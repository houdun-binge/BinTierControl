// 展示格式化。只做「人眼可读」，不做单位换算的第二套真相——
// 后端已经按字节给了原始计数，这里只负责带单位。

export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return '0 B';
  const units = ['B', 'kB', 'MB', 'GB', 'TB'];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function formatBps(n: number | undefined): string {
  // 历史曲线里「没有这一拍」与「这一拍是 0」是两件事，缺数据要显示 —。
  if (n === undefined) return '—';
  if (!Number.isFinite(n) || n <= 0) return '0';
  return `${formatBytes(n)}/s`;
}

export function formatMs(v: number | undefined): string {
  if (v === undefined || !Number.isFinite(v) || v < 0) return '—';
  if (v < 1) return `${v.toFixed(2)} ms`;
  if (v < 100) return `${v.toFixed(1)} ms`;
  return `${Math.round(v)} ms`;
}

/** `2026-12-08T04:11:03Z` → `12-08 12:11:03`（本地时区，日志与状态时间统一）。 */
export function formatTime(iso: string | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(
    d.getSeconds(),
  )}`;
}

export function formatClock(atMs: number): string {
  const d = new Date(atMs);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** 距某个毫秒时间戳多久了。用于「1 秒前停止」这类文案。 */
export function sinceMsText(atMs: number | null | undefined): string {
  if (atMs == null || !Number.isFinite(atMs)) return '—';
  const ms = Date.now() - atMs;
  // 时钟回拨或后端比本机快，都不要显示「-3 秒前」。
  const sec = Math.max(0, Math.round(ms / 1000));
  if (sec < 3) return '刚刚';
  if (sec < 60) return `${sec} 秒前`;
  if (sec < 3600) return `${Math.floor(sec / 60)} 分钟前`;
  if (sec < 86400) return `${Math.floor(sec / 3600)} 小时前`;
  return `${Math.floor(sec / 86400)} 天前`;
}

/** 相对时间，用于「已运行 12 分钟」这类文案。 */
export function sinceText(iso: string | undefined): string {
  if (!iso) return '—';
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return '—';
  return sinceMsText(t);
}
