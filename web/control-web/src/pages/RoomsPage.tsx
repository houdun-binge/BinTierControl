import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react'
import { api, type Me, type NetworkRow, type RoomServerGroupRow } from '../api'
import { HearthIcon } from '../components/HearthIcon'
import RoomDetail from '../RoomDetail'
import { errorText, initials, modeLabel } from '../utils'

type RoomFilter = 'all' | 'active' | 'mine'

interface Props {
  me: Me
  selectedRoomId: string | null
  onSelectRoom: (roomId: string | null) => void
}

export default function RoomsPage({ me, selectedRoomId, onSelectRoom }: Props) {
  const [rows, setRows] = useState<NetworkRow[] | null>(null)
  const [serverGroups, setServerGroups] = useState<RoomServerGroupRow[]>([])
  const [ownerNames, setOwnerNames] = useState<Record<number, string>>({})
  const [search, setSearch] = useState('')
  const [filter, setFilter] = useState<RoomFilter>('all')
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [createOpen, setCreateOpen] = useState(false)
  const [displayName, setDisplayName] = useState('')
  const [serverGroupId, setServerGroupId] = useState('')
  const [creating, setCreating] = useState(false)
  const [createError, setCreateError] = useState('')

  const load = useCallback(async () => {
    setError('')
    try {
      const [networkResult, userResult, groupResult] = await Promise.all([
        api.networks(),
        me.is_admin ? api.users() : Promise.resolve({ users: [] }),
        api.clientServerGroups(),
      ])
      setRows(networkResult.networks)
      setServerGroups(groupResult.groups)
      const names: Record<number, string> = { [me.user_id]: me.username }
      for (const user of userResult.users) names[user.id] = user.username
      setOwnerNames(names)
    } catch (err) {
      setError(errorText(err, '房间加载失败'))
    }
  }, [me.is_admin, me.user_id, me.username])

  useEffect(() => {
    void load()
  }, [load])

  useEffect(() => {
    if (!createOpen) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !creating) setCreateOpen(false)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [createOpen, creating])

  useEffect(() => {
    if (!createOpen) return
    if (
      serverGroupId &&
      serverGroups.some(
        (group) =>
          group.group_id === serverGroupId && group.enabled_node_count > 0,
      )
    ) {
      return
    }
    setServerGroupId(
      serverGroups.find((group) => group.enabled_node_count > 0)?.group_id ?? '',
    )
  }, [createOpen, serverGroupId, serverGroups])

  const visibleRows = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return (rows ?? []).filter((room) => {
      if (filter === 'active' && room.online_member_count === 0) return false
      if (filter === 'mine' && room.user_id !== me.user_id) return false
      if (!keyword) return true
      return [room.display_name, ownerNames[room.user_id] ?? '', modeLabel(room.networking_method)]
        .join(' ')
        .toLowerCase()
        .includes(keyword)
    })
  }, [rows, search, filter, me.user_id, ownerNames])

  async function createRoom(event: FormEvent) {
    event.preventDefault()
    const name = displayName.trim()
    if (!name) {
      setCreateError('请填写房间名称')
      return
    }
    const selectedGroup = serverGroups.find(
      (group) => group.group_id === serverGroupId && group.enabled_node_count > 0,
    )
    if (!selectedGroup) {
      setCreateError('创建房间必须选择一个包含可用节点的服务器组')
      return
    }
    setCreating(true)
    setCreateError('')
    try {
      await api.createNetwork({
        display_name: name,
        server_group_id: selectedGroup.group_id,
      })
      setCreateOpen(false)
      setDisplayName('')
      setNotice(
        `房间「${name}」已创建并绑定服务器组「${selectedGroup.name}」，其余组网设置由中心统一配置。`,
      )
      await load()
    } catch (err) {
      setCreateError(errorText(err, '创建房间失败'))
    } finally {
      setCreating(false)
    }
  }

  if (selectedRoomId) {
    return (
      <RoomDetail
        roomId={selectedRoomId}
        me={me}
        onBack={() => {
          onSelectRoom(null)
          void load()
        }}
      />
    )
  }

  return (
    <div className="page-stack">
      <header className="page-intro">
        <div>
          <p className="eyebrow">PRIVATE ROOMS</p>
          <h1>房间</h1>
          <p className="page-sub">
            每个房间都拥有独立的成员与邀请关系；复杂网络配置由中心统一生成与保管。
          </p>
        </div>
        <div className="page-actions">
          <button className="btn-primary" onClick={() => setCreateOpen(true)}>
            <HearthIcon name="plus" size={18} />
            创建房间
          </button>
        </div>
      </header>

      <div className="filter-bar paper-card">
        <label className="search-field">
          <HearthIcon name="search" size={18} />
          <input
            type="search"
            placeholder="搜索房间或归属账号"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>
        <div className="segmented compact" role="tablist" aria-label="房间筛选">
          {(
            [
              ['all', '全部'],
              ['active', '有人在线'],
              ['mine', '我创建的'],
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="tab"
              aria-selected={filter === value}
              className={filter === value ? 'active' : ''}
              onClick={() => setFilter(value)}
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

      {rows === null ? (
        <div className="room-grid">
          <div className="skeleton-card" />
          <div className="skeleton-card" />
          <div className="skeleton-card" />
        </div>
      ) : visibleRows.length === 0 ? (
        <EmptyRooms
          filtered={search.trim().length > 0 || filter !== 'all'}
          onCreate={() => setCreateOpen(true)}
        />
      ) : (
        <div className="room-grid">
          {visibleRows.map((room, index) => {
            const isOwner = room.user_id === me.user_id
            const owner = ownerNames[room.user_id] ?? `账号 #${room.user_id}`
            return (
              <article
                className="room-list-card paper-card"
                key={room.network_id}
                role="button"
                tabIndex={0}
                onClick={() => onSelectRoom(room.network_id)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault()
                    onSelectRoom(room.network_id)
                  }
                }}
              >
                <div className={`room-cover large tone-${index % 4}`} aria-hidden="true">
                  <span>{initials(room.display_name)}</span>
                  <i className="room-sun" />
                  <i className="room-hill" />
                </div>
                <div className="room-list-copy">
                  <div className="room-list-title">
                    <h2>{room.display_name}</h2>
                    {isOwner ? (
                      <span className="tag safe">我的房间</span>
                    ) : (
                      <span className="tag readonly">管理员只读</span>
                    )}
                  </div>
                  <p>
                    {modeLabel(room.networking_method)}
                    {room.server_group ? ` · 服务器组 ${room.server_group.name}` : ''}
                    {me.is_admin ? ` · 归属 ${owner}` : ''}
                  </p>
                  <div className="room-list-stats">
                    <span>
                      <HearthIcon name="users" size={15} />
                      {room.online_member_count} / {room.member_count} 在线
                    </span>
                    <span>
                      <HearthIcon name={room.secure_mode ? 'shield' : 'lock'} size={15} />
                      {room.secure_mode ? 'Noise 安全模式' : '标准加密'}
                    </span>
                  </div>
                </div>
                <span className="room-open-arrow">
                  <HearthIcon name="arrow" size={18} />
                </span>
              </article>
            )
          })}
        </div>
      )}

      {createOpen && (
        <div
          className="modal-layer"
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !creating) setCreateOpen(false)
          }}
        >
          <section
            className="modal-card form-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="create-room-title"
          >
            <div className="modal-heading">
              <div>
                <p className="eyebrow">NEW ROOM</p>
                <h2 id="create-room-title">创建一个新房间</h2>
                <p>填写房间名称并选择一个服务器组，其余设置会由中心安全生成。</p>
              </div>
              <button
                className="icon-button"
                aria-label="关闭"
                disabled={creating}
                onClick={() => setCreateOpen(false)}
              >
                <HearthIcon name="x" size={20} />
              </button>
            </div>
            <form className="modal-form" onSubmit={createRoom}>
              <label className="field">
                <span>房间名称</span>
                <input
                  type="text"
                  value={displayName}
                  maxLength={40}
                  onChange={(event) => setDisplayName(event.target.value)}
                  placeholder="例如：设计协作间"
                  autoFocus
                />
                <small>{displayName.trim().length}/40 个字符</small>
              </label>
              <label className="field">
                <span>服务器组</span>
                <select
                  required
                  value={serverGroupId}
                  onChange={(event) => setServerGroupId(event.target.value)}
                >
                  <option value="" disabled>
                    {serverGroups.length === 0
                      ? '中心暂未配置服务器组'
                      : '请选择可用的服务器组'}
                  </option>
                  {serverGroups.map((group) => (
                    <option
                      key={group.group_id}
                      value={group.group_id}
                      disabled={group.enabled_node_count === 0}
                    >
                      {group.name} ·{' '}
                      {group.enabled_node_count > 0
                        ? `${group.enabled_node_count} 个 EasyTier 服务器节点`
                        : '暂无可用节点'}
                    </option>
                  ))}
                </select>
                <small>
                  {serverGroups.some((group) => group.enabled_node_count > 0)
                    ? 'EasyTier 服务器节点只能通过服务器组使用；房间会动态跟随组内全部可用节点。'
                    : me.is_admin
                      ? '需要先在「服务器组」页面创建至少一个包含启用节点的服务器组。'
                      : '当前账号等级没有可用服务器组；请联系管理员调整等级或服务器组范围。'}
                </small>
              </label>
              <div className="config-note">
                <HearthIcon name="shield" size={19} />
                <div>
                  <strong>由中心统一下发配置</strong>
                  <p>
                    组网模式、虚拟网段、对等入口与网络密钥均由中心生成；管理台不会要求填写或展示这些内容。
                  </p>
                </div>
              </div>
              {createError && (
                <div className="inline-alert danger" role="alert">
                  <HearthIcon name="alert" size={18} />
                  <span>{createError}</span>
                </div>
              )}
              <div className="modal-actions">
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={creating}
                  onClick={() => setCreateOpen(false)}
                >
                  取消
                </button>
                <button
                  type="submit"
                  className="btn-primary"
                  disabled={creating || !displayName.trim() || !serverGroupId}
                >
                  {creating ? '正在创建…' : '创建房间'}
                </button>
              </div>
            </form>
          </section>
        </div>
      )}
    </div>
  )
}

function EmptyRooms({ filtered, onCreate }: { filtered: boolean; onCreate: () => void }) {
  return (
    <div className="empty-state paper-card">
      <span className="empty-illustration">
        <HearthIcon name="rooms" size={34} />
      </span>
      <h2>{filtered ? '未找到匹配的房间' : '暂无房间'}</h2>
      <p>
        {filtered
          ? '请调整检索关键词或筛选条件。'
          : '创建房间并选择服务器组，中心将下发完整连接配置。'}
      </p>
      {!filtered && (
        <button className="btn-primary" onClick={onCreate}>
          <HearthIcon name="plus" size={18} />
          创建房间
        </button>
      )}
    </div>
  )
}
