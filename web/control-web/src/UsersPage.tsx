import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react'
import {
  api,
  type Me,
  type ServerGroupRow,
  type TrafficLimitCapability,
  type UserDetail,
  type UserRow,
  type UserSession,
  type UserTier,
  type UserTierInput,
} from './api'
import { ConfirmDialog } from './components/ConfirmDialog'
import { HearthIcon } from './components/HearthIcon'
import { errorText, formatUnix, initials } from './utils'

type StatusFilter = 'all' | 'admin' | 'user' | 'disabled'
type TierDurationChoice =
  | 'permanent'
  | '1d'
  | '7d'
  | '30d'
  | '90d'
  | '1y'
  | 'custom'

const TIER_DURATIONS: { value: TierDurationChoice; label: string; seconds: number | null }[] = [
  { value: 'permanent', label: '永久有效', seconds: null },
  { value: '1d', label: '1 天', seconds: 24 * 60 * 60 },
  { value: '7d', label: '7 天', seconds: 7 * 24 * 60 * 60 },
  { value: '30d', label: '30 天', seconds: 30 * 24 * 60 * 60 },
  { value: '90d', label: '90 天', seconds: 90 * 24 * 60 * 60 },
  { value: '1y', label: '1 年', seconds: 365 * 24 * 60 * 60 },
  { value: 'custom', label: '自定义天数', seconds: null },
]

const STATUS_FILTERS: { value: StatusFilter; label: string }[] = [
  { value: 'all', label: '全部' },
  { value: 'admin', label: '管理员' },
  { value: 'user', label: '普通账号' },
  { value: 'disabled', label: '已禁用' },
]

const UNAVAILABLE_TRAFFIC_CAPABILITY: TrafficLimitCapability = {
  available: false,
  gateway_enabled: false,
  enforcement_verified: false,
}

function charLength(value: string) {
  return [...value].length
}

function formatRate(value: number | null | undefined): string {
  if (value == null) return '不限'
  if (value >= 1024 * 1024) {
    const scaled = value / (1024 * 1024)
    return `${Number.isInteger(scaled) ? scaled : scaled.toFixed(1)} MiB/s`
  }
  if (value >= 1024) {
    const scaled = value / 1024
    return `${Number.isInteger(scaled) ? scaled : scaled.toFixed(1)} KiB/s`
  }
  return `${value} B/s`
}

function formatQuota(value: number | null | undefined): string {
  if (value == null) return '不限'
  if (value >= 1024 * 1024 * 1024) {
    const scaled = value / (1024 * 1024 * 1024)
    return `${Number.isInteger(scaled) ? scaled : scaled.toFixed(1)} GiB`
  }
  if (value >= 1024 * 1024) {
    const scaled = value / (1024 * 1024)
    return `${Number.isInteger(scaled) ? scaled : scaled.toFixed(1)} MiB`
  }
  if (value >= 1024) {
    const scaled = value / 1024
    return `${Number.isInteger(scaled) ? scaled : scaled.toFixed(1)} KiB`
  }
  return `${value} B`
}

function tierTrafficLabel(tier: UserTier | null | undefined): string {
  if (!tier) return '速率与流量未配置'
  const rate =
    tier.upload_bps == null && tier.download_bps == null
      ? '速率不限'
      : `上行 ${formatRate(tier.upload_bps)} / 下行 ${formatRate(tier.download_bps)}`
  const quota =
    tier.quota_bytes == null
      ? '流量不限'
      : `${tier.quota_period === 'monthly' ? '每月' : '每日'} ${formatQuota(tier.quota_bytes)}`
  return `${rate} · ${quota}${tier.quota_bytes == null ? '' : ' · 超额阻断'}`
}

function hasConfiguredTrafficLimits(tier: UserTier | null | undefined): boolean {
  return Boolean(
    tier &&
      (tier.upload_bps != null ||
        tier.download_bps != null ||
        tier.quota_bytes != null ||
        tier.quota_period != null),
  )
}

function trafficCapabilityHint(capability: TrafficLimitCapability): string {
  if (capability.available) {
    return '按房间聚合计量上下行速率与流量；超过周期额度后中继连接会被阻断。'
  }
  if (capability.gateway_enabled && !capability.enforcement_verified) {
    return '受管网关已启用，但强制能力尚未通过部署验证；速率与流量额度暂不可配置。'
  }
  return '当前部署未启用受管中继数据面；速率与流量额度暂不可配置。'
}

function parseTrafficDraft(
  value: string,
  label: string,
): { ok: true; value: number | null } | { ok: false; message: string } {
  const raw = value.trim()
  if (!raw) return { ok: true, value: null }
  if (!/^\d+$/.test(raw)) {
    return { ok: false, message: `${label}必须是不带小数的正整数（单位：字节）` }
  }
  const parsed = Number(raw)
  if (!Number.isSafeInteger(parsed) || parsed <= 0) {
    return { ok: false, message: `${label}必须是大于 0 且不超过安全整数范围的正整数` }
  }
  return { ok: true, value: parsed }
}

function parseRoomLimitDraft(
  value: string,
): { ok: true; value: number | null } | { ok: false; message: string } {
  const raw = value.trim()
  if (!raw) return { ok: true, value: null }
  if (!/^\d+$/.test(raw)) {
    return { ok: false, message: '房间创建上限必须是非负整数' }
  }
  const parsed = Number(raw)
  if (!Number.isSafeInteger(parsed) || parsed < 0 || parsed > 10000) {
    return { ok: false, message: '房间创建上限必须在 0–10000 之间' }
  }
  return { ok: true, value: parsed }
}

function tierGroupLabel(
  tier: UserTier | null | undefined,
  serverGroups: ServerGroupRow[],
): string {
  if (!tier) return '—'
  if (tier.allow_all_server_groups) return '全部服务器组'
  if (tier.server_group_ids.length === 0) return '不可使用服务器组'
  return tier.server_group_ids
    .map((id) => serverGroups.find((group) => group.group_id === id)?.name ?? id)
    .join('、')
}

