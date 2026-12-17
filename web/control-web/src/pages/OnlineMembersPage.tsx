import { useCallback, useEffect, useMemo, useState } from 'react'
import { api, type OnlineMemberRow } from '../api'
import { HearthIcon } from '../components/HearthIcon'
import { errorText, formatSeen } from '../utils'

export default function OnlineMembersPage({ onBack }: { onBack: () => void }) {
  const [members, setMembers] = useState<OnlineMemberRow[] | null>(null)
  const [error, setError] = useState('')
  const [search, setSearch] = useState('')
  const [room, setRoom] = useState('all')
  const [loading, setLoading] = useState(true)

  const load = useCallback(async () => {
    setLoading(true)
    setError('')
    try {
      const result = await api.onlineMembers()
      setMembers(result.members)
    } catch (err) {
      setError(errorText(err, '在线成员加载失败'))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const rooms = useMemo(() => {
    const unique = new Map<string, string>()
    for (const member of members ?? []) {
      if (!unique.has(member.network_id)) unique.set(member.network_id, member.room_name)
    }
    return Array.from(unique, ([id, name]) => ({ id, name }))
  }, [members])

  const visible = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return (members ?? []).filter((member) => {
      if (room !== 'all' && member.network_id !== room) return false
      if (!keyword) return true
      return [member.display_name, member.account, member.room_name, member.os ?? '', member.version ?? '']
        .join(' ')
        .toLowerCase()
        .includes(keyword)
    })
  }, [members, room, search])

  return (
    <div className="page-stack online-members-page">
      <header className="page-intro">
        <div>
          <p className="eyebrow">ONLINE MEMBERS</p>
          <h1>在线成员</h1>
          <p className="page-sub">
            汇总当前可见房间中实际在线的成员。待确认申请与只读共享不计入统计，列表不展示虚拟地址或设备标识。
          </p>
        </div>
        <div className="page-actions">
          <button className="btn-secondary" type="button" onClick={onBack}>
            <HearthIcon name="back" size={17} />
            返回总览
          </button>
          <button
            className="btn-secondary"
            type="button"
            disabled={loading}
            onClick={() => void load()}
          >
            <HearthIcon name="refresh" size={17} />
            刷新
          </button>
        </div>
      </header>

      {error && (
        <div className="inline-alert danger" role="alert">
          <HearthIcon name="alert" size={18} />
          <span>{error}</span>
          <button className="text-link" type="button" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      <section className="online-members-summary paper-card">
        <div>
          <span>当前在线成员</span>
          <strong>{members?.length ?? '—'}</strong>
        </div>
        <div>
          <span>涉及房间</span>
          <strong>{rooms.length}</strong>
        </div>
        <p>
          <HearthIcon name="shield" size={17} />
          成员在线状态来源于官方中心活动会话，与总览“在线成员”指标采用同一统计口径。
        </p>
      </section>

      <div className="filter-bar paper-card">
        <label className="search-field">
          <HearthIcon name="search" size={18} />
          <input
            type="search"
            placeholder="搜索成员、账号、房间、系统或版本"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>
        <label className="select-field">
          <span className="sr-only">按房间筛选</span>
          <select value={room} onChange={(event) => setRoom(event.target.value)}>
            <option value="all">全部房间</option>
            {rooms.map((item) => (
              <option key={item.id} value={item.id}>
                {item.name}
              </option>
            ))}
          </select>
        </label>
        <span className="soft-summary">
          显示 {visible.length} / {members?.length ?? 0}
        </span>
      </div>

      {members === null ? (
        <div className="paper-card skeleton-list">
          <div className="skeleton-row" />
          <div className="skeleton-row" />
          <div className="skeleton-row" />
        </div>
      ) : visible.length === 0 ? (
        <div className="empty-state paper-card">
          <span className="empty-illustration">
            <HearthIcon name="users" size={32} />
          </span>
          <h2>{members.length === 0 ? '当前没有在线成员' : '未找到匹配的在线成员'}</h2>
          <p>
            {members.length === 0
              ? '成员通过中心客户端进入房间并保持在线后，会显示在这里。'
              : '请调整搜索关键词或房间筛选条件。'}
          </p>
        </div>
      ) : (
        <section className="paper-card online-member-table-card">
          <div className="online-member-table-wrap">
            <table className="online-member-table">
              <thead>
                <tr>
                  <th>成员</th>
                  <th>所属账号</th>
                  <th>房间</th>
                  <th>系统</th>
                  <th>EasyTier</th>
                  <th>最后在线</th>
                </tr>
              </thead>
              <tbody>
                {visible.map((member) => (
                  <tr key={`${member.member_ref}:${member.network_id}`}>
                    <td data-label="成员">
                      <strong>{member.display_name || '未命名成员'}</strong>
                    </td>
                    <td data-label="所属账号">{member.account || '—'}</td>
                    <td data-label="房间">{member.room_name || '未命名房间'}</td>
                    <td data-label="系统">{member.os || '未知'}</td>
                    <td data-label="EasyTier">{member.version || '未知'}</td>
                    <td data-label="最后在线">{formatSeen(member.last_seen_time)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
    </div>
  )
}
