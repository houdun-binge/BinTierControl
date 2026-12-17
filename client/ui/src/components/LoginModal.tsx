import { useEffect, useRef, useState } from 'react';
import type { FormEvent, KeyboardEvent as ReactKeyboardEvent } from 'react';

import { api, errorText } from '../api';
import type { CenterState } from '../types';
import { BrandMark, HearthIcon } from './HearthIcon';

type AuthMode = 'login' | 'register';

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])';

function passwordStrength(password: string): { level: 0 | 1 | 2 | 3; label: string } {
  if (password.length < 6) return { level: 0, label: '至少 6 位' };
  if (password.length < 8) return { level: 1, label: '已满足最低要求' };
  if (password.length < 12) return { level: 2, label: '可用，建议增加长度' };
  return { level: 3, label: '长度良好' };
}

interface Props {
  /** `true` 时覆盖整个应用；未登录期间不可关闭。 */
  open: boolean;
  /** 启动时还在读取登录状态。 */
  checking: boolean;
  /** 读取登录状态失败时的错误。 */
  statusError: string | null;
  onRetry: () => void;
  onSuccess: (state: CenterState) => void;
}

/**
 * 全局登录门禁。
 *
 * 登录与注册共用中心账号验证界面。未登录时主界面不渲染，窗口内也没有
 * 关闭或跳过入口；仅保留退出应用的操作。
 */
