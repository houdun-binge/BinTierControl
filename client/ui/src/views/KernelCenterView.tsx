import { useCallback, useEffect, useRef, useState } from 'react';

import { api, errorText, getBridge } from '../api';
import { HearthIcon } from '../components/HearthIcon';
import type { KernelProgress, KernelView, RemoteKernelView, VerifyView } from '../types';

function fmtSize(n: number): string {
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${n} B`;
}

function fmtDate(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toISOString().slice(0, 10);
}

const REQUIRED = '2.7.1';

/**
 * 运行组件页。客户端固定只使用 EasyTier 2.7.1：安装、校验、重新下载与本地导入。
 */
export function KernelCenterView() {
  const [kernels, setKernels] = useState<KernelView[]>([]);
  const [remote, setRemote] = useState<RemoteKernelView[]>([]);
  const [remoteErr, setRemoteErr] = useState<string | null>(null);
  const [remoteLoading, setRemoteLoading] = useState(false);
  const [corePath, setCorePath] = useState('');
  const [cliPath, setCliPath] = useState('');
  const [busy, setBusy] = useState(false);
  const [busyVersion, setBusyVersion] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [verify, setVerify] = useState<VerifyView | null>(null);
  const [dlProg, setDlProg] = useState<KernelProgress | null>(null);
  const lastSample = useRef<{ at: number; downloaded: number } | null>(null);
  const [dlSpeed, setDlSpeed] = useState(0);

  const refresh = useCallback(async () => {
    try {
      const list = await api.kernels();
      setKernels(list.filter((k) => k.supported && k.version === REQUIRED));
    } catch (e) {
      setErr(errorText(e));
    }
  }, []);

  const refreshRemote = useCallback(async () => {
    setRemoteLoading(true);
    setRemoteErr(null);
    try {
      const list = await api.remoteKernels();
      setRemote(list.filter((r) => r.version === REQUIRED));
    } catch (e) {
      setRemoteErr(errorText(e));
      setRemote([]);
    } finally {
      setRemoteLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
    void refreshRemote();
  }, [refresh, refreshRemote]);

  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    void (async () => {
      const bridge = await getBridge();
      if (!alive) return;
      un = await bridge.onKernelProgress((p) => {
        const now = Date.now();
        const prev = lastSample.current;
        if (p.stage === '下载中…' && prev && now > prev.at && p.downloaded >= prev.downloaded) {
          const instant = ((p.downloaded - prev.downloaded) / (now - prev.at)) * 1000;
          setDlSpeed((s) => (s === 0 ? instant : s * 0.6 + instant * 0.4));
        }
        if (p.stage !== '下载中…') setDlSpeed(0);
        lastSample.current = { at: now, downloaded: p.downloaded };
        setDlProg(p);
      });
    })();
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  async function doImport() {
    if (!corePath.trim() || !cliPath.trim()) return;
    setBusy(true);
    setErr(null);
    setInfo(null);
    setVerify(null);
    try {
      const k = await api.importKernel({
        version: REQUIRED,
        corePath: corePath.trim(),
        cliPath: cliPath.trim(),
      });
      setInfo(`已导入 EasyTier ${k.version}`);
      await refresh();
      await refreshRemote();
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function doDownload(v: string) {
    setBusy(true);
    setBusyVersion(v);
    setErr(null);
    setInfo(null);
    setVerify(null);
    setDlProg(null);
    try {
      const k = await api.downloadKernel({ version: v });
      setInfo(`已安装 EasyTier ${k.version}`);
      await refresh();
      await refreshRemote();
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
      setBusyVersion(null);
      setDlProg(null);
    }
  }

  async function doVerify(v: string) {
    setBusy(true);
    setBusyVersion(v);
    setErr(null);
    setInfo(null);
    try {
      setVerify(await api.verifyKernel(v));
    } catch (e) {
      setErr(errorText(e));
      setVerify(null);
    } finally {
      setBusy(false);
      setBusyVersion(null);
    }
  }

  const progressPercent = dlProg
    ? Math.min(
        100,
        dlProg.total > 0 ? (dlProg.downloaded / dlProg.total) * 100 : dlProg.percent,
      )
    : 0;

  return (
    <main className="hearth-page hearth-subpage gm-page gm-kernels-page">
      <header className="gm-page-head">
        <div>
          <h1>运行组件</h1>
          <p>客户端固定使用 EasyTier {REQUIRED}。安装并通过校验后即可连接中心组网。</p>
        </div>
        <div className="gm-head-actions">
          <span className="gm-badge is-blue">
            <HearthIcon name="shield" size={15} />
            EasyTier {REQUIRED}
          </span>
        </div>
      </header>

      {err && (
        <div className="hearth-inline-notice is-error" role="alert">
          <span>{err}</span>
        </div>
      )}
      {info && (
        <div className="hearth-inline-notice is-info" role="status">
          <span>{info}</span>
        </div>
      )}
      {verify && (
        <div
          className={`hearth-inline-notice ${verify.ok ? 'is-info' : 'is-error'}`}
          role={verify.ok ? 'status' : 'alert'}
        >
          <span>
            {verify.ok
              ? `${verify.version} 校验通过（文件摘要与清单一致）`
              : `${verify.version} 校验失败（core_ok=${verify.core_ok} cli_ok=${verify.cli_ok}）`}
          </span>
        </div>
      )}

      <div className="gm-kernel-grid">
        <section className="gm-card gm-kernel-card">
          <div className="gm-card-head">
            <div className="gm-section-title">
              <span className="gm-icon-tile">
                <HearthIcon name="server" size={21} />
              </span>
              <div>
                <h2>组件状态</h2>
                <p>当前客户端可使用的受支持运行组件。</p>
              </div>
            </div>
            <span className={`gm-badge${kernels.length > 0 ? ' is-blue' : ''}`}>
              {kernels.length > 0 ? '就绪' : '未安装'}
            </span>
          </div>

          {kernels.length === 0 ? (
            <div className="gm-empty-state gm-kernel-empty">
              <span className="gm-icon-tile is-muted">
                <HearthIcon name="download" size={20} />
              </span>
              <div>
                <strong>未安装 EasyTier {REQUIRED}</strong>
                <p>可通过在线安装包安装，或使用本地组件导入。</p>
              </div>
            </div>
          ) : (
            kernels.map((k) => (
              <div className="gm-kernel-ready" key={k.version}>
                <div className="gm-kernel-ready-main">
                  <span className="gm-icon-tile">
                    <HearthIcon name="shield" size={20} />
                  </span>
                  <div className="gm-kernel-copy">
                    <div className="gm-kernel-version mono">EasyTier {k.version}</div>
                    <div className="gm-kernel-meta">安装于 {fmtDate(k.installed_at)}</div>
                  </div>
                </div>
                <div className="gm-kernel-actions">
                  <button
                    className="gm-quiet-button"
                    disabled={busy}
                    onClick={() => void doVerify(k.version)}
                  >
                    {busyVersion === k.version ? '校验中…' : '校验'}
                  </button>
                </div>
              </div>
            ))
          )}
        </section>

        <section className="gm-card gm-kernel-card">
          <div className="gm-card-head">
            <div className="gm-section-title">
              <span className="gm-icon-tile is-purple">
                <HearthIcon name="download" size={21} />
              </span>
              <div>
                <h2>在线安装</h2>
                <p>获取适用于当前客户端的 EasyTier {REQUIRED} 安装包。</p>
              </div>
            </div>
            <button
              className="gm-quiet-button"
              type="button"
              onClick={() => void refreshRemote()}
              disabled={remoteLoading}
            >
              {remoteLoading ? '刷新中…' : '刷新'}
            </button>
          </div>

          {dlProg && (
            <div className="gm-kernel-progress">
              <div className="gm-kernel-progress-row">
                <span className="mono">
                  {busyVersion ?? ''} · {dlProg.stage}
                </span>
                <span className="mono">
                  {dlProg.total > 0 ? `${fmtSize(dlProg.downloaded)} / ${fmtSize(dlProg.total)}` : ''}
                  {dlSpeed > 0 ? ` · ${fmtSize(dlSpeed)}/s` : ''}
                </span>
              </div>
              <div
                className="gm-kernel-progress-track"
                role="progressbar"
                aria-label="EasyTier 安装包下载进度"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(progressPercent)}
              >
                <div
                  className="gm-kernel-progress-fill"
                  style={{ width: `${progressPercent}%` }}
                />
              </div>
            </div>
          )}

          {remoteErr ? (
            <div className="hearth-inline-notice is-error" role="alert">
              <span>
                {remoteErr}。检查网络后重试刷新，或使用本地组件导入。
              </span>
            </div>
          ) : remoteLoading && remote.length === 0 ? (
            <div className="gm-empty-state gm-kernel-empty">
              <span className="gm-icon-tile">
                <HearthIcon name="refresh" size={20} />
              </span>
              <div>
                <strong>正在获取安装包…</strong>
                <p>EasyTier {REQUIRED} 的版本信息正在同步。</p>
              </div>
            </div>
          ) : remote.length === 0 ? (
            <div className="gm-empty-state gm-kernel-empty">
              <span className="gm-icon-tile is-muted">
                <HearthIcon name="download" size={20} />
              </span>
              <div>
                <strong>暂无可用安装包</strong>
                <p>可以稍后刷新，或使用本地组件导入。</p>
              </div>
            </div>
          ) : (
            <div className="gm-kernel-list">
              {remote.map((r) => {
                const installed = kernels.some((k) => k.version === r.version);
                return (
                  <div className="gm-kernel-remote-row" key={r.version}>
                    <div className="gm-kernel-ready-main">
                      <span className="gm-icon-tile is-purple">
                        <HearthIcon name="server" size={20} />
                      </span>
                      <div className="gm-kernel-copy">
                        <div className="gm-kernel-version">
                          EasyTier {r.version}
                          <span className="gm-kernel-size"> · {fmtSize(r.asset_size)}</span>
                        </div>
                        <div className="gm-kernel-meta mono">{r.asset_name}</div>
                      </div>
                    </div>
                    <div className="gm-kernel-actions">
                      <button
                        className={
                          installed
                            ? 'gm-quiet-button'
                            : 'hearth-button hearth-button-compact'
                        }
                        disabled={busy}
                        onClick={() => void doDownload(r.version)}
                      >
                        {busyVersion === r.version
                          ? '下载中…'
                          : installed
                            ? '重新下载'
                            : '安装'}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        <section className="gm-card gm-kernel-card gm-kernel-import-card">
          <div className="gm-card-head">
            <div className="gm-section-title">
              <span className="gm-icon-tile is-amber">
                <HearthIcon name="folder" size={21} />
              </span>
              <div>
                <h2>本地组件导入</h2>
                <p>
                  选择版本为 EasyTier {REQUIRED} 的 core.exe 与 cli.exe；版本不符将被拒绝。
                </p>
              </div>
            </div>
          </div>
          <div className="gm-kernel-form">
            <label className="gm-field">
              <span>core.exe 路径</span>
              <input
                value={corePath}
                onChange={(e) => setCorePath(e.target.value)}
                placeholder="D:\tools\easytier\core.exe"
                className="mono"
              />
            </label>
            <label className="gm-field">
              <span>cli.exe 路径</span>
              <input
                value={cliPath}
                onChange={(e) => setCliPath(e.target.value)}
                placeholder="D:\tools\easytier\cli.exe"
                className="mono"
              />
            </label>
          </div>
          <div className="gm-kernel-actions">
            <button
              className="hearth-button hearth-button-compact"
              type="button"
              onClick={doImport}
              disabled={busy || !corePath.trim() || !cliPath.trim()}
            >
              {busy ? '导入中…' : '导入'}
            </button>
          </div>
        </section>
      </div>
    </main>
  );
}
