import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  api,
  type Me,
  type NetworkRow,
  type Overview,
  type ServerRow,
  type UserRow,
} from '../api'
import { BrandMark, HearthIcon, type IconName } from '../components/HearthIcon'
import { errorText, initials, modeLabel } from '../utils'

interface Props {
  me: Me
  onNavigate: (
    page: 'online-members' | 'rooms' | 'users' | 'audit',
    roomId?: string,
  ) => void
}

export default function OverviewPage({ me, onNavigate }: Props) {
  const [overview, setOverview] = useState<Overview | null>(null)
  const [servers, setServers] = useState<ServerRow[]>([])
  const [networks, setNetworks] = useState<NetworkRow[]>([])
  const [users, setUsers] = useState<UserRow[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [updatedAt, setUpdatedAt] = useState('')

  const load = useCallback(async () => {
    setLoading(true)
    setError('')
    try {
      const [overviewResult, serversResult, networksResult, usersResult] = await Promise.all([
        api.overview(),
        api.servers(),
        api.networks(),
        me.is_admin ? api.users() : Promise.resolve({ users: [] }),
      ])
      setOverview(overviewResult)
      setServers(serversResult)
      setNetworks(networksResult.networks)
      setUsers(usersResult.users)
      setUpdatedAt(
        new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' }),
      )
    } catch (err) {
      setError(errorText(err, '概览加载失败'))
    } finally {
      setLoading(false)
    }
  }, [me.is_admin])

  useEffect(() => {
    void load()
  }, [load])

  const summary = useMemo(() => {
    const onlineDevices = servers.filter((row) => row.online).length
    const offlineDevices = servers.length - onlineDevices
    const onlineMembers = networks.reduce((sum, room) => sum + room.online_member_count, 0)
    const totalMembers = networks.reduce((sum, room) => sum + room.member_count, 0)
    const disabledUsers = users.filter((user) => user.disabled).length
    return {
      onlineDevices,
      offlineDevices,
      onlineMembers,
      totalMembers,
      disabledUsers,
    }
  }, [servers, networks, users])

  const attention = [
    ...(overview && !overview.web_ok
      ? [
          {
            key: 'control',
            tone: 'danger',
            icon: 'alert' as IconName,
            title: '控制面暂不可达',
            detail: '核心连接状态异常，请在恢复后刷新确认。',
            action: '刷新',
            onClick: () => void load(),
          },
        ]
      : []),
    ...(summary.offlineDevices > 0
      ? [
          {
            key: 'offline',
            tone: 'warning',
            icon: 'nodes' as IconName,
            title: `${summary.offlineDevices} 个设备当前离线`,
            detail: '离线不影响既有记录，设备重新连接中心后会恢复在线状态。',
            action: '重新检查',
            onClick: () => void load(),
          },
        ]
      : []),
    ...(summary.disabledUsers > 0
      ? [
          {
            key: 'disabled',
            tone: 'neutral',
            icon: 'users' as IconName,
            title: `${summary.disabledUsers} 个账号处于禁用状态`,
            detail: '禁用会终止登录与当前组网连接，并阻止对应设备自动重连；房间与设备记录继续保留。',
            action: '查看账号',
            onClick: () => onNavigate('users'),
          },
        ]
      : []),
  ]

  return (
    <div className="page-stack">
      <section className="overview-hero">
        <div className="hero-copy">
          <p className="eyebrow light">OPERATIONS OVERVIEW · {me.username}</p>
          <h1>中心运行状态总览</h1>
          <p className="hero-sub">
            汇总控制面、在线设备、房间与账号指标，优先显示需要处理的事项。
          </p>
          <div className="hero-tools">
            <span className={`hero-status ${overview?.web_ok === false ? 'offline' : ''}`}>
              <i />
              {overview?.web_ok === false ? '控制面不可达' : '控制面运行正常'}
            </span>
            <button className="btn-on-dark" type="button" disabled={loading} onClick={() => void load()}>
              <HearthIcon name="refresh" size={17} />
              {loading ? '正在刷新' : '刷新概览'}
            </button>
          </div>
        </div>
        <div className="hero-art" aria-hidden="true">
          <svg viewBox="0 0 430 270" fill="none">
            <path
              d="M69 193c45-106 107-137 181-105 69 30 103 79 127 137"
              stroke="rgba(228,237,252,.24)"
              strokeWidth="1.5"
              strokeDasharray="5 8"
            />
            <path
              d="M106 69c55 37 92 88 112 154M315 65c-51 40-88 91-104 154"
              stroke="rgba(228,237,252,.16)"
              strokeWidth="1.5"
            />
            <circle cx="203" cy="130" r="61" fill="rgba(228,237,252,.08)" />
            <circle cx="203" cy="130" r="34" fill="rgba(228,237,252,.12)" />
            <circle cx="203" cy="130" r="16" fill="#D29A78" />
            <circle cx="110" cy="72" r="18" fill="#91AFE0" />
            <circle cx="314" cy="67" r="14" fill="#7F9BC7" />
            <circle cx="380" cy="219" r="19" fill="rgba(228,237,252,.2)" />
            <circle cx="80" cy="202" r="12" fill="rgba(228,237,252,.3)" />
            <rect x="152" y="218" width="101" height="24" rx="12" fill="rgba(228,237,252,.16)" />
          </svg>
        </div>
      </section>

      {error && (
        <div className="inline-alert danger" role="alert">
          <HearthIcon name="alert" size={18} />
          <span>{error}</span>
          <button className="text-link" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      <section className="section-block">
        <div className="section-heading">
          <div>
            <p className="eyebrow">KEY METRICS</p>
            <h2>核心指标</h2>
          </div>
          <span className="section-note">{updatedAt ? `更新于 ${updatedAt}` : '正在读取中心状态'}</span>
        </div>
        <div className="metric-grid">
          <MetricCard
            tone="sage"
            icon="nodes"
            label="在线设备"
            value={loading ? '—' : summary.onlineDevices}
            note={`共 ${servers.length} 个可见设备`}
          />
          <MetricCard
            tone="terracotta"
            icon="rooms"
            label="私人房间"
            value={loading ? '—' : networks.length}
            note={`${summary.totalMembers} 个成员席位`}
          />
          <MetricCard
            tone="butter"
            icon="activity"
            label="在线成员"
            value={loading ? '—' : summary.onlineMembers}
            note="点击查看在线成员明细"
            onClick={() => onNavigate('online-members')}
            ariaLabel={`查看在线成员明细，当前 ${loading ? '正在加载' : summary.onlineMembers} 人`}
          />
          <MetricCard
            tone="blue"
            icon="users"
            label={me.is_admin ? '中心账号' : '访问身份'}
            value={me.is_admin ? (loading ? '—' : users.length) : '成员'}
            note={
              me.is_admin
                ? summary.disabledUsers > 0
                  ? `${summary.disabledUsers} 个账号已禁用`
                  : '所有账号状态正常'
                : '仅查看你名下的数据'
            }
          />
        </div>
      </section>

      <div className="overview-columns">
        <section className="paper-card attention-card">
          <div className="card-heading">
            <div>
              <p className="eyebrow">REQUIRES ATTENTION</p>
              <h2>待处理事项</h2>
            </div>
            <span className={`count-pill ${attention.length > 0 ? 'warm' : ''}`}>
              {attention.length}
            </span>
          </div>
          {loading ? (
            <div className="skeleton-list" aria-label="正在加载">
              <div className="skeleton-row" />
              <div className="skeleton-row" />
            </div>
          ) : attention.length === 0 ? (
            <div className="calm-empty">
              <span className="calm-orb">
                <HearthIcon name="check" size={24} />
              </span>
              <div>
                <strong>当前无待处理事项</strong>
                <p>所有可见指标均在正常范围内。</p>
              </div>
            </div>
          ) : (
            <div className="attention-list">
              {attention.map((item) => (
                <div className="attention-item" key={item.key}>
                  <span className={`mini-symbol ${item.tone}`}>
                    <HearthIcon name={item.icon} size={18} />
                  </span>
                  <div>
                    <strong>{item.title}</strong>
                    <p>{item.detail}</p>
                  </div>
                  <button className="text-link" onClick={item.onClick}>
                    {item.action}
                    <HearthIcon name="chevron" size={14} />
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="paper-card online-mini-card">
          <div className="card-heading">
            <div>
              <p className="eyebrow">ONLINE DEVICES</p>
              <h2>在线设备</h2>
            </div>
          </div>
          {loading ? (
            <div className="skeleton-list">
              <div className="skeleton-row" />
              <div className="skeleton-row" />
            </div>
          ) : servers.filter((row) => row.online).length === 0 ? (
            <div className="quiet-empty">当前没有在线设备。</div>
          ) : (
            <div className="online-node-list">
              {servers
                .filter((row) => row.online)
                .slice(0, 4)
                .map((row) => {
                  const name = row.alias || row.hostname || '未命名设备'
                  return (
                    <div className="online-node-row" key={row.device_ref}>
                      <span className="avatar-soft">{initials(name)}</span>
                      <div>
                        <strong>{name}</strong>
                        <span>
                          {row.os || '系统未知'}
                          {row.version ? ` · EasyTier ${row.version}` : ''}
                        </span>
                      </div>
                      <span className="live-dot" title="在线" />
                    </div>
                  )
                })}
            </div>
          )}
        </section>
      </div>

      <section className="paper-card room-preview-card">
        <div className="card-heading">
          <div>
            <p className="eyebrow">ROOMS</p>
            <h2>房间一览</h2>
          </div>
          <button className="btn-secondary btn-small" onClick={() => onNavigate('rooms')}>
            进入房间
            <HearthIcon name="arrow" size={16} />
          </button>
        </div>
        {loading ? (
          <div className="room-card-grid">
            <div className="skeleton-card" />
            <div className="skeleton-card" />
            <div className="skeleton-card" />
          </div>
        ) : networks.length === 0 ? (
          <div className="quiet-empty room-quiet">
            <BrandMark size={38} />
            <div>
              <strong>暂无房间</strong>
              <p>进入房间页，创建一个由中心统一托管配置的房间。</p>
            </div>
          </div>
        ) : (
          <div className="room-card-grid">
            {networks.slice(0, 6).map((room, index) => (
              <button
                className="preview-room-card"
                key={room.network_id}
                onClick={() => onNavigate('rooms', room.network_id)}
              >
                <div className={`room-cover tone-${index % 4}`}>
                  <span>{initials(room.display_name)}</span>
                  <i className="room-sun" />
                  <i className="room-hill" />
                </div>
                <div className="preview-room-copy">
                  <strong>{room.display_name}</strong>
                  <span>
                    {modeLabel(room.networking_method)} · {room.online_member_count}/{room.member_count}{' '}
                    在线
                  </span>
                  <div className="preview-room-tags">
                    <em className="tag safe">
                      {room.secure_mode ? 'Noise 安全模式' : '标准加密'}
                    </em>
                    {room.user_id === me.user_id && <em className="tag">我的房间</em>}
                  </div>
                </div>
                <HearthIcon name="chevron" size={18} />
              </button>
            ))}
          </div>
        )}
      </section>
    </div>
  )
}

function MetricCard({
  tone,
  icon,
  label,
  value,
  note,
  onClick,
  ariaLabel,
}: {
  tone: 'sage' | 'terracotta' | 'butter' | 'blue'
  icon: IconName
  label: string
  value: number | string
  note: string
  onClick?: () => void
  ariaLabel?: string
}) {
  const content = (
    <>
      <div className="metric-top">
        <span>{label}</span>
        <span className="metric-icon">
          <HearthIcon name={icon} size={19} />
        </span>
      </div>
      <strong>{value}</strong>
      <p>{note}</p>
    </>
  )
  if (onClick) {
    return (
      <button
        type="button"
        className={`metric-card metric-card-link ${tone}`}
        aria-label={ariaLabel}
        onClick={onClick}
      >
        {content}
        <span className="metric-card-arrow" aria-hidden="true">
          <HearthIcon name="arrow" size={17} />
        </span>
      </button>
    )
  }
  return <article className={`metric-card ${tone}`}>{content}</article>
}
