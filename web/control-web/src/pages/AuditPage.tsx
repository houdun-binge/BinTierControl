import { useCallback, useEffect, useMemo, useState } from 'react'
import { api, type AuditEntry } from '../api'
import { HearthIcon } from '../components/HearthIcon'
import { errorText, formatAuditTime, initials, safeAuditText } from '../utils'

const ACTION_LABELS: Record<string, string> = {
  'auth.login': '账号登录',
  'auth.register': '注册账号',
  'auth.password': '修改密码',
  'user.create': '创建账号',
  'user.password.reset': '重置账号密码',
  'user.disable': '禁用账号',
  'user.enable': '启用账号',
  'user.room_limit.update': '调整房间创建上限',
  'user.tier.update': '调整用户等级',
  'user.tier.expire': '限时等级自动退回',
  'user_tier.create': '创建用户等级',
  'user_tier.update': '编辑用户等级',
  'user_tier.delete': '删除用户等级',
  'user.session.revoke': '下线登录会话',
  'user.session.revoke_all': '下线账号全部会话',
  'network.create': '创建房间',
  'network.update': '编辑房间',
  'network.rename': '重命名房间',
  'network.delete': '删除房间',
  'network.rotate_secret': '轮换网络密钥',
  'network.member.add': '添加房间成员',
  'network.member.update': '更新房间成员',
  'network.member.ip.update': '更新成员固定 IP',
  'network.member.note.update': '更新成员备注',
  'network.member.remove': '移除房间成员',
  'network.credential.generate': '生成邀请码',
  'network.credential.revoke': '吊销邀请码',
  'room.share.approve': '通过加入申请',
  'room.share.reject': '拒绝加入申请',
  'device.disconnect': '断开节点连接',
  'device.block': '封禁设备',
  'device.unblock': '解除设备封禁',
  'device.remove': '移除设备',
  'device.rename': '重命名设备',
  'audit.export': '导出审计日志',
}

function actionLabel(action: string): string {
  return ACTION_LABELS[action] ?? action
}

const DETAIL_LABELS: Record<string, string> = {
  'member.ip.fixed': '已设为固定地址',
  'member.ip.auto': '已恢复自动分配',
  'member.note.set': '已更新备注',
  'member.note.clear': '已清空备注',
  'member.hostname': '已更新主机名',
}

function detailLabel(detail: string | null | undefined): string {
  if (!detail) return '—'
  return DETAIL_LABELS[detail] ?? safeAuditText(detail)
}

