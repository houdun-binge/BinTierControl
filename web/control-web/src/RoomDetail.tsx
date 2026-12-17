import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react'
import {
  api,
  type Credential,
  type GeneratedInvite,
  type Me,
  type Member,
  type NetworkRow,
  type ServerRow,
} from './api'
import { ConfirmDialog } from './components/ConfirmDialog'
import { HearthIcon } from './components/HearthIcon'
import { errorText, formatBytes, formatUnix, initials, modeLabel } from './utils'

function formatLastSeen(raw: string | null | undefined): string {
  const text = raw?.trim()
  if (!text) return '—'
  const parsed = new Date(text)
  if (Number.isNaN(parsed.getTime())) return text
  return parsed.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
}

function formatClientVersion(raw: string | null | undefined): string {
  const version = raw?.trim()
  if (!version) return '—'
  return /^easytier\b/i.test(version) ? version : `EasyTier ${version}`
}

interface Props {
  roomId: string
  me: Me
  onBack: () => void
}

type Tab = 'members' | 'invites'
type PendingAction =
  | { kind: 'delete-room' }
  | { kind: 'remove-member'; memberRef: string; name: string }
  | { kind: 'revoke-invite'; credentialRef: string; label: string }

export default function RoomDetail({ roomId, me, onBack }: Props) {
  const [room, setRoom] = useState<NetworkRow | null>(null)
  const [members, setMembers] = useState<Member[] | null>(null)
  const [credentials, setCredentials] = useState<Credential[] | null>(null)
  const [candidates, setCandidates] = useState<ServerRow[]>([])
  const [tab, setTab] = useState<Tab>('members')
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [freshInvite, setFreshInvite] = useState<GeneratedInvite | null>(null)
  const [copied, setCopied] = useState(false)
  const [pending, setPending] = useState<PendingAction | null>(null)
  const [busy, setBusy] = useState(false)
  const [editOpen, setEditOpen] = useState(false)
  const [editName, setEditName] = useState('')
  const [editError, setEditError] = useState('')
  const [editBusy, setEditBusy] = useState(false)

  const loadAll = useCallback(async () => {
    setError('')
    try {
      const [roomResult, memberResult, credentialResult] = await Promise.all([
        api.networkDetail(roomId),
        api.members(roomId),
        api.credentials(roomId),
      ])
      setRoom(roomResult)
      setMembers(memberResult.members)
      setCredentials(credentialResult.credentials)
      if (roomResult.user_id === me.user_id) {
        const serverRows = await api.servers()
        setCandidates(serverRows.filter((row) => row.user_id === me.user_id))
      } else {
        setCandidates([])
      }
    } catch (err) {
      setError(errorText(err, '房间加载失败'))
    }
  }, [roomId, me.user_id])

  useEffect(() => {
    void loadAll()
  }, [loadAll])

  useEffect(() => {
    if (!editOpen) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !editBusy) setEditOpen(false)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [editOpen, editBusy])

  const readOnly = !!room && room.user_id !== me.user_id

  const availableCandidates = useMemo(() => {
    const joined = new Set((members ?? []).map((member) => member.member_ref))
    return candidates.filter((candidate) => !joined.has(candidate.device_ref))
  }, [candidates, members])

  async function reloadMembers() {
    const result = await api.members(roomId)
    setMembers(result.members)
    setError('')
  }

  async function reloadCredentials() {
    const result = await api.credentials(roomId)
    setCredentials(result.credentials)
    setError('')
  }

  function openEdit() {
    if (!room) return
    setEditName(room.display_name)
    setEditError('')
    setEditOpen(true)
  }

  async function saveRoomName(event: FormEvent) {
    event.preventDefault()
    const name = editName.trim()
    if (!name) {
      setEditError('房间名称不能为空')
      return
    }
    setEditBusy(true)
    setEditError('')
    try {
      await api.updateNetwork(roomId, { display_name: name })
      setEditOpen(false)
      setNotice('房间名称已更新；其余中心配置保持不变。')
      await loadAll()
    } catch (err) {
      setEditError(errorText(err, '保存失败'))
    } finally {
      setEditBusy(false)
    }
  }

  async function handlePendingAction() {
    if (!pending) return
    setBusy(true)
    setError('')
    setNotice('')
    try {
      if (pending.kind === 'delete-room') {
        await api.deleteNetwork(roomId)
        onBack()
        return
      }
      if (pending.kind === 'remove-member') {
        await api.removeMember(roomId, pending.memberRef)
        setNotice(`已把「${pending.name}」移出房间。`)
        await reloadMembers()
      } else {
        await api.revokeCredential(roomId, pending.credentialRef)
        setNotice(`已吊销${pending.label}。`)
        await reloadCredentials()
      }
    } catch (err) {
      setError(errorText(err, '操作失败'))
    } finally {
      setBusy(false)
      setPending(null)
    }
  }

  async function copyInvite() {
    if (!freshInvite) return
    try {
      await navigator.clipboard.writeText(freshInvite.invite_code)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1800)
    } catch {
      setError('复制失败，请手动选择邀请码文本。')
    }
  }

  if (!room) {
    return (
      <div className="page-stack">
        <button className="btn-quiet back-link" onClick={onBack}>
          <HearthIcon name="back" size={17} />
          返回房间列表
        </button>
        {error ? (
          <div className="inline-alert danger" role="alert">
            <HearthIcon name="alert" size={18} />
            <span>{error}</span>
            <button className="text-link" onClick={() => void loadAll()}>
              重试
            </button>
          </div>
        ) : (
          <div className="skeleton-card tall" />
        )}
      </div>
    )
  }

  return (
    <div className="page-stack room-detail-page">
      <button className="btn-quiet back-link" onClick={onBack}>
        <HearthIcon name="back" size={17} />
        返回房间列表
      </button>

      <section className="room-detail-hero paper-card">
        <div className="room-detail-cover" aria-hidden="true">
          <span>{initials(room.display_name)}</span>
          <i className="room-sun" />
          <i className="room-hill" />
        </div>
        <div className="room-detail-copy">
          <p className="eyebrow">{readOnly ? 'READ-ONLY ROOM' : 'YOUR ROOM'}</p>
          <div className="room-detail-title">
            <h1>{room.display_name}</h1>
            {readOnly ? (
              <span className="tag readonly">管理员只读</span>
            ) : (
              <span className="tag safe">由你管理</span>
            )}
          </div>
          <div className="detail-tags">
            <span>{modeLabel(room.networking_method)}</span>
            <span>
              <HearthIcon name="users" size={14} />
              {room.online_member_count}/{room.member_count} 在线
            </span>
            <span>
              <HearthIcon name={room.secure_mode ? 'shield' : 'lock'} size={14} />
              {room.secure_mode ? 'Noise 安全模式' : '标准加密'}
            </span>
            {room.virtual_cidr && <span>{room.virtual_cidr}</span>}
          </div>
        </div>
        {!readOnly && (
          <div className="room-detail-actions">
            <button className="btn-secondary btn-small" onClick={openEdit}>
              <HearthIcon name="edit" size={16} />
              重命名
            </button>
            <button
              className="btn-quiet danger btn-small"
              onClick={() => setPending({ kind: 'delete-room' })}
            >
              删除房间
            </button>
          </div>
        )}
      </section>

      {readOnly && (
        <div className="inline-alert info">
          <HearthIcon name="lock" size={18} />
          <span>管理员只读视图：该房间属于其他账号，不能修改成员、邀请码或房间设置。</span>
        </div>
      )}

      <div className="ownership-note">
        <HearthIcon name="key" size={18} />
        <div>
          <strong>房间所有权不可转让</strong>
          <p>
            EasyTier 2.7.1 没有所有权转移接口。账号无法登录时，请由管理员重置密码恢复访问，而不是更换房间归属。
          </p>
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

      <div className="tabs-row">
        <div className="segmented" role="tablist" aria-label="房间详情">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'members'}
            className={tab === 'members' ? 'active' : ''}
            onClick={() => setTab('members')}
          >
            成员{members ? ` · ${members.length}` : ''}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'invites'}
            className={tab === 'invites' ? 'active' : ''}
            onClick={() => setTab('invites')}
          >
            邀请码{credentials ? ` · ${credentials.length}` : ''}
          </button>
        </div>
        <button className="btn-quiet btn-small" onClick={() => void loadAll()}>
          <HearthIcon name="refresh" size={16} />
          刷新
        </button>
      </div>

      {tab === 'members' ? (
        <MembersTab
          roomId={roomId}
          members={members}
          availableCandidates={availableCandidates}
          readOnly={readOnly}
          onReload={reloadMembers}
          onError={setError}
          onNotice={setNotice}
          onRemove={(member) =>
            setPending({
              kind: 'remove-member',
              memberRef: member.member_ref,
              name: member.alias || member.hostname || '未命名成员',
            })
          }
        />
      ) : (
        <InvitesTab
          roomId={roomId}
          credentials={credentials}
          readOnly={readOnly}
          freshInvite={freshInvite}
          copied={copied}
          onCreated={(invite) => {
            setFreshInvite(invite)
            setCopied(false)
            setNotice('')
          }}
          onDismissInvite={() => {
            setFreshInvite(null)
            setCopied(false)
          }}
          onCopy={() => void copyInvite()}
          onReload={reloadCredentials}
          onError={setError}
          onRevoke={(credential, index) =>
            setPending({
              kind: 'revoke-invite',
              credentialRef: credential.credential_ref,
              label: `第 ${index + 1} 个邀请码`,
            })
          }
        />
      )}

      {editOpen && (
        <div
          className="modal-layer"
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !editBusy) setEditOpen(false)
          }}
        >
          <section
            className="modal-card form-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="edit-room-title"
          >
            <div className="modal-heading">
              <div>
                <p className="eyebrow">ROOM SETTINGS</p>
                <h2 id="edit-room-title">重命名房间</h2>
                <p>只修改展示名称，网络配置、成员和所有权都保持不变。</p>
              </div>
              <button
                className="icon-button"
                aria-label="关闭"
                disabled={editBusy}
                onClick={() => setEditOpen(false)}
              >
                <HearthIcon name="x" size={20} />
              </button>
            </div>
            <form className="modal-form" onSubmit={saveRoomName}>
              <label className="field">
                <span>房间名称</span>
                <input
                  type="text"
                  value={editName}
                  maxLength={40}
                  onChange={(event) => setEditName(event.target.value)}
                  autoFocus
                />
                <small>{editName.trim().length}/40 个字符</small>
              </label>
              <div className="config-note">
                <HearthIcon name="shield" size={19} />
                <div>
                  <strong>中心配置保持原样</strong>
                  <p>
                    管理台不提供手动对等入口或密钥编辑；模式、网段、入口与密钥继续由中心托管。
                  </p>
                </div>
              </div>
              {editError && (
                <div className="inline-alert danger" role="alert">
                  <HearthIcon name="alert" size={18} />
                  <span>{editError}</span>
                </div>
              )}
              <div className="modal-actions">
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={editBusy}
                  onClick={() => setEditOpen(false)}
                >
                  取消
                </button>
                <button
                  type="submit"
                  className="btn-primary"
                  disabled={editBusy || !editName.trim()}
                >
                  {editBusy ? '保存中…' : '保存名称'}
                </button>
              </div>
            </form>
          </section>
        </div>
      )}

      <ConfirmDialog
        open={pending !== null}
        tone={pending?.kind === 'delete-room' ? 'danger' : 'primary'}
        title={
          pending?.kind === 'delete-room'
            ? '删除这个房间？'
            : pending?.kind === 'remove-member'
              ? '把成员移出房间？'
              : '吊销这个邀请码？'
        }
        description={
          pending?.kind === 'delete-room'
            ? '房间删除后不可恢复，成员与共享实例会一并清理。该操作不会改变房间所有权规则。'
            : pending?.kind === 'remove-member'
              ? `「${pending.name}」将失去通过这个房间进行连接的能力，之后可以重新邀请。`
              : '使用该邀请码加入的新申请会失效；已经生效的成员不会因此被移除。'
        }
        confirmLabel={
          pending?.kind === 'delete-room'
            ? '确认删除'
            : pending?.kind === 'remove-member'
              ? '移出成员'
              : '吊销邀请码'
        }
        busy={busy}
        onCancel={() => setPending(null)}
        onConfirm={() => void handlePendingAction()}
      />
    </div>
  )
}

