import { useEffect, useState } from 'react';

import {
  api,
  checkForUpdate,
  errorCode,
  errorText,
  installUpdate,
  updaterEnabled,
} from '../api';
import type { DiagnosticsView, SettingsView as SettingsData, SystemView } from '../types';
import type { ThemePref } from '../theme';
import { AccountSecurity } from '../components/AccountSecurity';
import { HearthIcon } from '../components/HearthIcon';

interface Props {
  /** 是否已登录中心：账号安全卡片只在登录后显示。 */
  loggedIn: boolean;
  /** 系统视图：密钥保护状态与提权状态在设置页只读展示。 */
  system: SystemView | null;
  /** 启动时已经查到的新版本：进页面就先显示卡片，省掉再点一次「检查更新」。 */
  knownUpdate?: { version: string; notes: string; at: string } | null;
  /** 主题偏好由 App 持有，这里只负责显示与改值（顶栏按钮与设置页必须同步）。 */
  themePref: ThemePref;
  onThemeChange: (p: ThemePref) => void;
  /** 打开连接诊断弹窗（检查结果与处理入口在弹窗里）。 */
  onOpenDiagnostics: () => void;
  /** 打开运行组件页（从设置页进入，不占用主导航）。 */
  onOpenKernels?: () => void;
}

/** 一次检查更新的结果。`latest` 也要给时间戳：否则用户分不清是刚查的还是上次的残留。 */
type UpdateCheck =
  | { kind: 'found'; version: string; notes: string; at: string }
  | { kind: 'latest'; at: string }
  | { kind: 'installed'; version?: string; at: string }
  | { kind: 'error'; text: string; at: string };

function nowHm(): string {
  return new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' });
}