export function LoginModal({ open, checking, statusError, onRetry, onSuccess }: Props) {
  const [mode, setMode] = useState<AuthMode>('login');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [rememberLogin, setRememberLogin] = useState(true);
  const [busy, setBusy] = useState(false);
  const [quitting, setQuitting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  const usernameRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open || checking) return;
    const frame = window.requestAnimationFrame(() => {
      if (!document.activeElement || !dialogRef.current?.contains(document.activeElement)) {
        usernameRef.current?.focus();
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [checking, open]);

  if (!open) return null;

  const strength = passwordStrength(password);

  function switchMode(next: AuthMode) {
    setMode(next);
    setPassword('');
    setConfirmPassword('');
    setShowPassword(false);
    setErr(null);
  }

  function trapFocus(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (event.key !== 'Tab') return;
    const dialog = dialogRef.current;
    if (!dialog) return;
    const focusable = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
      (node) => node.getAttribute('aria-hidden') !== 'true',
    );
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!dialog.contains(document.activeElement)) {
      event.preventDefault();
      first.focus();
      return;
    }
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const name = username.trim();
    if (!name || !password) {
      setErr('请输入账号名称和密码');
      return;
    }
    if (mode === 'register') {
      if (password.length < 6) {
        setErr('密码至少需要 6 位');
        return;
      }
      if (password !== confirmPassword) {
        setErr('两次输入的密码不一致');
        return;
      }
    }
    setBusy(true);
    setErr(null);
    try {
      const input = { username: name, password, rememberLogin };
      const next =
        mode === 'register'
          ? await api.centerRegister(input)
          : await api.centerLogin(input);
      setPassword('');
      setConfirmPassword('');
      onSuccess(next);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function quitApplication() {
    if (quitting) return;
    setQuitting(true);
    setErr(null);
    try {
      await api.quitApp();
    } catch (e) {
      setQuitting(false);
      setErr(`退出失败：${errorText(e)}`);
    }
  }

  return (
    <div
      ref={dialogRef}
      className="hearth-login gm-login"
      role="dialog"
      aria-modal="true"
      aria-labelledby="hearth-login-title"
      aria-describedby="hearth-login-description"
      onKeyDown={trapFocus}
    >
      <section className="gm-login-visual">
        <div className="gm-login-brand">
          <BrandMark size={42} />
          <span>
            <strong>BinTierControl</strong>
            <small>安全组网控制台</small>
          </span>
        </div>

        <div className="gm-login-copy">
          <span className="gm-eyebrow">中心化安全组网</span>
          <h1>
            统一管理
            <br />
            设备、房间与连接。
          </h1>
          <p>
            仅使用中心下发的服务器配置；房间、成员与权限由控制面统一管理。
          </p>
        </div>

        <div className="gm-login-art" aria-hidden="true">
          <svg viewBox="0 0 500 360">
            <circle cx="244" cy="188" r="154" fill="var(--gm-art-orb)" />
            <circle
              cx="244"
              cy="188"
              r="108"
              fill="none"
              stroke="var(--gm-art-ring)"
              strokeWidth="2"
              strokeDasharray="4 10"
            />
            <path
              d="M111 259 236 164 379 134 384 244 264 292 236 164 111 259ZM111 259 264 292M379 134 384 244"
              fill="none"
              stroke="var(--gm-art-line)"
              strokeWidth="3"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
            <circle cx="111" cy="259" r="15" fill="var(--gm-art-surface)" />
            <circle cx="111" cy="259" r="8" fill="#fbbc04" />
            <circle cx="379" cy="134" r="15" fill="var(--gm-art-surface)" />
            <circle cx="379" cy="134" r="8" fill="#ea6b62" />
            <circle cx="264" cy="292" r="15" fill="var(--gm-art-surface)" />
            <circle cx="264" cy="292" r="8" fill="#1a73e8" />
            <circle cx="384" cy="244" r="15" fill="var(--gm-art-surface)" />
            <circle cx="384" cy="244" r="8" fill="#8e6be8" />
            <circle cx="236" cy="164" r="34" fill="var(--gm-art-surface)" />
            <circle cx="236" cy="164" r="21" fill="var(--gm-art-primary)" />
            <path
              d="M229 164h14M236 157v14"
              fill="none"
              stroke="#fff"
              strokeWidth="3"
              strokeLinecap="round"
            />
          </svg>
        </div>

        <p className="gm-login-visual-foot">
          身份验证后可查看当前账号的设备、房间与联系人状态。客户端不提供手动服务器、对等节点或网络密钥配置入口。
        </p>
      </section>

      <section className="gm-login-form-side" aria-label="账号登录">
        <div className="gm-login-card">
          <span className="gm-eyebrow">中心账号</span>
          <h2 id="hearth-login-title">
            {mode === 'login' ? '登录 BinTierControl' : '创建中心账号'}
          </h2>
          <p id="hearth-login-description" className="gm-login-lead">
            {mode === 'login'
              ? '请输入中心账号与密码。账号名称同时用于房间内的成员显示。'
              : '创建账号后可加入中心管理的房间；账号名称会成为房间内的成员显示名。'}
          </p>

          {checking ? (
            <>
              <p className="sr-only" role="status">
                正在检查登录状态
              </p>
              <div className="gm-login-checking" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
            </>
          ) : (
            <>
              {statusError && (
                <div className="gm-login-restore-error" role="alert">
                  <span>
                    <strong>无法验证已保存的登录状态</strong>
                    {statusError}
                  </span>
                  <button className="hearth-soft-button" type="button" onClick={onRetry}>
                    重试自动登录
                  </button>
                </div>
              )}
              <div className="gm-auth-switch" role="group" aria-label="登录或注册">
                <button
                  type="button"
                  aria-pressed={mode === 'login'}
                  className={mode === 'login' ? 'is-active' : ''}
                  onClick={() => switchMode('login')}
                >
                  登录
                </button>
                <button
                  type="button"
                  aria-pressed={mode === 'register'}
                  className={mode === 'register' ? 'is-active' : ''}
                  onClick={() => switchMode('register')}
                >
                  创建账号
                </button>
              </div>

              <form className="gm-login-form" onSubmit={(event) => void submit(event)}>
                <label className="gm-field">
                  <span>账号名称</span>
                  <span className="gm-input-wrap">
                    <HearthIcon name="friends" size={17} />
                    <input
                      ref={usernameRef}
                      value={username}
                      onChange={(e) => setUsername(e.target.value)}
                      placeholder="请输入中心账号"
                      autoComplete="username"
                      maxLength={64}
                      autoFocus
                    />
                  </span>
                </label>

                <label className="gm-field">
                  <span>密码</span>
                  <span className="gm-input-wrap">
                    <HearthIcon name="lock" size={17} />
                    <input
                      type={showPassword ? 'text' : 'password'}
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                      placeholder={mode === 'register' ? '至少 6 位' : '请输入密码'}
                      autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                      minLength={mode === 'register' ? 6 : undefined}
                      maxLength={128}
                      aria-describedby={mode === 'register' ? 'hearth-password-hint' : undefined}
                    />
                    <button
                      className="gm-input-action"
                      type="button"
                      aria-label={showPassword ? '隐藏密码' : '显示密码'}
                      title={showPassword ? '隐藏密码' : '显示密码'}
                      onClick={() => setShowPassword((visible) => !visible)}
                    >
                      <HearthIcon name={showPassword ? 'eye-off' : 'eye'} size={17} />
                    </button>
                  </span>
                </label>

                {mode === 'register' && (
                  <>
                    <div id="hearth-password-hint" className="gm-password-meter">
                      <span className="gm-password-bars" aria-hidden="true">
                        <i className={strength.level >= 1 ? 'is-on' : ''} />
                        <i className={strength.level >= 2 ? 'is-on' : ''} />
                        <i className={strength.level >= 3 ? 'is-on' : ''} />
                      </span>
                      <span>{strength.label}</span>
                    </div>

                    <label className="gm-field">
                      <span>确认密码</span>
                      <span className="gm-input-wrap">
                        <HearthIcon name="lock" size={17} />
                        <input
                          type={showPassword ? 'text' : 'password'}
                          value={confirmPassword}
                          onChange={(e) => setConfirmPassword(e.target.value)}
                          placeholder="再次输入密码"
                          autoComplete="new-password"
                          maxLength={128}
                        />
                      </span>
                    </label>
                  </>
                )}

                <label className="gm-remember-login">
                  <input
                    type="checkbox"
                    checked={rememberLogin}
                    onChange={(event) => setRememberLogin(event.target.checked)}
                  />
                  <span>
                    <strong>记住登录状态，下次自动登录</strong>
                    <small>
                      仅保存由系统密钥存储保护的会话令牌，不保存密码。会话撤销、过期或账号禁用后需重新登录。
                    </small>
                  </span>
                </label>

                {err && (
                  <p className="gm-login-error" role="alert">
                    {err}
                  </p>
                )}

                <button
                  className="hearth-login-submit gm-login-submit"
                  type="submit"
                  disabled={busy || !username.trim() || !password}
                >
                  <span>
                    {busy
                      ? '正在验证…'
                      : mode === 'register'
                        ? '创建账号并登录'
                        : '登录'}
                  </span>
                </button>
              </form>

              <div className="gm-login-boundary">
                <span>
                  <HearthIcon name="shield" size={18} />
                </span>
                <p>
                  <strong>登录凭据仅提交至中心控制面</strong>
                  本地不保存密码；界面不显示服务器地址、网络密钥、令牌或设备标识。
                </p>
              </div>

              <p className="gm-login-help">
                忘记密码请联系中心管理员重置。未勾选时，登录会话仅在本次应用运行期间有效。
              </p>
            </>
          )}

          <div className="gm-login-footer">
            <span>登录门禁不可跳过</span>
            <button
              type="button"
              disabled={quitting}
              onClick={() => void quitApplication()}
            >
              <HearthIcon name="logout" size={15} />
              {quitting ? '正在退出…' : '退出应用'}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