function MembersTab({
  roomId,
  members,
  availableCandidates,
  readOnly,
  onReload,
  onError,
  onNotice,
  onRemove,
}: {
  roomId: string
  members: Member[] | null
  availableCandidates: ServerRow[]
  readOnly: boolean
  onReload: () => Promise<void>
  onError: (message: string) => void
  onNotice: (message: string) => void
  onRemove: (member: Member) => void
}) {
  const [deviceRef, setDeviceRef] = useState('')
  const [adding, setAdding] = useState(false)
  const [editingRef, setEditingRef] = useState<string | null>(null)
  const [ipDraft, setIpDraft] = useState('')
  const [noteDraft, setNoteDraft] = useState('')
  const [savingIp, setSavingIp] = useState(false)

  useEffect(() => {
    if (deviceRef && !availableCandidates.some((item) => item.device_ref === deviceRef)) {
      setDeviceRef('')
    }
  }, [availableCandidates, deviceRef])

  async function addMember(event: FormEvent) {
    event.preventDefault()
    if (!deviceRef) return
    setAdding(true)
    onError('')
    try {
      await api.addMembers(roomId, [deviceRef])
      const added = availableCandidates.find((item) => item.device_ref === deviceRef)
      setDeviceRef('')
      onNotice(`已将「${added?.alias || added?.hostname || '设备'}」加入房间。`)
      await onReload()
    } catch (err) {
      onError(errorText(err, '添加成员失败'))
    } finally {
      setAdding(false)
    }
  }

  async function saveMember(member: Member) {
    const patch: { virtual_ipv4?: string; note?: string } = {}
    const nextIp = ipDraft.trim()
    const nextNote = noteDraft.trim()
    if (nextIp !== (member.virtual_ipv4 ?? '').trim()) patch.virtual_ipv4 = nextIp
    if (nextNote !== (member.note ?? '').trim()) patch.note = nextNote
    if (Object.keys(patch).length === 0) {
      setEditingRef(null)
      return
    }
    setSavingIp(true)
    onError('')
    try {
      await api.updateMember(roomId, member.member_ref, patch)
      setEditingRef(null)
      setIpDraft('')
      setNoteDraft('')
      onNotice('成员信息已更新。')
      await onReload()
    } catch (err) {
      onError(errorText(err, '更新成员信息失败'))
    } finally {
      setSavingIp(false)
    }
  }

  if (members === null) {
    return <div className="skeleton-card tall" />
  }

  return (
    <div className="page-stack compact-stack">
      {!readOnly && (
        <section className="paper-card add-member-card">
          <div className="card-heading">
            <div>
              <p className="eyebrow">ADD A DEVICE</p>
              <h2>把已登记设备加入房间</h2>
            </div>
            <span className="section-note">跨账号成员请使用邀请码</span>
          </div>
          {availableCandidates.length === 0 ? (
            <p className="quiet-copy">
              当前账号没有可添加的设备。请先让设备接入中心，或生成邀请码邀请其他人。
            </p>
          ) : (
            <form className="add-member-form" onSubmit={addMember}>
              <label className="field grow-field">
                <span>选择设备</span>
                <select value={deviceRef} onChange={(event) => setDeviceRef(event.target.value)}>
                  <option value="">选择一台已登记设备</option>
                  {availableCandidates.map((item) => (
                    <option key={item.device_ref} value={item.device_ref}>
                      {item.alias || item.hostname || '未命名设备'}
                      {item.os ? ` · ${item.os}` : ''}
                    </option>
                  ))}
                </select>
              </label>
              <button className="btn-primary" disabled={adding || !deviceRef}>
                <HearthIcon name="plus" size={17} />
                {adding ? '正在加入…' : '加入房间'}
              </button>
            </form>
          )}
        </section>
      )}

      {members.length === 0 ? (
        <div className="empty-state paper-card small-empty">
          <span className="empty-illustration">
            <HearthIcon name="users" size={30} />
          </span>
          <h2>房间暂无成员</h2>
          <p>添加同一账号下的设备，或生成邀请码让其他人加入。</p>
        </div>
      ) : (
        <div className="member-list">
          {members.map((member) => {
            const name = member.alias || member.hostname || '未命名成员'
            const address =
              member.virtual_ipv4 ?? member.allocated_ipv4 ?? member.runtime_virtual_ipv4
            const editing = editingRef === member.member_ref
            return (
              <article className="member-card paper-card" key={member.member_ref}>
                <div className="member-main">
                  <span className="member-avatar">{initials(name)}</span>
                  <div className="member-copy">
                    <div>
                      <h3>{name}</h3>
                      <span className={`status-pill ${member.online ? 'online' : 'offline'}`}>
                        <i />
                        {member.online ? '在线' : '离线'}
                      </span>
                      <span className="tag">
                        {member.temporary ? '邀请加入' : '常驻成员'}
                      </span>
                    </div>
                    <p className="member-detail-line">
                      <span>系统 {member.os || '—'}</span>
                      <span>版本 {formatClientVersion(member.version)}</span>
                      <span>最后在线 {formatLastSeen(member.last_seen_time)}</span>
                      {member.online && member.latency_ms != null && (
                        <span>{member.latency_ms.toFixed(1)} ms</span>
                      )}
                    </p>
                    {member.note && (
                      <p className="member-note-line">备注：{member.note}</p>
                    )}
                  </div>
                </div>

                <div className="member-metrics">
                  <div>
                    <span>虚拟地址</span>
                    <strong className="mono-value">
                      {address || '未分配'}
                      {address && (
                        <span className="tag">{member.virtual_ipv4 ? '固定' : '自动'}</span>
                      )}
                      {!readOnly && !editing && (
                        <button
                          className="text-link"
                          onClick={() => {
                            setEditingRef(member.member_ref)
                            setIpDraft(member.virtual_ipv4 ?? '')
                            setNoteDraft(member.note ?? '')
                            onError('')
                          }}
                        >
                          编辑
                        </button>
                      )}
                    </strong>
                  </div>
                  <div>
                    <span>收 / 发流量</span>
                    <strong className="mono-value">
                      {member.online
                        ? `${formatBytes(member.rx_bytes)} / ${formatBytes(member.tx_bytes)}`
                        : '—'}
                    </strong>
                  </div>
                  <div>
                    <span>加入方式</span>
                    <strong className="mono-value">
                      {member.temporary && member.credential_expiry_unix
                        ? `邀请至 ${formatUnix(member.credential_expiry_unix)}`
                        : member.temporary
                          ? '邀请加入'
                          : '账号设备'}
                    </strong>
                  </div>
                </div>

                {editing && (
                  <div className="member-edit-panel">
                    <div className="member-edit-fields">
                      <label>
                        <span>固定虚拟 IP</span>
                        <input
                          value={ipDraft}
                          onChange={(event) => setIpDraft(event.target.value)}
                          placeholder="留空恢复自动分配"
                          autoFocus
                        />
                      </label>
                      <label>
                        <span>成员备注</span>
                        <input
                          value={noteDraft}
                          onChange={(event) => setNoteDraft(event.target.value)}
                          placeholder="留空清除备注"
                          maxLength={60}
                        />
                      </label>
                    </div>
                    <p className="member-edit-hint">
                      当前地址 {address || '未分配'}。留空 IP 将恢复自动分配；修改后中心会校验网段与冲突。
                    </p>
                    <div className="member-edit-actions">
                      <button
                        className="btn-primary"
                        type="button"
                        disabled={savingIp}
                        onClick={() => void saveMember(member)}
                      >
                        {savingIp ? '保存中…' : '保存'}
                      </button>
                      <button
                        className="btn-quiet"
                        type="button"
                        disabled={savingIp}
                        onClick={() => setEditingRef(null)}
                      >
                        取消
                      </button>
                    </div>
                  </div>
                )}

                {!readOnly && (
                  <button className="btn-quiet danger" onClick={() => onRemove(member)}>
                    移出房间
                  </button>
                )}
              </article>
            )
          })}
        </div>
      )}
    </div>
  )
}