function Toggle({
  checked,
  onChange,
  title,
  desc,
  disabled,
  icon,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  title: string;
  desc: string;
  disabled?: boolean;
  icon: 'power' | 'loop';
}) {
  return (
    <label className={`gm-setting-row setting-row${disabled ? ' is-disabled' : ''}`}>
      <span className="gm-setting-icon">
        <HearthIcon name={icon} size={19} />
      </span>
      <div className="gm-setting-copy setting-text">
        <strong className="setting-title">{title}</strong>
        <span className="dim small">{desc}</span>
      </div>
      <input
        type="checkbox"
        className="gm-switch switch"
        role="switch"
        aria-label={title}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

/**
 * 设置页。
 *
 * 只放**真的会改变行为**的开关。保存是增量的：只把动过的字段发给后端，
 * 避免两个窗口同时改设置时互相覆盖。开机自启写注册表失败时（B1007），
 * 界面保留保存前的值，不做出「已经开了」的假象。
 */
export function SettingsView({
  loggedIn,
  system,
  knownUpdate,
  themePref,
  onThemeChange,
  onOpenDiagnostics,
  onOpenKernels,
}: Props) {
  const [saved, setSaved] = useState<SettingsData | null>(null);
  const [draft, setDraft] = useState<SettingsData | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ kind: 'ok' | 'err'; text: string } | null>(null);
  const [diag, setDiag] = useState<DiagnosticsView | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);
  const [updaterOn, setUpdaterOn] = useState(false);
  const [updBusy, setUpdBusy] = useState(false);
  const [upd, setUpd] = useState<UpdateCheck | null>(() =>
    knownUpdate ? { kind: 'found', version: knownUpdate.version, notes: knownUpdate.notes, at: knownUpdate.at } : null,
  );

  useEffect(() => {
    void updaterEnabled()
      .then(setUpdaterOn)
      .catch(() => setUpdaterOn(false));
  }, []);

  async function checkUpd() {
    setUpdBusy(true);
    try {
      const found = await checkForUpdate();
      setUpd(
        found
          ? { kind: 'found', version: found.version, notes: found.notes, at: nowHm() }
          : { kind: 'latest', at: nowHm() },
      );
    } catch (e) {
      setUpd({ kind: 'error', text: errorText(e), at: nowHm() });
    } finally {
      setUpdBusy(false);
    }
  }

  async function applyUpd() {
    setUpdBusy(true);
    try {
      await installUpdate();
      setUpd({ kind: 'installed', version: upd?.kind === 'found' ? upd.version : undefined, at: nowHm() });
    } catch (e) {
      setUpd({ kind: 'error', text: errorText(e), at: nowHm() });
    } finally {
      setUpdBusy(false);
    }
  }
  async function exportDiagnostics() {
    setDiagBusy(true);
    setMsg(null);
    try {
      setDiag(await api.exportDiagnostics());
    } catch (e) {
      setMsg({ kind: 'err', text: errorText(e) });
    } finally {
      setDiagBusy(false);
    }
  }

  useEffect(() => {
    let alive = true;
    void api
      .settings()
      .then((s) => {
        if (!alive) return;
        setSaved(s);
        setDraft(s);
      })
      .catch((e) => {
        if (alive) setMsg({ kind: 'err', text: errorText(e) });
      });
    return () => {
      alive = false;
    };
  }, []);

  if (!draft || !saved) {
    return (
      <main className="hearth-page hearth-simple-page">
        <section className="hearth-panel hearth-loading-panel">
          <span className="hearth-soft-icon">
            <HearthIcon name="settings" size={19} />
          </span>
          <div>
            <strong>{msg ? msg.text : '正在读取设置…'}</strong>
            <p>客户端偏好仅在本机生效，不会改写中心下发的网络配置。</p>
          </div>
        </section>
      </main>
    );
  }

  const dirty =
    draft.auto_start !== saved.auto_start ||
    draft.resume_on_launch !== saved.resume_on_launch ||
    draft.auto_connect !== saved.auto_connect ||
    draft.log_retain_days !== saved.log_retain_days;

  const set = <K extends keyof SettingsData>(k: K, v: SettingsData[K]) => {
    setDraft((d) => (d ? { ...d, [k]: v } : d));
    setMsg(null);
  };

  const save = async () => {
    setBusy(true);
    setMsg(null);
    try {
      const next = await api.updateSettings({
        ...(draft.auto_start !== saved.auto_start ? { autoStart: draft.auto_start } : {}),
        ...(draft.resume_on_launch !== saved.resume_on_launch
          ? { resumeOnLaunch: draft.resume_on_launch }
          : {}),
        ...(draft.auto_connect !== saved.auto_connect
          ? { autoConnect: draft.auto_connect }
          : {}),
        ...(draft.log_retain_days !== saved.log_retain_days
          ? { logRetainDays: draft.log_retain_days }
          : {}),
      });
      setSaved(next);
      setDraft(next);
      setMsg({ kind: 'ok', text: '设置已保存' });
    } catch (e) {
      // 开机自启写注册表失败：把开关拨回保存前的状态，别让用户以为已经生效。
      if (errorCode(e) === 'B1007') {
        setDraft((d) => (d ? { ...d, auto_start: saved.auto_start } : d));
      }
      setMsg({ kind: 'err', text: errorText(e) });
    } finally {
      setBusy(false);
    }
  };

  const themeOptions = [
    ['light', '浅色'],
    ['dark', '深色'],
    ['system', '跟随系统'],
  ] as const;

  return (
    <main className="hearth-page hearth-simple-page hearth-settings-page gm-page gm-settings-page">
      {msg && (
        <div
          className={`hearth-inline-notice is-${msg.kind === 'ok' ? 'info' : 'error'}`}
          role="status"
        >
          <span>{msg.text}</span>
        </div>
      )}

      <header className="gm-page-head">
        <div>
          <h1>设置</h1>
          <p>管理界面外观、启动行为、更新与诊断工具。</p>
        </div>
        <div className="gm-head-actions">
          <span className={`gm-saved-chip${dirty ? ' is-dirty' : ''}`}>
            <HearthIcon name={dirty ? 'clock' : 'check'} size={16} />
            {dirty ? '有未保存更改' : '已保存'}
          </span>
          {dirty && (
            <button
              className="hearth-button hearth-button-compact"
              type="button"
              onClick={() => void save()}
              disabled={busy}
            >
              {busy ? '保存中…' : '保存设置'}
            </button>
          )}
        </div>
      </header>

      <div className="gm-settings-grid">
        <div className="gm-settings-column">
          <section className="gm-card gm-settings-card">
            <div className="gm-section-title">
              <span className="gm-icon-tile">
                <HearthIcon name="palette" size={22} />
              </span>
              <div>
                <h2>界面外观</h2>
                <p>外观偏好仅影响本机界面，不修改内核与网络行为。</p>
              </div>
            </div>
            <div className="gm-theme-grid" role="group" aria-label="界面主题">
              {themeOptions.map(([key, label]) => (
                <button
                  key={key}
                  className={`gm-theme-option${themePref === key ? ' is-active' : ''}`}
                  type="button"
                  aria-pressed={themePref === key}
                  onClick={() => onThemeChange(key)}
                >
                  <span className={`gm-theme-swatch is-${key}`} aria-hidden="true">
                    <i className="gm-sw-side" />
                    <i className="gm-sw-card one" />
                    <i className="gm-sw-pill" />
                    <i className="gm-sw-card two" />
                  </span>
                  <span className="gm-theme-label">{label}</span>
                  <span className="gm-theme-check">
                    <HearthIcon name="check" size={14} />
                  </span>
                </button>
              ))}
            </div>
          </section>

          <section className="gm-card gm-settings-card">
            <div className="gm-section-title">
              <span className="gm-icon-tile">
                <HearthIcon name="power" size={22} />
              </span>
              <div>
                <h2>启动与连接</h2>
                <p>控制客户端的启动行为和房间内自动重连。</p>
              </div>
            </div>
            <div className="gm-setting-list">
              <Toggle
                checked={draft.auto_start}
                onChange={(value) => set('auto_start', value)}
                title="开机时自动启动 BinTierControl"
                desc="登录 Windows 后自动打开客户端，不会自动发起组网。"
                icon="power"
              />
              <Toggle
                checked={draft.auto_connect}
                onChange={(value) => set('auto_connect', value)}
                title="进入房间后断线自动重连"
                desc="仅在进入可连接的已加入房间后生效；启动或登录时不会自动组网，手动断开后不再自动重连。"
                icon="loop"
              />
            </div>
          </section>
        </div>

        <div className="gm-settings-column">
          <section className="gm-card gm-settings-card">
            <div className="gm-section-title">
              <span className="gm-icon-tile is-amber">
                <HearthIcon name="download" size={22} />
              </span>
              <div>
                <h2>版本与运行环境</h2>
                <p>当前构建版本、运行组件与权限状态。</p>
              </div>
            </div>

            <div className="gm-info-rows">
              <div>
                <span>当前版本</span>
                <strong>BinTierControl {draft.app_version}</strong>
              </div>
              <div>
                <span>运行组件</span>
                <strong>EasyTier {system?.default_kernel_version || '2.7.1'}</strong>
              </div>
              <div>
                <span>远程更新源</span>
                <em className={`gm-badge${updaterOn ? ' is-blue' : ''}`}>
                  {updaterOn ? '已配置' : '未配置'}
                </em>
              </div>
              <div>
                <span>管理员权限</span>
                <strong>
                  {system?.elevated
                    ? '已提权（可创建 TUN）'
                    : '按需授权（进入房间时请求）'}
                </strong>
              </div>
            </div>

            {(updaterOn || onOpenKernels) && (
              <div className="gm-settings-actions">
                {updaterOn && (
                  <button
                    className="hearth-soft-button hearth-button-compact"
                    disabled={updBusy}
                    onClick={() => void checkUpd()}
                  >
                    <HearthIcon name="refresh" size={16} />
                    {updBusy ? '检查中…' : '检查更新'}
                  </button>
                )}
                {onOpenKernels && (
                  <button
                    className="hearth-soft-button hearth-button-compact"
                    onClick={onOpenKernels}
                  >
                    <HearthIcon name="power" size={16} />
                    运行组件
                  </button>
                )}
              </div>
            )}

            {upd && (
              <div className={`upd-card upd-${upd.kind}`} role="status">
                <span className="upd-mark" aria-hidden="true">
                  {upd.kind === 'found'
                    ? '↑'
                    : upd.kind === 'latest'
                      ? '✓'
                      : upd.kind === 'installed'
                        ? '⟳'
                        : '!'}
                </span>
                <div className="upd-body">
                  <span className="upd-title">
                    {upd.kind === 'found' && `发现新版本 v${upd.version}`}
                    {upd.kind === 'latest' && '已是最新版本'}
                    {upd.kind === 'installed' && `v${upd.version ?? ''} 已下载安装`}
                    {upd.kind === 'error' && '检查更新失败'}
                  </span>
                  <span className="upd-sub">
                    {upd.kind === 'found' &&
                      `当前 ${draft.app_version} · ${upd.at} 检查`}
                    {upd.kind === 'latest' &&
                      `当前 ${draft.app_version} · ${upd.at} 检查`}
                    {upd.kind === 'installed' &&
                      '关闭 BinTierControl 后重新打开即可使用新版本'}
                    {upd.kind === 'error' && `${upd.text} · ${upd.at}`}
                  </span>
                  {upd.kind === 'found' && upd.notes && (
                    <span className="upd-notes">{upd.notes}</span>
                  )}
                </div>
                {upd.kind === 'found' && (
                  <button
                    className="hearth-button hearth-button-compact upd-cta"
                    disabled={updBusy}
                    onClick={() => void applyUpd()}
                  >
                    {updBusy ? '正在下载…' : `更新到 v${upd.version}`}
                  </button>
                )}
              </div>
            )}
          </section>

          <section className="gm-card gm-settings-card">
            <div className="gm-section-title">
              <span className="gm-icon-tile">
                <HearthIcon name="folder" size={22} />
              </span>
              <div>
                <h2>连接诊断与日志</h2>
                <p>检查运行环境，或导出脱敏诊断信息。</p>
              </div>
            </div>
            <div className="gm-action-list">
              <button type="button" onClick={onOpenDiagnostics}>
                <span className="gm-action-icon">
                  <HearthIcon name="activity" size={20} />
                </span>
                <span>
                  <strong>连接诊断</strong>
                  <small>检查客户端环境、运行组件、中心会话与组网状态</small>
                </span>
                <HearthIcon name="chevron" size={17} />
              </button>
              <button type="button" onClick={() => void api.openLogsDir()}>
                <span className="gm-action-icon is-purple">
                  <HearthIcon name="external" size={20} />
                </span>
                <span>
                  <strong>打开日志</strong>
                  <small>查看客户端运行日志与配置同步记录</small>
                </span>
                <HearthIcon name="chevron" size={17} />
              </button>
              <button type="button" onClick={() => void api.openDiagnosticsDir()}>
                <span className="gm-action-icon is-muted">
                  <HearthIcon name="folder" size={20} />
                </span>
                <span>
                  <strong>打开诊断目录</strong>
                  <small>查看已导出的诊断文件</small>
                </span>
                <HearthIcon name="chevron" size={17} />
              </button>
              <button type="button" disabled={diagBusy} onClick={() => void exportDiagnostics()}>
                <span className="gm-action-icon is-amber">
                  <HearthIcon name="download" size={20} />
                </span>
                <span>
                  <strong>{diagBusy ? '正在导出…' : '导出诊断包'}</strong>
                  <small>汇总配置摘要、最近事件与脱敏日志，不包含网络密钥</small>
                </span>
                <HearthIcon name="chevron" size={17} />
              </button>
            </div>
            {diag && (
              <p className="gm-inline-note mono">
                {diag.path}（{diag.files} 个文件，{(diag.bytes / 1024).toFixed(1)} KB）
              </p>
            )}
          </section>
        </div>
      </div>

      <section className="gm-boundary-card gm-settings-boundary">
        <span className="gm-boundary-icon">
          <HearthIcon name="lock" size={25} />
        </span>
        <div>
          <span className="gm-eyebrow">隐私边界</span>
          <h2>敏感连接信息不会出现在界面中。</h2>
          <p>
            服务器地址、网络密钥、对等连接地址、令牌与设备标识仅在后台使用。房间所有权不可转让；如需交接，请联系中心管理员。
          </p>
        </div>
      </section>

      <div className="gm-security-wrap">
        <AccountSecurity loggedIn={loggedIn} />
      </div>
    </main>
  );
}
