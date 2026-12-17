import { ApiError } from './api'

export function errorText(error: unknown, fallback = '操作失败'): string {
  if (error instanceof ApiError) return error.message
  if (error instanceof Error && error.message) return error.message
  return fallback
}

export function initials(name: string): string {
  const clean = name.trim()
  if (!clean) return '·'
  const chars = Array.from(clean)
  return chars.slice(0, chars.length > 2 && /^[a-zA-Z]+$/.test(clean) ? 2 : 1).join('').toUpperCase()
}

export function formatUnix(unix: number | null | undefined, withTime = false): string {
  if (!unix) return '—'
  const date = new Date(unix * 1000)
  if (Number.isNaN(date.getTime())) return '—'
  return date.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    ...(withTime ? { hour: '2-digit', minute: '2-digit' } : {}),
  })
}

export function formatSeen(value: string | null | undefined): string {
  if (!value) return '—'
  const normalized = value.replace('T', ' ').replace('Z', '')
  return normalized.length > 16 ? normalized.slice(0, 16) : normalized
}

export function formatAuditTime(value: string): { date: string; time: string } {
  const [date = value, time = ''] = value.replace('T', ' ').split(' ')
  return { date, time: time.slice(0, 8) }
}

export function modeLabel(method: string): string {
  switch (method.toLowerCase()) {
    case 'manual':
      return '中继优先'
    case 'gateway':
      return '网关模式'
    case 'public_server':
      return '中心中转'
    case 'standalone':
      return '独立运行'
    default:
      return method || '中心配置'
  }
}

export function formatBytes(value?: number): string {
  if (value === undefined) return '0 B'
  if (value < 1024) return `${value} B`
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`
  if (value < 1024 * 1024 * 1024) return `${(value / 1024 / 1024).toFixed(1)} MB`
  return `${(value / 1024 / 1024 / 1024).toFixed(2)} GB`
}

/** 防御性脱敏：旧审计记录即使含地址或对象标识，也不会直接进入 DOM。 */
export function safeAuditText(value: string | null | undefined): string {
  if (!value) return '—'
  return value
    .replace(/\b[a-z][a-z0-9+.-]*:\/\/[^\s]+/gi, '[已隐去地址]')
    .replace(/\b(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?\b/g, '[已隐去地址]')
    .replace(
      /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi,
      '[设备]',
    )
    .replace(/\b(?:secret|token|credential|invite)[A-Za-z0-9_-]*\b/gi, '[凭据]')
}

export function pageTitle(page: string): { eyebrow: string; title: string } {
  switch (page) {
    case 'nodes':
      return { eyebrow: 'NETWORK NODES', title: '连接节点' }
    case 'rooms':
      return { eyebrow: 'PRIVATE ROOMS', title: '房间' }
    case 'users':
      return { eyebrow: 'ACCOUNTS & ACCESS', title: '用户' }
    case 'audit':
      return { eyebrow: 'TRACE & REVIEW', title: '审计' }
    default:
      return { eyebrow: 'CONTROL OVERVIEW', title: '总览' }
  }
}