function InvitesTab({
  roomId,
  credentials,
  readOnly,
  freshInvite,
  copied,
  onCreated,
  onDismissInvite,
  onCopy,
  onReload,
  onError,
  onRevoke,
}: {
  roomId: string
  credentials: Credential[] | null
  readOnly: boolean
  freshInvite: GeneratedInvite | null
  copied: boolean
  onCreated: (invite: GeneratedInvite) => void
  onDismissInvite: () => void
  onCopy: () => void
  onReload: () => Promise<void>
  onError: (message: string) => void
  onRevoke: (credential: Credential, index: number) => void
}) {
  const [ttlDays, setTtlDays] = useState(30)
  const [reusable, setReusable] = useState(true)
  const [creating, setCreating] = useState(false)

  async function createInvite() {
    setCreating(true)
    onError('')
    try {
      const invite = await api.generateCredential(roomId, ttlDays * 86400, reusable)
      onCreated(invite)
      await onReload()
    } catch (err) {
      onError(errorText(err, '邀请码生成失败'))
    } finally {
      setCreating(false)
    }
  }

  if (credentials === null) {
    return <div className="skeleton-card tall" />
  }

  return (
    <div className="page-stack compact-stack">
      {!readOnly && (
        <section className="paper-card invite-generator">
          <div className="card-heading">
            <div>
              <p className="eyebrow">NEW INVITATION</p>
              <h2>生成邀请码</h2>
            </div>
            <span className="section-note">明文只在创建后出现一次</span>
          </div>
          <div className="invite-controls">
            <label className="field compact-field">
              <span>有效期</span>
              <select
                value={ttlDays}
                onChange={(event) => setTtlDays(Number(event.target.value))}
              >
                <option value={1}>1 天</option>
                <option value={7}>7 天</option>
                <option value={30}>30 天</option>
                <option value={90}>90 天</option>
                <option value={365}>365 天</option>
              </select>
            </label>
            <label className="switch-row">
              <input
                type="checkbox"
                checked={reusable}
                onChange={(event) => setReusable(event.target.checked)}
              />
              <span className="switch-track">
                <i />
              </span>
              <span>
                <strong>允许多次使用</strong>
                <small>关闭后生成一次性邀请码</small>
              </span>
            </label>
            <button className="btn-primary" disabled={creating} onClick={() => void createInvite()}>
              <HearthIcon name="key" size={18} />
              {creating ? '正在生成…' : '生成邀请码'}
            </button>
          </div>
        </section>
      )}

      {freshInvite && (
        <section className="invite-reveal" role="status">
          <div className="invite-reveal-head">
            <span className="reveal-icon">
              <HearthIcon name="key" size={21} />
            </span>
            <div>
              <p className="eyebrow">ONE-TIME REVEAL</p>
              <h2>邀请码已生成</h2>
              <p>请现在复制并交给受邀人。关闭这张卡片后，明文无法再次查看。</p>
            </div>
          </div>
          <div className="invite-code-row">
            <code>{freshInvite.invite_code}</code>
            <button className="btn-secondary btn-small" onClick={onCopy}>
              <HearthIcon name={copied ? 'check' : 'copy'} size={16} />
              {copied ? '已复制' : '复制邀请码'}
            </button>
          </div>
          <div className="invite-reveal-foot">
            <span>有效期至 {formatUnix(freshInvite.expiry_unix)}</span>
            <span>{freshInvite.reusable ? '可重复使用' : '仅可使用一次'}</span>
            <button className="text-link" onClick={onDismissInvite}>
              我已保存，关闭明文
            </button>
          </div>
        </section>
      )}

      {credentials.length === 0 ? (
        <div className="empty-state paper-card small-empty">
          <span className="empty-illustration">
            <HearthIcon name="key" size={30} />
          </span>
          <h2>暂无邀请码</h2>
          <p>
            {readOnly
              ? '这个房间当前没有可查看的邀请码。'
              : '生成一个带有效期的邀请码，让其他账号的设备安全加入。'}
          </p>
        </div>
      ) : (
        <div className="invite-list">
          {credentials.map((credential, index) => (
            <article className="invite-card paper-card" key={credential.credential_ref}>
              <span className="invite-number">{String(index + 1).padStart(2, '0')}</span>
              <div>
                <h3>邀请码 {String(index + 1).padStart(2, '0')}</h3>
                <p>
                  有效期至 {formatUnix(credential.expiry_unix)}
                  <span>·</span>
                  {credential.reusable ? '可重复使用' : '一次性'}
                  <span>·</span>
                  {credential.online_peers} 个在线连接
                </p>
              </div>
              {!readOnly && (
                <button
                  className="btn-quiet danger"
                  onClick={() => onRevoke(credential, index)}
                >
                  吊销
                </button>
              )}
            </article>
          ))}
        </div>
      )}
    </div>
  )
}