export default function UsersPage({ me }: { me: Me }) {
  const [users, setUsers] = useState<UserRow[] | null>(null)
  const [tiers, setTiers] = useState<UserTier[] | null>(null)
  const [trafficCapability, setTrafficCapability] = useState<TrafficLimitCapability>(
    UNAVAILABLE_TRAFFIC_CAPABILITY,
  )
  const [serverGroups, setServerGroups] = useState<ServerGroupRow[]>([])
  const [selected, setSelected] = useState<number | null>(null)
  const [detail, setDetail] = useState<UserDetail | null>(null)
  const [search, setSearch] = useState('')
  const [error, setError] = useState('')
  const [info, setInfo] = useState('')
  const [busy, setBusy] = useState(false)
  const [target, setTarget] = useState<UserRow | null>(null)
  const [newPassword, setNewPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all')
  const [createOpen, setCreateOpen] = useState(false)
  const [createUsername, setCreateUsername] = useState('')
  const [createPassword, setCreatePassword] = useState('')
  const [createConfirm, setCreateConfirm] = useState('')
  const [creating, setCreating] = useState(false)
  const [createError, setCreateError] = useState('')
  const [sessionTarget, setSessionTarget] = useState<UserSession | null>(null)
  const [revokeAllOpen, setRevokeAllOpen] = useState(false)
  const [roomLimitDraft, setRoomLimitDraft] = useState('')
  const [tierDraft, setTierDraft] = useState('')
  const [durationChoice, setDurationChoice] = useState<TierDurationChoice>('permanent')
  const [customDays, setCustomDays] = useState('30')
  const [tierEditor, setTierEditor] = useState<UserTier | 'new' | null>(null)
  const [tierDeleteTarget, setTierDeleteTarget] = useState<UserTier | null>(null)

  const loadUsers = useCallback(async () => {
    try {
      const [out, tierOut, groupOut] = await Promise.all([
        api.users(),
        api.userTiers(),
        api.serverGroups(),
      ])
      setUsers(out.users)
      setTiers(tierOut.tiers)
      setTrafficCapability(
        tierOut.capabilities?.traffic_limits ?? UNAVAILABLE_TRAFFIC_CAPABILITY,
      )
      setServerGroups(groupOut.groups)
      setSelected((current) => {
        if (current !== null && out.users.some((user) => user.id === current)) return current
        return out.users[0]?.id ?? null
      })
    } catch (err) {
      setError(errorText(err, '账号加载失败'))
    }
  }, [])

  const loadDetail = useCallback(async (id: number) => {
    setDetail(null)
    try {
      setDetail(await api.userDetail(id))
    } catch (err) {
      setError(errorText(err, '账号详情加载失败'))
    }
  }, [])

  useEffect(() => {
    void loadUsers()
  }, [loadUsers])

  useEffect(() => {
    if (selected !== null) void loadDetail(selected)
  }, [selected, loadDetail])

  useEffect(() => {
    if (!createOpen) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !creating) setCreateOpen(false)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [createOpen, creating])

  useEffect(() => {
    if (!detail) return
    setRoomLimitDraft(
      detail.user.max_owned_rooms == null ? '' : String(detail.user.max_owned_rooms),
    )
    const currentTierId =
      detail.user.tier?.tier_id ??
      (detail.user.max_owned_rooms != null ? '' : 'normal')
    setTierDraft(currentTierId)
    setDurationChoice(
      detail.user.tier_expires_at
        ? (() => {
            const remaining = detail.user.tier_expires_at - Math.floor(Date.now() / 1000)
            if (Math.abs(remaining - 24 * 60 * 60) < 3600) return '1d'
            if (Math.abs(remaining - 7 * 24 * 60 * 60) < 3600) return '7d'
            if (Math.abs(remaining - 30 * 24 * 60 * 60) < 3600) return '30d'
            if (Math.abs(remaining - 90 * 24 * 60 * 60) < 3600) return '90d'
            if (Math.abs(remaining - 365 * 24 * 60 * 60) < 3600) return '1y'
            return 'custom'
          })()
        : 'permanent',
    )
    if (detail.user.tier_expires_at) {
      const days = Math.max(
        1,
        Math.ceil((detail.user.tier_expires_at - Date.now() / 1000) / (24 * 60 * 60)),
      )
      setCustomDays(String(days))
    }
  }, [detail])

  const filtered = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return (users ?? []).filter((user) => {
      if (keyword && !user.username.toLowerCase().includes(keyword)) return false
      if (statusFilter === 'admin') return user.is_admin
      if (statusFilter === 'user') return !user.is_admin
      if (statusFilter === 'disabled') return Boolean(user.disabled)
      return true
    })
  }, [users, search, statusFilter])

  useEffect(() => {
    if (users === null) return
    if (selected !== null && filtered.some((user) => user.id === selected)) return
    setSelected(filtered[0]?.id ?? null)
  }, [filtered, users, selected])

  function openCreate() {
    setCreateUsername('')
    setCreatePassword('')
    setCreateConfirm('')
    setCreateError('')
    setCreateOpen(true)
  }

  async function createUser(event: FormEvent) {
    event.preventDefault()
    const name = createUsername.trim()
    if (!name || charLength(name) > 64) {
      setCreateError('用户名不能为空且不超过 64 个字符')
      return
    }
    const passwordLength = charLength(createPassword)
    if (passwordLength < 6 || passwordLength > 128) {
      setCreateError('密码长度必须为 6–128 位')
      return
    }
    if (createPassword !== createConfirm) {
      setCreateError('两次输入的密码不一致')
      return
    }
    setCreating(true)
    setCreateError('')
    setError('')
    setInfo('')
    try {
      const out = await api.createUser(name, createPassword)
      setCreateOpen(false)
      setCreateUsername('')
      setCreatePassword('')
      setCreateConfirm('')
      setStatusFilter('all')
      setSearch('')
      setInfo(`已创建账号「${out.user.username}」，并归入默认等级。请通过安全渠道交付初始密码。`)
      await loadUsers()
      setSelected(out.user.id)
    } catch (err) {
      setCreateError(errorText(err, '创建账号失败'))
    } finally {
      setCreating(false)
    }
  }

  async function revokeSession() {
    if (!detail || !sessionTarget) return
    const userId = detail.user.id
    const label = sessionTarget.label
    setBusy(true)
    setError('')
    setInfo('')
    try {
      const out = await api.revokeUserSession(userId, sessionTarget.id)
      setSessionTarget(null)
      setInfo(
        out.disconnected > 0
          ? `已下线会话「${label}」，断开 ${out.disconnected} 台在线设备的 EasyTier 连接，并阻止对应设备在重新登录中心前自动重连。`
          : `已下线会话「${label}」，并阻止对应设备在重新登录中心前自动重连。`,
      )
      await loadDetail(userId)
    } catch (err) {
      setError(errorText(err, '下线会话失败'))
    } finally {
      setBusy(false)
      setSessionTarget(null)
    }
  }

  async function revokeAllSessions() {
    if (!detail) return
    const userId = detail.user.id
    const isSelf = userId === me.user_id
    const username = detail.user.username
    setBusy(true)
    setError('')
    setInfo('')
    try {
      const out = await api.revokeUserSessions(userId)
      setRevokeAllOpen(false)
      const cut =
        out.disconnected > 0
          ? `，断开 ${out.disconnected} 台在线设备的 EasyTier 连接`
          : ''
      setInfo(
        isSelf
          ? `已下线其他 ${out.revoked} 个会话${cut}，并阻止对应设备在重新登录中心前自动重连；当前会话及其设备连接保留。`
          : `已下线「${username}」的 ${out.revoked} 个会话${cut}，并阻止对应设备在重新登录中心前自动重连。`,
      )
      await loadDetail(userId)
    } catch (err) {
      setError(errorText(err, '下线会话失败'))
    } finally {
      setBusy(false)
      setRevokeAllOpen(false)
    }
  }

  async function toggleDisabled() {
    if (!target) return
    const next = !target.disabled
    setBusy(true)
    setError('')
    setInfo('')
    try {
      const out = await api.setUserDisabled(target.id, next)
      if (next) {
        setInfo(
          `已禁用「${target.username}」，下线 ${out.revoked ?? 0} 个会话、断开 ${
            out.disconnected ?? 0
          } 台在线设备的 EasyTier 连接，并阻止对应设备自动重连。`,
        )
      } else {
        const released = out.released_forced_offline ?? 0
        setInfo(
          released > 0
            ? `已启用「${target.username}」，该账号可以重新登录；已解除 ${released} 台设备的临时组网阻断，永久设备封禁保持不变。`
            : `已启用「${target.username}」，该账号可以重新登录。`,
        )
      }
      await loadUsers()
      if (selected === target.id) await loadDetail(target.id)
    } catch (err) {
      setError(errorText(err, '账号状态更新失败'))
    } finally {
      setBusy(false)
      setTarget(null)
    }
  }

  async function resetPassword(event: FormEvent) {
    event.preventDefault()
    if (selected === null || !detail) return
    if (newPassword.length < 6 || newPassword.length > 128) {
      setError('新密码长度必须为 6–128 位')
      return
    }
    if (newPassword !== confirmPassword) {
      setError('两次输入的新密码不一致')
      return
    }
    setBusy(true)
    setError('')
    setInfo('')
    try {
      const out = await api.resetUserPassword(selected, newPassword)
      setNewPassword('')
      setConfirmPassword('')
      setInfo(
        selected === me.user_id
          ? `密码已重置，当前会话保留；已下线其他 ${out.revoked} 个会话，并阻止对应设备自动重连。`
          : `密码已重置，已下线 ${out.revoked} 个会话，并阻止对应设备自动重连。请通过安全渠道交付新密码，用户需重新登录。`,
      )
      await loadDetail(selected)
    } catch (err) {
      setError(errorText(err, '密码重置失败'))
    } finally {
      setBusy(false)
    }
  }

  async function saveRoomLimit(event: FormEvent) {
    event.preventDefault()
    if (!detail) return
    const parsed = parseRoomLimitDraft(roomLimitDraft)
    if (!parsed.ok) {
      setError(parsed.message)
      return
    }
    const next = parsed.value
    setBusy(true)
    setError('')
    setInfo('')
    try {
      await api.setUserRoomLimit(detail.user.id, next)
      setInfo(
        next === null
          ? `已清除「${detail.user.username}」的单独上限，改为跟随所属等级。`
          : `已将「${detail.user.username}」的单独上限设为 ${next} 个。`,
      )
      await loadUsers()
      await loadDetail(detail.user.id)
    } catch (err) {
      setError(errorText(err, '房间创建上限更新失败'))
    } finally {
      setBusy(false)
    }
  }

  async function saveUserTier(event: FormEvent) {
    event.preventDefault()
    if (!detail || !tierDraft) return
    const target = tiers?.find((tier) => tier.tier_id === tierDraft)
    if (!target) {
      setError('请选择有效的用户等级')
      return
    }
    let durationSeconds: number | null = null
    if (!target.is_default) {
      if (durationChoice === 'custom') {
        const raw = customDays.trim()
        const days = Number(raw)
        if (!/^\d+$/.test(raw) || !Number.isSafeInteger(days) || days < 1 || days > 3650) {
          setError('自定义持续时间必须是 1–3650 天的整数')
          return
        }
        durationSeconds = days * 24 * 60 * 60
      } else {
        durationSeconds =
          TIER_DURATIONS.find((item) => item.value === durationChoice)?.seconds ?? null
      }
    }
    setBusy(true)
    setError('')
    setInfo('')
    try {
      const out = await api.setUserTier(detail.user.id, target.tier_id, durationSeconds)
      const expiresAt = out.user.tier_expires_at
      const defaultTierName = tiers?.find((tier) => tier.is_default)?.name ?? '普通'
      setInfo(
        target.is_default
          ? `已将「${detail.user.username}」调整为默认等级「${target.name}」。`
          : expiresAt
            ? `已将「${detail.user.username}」调整为「${target.name}」，有效期至 ${formatUnix(
                expiresAt,
                true,
              )}，到期后自动退回「${defaultTierName}」。`
            : `已将「${detail.user.username}」调整为「${target.name}」，当前为永久有效。`,
      )
      await loadUsers()
      await loadDetail(detail.user.id)
    } catch (err) {
      setError(errorText(err, '用户等级更新失败'))
    } finally {
      setBusy(false)
    }
  }

  async function saveTier(input: UserTierInput) {
    const editing = tierEditor === 'new' ? null : tierEditor
    const out = editing
      ? await api.updateUserTier(editing.tier_id, input)
      : await api.createUserTier(input)
    setTierEditor(null)
    setInfo(editing ? `已更新等级「${out.tier.name}」。` : `已创建等级「${out.tier.name}」。`)
    await loadUsers()
    if (selected !== null) await loadDetail(selected)
  }

  async function deleteTier() {
    if (!tierDeleteTarget) return
    const target = tierDeleteTarget
    setBusy(true)
    setError('')
    setInfo('')
    try {
      await api.deleteUserTier(target.tier_id)
      setTierDeleteTarget(null)
      setInfo(`已删除等级「${target.name}」。`)
      await loadUsers()
    } catch (err) {
      setError(errorText(err, '删除用户等级失败'))
      setTierDeleteTarget(null)
    } finally {
      setBusy(false)
    }
  }

  const passwordLooksValid =
    newPassword.length >= 6 &&
    newPassword.length <= 128 &&
    newPassword === confirmPassword
  const defaultTierName = tiers?.find((tier) => tier.is_default)?.name ?? '普通'

  return (
    <div className="page-stack">
      <header className="page-intro">
        <div>
          <p className="eyebrow">ACCOUNTS & ACCESS</p>
          <h1>用户</h1>
          <p className="page-sub">
            管理账号访问与恢复方式；禁用是中心侧本地状态，不会删除房间或设备记录。
          </p>
        </div>
        <div className="page-actions">
          <span className="soft-summary">{users ? `${users.length} 个账号` : '正在读取'}</span>
          <button className="btn-primary" onClick={openCreate}>
            <HearthIcon name="plus" size={17} />
            创建账号
          </button>
          <button className="btn-secondary" onClick={() => void loadUsers()}>
            <HearthIcon name="refresh" size={17} />
            刷新
          </button>
        </div>
      </header>

      {error && (
        <div className="inline-alert danger" role="alert">
          <HearthIcon name="alert" size={18} />
          <span>{error}</span>
          <button className="text-link" onClick={() => setError('')}>
            关闭
          </button>
        </div>
      )}
      {info && (
        <div className="inline-alert success" role="status">
          <HearthIcon name="check" size={18} />
          <span>{info}</span>
          <button className="text-link" onClick={() => setInfo('')}>
            关闭提示
          </button>
        </div>
      )}

      <TierManagement
        tiers={tiers}
        trafficCapability={trafficCapability}
        serverGroups={serverGroups}
        onRefresh={() => void loadUsers()}
        onCreate={() => setTierEditor('new')}
        onEdit={(tier) => setTierEditor(tier)}
        onDelete={setTierDeleteTarget}
      />

      <div className="users-layout">
        <aside className="user-list-card paper-card">
          <div className="user-list-head">
            <p className="eyebrow">DIRECTORY</p>
            <h2>账号目录</h2>
          </div>
          <label className="search-field compact-search">
            <HearthIcon name="search" size={17} />
            <input
              type="search"
              placeholder="搜索用户名"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
            />
          </label>
          <div className="segmented compact user-filter" role="tablist" aria-label="账号状态筛选">
            {STATUS_FILTERS.map((item) => (
              <button
                type="button"
                key={item.value}
                role="tab"
                aria-selected={statusFilter === item.value}
                className={statusFilter === item.value ? 'active' : ''}
                onClick={() => setStatusFilter(item.value)}
              >
                {item.label}
              </button>
            ))}
          </div>
          <div className="user-list">
            {users === null ? (
              <>
                <div className="skeleton-row" />
                <div className="skeleton-row" />
                <div className="skeleton-row" />
              </>
            ) : filtered.length === 0 ? (
              <p className="quiet-copy list-empty">没有匹配的账号。</p>
            ) : (
              filtered.map((user) => {
                const effectiveLimit =
                  user.effective_max_owned_rooms === undefined
                    ? (user.max_owned_rooms ?? null)
                    : user.effective_max_owned_rooms
                const source =
                  user.room_limit_source ??
                  (user.max_owned_rooms == null
                    ? 'tier'
                    : 'user')
                const limitLabel = source === 'user' ? '单独上限' : '等级上限'
                return (
                  <button
                    type="button"
                    key={user.id}
                    className={`user-row ${selected === user.id ? 'selected' : ''}`}
                    onClick={() => setSelected(user.id)}
                  >
                    <span className={`user-avatar ${user.is_admin ? 'admin' : ''}`}>
                      {initials(user.username)}
                    </span>
                    <span className="user-row-copy">
                      <strong>{user.username}</strong>
                      <small>
                        {user.is_admin ? '管理员' : '账号'} · {user.tier?.name ?? '普通'}
                        {user.tier_expires_at ? ' · 限时' : ''}
                        {user.disabled ? ' · 已禁用' : ''}
                      </small>
                    </span>
                    <span
                      className="user-room-count"
                      title={
                        effectiveLimit == null
                          ? `已创建 ${user.owned_rooms ?? 0} 个房间`
                          : `已创建 ${user.owned_rooms ?? 0} / ${limitLabel} ${effectiveLimit}`
                      }
                    >
                      {user.owned_rooms ?? 0}
                      {effectiveLimit == null ? '' : ` / ${effectiveLimit}`}
                    </span>
                    <HearthIcon name="chevron" size={16} />
                  </button>
                )
              })
            )}
          </div>
          <div className="user-list-foot">
            <HearthIcon name="shield" size={15} />
            <span>密码与设备标识不会出现在管理台详情中。</span>
          </div>
        </aside>

        <div className="user-detail-column">
          {selected === null ? (
            <div className="empty-state paper-card">
              <span className="empty-illustration">
                <HearthIcon name="users" size={32} />
              </span>
              <h2>选择一个账号</h2>
              <p>从左侧选择账号，查看设备、房间与登录记录。</p>
            </div>
          ) : detail === null ? (
            <div className="skeleton-card tall" />
          ) : (
            <UserDetailPanel
              me={me}
              detail={detail}
              tiers={tiers ?? []}
              serverGroups={serverGroups}
              busy={busy}
              newPassword={newPassword}
              confirmPassword={confirmPassword}
              passwordLooksValid={passwordLooksValid}
              roomLimitDraft={roomLimitDraft}
              tierDraft={tierDraft}
              durationChoice={durationChoice}
              customDays={customDays}
              setNewPassword={setNewPassword}
              setConfirmPassword={setConfirmPassword}
              setRoomLimitDraft={setRoomLimitDraft}
              setTierDraft={setTierDraft}
              setDurationChoice={setDurationChoice}
              setCustomDays={setCustomDays}
              onResetPassword={resetPassword}
              onSaveRoomLimit={saveRoomLimit}
              onSaveUserTier={saveUserTier}
              onRevokeSession={setSessionTarget}
              onRevokeAllSessions={() => setRevokeAllOpen(true)}
              onToggleDisabled={() => {
                const row = users?.find((item) => item.id === detail.user.id) ?? detail.user
                setTarget(row)
              }}
            />
          )}
        </div>
      </div>

      <ConfirmDialog
        open={target !== null}
        tone={target && !target.disabled ? 'danger' : 'primary'}
        title={target?.disabled ? '重新启用这个账号？' : '禁用这个账号？'}
        description={
          target?.disabled
            ? `启用后，「${target.username}」可以重新登录中心；系统仅解除此前的临时组网阻断，用户设置的永久设备封禁保持不变。`
            : `禁用后，「${target?.username ?? ''}」将无法登录中心，现有会话会被下线，对应设备的 EasyTier 连接会被断开并阻止自动重连。${
                target?.owned_rooms
                  ? `该账号创建的 ${target.owned_rooms} 个房间仍会保留。`
                  : ''
              }`
        }
        confirmLabel={target?.disabled ? '确认启用' : '确认禁用'}
        busy={busy}
        onCancel={() => setTarget(null)}
        onConfirm={() => void toggleDisabled()}
      />

      <ConfirmDialog
        open={sessionTarget !== null}
        tone="danger"
        title="下线会话并终止组网连接？"
        description={`将立即终止「${detail?.user.username ?? ''}」在「${
          sessionTarget?.label ?? ''
        }」上的中心会话，断开该设备当前的 EasyTier 组网连接，并阻止其在重新登录中心前自动重连。`}
        confirmLabel="确认下线并断开"
        busy={busy}
        onCancel={() => setSessionTarget(null)}
        onConfirm={() => void revokeSession()}
      />

      <ConfirmDialog
        open={revokeAllOpen}
        tone="danger"
        title={
          detail?.user.id === me.user_id
            ? '下线其他会话并终止组网连接？'
            : '下线该账号的全部会话并终止组网连接？'
        }
        description={
          detail?.user.id === me.user_id
            ? `将下线你在「${me.username}」上的其他 ${Math.max(
                (detail?.sessions.active ?? 1) - 1,
                0,
              )} 个活动会话，断开对应设备当前的 EasyTier 组网连接，并阻止其在重新登录中心前自动重连；当前会话及其设备连接保留。`
            : `将下线「${detail?.user.username ?? ''}」当前的 ${
                detail?.sessions.active ?? 0
              } 个活动会话，断开对应设备当前的 EasyTier 组网连接，并阻止其在重新登录中心前自动重连。该用户需要重新登录；不会删除设备、房间或共享记录。`
        }
        confirmLabel={detail?.user.id === me.user_id ? '下线其他并断开' : '全部下线并断开'}
        busy={busy}
        onCancel={() => setRevokeAllOpen(false)}
        onConfirm={() => void revokeAllSessions()}
      />

      <ConfirmDialog
        open={tierDeleteTarget !== null}
        tone="danger"
        title="删除这个用户等级？"
        description={`将删除等级「${tierDeleteTarget?.name ?? ''}」。删除后不可恢复；仍被账号使用的等级和默认等级不能删除。`}
        confirmLabel="确认删除等级"
        busy={busy}
        onCancel={() => setTierDeleteTarget(null)}
        onConfirm={() => void deleteTier()}
      />

      {tierEditor && (
        <TierEditorModal
          key={tierEditor === 'new' ? 'new' : tierEditor.tier_id}
          tier={tierEditor === 'new' ? null : tierEditor}
          serverGroups={serverGroups}
          trafficCapability={trafficCapability}
          onClose={() => setTierEditor(null)}
          onSubmit={saveTier}
        />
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
            aria-labelledby="create-user-title"
          >
            <div className="modal-heading">
              <div>
                <p className="eyebrow">NEW ACCOUNT</p>
                <h2 id="create-user-title">创建账号</h2>
                <p>
                  设置用户名与初始密码；新账号始终归入默认等级「{defaultTierName}」，不拥有管理员权限。
                </p>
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
            <form className="modal-form" onSubmit={createUser}>
              <label className="field">
                <span>用户名</span>
                <input
                  type="text"
                  value={createUsername}
                  maxLength={64}
                  autoFocus
                  autoComplete="off"
                  onChange={(event) => setCreateUsername(event.target.value)}
                  placeholder="例如：lin.mei"
                />
                <small>{charLength(createUsername.trim())}/64 个字符</small>
              </label>
              <label className="field">
                <span>初始密码</span>
                <input
                  type="password"
                  value={createPassword}
                  minLength={6}
                  maxLength={128}
                  autoComplete="new-password"
                  onChange={(event) => setCreatePassword(event.target.value)}
                  placeholder="6–128 位"
                />
              </label>
              <label className="field">
                <span>确认初始密码</span>
                <input
                  type="password"
                  value={createConfirm}
                  minLength={6}
                  maxLength={128}
                  autoComplete="new-password"
                  onChange={(event) => setCreateConfirm(event.target.value)}
                  placeholder="再次输入初始密码"
                />
                {createConfirm.length > 0 && createPassword !== createConfirm && (
                  <small className="field-error">两次输入的密码不一致</small>
                )}
              </label>
              <div className="config-note">
                <HearthIcon name="shield" size={19} />
                <div>
                  <strong>初始密码只在本次提交时使用</strong>
                  <p>
                    创建后不会再次显示密码；请通过安全渠道交付给用户，并建议其登录后尽快修改。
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
                  disabled={
                    creating ||
                    !createUsername.trim() ||
                    charLength(createPassword) < 6 ||
                    createPassword !== createConfirm
                  }
                >
                  {creating ? '正在创建…' : '创建账号'}
                </button>
              </div>
            </form>
          </section>
        </div>
      )}
    </div>
  )
}