export default function AuditPage() {
  const [entries, setEntries] = useState<AuditEntry[] | null>(null)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [from, setFrom] = useState('')
  const [to, setTo] = useState('')
  const [search, setSearch] = useState('')
  const [resultFilter, setResultFilter] = useState<'all' | 'ok' | 'other'>('all')
  const [exporting, setExporting] = useState<'csv' | 'jsonl' | null>(null)

  const load = useCallback(async () => {
    setError('')
    try {
      const result = await api.audit()
      setEntries(result.entries)
    } catch (err) {
      setError(errorText(err, '审计记录加载失败'))
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  async function exportAudit(format: 'csv' | 'jsonl') {
    setExporting(format)
    setError('')
    setNotice('')
    try {
      const file = await api.exportAudit({
        from: from || undefined,
        to: to || undefined,
        format,
      })
      const url = URL.createObjectURL(file.blob)
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = file.filename
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      URL.revokeObjectURL(url)
      setNotice(
        file.truncated
          ? '导出已达到行数上限，结果被截断；请缩小时间范围后重新导出。'
          : `已导出 ${file.filename}。导出内容已按脱敏规则处理。`,
      )
    } catch (err) {
      setError(errorText(err, '审计导出失败'))
    } finally {
      setExporting(null)
    }
  }

  const visibleEntries = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return (entries ?? []).filter((entry) => {
      if (resultFilter === 'ok' && entry.result !== 'ok') return false
      if (resultFilter === 'other' && entry.result === 'ok') return false
      if (!keyword) return true
      return [
        entry.actor,
        actionLabel(entry.action),
        safeAuditText(entry.resource),
        detailLabel(entry.detail),
      ]
        .join(' ')
        .toLowerCase()
        .includes(keyword)
    })
  }, [entries, search, resultFilter])

  return (
    <div className="page-stack">
      <header className="page-intro">
        <div>
          <p className="eyebrow">TRACE & REVIEW</p>
          <h1>审计</h1>
          <p className="page-sub">
            回看谁在何时做了什么。日志展示与导出都会先经过地址、设备标识与凭据脱敏。
          </p>
        </div>
        <div className="page-actions">
          <span className="soft-summary">
            {entries ? `最近 ${entries.length} 条记录` : '正在读取'}
          </span>
          <button className="btn-secondary" onClick={() => void load()}>
            <HearthIcon name="refresh" size={17} />
            刷新
          </button>
        </div>
      </header>

      <section className="audit-toolbar paper-card">
        <div className="audit-date-range">
          <label className="field compact-field">
            <span>开始日期</span>
            <input
              type="date"
              value={from}
              aria-label="导出开始日期"
              onChange={(event) => setFrom(event.target.value)}
            />
          </label>
          <span className="date-separator" />
          <label className="field compact-field">
            <span>结束日期</span>
            <input
              type="date"
              value={to}
              aria-label="导出结束日期"
              onChange={(event) => setTo(event.target.value)}
            />
          </label>
        </div>
        <div className="audit-export-actions">
          <button
            className="btn-secondary btn-small"
            disabled={exporting !== null}
            onClick={() => void exportAudit('csv')}
          >
            <HearthIcon name="download" size={16} />
            {exporting === 'csv' ? '导出中…' : '导出 CSV'}
          </button>
          <button
            className="btn-secondary btn-small"
            disabled={exporting !== null}
            onClick={() => void exportAudit('jsonl')}
          >
            <HearthIcon name="download" size={16} />
            {exporting === 'jsonl' ? '导出中…' : '导出 JSONL'}
          </button>
        </div>
      </section>

      <div className="filter-bar paper-card">
        <label className="search-field">
          <HearthIcon name="search" size={18} />
          <input
            type="search"
            placeholder="搜索操作者、动作或对象"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>
        <div className="segmented compact" role="tablist" aria-label="操作结果筛选">
          {(
            [
              ['all', '全部'],
              ['ok', '成功'],
              ['other', '未通过'],
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="tab"
              aria-selected={resultFilter === value}
              className={resultFilter === value ? 'active' : ''}
              onClick={() => setResultFilter(value)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {error && (
        <div className="inline-alert danger" role="alert">
          <HearthIcon name="alert" size={18} />
          <span>{error}</span>
          <button className="text-link" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}
      {notice && (
        <div className="inline-alert success" role="status">
          <HearthIcon name="check" size={18} />
          <span>{notice}</span>
          <button className="text-link" onClick={() => setNotice('')}>
            关闭提示
          </button>
        </div>
      )}

      {entries === null ? (
        <div className="paper-card skeleton-list padded">
          <div className="skeleton-row" />
          <div className="skeleton-row" />
          <div className="skeleton-row" />
          <div className="skeleton-row" />
        </div>
      ) : visibleEntries.length === 0 ? (
        <div className="empty-state paper-card">
          <span className="empty-illustration">
            <HearthIcon name="audit" size={32} />
          </span>
          <h2>{entries.length === 0 ? '暂无审计记录' : '未找到匹配记录'}</h2>
          <p>
            {entries.length === 0
              ? '账号、房间、设备与权限发生关键操作时，记录会显示在这里。'
              : '当前条件下没有匹配记录，请调整检索条件。'}
          </p>
        </div>
      ) : (
        <div className="audit-table-card paper-card">
          <div className="table-scroll">
            <table className="data-table audit-table">
              <thead>
                <tr>
                  <th>时间</th>
                  <th>操作者</th>
                  <th>操作</th>
                  <th>对象与说明</th>
                  <th>结果</th>
                </tr>
              </thead>
              <tbody>
                {visibleEntries.map((entry) => {
                  const when = formatAuditTime(entry.ts)
                  return (
                    <tr key={entry.id}>
                      <td>
                        <span className="audit-time">
                          <strong>{when.date}</strong>
                          <small>{when.time}</small>
                        </span>
                      </td>
                      <td>
                        <span className="audit-actor">
                          <span className="avatar-tiny">{initials(entry.actor)}</span>
                          {entry.actor}
                        </span>
                      </td>
                      <td>
                        <span className="audit-action">{actionLabel(entry.action)}</span>
                      </td>
                      <td>
                        <span className="audit-object">
                          <strong>{safeAuditText(entry.resource)}</strong>
                          {entry.detail && (
                            <small title={detailLabel(entry.detail)}>
                              {detailLabel(entry.detail)}
                            </small>
                          )}
                        </span>
                      </td>
                      <td>
                        <span className={`status-pill ${entry.result === 'ok' ? 'online' : 'offline'}`}>
                          <i />
                          {entry.result === 'ok' ? '成功' : '未通过'}
                        </span>
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  )
}
