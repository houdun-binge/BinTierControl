import { useCallback, useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';

import { api, errorText } from '../api';
import { sinceMsText } from '../format';
import type { CenterSecuritySessionState, CenterSecurityState } from '../types';

/** 秒级时间戳 → `12-14 18:05`（登录/最近活动都只到分钟）。 */
function timeText(sec: number | undefined): string {
  if (!sec || !Number.isFinite(sec)) return '—';
  const d = new Date(sec * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function actionText(action: string): string {
  if (action === 'auth.register') return '注册';
  return '登录';
}

/**
 * 表单错误只给人话：IPC 的 `B1009` 与「检查账号密码…」提示在改密码场景里
 * 会误导（当前密码填错不是登录失效），这里取服务端原文并去掉错误码前缀。
 */
function securityError(e: unknown): string {
  if (typeof e === 'object' && e !== null && 'message' in e) {
    const msg = (e as { message?: unknown }).message;
    if (typeof msg === 'string' && msg.trim()) {
      return msg.trim().replace(/^B\d{4}:?\s*/, '');
    }
  }
  return errorText(e).replace(/^B\d{4}:?\s*/, '');
}

interface Props {
  loggedIn: boolean;
}

/**
 * 账号安全：中心会话、修改密码与最近登录。
 *
 * 会话列表只来自服务端内存（客户端 Bearer 令牌的会话），不含令牌本身；
 * 终止其他会话后，对方下一次中心请求会收到 401 并回到登录门禁；
 * 中心同时断开对应设备的当前 EasyTier 连接，并阻止其在重新登录前自动重连。
 */
export function AccountSecurity({ loggedIn }: Props) {
  const [state, setState] = useState<CenterSecurityState | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [revokingAll, setRevokingAll] = useState(false);
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [changing, setChanging] = useState(false);
  const alive = useRef(true);

  const load = useCallback(async (quiet = false) => {
    if (!quiet) setLoading(true);
    try {
      const next = await api.centerSecurity();
      if (!alive.current) return;
      setState(next);
      if (!quiet) setErr(null);
    } catch (e) {
      if (alive.current && !quiet) setErr(securityError(e));
    } finally {
      if (alive.current && !quiet) setLoading(false);
    }
  }, []);

  useEffect(() => {
    alive.current = true;
    if (!loggedIn) {
      setState(null);
      return () => {
        alive.current = false;
      };
    }
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load(true);
    }, 60_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load(true);
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      alive.current = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [loggedIn, load]);

  if (!loggedIn) return null;

  const sessions = state?.sessions ?? [];
  const logins = state?.logins ?? [];
  const others = sessions.filter((s) => !s.current);

  async function revoke(session: CenterSecuritySessionState) {
    if (!window.confirm(`终止「${session.label}」的中心会话？当前 EasyTier 组网连接将被断开，并在重新登录中心前阻止自动重连。`)) return;
    setBusyId(session.id);
    setErr(null);
    setInfo(null);
    try {
      await api.centerSessionRevoke(session.id);
      setInfo(`已终止「${session.label}」的中心会话，并阻止对应设备自动重连`);
      await load(true);
    } catch (e) {
      setErr(securityError(e));
    } finally {
      setBusyId(null);
    }
  }

  async function revokeOthers() {
    if (
      !window.confirm(
        `终止其他 ${others.length} 个中心会话？这些客户端需要重新登录，对应 EasyTier 组网连接将被断开并阻止自动重连；当前会话及其设备连接不受影响。`,
      )
    ) {
      return;
    }
    setRevokingAll(true);
    setErr(null);
    setInfo(null);
    try {
      const revoked = await api.centerSessionsRevokeOthers();
      setInfo(
        revoked > 0
          ? `已终止 ${revoked} 个其他中心会话，并阻止对应设备自动重连`
          : '没有其他在线会话',
      );
      await load(true);
    } catch (e) {
      setErr(securityError(e));
    } finally {
      setRevokingAll(false);
    }
  }

  async function changePassword(e: FormEvent) {
    e.preventDefault();
    if (!currentPassword) {
      setErr('请输入当前密码');
      return;
    }
    const len = newPassword.length;
    if (len < 6 || len > 128) {
      setErr('新密码长度必须为 6..=128 位');
      return;
    }
    if (newPassword !== confirmPassword) {
      setErr('两次输入的新密码不一致');
      return;
    }
    if (newPassword === currentPassword) {
      setErr('新密码不能与当前密码相同');
      return;
    }
    setChanging(true);
    setErr(null);
    setInfo(null);
    try {
      const revoked = await api.centerPasswordChange(currentPassword, newPassword);
      setCurrentPassword('');
      setNewPassword('');
      setConfirmPassword('');
      setInfo(
        revoked > 0
          ? `密码已更新，已终止 ${revoked} 个其他中心会话并阻止对应设备自动重连`
          : '密码已更新',
      );
      await load(true);
    } catch (e) {
      setErr(securityError(e));
    } finally {
      setChanging(false);
    }
  }

  return (
    <section className="card settings-section security-section">
      <h2>账号安全</h2>

      {err && <div className="banner banner-error">{err}</div>}
      {info && <div className="banner banner-info">{info}</div>}

      <div className="security-block">
        <div className="security-head">
          <div className="setting-text">
            <span className="setting-title">中心会话</span>
            <span className="dim small">
              终止会话会立即关闭中心控制面登录与 SSE，断开对应设备当前的 EasyTier 组网连接，并阻止其在重新登录中心前自动重连；当前会话及其设备连接不受影响。
            </span>
          </div>
          <button
            className="ghost small"
            type="button"
            disabled={revokingAll || others.length === 0}
            onClick={() => void revokeOthers()}
          >
            {revokingAll ? '处理中…' : '终止其他会话'}
          </button>
        </div>

        {loading && !state && <p className="dim small">正在读取中心会话…</p>}
        {state && sessions.length === 0 && (
          <p className="dim small">暂无可显示的登录会话。</p>
        )}
        {sessions.length > 0 && (
          <div className="security-list">
            {sessions.map((s) => (
              <div className="security-row" key={s.id}>
                <div className="security-main">
                  <div className="security-title">
                    <span>{s.label}</span>
                    {s.current && <span className="badge badge-ok">当前会话</span>}
                  </div>
                  <div className="dim small">
                    登录于 {timeText(s.created_at)} · 最近活动{' '}
                    {sinceMsText(s.last_seen * 1000)}
                  </div>
                </div>
                {!s.current && (
                  <button
                    className="ghost small"
                    type="button"
                    disabled={busyId === s.id || revokingAll}
                    onClick={() => void revoke(s)}
                  >
                    {busyId === s.id ? '处理中…' : '终止'}
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="security-block">
        <div className="security-head">
          <div className="setting-text">
            <span className="setting-title">修改密码</span>
            <span className="dim small">
              密码同时用于登录中心；修改成功后其他中心会话会自动终止，对应设备连接断开并阻止自动重连，当前会话保持登录。
              房主身份绑定当前账号且不支持转让；账号无法登录时，所创建的房间将无法管理。
            </span>
          </div>
        </div>
        <form className="security-password" onSubmit={(e) => void changePassword(e)}>
          <div className="form-grid">
            <label className="field">
              <span>当前密码</span>
              <input
                type="password"
                value={currentPassword}
                autoComplete="current-password"
                maxLength={128}
                onChange={(e) => setCurrentPassword(e.target.value)}
              />
            </label>
            <label className="field">
              <span>新密码</span>
              <input
                type="password"
                value={newPassword}
                autoComplete="new-password"
                maxLength={128}
                onChange={(e) => setNewPassword(e.target.value)}
              />
            </label>
            <label className="field">
              <span>确认新密码</span>
              <input
                type="password"
                value={confirmPassword}
                autoComplete="new-password"
                maxLength={128}
                onChange={(e) => setConfirmPassword(e.target.value)}
              />
            </label>
          </div>
          <div className="security-actions">
            <span className="dim small">至少 6 位；修改后当前设备保持登录。</span>
            <button
              className="primary small"
              type="submit"
              disabled={
                changing ||
                !currentPassword ||
                !newPassword ||
                !confirmPassword
              }
            >
              {changing ? '保存中…' : '保存新密码'}
            </button>
          </div>
        </form>
      </div>

      {logins.length > 0 && (
        <div className="security-block">
          <div className="security-head">
            <div className="setting-text">
              <span className="setting-title">最近登录</span>
              <span className="dim small">最近 20 条登录 / 注册记录，失败也会列出。</span>
            </div>
          </div>
          <div className="security-logins">
            {logins.map((l, i) => (
              <div className="security-login-row" key={`${l.ts}-${i}`}>
                <span
                  className={`security-login-dot${
                    l.result === 'ok' ? ' is-ok' : ' is-bad'
                  }`}
                  aria-hidden="true"
                />
                <span className="security-login-time mono">{l.ts}</span>
                <span className="security-login-action">{actionText(l.action)}</span>
                <span
                  className={l.result === 'ok' ? 'security-ok' : 'warn-text'}
                >
                  {l.result === 'ok' ? '成功' : '失败'}
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}
