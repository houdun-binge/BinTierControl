import { faultCopy } from '../faults';
import type { FaultCodeName, IpcError } from '../types';

interface Props {
  /** 结构化错误（`IpcError`）；有它就能自动取到码、提示和详情。 */
  error?: IpcError | null;
  /** 只有 `InstanceStatus.fault` 时，用故障名查文案。 */
  fault?: FaultCodeName | null;
  /** 覆盖标题（例如「home-lan 启动失败」）。 */
  title?: string;
  /** 主操作按钮，例如 E5001 的「前往房间」。 */
  action?: { label: string; run: () => void };
  /** 嵌在 banner 里时更紧凑：不重复大标题。 */
  compact?: boolean;
}

/**
 * 故障说明卡片。
 *
 * 展示顺序按用户理解成本排：先一句话发生了什么 → 再能做什么 →
 * 最后才是折叠起来的错误码 / 原始日志。错误原文永远不做主标题。
 */
export function FaultHumanCard({ error, fault, title, action, compact }: Props) {
  const copy = faultCopy(error?.code, fault);
  const heading = title ?? copy.title;
  // 有自定义标题（比如「home-lan 需要处理」）时，把「端口被占用了」作为副标题，
  // 而不是把 `port_conflict` 这种机器标识塞给用户看。
  const subtitle = copy.title !== heading ? copy.title : null;

  return (
    <div className={`fault-card${compact ? ' is-compact' : ''}`}>
      <div className="fault-head">
        <span className="fault-mark" aria-hidden>
          !
        </span>
        <div className="fault-head-text">
          <div className="fault-title">{heading}</div>
          {subtitle && <div className="fault-sub">{subtitle}</div>}
          {error?.code && <div className="fault-code mono">{error.code}</div>}
        </div>
      </div>

      <div className="fault-section">
        <span className="fault-label">问题说明</span>
        <p>{copy.what}</p>
      </div>

      <div className="fault-section">
        <span className="fault-label">建议处理</span>
        <p>{copy.next}</p>
      </div>

      {action && (
        <div className="fault-actions">
          <button className="small primary" onClick={action.run}>
            {action.label}
          </button>
        </div>
      )}

      {(error?.message || error?.hint || error?.detail || fault) && (
        <details className="fault-details">
          <summary>技术细节（排查用）</summary>
          <div className="fault-detail-body mono">
            {fault && !error?.code && <p className="dim">故障标识：{fault}</p>}
            {error?.message && <p>{error.message}</p>}
            {error?.hint && <p className="dim">{error.hint}</p>}
            {error?.detail && <p className="dim">{error.detail}</p>}
          </div>
        </details>
      )}
    </div>
  );
}