function UserDetailPanel({
  me,
  detail,
  tiers,
  serverGroups,
  busy,
  newPassword,
  confirmPassword,
  passwordLooksValid,
  roomLimitDraft,
  tierDraft,
  durationChoice,
  customDays,
  setNewPassword,
  setConfirmPassword,
  setRoomLimitDraft,
  setTierDraft,
  setDurationChoice,
  setCustomDays,
  onResetPassword,
  onSaveRoomLimit,
  onSaveUserTier,
  onRevokeSession,
  onRevokeAllSessions,
  onToggleDisabled,
}: {
  me: Me
  detail: UserDetail
  tiers: UserTier[]
  serverGroups: ServerGroupRow[]
  busy: boolean
  newPassword: string
  confirmPassword: string
  passwordLooksValid: boolean
  roomLimitDraft: string
  tierDraft: string
  durationChoice: TierDurationChoice
  customDays: string
  setNewPassword: (value: string) => void
  setConfirmPassword: (value: string) => void
  setRoomLimitDraft: (value: string) => void
  setTierDraft: (value: string) => void
  setDurationChoice: (value: TierDurationChoice) => void
  setCustomDays: (value: string) => void
  onResetPassword: (event: FormEvent) => void
  onSaveRoomLimit: (event: FormEvent) => void
  onSaveUserTier: (event: FormEvent) => void
  onRevokeSession: (session: UserSession) => void
  onRevokeAllSessions: () => void
  onToggleDisabled: () => void
}) {
  const onlineDevices = detail.devices.filter((device) => device.online).length
  const isSelf = me.user_id === detail.user.id
  const revocableCount = detail.sessions.items.filter((item) => !item.current).length
  const ownedRooms = detail.user.owned_rooms ?? detail.rooms.length
  const overrideRooms = detail.user.max_owned_rooms ?? null
  const effectiveRooms =
    detail.user.effective_max_owned_rooms === undefined
      ? overrideRooms
      : detail.user.effective_max_owned_rooms
  const limitSource =
    detail.user.room_limit_source ??
    (overrideRooms != null ? 'user' : 'tier')
  const currentTierName = detail.user.tier?.name ?? '普通'
  const defaultTierName = tiers.find((tier) => tier.is_default)?.name ?? '普通'
  const remainingRooms =
    effectiveRooms == null ? null : Math.max(effectiveRooms - ownedRooms, 0)
  const roomLimitStatus =
    limitSource === 'user'
      ? overrideRooms === 0
        ? '单独设置：禁止创建新房间，已有房间保留'
        : `单独设置：上限 ${overrideRooms ?? 0} 个，还可创建 ${remainingRooms ?? 0} 个`
      : effectiveRooms === 0
        ? `跟随等级「${currentTierName}」：当前禁止创建新房间，已有房间保留`
        : `跟随等级「${currentTierName}」：最多 ${effectiveRooms ?? 0} 个，还可创建 ${
            remainingRooms ?? 0
          } 个`
  const selectedTier = tiers.find((tier) => tier.tier_id === tierDraft) ?? null
  const selectedTierGroupLabel = tierGroupLabel(selectedTier, serverGroups)

  return (
    <div className="page-stack compact-stack">
      <section className="paper-card user-detail-head">
        <div className="user-hero">
          <span className={`user-avatar xlarge ${detail.user.is_admin ? 'admin' : ''}`}>
            {initials(detail.user.username)}
          </span>
          <div>
            <p className="eyebrow">ACCOUNT PROFILE</p>
            <div className="user-hero-title">
              <h2>{detail.user.username}</h2>
              {isSelf && <span className="tag special">当前账号</span>}
              <span className={`tag ${detail.user.is_admin ? 'safe' : ''}`}>
                {detail.user.is_admin ? '管理员' : '普通账号'}
              </span>
              <span className="tag readonly">等级 · {currentTierName}</span>
              <span className={`status-pill ${detail.user.disabled ? 'offline' : 'online'}`}>
                <i />
                {detail.user.disabled ? '已禁用' : '正常'}
              </span>
            </div>
            <p>
              {detail.user.disabled && detail.user.disabled_at
                ? `禁用时间 ${detail.user.disabled_at}`
                : '账号权限与状态由中心统一记录'}
            </p>
          </div>
        </div>
        {!isSelf && (
          <button
            className={detail.user.disabled ? 'btn-secondary' : 'btn-quiet danger'}
            disabled={busy}
            onClick={onToggleDisabled}
          >
            {detail.user.disabled ? '启用账号' : '禁用账号'}
          </button>
        )}
      </section>

      {detail.user.disabled && (
        <div className="inline-alert warning">
          <HearthIcon name="alert" size={18} />
          <span>
            账号已禁用：中心登录被拒绝，现有会话及对应 EasyTier 组网连接已下线，并阻止自动重连。房间与设备记录保留；如需恢复访问，请启用账号后由用户重新登录。
          </span>
        </div>
      )}

      <div className="detail-metrics">
        <Metric label="设备" value={detail.devices.length} />
        <Metric label="在线设备" value={onlineDevices} />
        <Metric label="房间" value={detail.rooms.length} />
        <Metric label="活动会话" value={detail.sessions.active} />
        <Metric
          label="最近活动"
          value={detail.sessions.last_seen ? formatUnix(detail.sessions.last_seen, true) : '—'}
          small
        />
      </div>

      <section className="paper-card detail-section user-tier-section">
        <div className="card-heading">
          <div>
            <p className="eyebrow">USER TIER &amp; VALIDITY</p>
            <h2>用户等级与有效期</h2>
          </div>
          <span className="section-note">
            当前：{currentTierName}
            {detail.user.tier_expires_at
              ? ` · ${formatUnix(detail.user.tier_expires_at, true)} 到期`
              : ' · 永久有效'}
          </span>
        </div>
        <p className="section-description">
          {`等级由管理员在后台调整。房间成员上限按房主当前等级计算；变更等级或到期只影响后续操作，不会移出已有成员、删除房间或改变已有房间的服务器组绑定。非默认等级的限时设置到期后立即按「${defaultTierName}」等级计算权限，并自动退回默认等级。`}
        </p>
        <form
          className={`tier-assignment-form ${
            selectedTier && !selectedTier.is_default && durationChoice === 'custom'
              ? 'has-custom-days'
              : ''
          }`}
          onSubmit={onSaveUserTier}
        >
          <label className="field">
            <span>目标等级</span>
            <select
              value={tierDraft}
              disabled={busy || tiers.length === 0}
              onChange={(event) => {
                const nextId = event.target.value
                setTierDraft(nextId)
                const nextTier = tiers.find((tier) => tier.tier_id === nextId)
                if (nextTier?.is_default) setDurationChoice('permanent')
              }}
            >
              {tiers.length === 0 && <option value="">正在读取等级…</option>}
              {tiers.map((tier) => (
                <option key={tier.tier_id} value={tier.tier_id}>
                  {tier.name}
                  {tier.is_default ? '（默认）' : ''}
                </option>
              ))}
            </select>
            {selectedTier && (
              <small>
                房间 {selectedTier.max_owned_rooms} 个 · 单房成员{' '}
                {selectedTier.max_room_members} 人 · {selectedTierGroupLabel} ·{' '}
                {tierTrafficLabel(selectedTier)}
              </small>
            )}
          </label>
          <label className="field">
            <span>持续时间</span>
            <select
              value={durationChoice}
              disabled={busy || !selectedTier || selectedTier.is_default}
              onChange={(event) =>
                setDurationChoice(event.target.value as TierDurationChoice)
              }
            >
              {TIER_DURATIONS.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </select>
            <small>
              {selectedTier?.is_default
                ? '默认等级永久有效，不设置到期时间'
                : durationChoice === 'permanent'
                  ? '保持目标等级，直到管理员再次调整'
                  : `到期后自动退回「${defaultTierName}」`}
            </small>
          </label>
          {selectedTier && !selectedTier.is_default && durationChoice === 'custom' && (
            <label className="field">
              <span>持续天数</span>
              <input
                type="number"
                min={1}
                max={3650}
                step={1}
                inputMode="numeric"
                value={customDays}
                disabled={busy}
                onChange={(event) => setCustomDays(event.target.value)}
                placeholder="1–3650"
              />
              <small>按当前时间起算，最长 10 年</small>
            </label>
          )}
          <button
            className="btn-primary"
            type="submit"
            disabled={busy || !selectedTier}
          >
            {busy ? '保存中…' : '应用等级'}
          </button>
        </form>
        <div className="tier-current-summary">
          <div>
            <span>当前权益</span>
            <strong>
              创建 {detail.user.tier?.max_owned_rooms ?? '—'} 个房间 · 单房最多{' '}
              {detail.user.tier?.max_room_members ?? '—'} 名成员
            </strong>
          </div>
          <div>
            <span>服务器组范围</span>
            <strong>{tierGroupLabel(detail.user.tier, serverGroups)}</strong>
          </div>
          <div>
            <span>速率与流量</span>
            <strong>{tierTrafficLabel(detail.user.tier)}</strong>
          </div>
          <div>
            <span>到期处理</span>
            <strong>
              {detail.user.tier_expires_at
                ? `${formatUnix(detail.user.tier_expires_at, true)} 自动退回「${defaultTierName}」`
                : '永久有效'}
            </strong>
          </div>
        </div>
      </section>

      <section className="paper-card detail-section room-limit-section">
        <div className="card-heading">
          <div>
            <p className="eyebrow">USER OVERRIDE</p>
            <h2>该账号的单独上限</h2>
          </div>
          <span className="section-note">已创建 {ownedRooms} 个</span>
        </div>
        <p className="section-description">
          {`仅覆盖该账号所属等级的房间创建额度。留空表示跟随等级「${currentTierName}」（当前最多 ${
            detail.user.tier?.max_owned_rooms ?? 0
          } 个），0 表示禁止创建新房间；调整不会删除或转移已有房间。`}
        </p>
        <form className="room-limit-form" onSubmit={onSaveRoomLimit}>
          <label className="field">
            <span>该账号单独上限</span>
            <input
              type="number"
              min={0}
              max={10000}
              step={1}
              inputMode="numeric"
              value={roomLimitDraft}
              onChange={(event) => setRoomLimitDraft(event.target.value)}
              placeholder={
                `跟随等级「${currentTierName}」（${
                  detail.user.tier?.max_owned_rooms ?? 0
                } 个）`
              }
            />
            <small>0–10000 的整数；留空表示跟随所属等级</small>
          </label>
          <div className="room-limit-status">{roomLimitStatus}</div>
          <button className="btn-primary" type="submit" disabled={busy}>
            {busy ? '保存中…' : '保存单独上限'}
          </button>
        </form>
      </section>

      <section className="paper-card detail-section">
        <div className="card-heading">
          <div>
            <p className="eyebrow">ACTIVE SESSIONS</p>
            <h2>活动会话</h2>
          </div>
          <div className="session-head-actions">
            <span className="section-note">{detail.sessions.items.length} 个</span>
            {revocableCount > 0 && (
              <button
                className="btn-quiet danger"
                disabled={busy}
                onClick={onRevokeAllSessions}
              >
                {isSelf ? '下线其他会话' : '下线全部会话'}
              </button>
            )}
          </div>
        </div>
        <p className="section-description">
          仅展示会话所属设备标签与时间，不展示令牌或设备标识。下线后登录立即失效，对应设备当前的 EasyTier 连接被断开，并在重新登录中心前无法自动重连。
        </p>
        <div className="session-list">
          {detail.sessions.items.map((item) => (
            <div className="session-row" key={item.id}>
              <span className="mini-record-icon">
                <HearthIcon name="activity" size={17} />
              </span>
              <div className="session-copy">
                <strong>
                  {item.label}
                  {item.current && <span className="tag special">当前会话</span>}
                </strong>
                <small>
                  登录于 {formatUnix(item.created_at, true)} · 最近活动{' '}
                  {formatUnix(item.last_seen, true)}
                </small>
              </div>
              {!item.current && (
                <button
                  className="text-link danger"
                  disabled={busy}
                  onClick={() => onRevokeSession(item)}
                >
                  下线
                </button>
              )}
            </div>
          ))}
          {detail.sessions.items.length === 0 && (
            <p className="quiet-copy">该账号当前没有活动会话。</p>
          )}
        </div>
      </section>

      <section className="paper-card detail-section">
        <div className="card-heading">
          <div>
            <p className="eyebrow">DEVICES</p>
            <h2>设备</h2>
          </div>
          <span className="section-note">{detail.devices.length} 台</span>
        </div>
        <div className="table-scroll">
          <table className="data-table compact">
            <thead>
              <tr>
                <th>名称</th>
                <th>主机名</th>
                <th>系统</th>
                <th>版本</th>
                <th>状态</th>
                <th>最后在线</th>
              </tr>
            </thead>
            <tbody>
              {detail.devices.map((device, index) => (
                <tr key={`${device.hostname}-${index}`}>
                  <td>{device.name || '未命名设备'}</td>
                  <td>{device.hostname}</td>
                  <td>{device.os || '—'}</td>
                  <td>{device.version || '—'}</td>
                  <td>
                    <span className={`status-pill ${device.online ? 'online' : 'offline'}`}>
                      <i />
                      {device.online ? '在线' : '离线'}
                    </span>
                  </td>
                  <td>{device.last_seen_time || '—'}</td>
                </tr>
              ))}
              {detail.devices.length === 0 && (
                <tr>
                  <td colSpan={6} className="table-empty">
                    暂无设备。
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </section>

      <div className="detail-two-column">
        <section className="paper-card detail-section">
          <div className="card-heading">
            <div>
              <p className="eyebrow">ROOMS</p>
              <h2>房间</h2>
            </div>
            <span className="section-note">{detail.rooms.length} 个</span>
          </div>
          <div className="mini-record-list">
            {detail.rooms.map((room) => (
              <div className="mini-record" key={room.network_id}>
                <span className="mini-record-icon">
                  <HearthIcon name="rooms" size={17} />
                </span>
                <div>
                  <strong>{room.display_name}</strong>
                  <small>
                    {room.online_member_count}/{room.member_count} 在线 ·{' '}
                    {room.secure_mode ? 'Noise 安全模式' : '标准加密'}
                  </small>
                </div>
              </div>
            ))}
            {detail.rooms.length === 0 && <p className="quiet-copy">该账号暂未创建房间。</p>}
          </div>
        </section>

        <section className="paper-card detail-section">
          <div className="card-heading">
            <div>
              <p className="eyebrow">LOGIN HISTORY</p>
              <h2>登录记录</h2>
            </div>
            <span className="section-note">最近 {detail.logins.length} 条</span>
          </div>
          <div className="mini-record-list">
            {detail.logins.map((login, index) => (
              <div className="mini-record" key={`${login.ts}-${index}`}>
                <span className="mini-record-icon">
                  <HearthIcon name="clock" size={17} />
                </span>
                <div>
                  <strong>{login.action === 'auth.register' ? '注册账号' : '账号登录'}</strong>
                  <small>{login.ts}</small>
                </div>
                <span className={`tag ${login.result === 'ok' ? 'safe' : 'warn'}`}>
                  {login.result === 'ok' ? '成功' : '未通过'}
                </span>
              </div>
            ))}
            {detail.logins.length === 0 && <p className="quiet-copy">暂无登录记录。</p>}
          </div>
        </section>
      </div>

      <section className="paper-card detail-section password-section">
        <div className="card-heading">
          <div>
            <p className="eyebrow">ACCOUNT RECOVERY</p>
            <h2>重置密码</h2>
          </div>
          <span className="section-note">推荐的账号恢复方式</span>
        </div>
        <p className="section-description">
          管理员直接设置新密码，不校验旧密码；重置后该账号的其他会话会被下线。
          {isSelf && ' 重置自己的密码时当前会话保留。'}
          {detail.user.owned_rooms
            ? ` 该账号创建了 ${detail.user.owned_rooms} 个房间，密码重置不会改变房间归属。`
            : ''}
        </p>
        <form className="password-form" onSubmit={onResetPassword}>
          <label className="field">
            <span>新密码</span>
            <input
              type="password"
              value={newPassword}
              minLength={6}
              maxLength={128}
              onChange={(event) => setNewPassword(event.target.value)}
              placeholder="6–128 位"
              autoComplete="new-password"
            />
          </label>
          <label className="field">
            <span>确认新密码</span>
            <input
              type="password"
              value={confirmPassword}
              minLength={6}
              maxLength={128}
              onChange={(event) => setConfirmPassword(event.target.value)}
              placeholder="再次输入新密码"
              autoComplete="new-password"
            />
            {confirmPassword.length > 0 && newPassword !== confirmPassword && (
              <small className="field-error">两次输入的新密码不一致</small>
            )}
          </label>
          <button
            className="btn-primary"
            type="submit"
            disabled={busy || !passwordLooksValid}
          >
            {busy ? '处理中…' : '重置密码'}
          </button>
        </form>
      </section>
    </div>
  )
}

function Metric({
  label,
  value,
  small = false,
}: {
  label: string
  value: number | string
  small?: boolean
}) {
  return (
    <div className={`detail-metric ${small ? 'small' : ''}`}>
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  )
}

function TierManagement({
  tiers,
  trafficCapability,
  serverGroups,
  onRefresh,
  onCreate,
  onEdit,
  onDelete,
}: {
  tiers: UserTier[] | null
  trafficCapability: TrafficLimitCapability
  serverGroups: ServerGroupRow[]
  onRefresh: () => void
  onCreate: () => void
  onEdit: (tier: UserTier) => void
  onDelete: (tier: UserTier) => void
}) {
  return (
    <section className="paper-card tier-management">
      <div className="card-heading">
        <div>
          <p className="eyebrow">USER TIER POLICY</p>
          <h2>用户等级与权益</h2>
        </div>
        <div className="page-actions">
          <span className="section-note">
            {tiers ? `${tiers.length} 个等级` : '正在读取'}
          </span>
          <button className="btn-secondary" onClick={onRefresh}>
            <HearthIcon name="refresh" size={16} />
            刷新
          </button>
          <button className="btn-primary" onClick={onCreate}>
            <HearthIcon name="plus" size={16} />
            新建等级
          </button>
        </div>
      </div>
      <p className="section-description">
        新注册及管理员新建账号始终归入默认等级，等级只能在后台调整。每级可独立配置房间创建数、单房成员上限、可用服务器组，以及受管数据面启用后的房间聚合上下行速率与周期流量额度；成员上限由房主当前等级决定，房主身份不可转交。限时等级到期后立即按默认等级计算权限并自动退回，已有房间、成员与服务器组绑定不会被回收或改写。
      </p>
      <div
        className={`inline-alert ${trafficCapability.available ? 'success' : 'info'}`}
        role="note"
      >
        <HearthIcon name="shield" size={18} />
        <span>{trafficCapabilityHint(trafficCapability)}</span>
      </div>
      {tiers === null ? (
        <div className="tier-grid">
          <div className="skeleton-card" />
          <div className="skeleton-card" />
          <div className="skeleton-card" />
        </div>
      ) : tiers.length === 0 ? (
        <p className="quiet-copy">当前没有可用等级。</p>
      ) : (
        <div className="tier-grid">
          {tiers.map((tier) => {
            const deleteBlocked = tier.is_default || tier.user_count > 0
            const deleteTitle = tier.is_default
              ? '默认等级不可删除'
              : tier.user_count > 0
                ? '仍有账号使用该等级，需先调整账号等级'
                : '删除等级'
            return (
              <article
                className={`tier-card ${tier.is_default ? 'is-default' : ''}`}
                key={tier.tier_id}
              >
                <div className="tier-card-head">
                  <div>
                    <div className="tier-title-row">
                      <h3>{tier.name}</h3>
                      {tier.is_default && <span className="tag special">默认等级</span>}
                    </div>
                    <p>{tier.description || '未填写等级说明'}</p>
                  </div>
                  <span className="tier-user-count">{tier.user_count} 个账号</span>
                </div>
                <div className="tier-quota-grid">
                  <div>
                    <span>最多创建房间</span>
                    <strong>{tier.max_owned_rooms}</strong>
                  </div>
                  <div>
                    <span>单房成员上限</span>
                    <strong>{tier.max_room_members}</strong>
                  </div>
                </div>
                <div className="tier-group-policy">
                  <HearthIcon name="serverGroups" size={16} />
                  <span>{tierGroupLabel(tier, serverGroups)}</span>
                </div>
                <div className="tier-group-policy">
                  <HearthIcon name="activity" size={16} />
                  <span>{tierTrafficLabel(tier)}</span>
                </div>
                <div className="tier-card-foot">
                  <span>
                    {tier.is_default
                      ? '新账号默认归属 · 不可删除'
                      : '支持限时授权 · 到期自动退回默认等级'}
                  </span>
                  <div>
                    <button
                      className="btn-quiet"
                      type="button"
                      onClick={() => onEdit(tier)}
                    >
                      <HearthIcon name="edit" size={15} />
                      编辑
                    </button>
                    <button
                      className="btn-quiet danger"
                      type="button"
                      disabled={deleteBlocked}
                      title={deleteTitle}
                      onClick={() => onDelete(tier)}
                    >
                      删除
                    </button>
                  </div>
                </div>
              </article>
            )
          })}
        </div>
      )}
    </section>
  )
}

function TierEditorModal({
  tier,
  serverGroups,
  trafficCapability,
  onClose,
  onSubmit,
}: {
  tier: UserTier | null
  serverGroups: ServerGroupRow[]
  trafficCapability: TrafficLimitCapability
  onClose: () => void
  onSubmit: (input: UserTierInput) => Promise<void>
}) {
  const [name, setName] = useState(tier?.name ?? '')
  const [description, setDescription] = useState(tier?.description ?? '')
  const [maxRooms, setMaxRooms] = useState(String(tier?.max_owned_rooms ?? 10))
  const [maxMembers, setMaxMembers] = useState(String(tier?.max_room_members ?? 20))
  const [allowAll, setAllowAll] = useState(tier?.allow_all_server_groups ?? true)
  const [groupIds, setGroupIds] = useState<string[]>(tier?.server_group_ids ?? [])
  const [uploadBps, setUploadBps] = useState(
    tier?.upload_bps == null ? '' : String(tier.upload_bps),
  )
  const [downloadBps, setDownloadBps] = useState(
    tier?.download_bps == null ? '' : String(tier.download_bps),
  )
  const [quotaBytes, setQuotaBytes] = useState(
    tier?.quota_bytes == null ? '' : String(tier.quota_bytes),
  )
  const [quotaPeriod, setQuotaPeriod] = useState<'' | 'daily' | 'monthly'>(
    tier?.quota_period ?? '',
  )
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const titleId = tier ? `tier-edit-${tier.tier_id}` : 'tier-create'
  const trafficSaveBlocked = Boolean(
    tier && hasConfiguredTrafficLimits(tier) && !trafficCapability.available,
  )
  const fieldsLocked = saving || trafficSaveBlocked

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !saving) onClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [saving, onClose])

  function toggleGroup(groupId: string) {
    setGroupIds((current) =>
      current.includes(groupId)
        ? current.filter((id) => id !== groupId)
        : [...current, groupId],
    )
  }

  async function submit(event: FormEvent) {
    event.preventDefault()
    const cleanName = name.trim()
    const cleanDescription = description.trim()
    if (!cleanName || charLength(cleanName) > 64) {
      setError('等级名称不能为空且不能超过 64 个字符')
      return
    }
    if (charLength(cleanDescription) > 200) {
      setError('等级说明不能超过 200 个字符')
      return
    }
    if (!/^\d+$/.test(maxRooms.trim())) {
      setError('房间创建上限必须是非负整数')
      return
    }
    const rooms = Number(maxRooms)
    if (!Number.isSafeInteger(rooms) || rooms < 0 || rooms > 10000) {
      setError('房间创建上限必须在 0–10000 之间')
      return
    }
    if (!/^\d+$/.test(maxMembers.trim())) {
      setError('单房成员上限必须是正整数')
      return
    }
    const members = Number(maxMembers)
    if (!Number.isSafeInteger(members) || members < 1 || members > 10000) {
      setError('单房成员上限必须在 1–10000 之间')
      return
    }
    const upload = parseTrafficDraft(uploadBps, '上行速率上限')
    if (!upload.ok) {
      setError(upload.message)
      return
    }
    const download = parseTrafficDraft(downloadBps, '下行速率上限')
    if (!download.ok) {
      setError(download.message)
      return
    }
    const quota = parseTrafficDraft(quotaBytes, '流量额度')
    if (!quota.ok) {
      setError(quota.message)
      return
    }
    if (quota.value !== null && quotaPeriod === '') {
      setError('设置流量额度时必须选择每日或每月额度周期')
      return
    }
    if (quota.value === null && quotaPeriod !== '') {
      setError('未设置流量额度时不能指定额度周期')
      return
    }
    setSaving(true)
    setError('')
    try {
      await onSubmit({
        name: cleanName,
        description: cleanDescription,
        max_owned_rooms: rooms,
        max_room_members: members,
        allow_all_server_groups: allowAll,
        server_group_ids: allowAll ? [] : groupIds,
        upload_bps: upload.value,
        download_bps: download.value,
        quota_bytes: quota.value,
        quota_period: quota.value === null ? null : quotaPeriod || null,
      })
    } catch (err) {
      setError(errorText(err, '保存用户等级失败'))
      setSaving(false)
    }
  }

  return (
    <div
      className="modal-layer"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !saving) onClose()
      }}
    >
      <section
        className="modal-card tier-editor-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
      >
        <div className="modal-heading">
          <div>
            <p className="eyebrow">{tier ? 'EDIT USER TIER' : 'NEW USER TIER'}</p>
            <h2 id={titleId}>{tier ? `编辑等级「${tier.name}」` : '新建用户等级'}</h2>
            <p>
              权益变更立即用于后续创建、加入与共享操作；不删除已有房间，也不移出已有成员。
            </p>
          </div>
          <button
            className="icon-button"
            aria-label="关闭"
            disabled={saving}
            onClick={onClose}
          >
            <HearthIcon name="x" size={20} />
          </button>
        </div>
        <form className="modal-form" onSubmit={submit}>
          {trafficSaveBlocked && (
            <div className="inline-alert info" role="note">
              <HearthIcon name="shield" size={18} />
              <span>
                该等级已保存速率或流量额度。当前部署的强制能力未启用，等级内容保持只读；恢复能力后方可修改并保存。
              </span>
            </div>
          )}
          <div className="tier-editor-grid">
            <label className="field">
              <span>等级名称</span>
              <input
                type="text"
                value={name}
                maxLength={64}
                autoFocus
                autoComplete="off"
                disabled={fieldsLocked}
                onChange={(event) => setName(event.target.value)}
                placeholder="例如：团队版"
              />
              <small>{charLength(name.trim())}/64 个字符</small>
            </label>
            <label className="field">
              <span>等级说明</span>
              <input
                type="text"
                value={description}
                maxLength={200}
                autoComplete="off"
                disabled={fieldsLocked}
                onChange={(event) => setDescription(event.target.value)}
                placeholder="说明该等级的适用对象与权益"
              />
              <small>{charLength(description.trim())}/200 个字符</small>
            </label>
            <label className="field">
              <span>最多创建房间数</span>
              <input
                type="number"
                min={0}
                max={10000}
                step={1}
                inputMode="numeric"
                value={maxRooms}
                disabled={fieldsLocked}
                onChange={(event) => setMaxRooms(event.target.value)}
              />
              <small>0 表示不能新建房间，已有房间保留</small>
            </label>
            <label className="field">
              <span>单个房间成员上限</span>
              <input
                type="number"
                min={1}
                max={10000}
                step={1}
                inputMode="numeric"
                value={maxMembers}
                disabled={fieldsLocked}
                onChange={(event) => setMaxMembers(event.target.value)}
              />
              <small>按房主所属等级计算，包含房主自己的设备</small>
            </label>
          </div>
          <fieldset className="tier-group-fieldset">
            <legend>可用服务器组</legend>
            <label className="check-row">
              <input
                type="checkbox"
                checked={allowAll}
                disabled={fieldsLocked}
                onChange={(event) => setAllowAll(event.target.checked)}
              />
              <span>
                <strong>允许全部服务器组</strong>
                <small>包括后续新建的服务器组。</small>
              </span>
            </label>
            {!allowAll && (
              <>
                {serverGroups.length === 0 ? (
                  <p className="quiet-copy">
                    当前没有服务器组。保存后该等级不能创建新房间，已有房间不受影响。
                  </p>
                ) : (
                  <div className="group-choice-grid">
                    {serverGroups.map((group) => {
                      const checked = groupIds.includes(group.group_id)
                      return (
                        <label
                          className={`group-choice ${checked ? 'selected' : ''}`}
                          key={group.group_id}
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            disabled={fieldsLocked}
                            onChange={() => toggleGroup(group.group_id)}
                          />
                          <span>
                            <strong>{group.name}</strong>
                            <small>{group.enabled_node_count} 个可用节点</small>
                          </span>
                        </label>
                      )
                    })}
                  </div>
                )}
                <small className="field-hint">
                  未勾选任何服务器组时，该等级禁止创建新房间。
                </small>
              </>
            )}
          </fieldset>
          <fieldset className="tier-group-fieldset tier-traffic-fieldset">
            <legend>速率与流量额度</legend>
            <p className="field-hint">{trafficCapabilityHint(trafficCapability)}</p>
            <div className="tier-editor-grid">
              <label className="field">
                <span>上行速率上限（B/s）</span>
                <input
                  type="number"
                  min={1}
                  step={1}
                  inputMode="numeric"
                  value={uploadBps}
                  disabled={!trafficCapability.available || fieldsLocked}
                  onChange={(event) => setUploadBps(event.target.value)}
                  placeholder="留空表示不限"
                />
                <small>成员发往中继的整屋聚合速率上限</small>
              </label>
              <label className="field">
                <span>下行速率上限（B/s）</span>
                <input
                  type="number"
                  min={1}
                  step={1}
                  inputMode="numeric"
                  value={downloadBps}
                  disabled={!trafficCapability.available || fieldsLocked}
                  onChange={(event) => setDownloadBps(event.target.value)}
                  placeholder="留空表示不限"
                />
                <small>中继发往成员的整屋聚合速率上限</small>
              </label>
              <label className="field">
                <span>周期流量额度（字节）</span>
                <input
                  type="number"
                  min={1}
                  step={1}
                  inputMode="numeric"
                  value={quotaBytes}
                  disabled={!trafficCapability.available || fieldsLocked}
                  onChange={(event) => setQuotaBytes(event.target.value)}
                  placeholder="留空表示不限"
                />
                <small>按房间累计上下行中继字节，周期按 UTC 重置</small>
              </label>
              <label className="field">
                <span>额度周期</span>
                <select
                  value={quotaPeriod}
                  disabled={!trafficCapability.available || fieldsLocked}
                  onChange={(event) =>
                    setQuotaPeriod(event.target.value as '' | 'daily' | 'monthly')
                  }
                >
                  <option value="">未设置流量额度</option>
                  <option value="daily">每日（UTC）</option>
                  <option value="monthly">每月（UTC）</option>
                </select>
                <small>超额策略固定为阻断中继连接</small>
              </label>
            </div>
          </fieldset>
          {error && (
            <div className="inline-alert danger" role="alert">
              <HearthIcon name="alert" size={18} />
              <span>{error}</span>
            </div>
          )}
          <div className="modal-actions">
            <button
              type="button"
              className="btn-secondary"
              disabled={saving}
              onClick={onClose}
            >
              取消
            </button>
            <button
              type="submit"
              className="btn-primary"
              disabled={fieldsLocked}
              title={trafficSaveBlocked ? '恢复受管强制能力后方可保存该等级' : undefined}
            >
              {saving ? '正在保存…' : tier ? '保存等级' : '创建等级'}
            </button>
          </div>
        </form>
      </section>
    </div>
  )
}
