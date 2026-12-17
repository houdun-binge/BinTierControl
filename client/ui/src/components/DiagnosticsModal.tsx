import { useCallback, useEffect, useState } from 'react';

import { api, errorText } from '../api';
import { copyText } from '../clipboard';
import type {
  DiagnosticCheckState,
  DiagnosticReportState,
  DiagnosticStatus,
} from '../types';

interface Props {
  open: boolean;
  onClose: () => void;
  onOpenKernels: () => void;
  onOpenCenter: () => void;
  onOpenSettings: () => void;
  onElevate: () => void;
  /** 会话失效时：关闭弹窗并刷新中心状态，让登录门禁重新出现。 */
  onLogin: () => void;
}

const STATUS_LABEL: Record<DiagnosticStatus, string> = {
  ok: '正常',
  warn: '提醒',
  fail: '异常',
  skip: '跳过',
};

const ACTION_LABEL: Record<NonNullable<DiagnosticCheckState['action']>, string> = {
  open_kernels: '打开运行组件',
  open_center: '打开房间',
  open_settings: '打开设置',
  login: '登录',
  elevate: '授权并连接',
  retry: '重新检查',
};

function fullReportText(report: DiagnosticReportState): string {
  const stamp = new Date(report.generated_at_ms).toLocaleString('zh-CN');
  return `BinTierControl 连接诊断\n时间：${stamp}\n\n${report.report_text}`;
}

function statusHeadline(report: DiagnosticReportState): string {
  if (report.summary.fail > 0) return '发现异常';
  if (report.summary.warn > 0) return '存在提示项';
  return '未发现异常';
}

/**
 * 连接诊断弹窗。
 *
 * 打开即自动检查；检查项的动作只做导航或已有操作（按需授权/重试），不在这里
 * 发明新的修复流程。报告文本由后端生成，复制时只补本地时间。
 */
export function DiagnosticsModal({
  open,
  onClose,
  onOpenKernels,
  onOpenCenter,
  onOpenSettings,
  onElevate,
  onLogin,
}: Props) {
  const [report, setReport] = useState<DiagnosticReportState | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [showText, setShowText] = useState(false);

  const run = useCallback(async () => {
    setLoading(true);
    setError(null);
    setCopied(false);
    setShowText(false);
    setReport(null);
    try {
      setReport(await api.runDiagnostics());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (open) void run();
  }, [open, run]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  async function copyReport() {
    if (!report) return;
    setError(null);
    try {
      await copyText(fullReportText(report));
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1_800);
    } catch {
      // 自动复制被系统拒绝时，把文本展开给用户手动选择。
      setShowText(true);
      setError('无法写入剪贴板，请手动选择下方文本复制');
    }
  }

  function runAction(action: DiagnosticCheckState['action']) {
    switch (action) {
      case 'open_kernels':
        onOpenKernels();
        break;
      case 'open_center':
        onOpenCenter();
        break;
      case 'open_settings':
        onOpenSettings();
        break;
      case 'elevate':
        onElevate();
        break;
      case 'login':
        onLogin();
        break;
      case 'retry':
        void run();
        break;
      default:
        break;
    }
  }

  if (!open) return null;

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal modal-wide diagnostics-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="diag-title"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <div>
            <h2 id="diag-title">连接诊断</h2>
            <p className="modal-sub diag-sub">
              检查客户端环境、运行组件、中心会话与组网状态；结果可复制给支持人员。
            </p>
          </div>
          <div className="modal-head-actions">
            <button className="ghost small" type="button" onClick={onClose}>
              关闭
            </button>
          </div>
        </div>

        <div className="modal-body diagnostics-body">
          {loading && <p className="dim">正在检查…</p>}
          {error && <div className="banner banner-error">{error}</div>}

          {report && !loading && (
            <>
              <div className={`diag-summary is-${report.summary.fail > 0 ? 'fail' : report.summary.warn > 0 ? 'warn' : 'ok'}`}>
                <span className="diag-overall">{statusHeadline(report)}</span>
                <span className="diag-counts">
                  正常 {report.summary.ok} · 提醒 {report.summary.warn} · 异常{' '}
                  {report.summary.fail} · 跳过 {report.summary.skip}
                </span>
                <span className="dim small diag-time">
                  {new Date(report.generated_at_ms).toLocaleTimeString('zh-CN', {
                    hour: '2-digit',
                    minute: '2-digit',
                  })}
                </span>
              </div>

              <ul className="diag-list">
                {report.checks.map((check) => (
                  <li className={`diag-row is-${check.status}`} key={check.id}>
                    <span className={`diag-dot is-${check.status}`} aria-hidden="true" />
                    <div className="diag-main">
                      <div className="diag-title-row">
                        <span className="diag-title">{check.title}</span>
                        <span className={`diag-badge is-${check.status}`}>
                          {STATUS_LABEL[check.status]}
                        </span>
                      </div>
                      <p className="diag-detail">{check.detail}</p>
                      {check.hint && <p className="dim small diag-hint">{check.hint}</p>}
                    </div>
                    {check.action && check.action !== 'retry' && (
                      <button
                        className="ghost small diag-action"
                        type="button"
                        onClick={() => runAction(check.action)}
                      >
                        {ACTION_LABEL[check.action]}
                      </button>
                    )}
                  </li>
                ))}
              </ul>

              {showText && (
                <div className="diag-report">
                  <div className="field-label">报告文本</div>
                  <textarea
                    className="diag-report-text mono"
                    readOnly
                    rows={8}
                    value={fullReportText(report)}
                    onFocus={(e) => e.currentTarget.select()}
                    aria-label="诊断报告文本"
                  />
                </div>
              )}
            </>
          )}
        </div>

        <div className="modal-foot">
          <button
            className="ghost small"
            type="button"
            disabled={!report || loading}
            onClick={() => setShowText((v) => !v)}
          >
            {showText ? '收起文本' : '查看文本'}
          </button>
          <button
            className="ghost small"
            type="button"
            disabled={!report || loading}
            onClick={() => void copyReport()}
          >
            {copied ? '已复制 ✓' : '复制报告'}
          </button>
          <button
            className="primary small"
            type="button"
            disabled={loading}
            onClick={() => void run()}
          >
            {loading ? '检查中…' : '重新检查'}
          </button>
        </div>
      </div>
    </div>
  );
}
