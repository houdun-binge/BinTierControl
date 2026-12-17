import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { api, type ServerGroupRow, type ServerNodeRow } from '../api'
import { ConfirmDialog } from '../components/ConfirmDialog'
import { HearthIcon } from '../components/HearthIcon'
import { errorText } from '../utils'

type ModalState =
  | { kind: 'create-group' }
  | { kind: 'edit-group'; group: ServerGroupRow }
  | { kind: 'edit-members'; group: ServerGroupRow }
  | null

interface ConfirmState {
  title: string
  description: string
  confirmLabel: string
  run: () => Promise<void>
}

export default function ServerGroupsPage() {
  const [nodes, setNodes] = useState<ServerNodeRow[] | null>(null)
  const [groups, setGroups] = useState<ServerGroupRow[] | null>(null)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [modal, setModal] = useState<ModalState>(null)
  const [busy, setBusy] = useState(false)
  const [confirm, setConfirm] = useState<ConfirmState | null>(null)
  const [confirmBusy, setConfirmBusy] = useState(false)

  const [groupName, setGroupName] = useState('')
  const [groupDescription, setGroupDescription] = useState('')
  const [selectedNodeIds, setSelectedNodeIds] = useState<string[]>([])
  const modalRef = useRef<HTMLElement>(null)

  const load = useCallback(async () => {
    try {
      const [nodeResult, groupResult] = await Promise.all([
        api.serverNodes(),
        api.serverGroups(),
      ])
      setNodes(nodeResult.nodes)
      setGroups(groupResult.groups)
    } catch (err) {
      setError(errorText(err, '服务器组加载失败'))
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  useEffect(() => {
    if (!modal) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !busy) setModal(null)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [modal, busy])

  useEffect(() => {
    if (!modal) return
    const previous = document.activeElement as HTMLElement | null
    const timer = window.setTimeout(() => {
      const container = modalRef.current
      if (container && !container.contains(document.activeElement)) {
        container.focus()
      }
    }, 0)
    return () => {
      window.clearTimeout(timer)
      previous?.focus?.()
    }
  }, [modal])

  function openCreateGroup() {
    setError('')
    setGroupName('')
    setGroupDescription('')
    setSelectedNodeIds([])
    setModal({ kind: 'create-group' })
  }

  function openEditGroup(group: ServerGroupRow) {
    setError('')
    setGroupName(group.name)
    setGroupDescription(group.description)
    setSelectedNodeIds(group.nodes.map((node) => node.node_id))
    setModal({ kind: 'edit-group', group })
  }

  function openEditMembers(group: ServerGroupRow) {
    setError('')
    setSelectedNodeIds(group.nodes.map((node) => node.node_id))
    setModal({ kind: 'edit-members', group })
  }

  function toggleSelected(nodeId: string) {
    setSelectedNodeIds((current) =>
      current.includes(nodeId)
        ? current.filter((id) => id !== nodeId)
        : [...current, nodeId],
    )
  }

  async function submitGroup(event: FormEvent) {
    event.preventDefault()
    if (!modal) return
    setBusy(true)
    setError('')
    try {
      if (modal.kind === 'edit-members') {
        const result = await api.setServerGroupNodes(
          modal.group.group_id,
          selectedNodeIds,
        )
        setNotice(
          `服务器组「${modal.group.name}」成员已更新` +
            (result.refreshed_rooms > 0
              ? `，已同步 ${result.refreshed_rooms} 个绑定房间的配置。`
              : '。'),
        )
      } else {
        const name = groupName.trim()
        if (!name) {
          setError('请填写服务器组名称')
          return
        }
        if (modal.kind === 'create-group') {
          await api.createServerGroup({
            name,
            description: groupDescription.trim(),
            node_ids: selectedNodeIds,
          })
          setNotice(`服务器组「${name}」已创建。`)
        } else {
          await api.updateServerGroup(modal.group.group_id, {
            name,
            description: groupDescription.trim(),
          })
          setNotice(`服务器组「${name}」已更新。`)
        }
      }
      setModal(null)
      await load()
    } catch (err) {
      setError(errorText(err, '保存服务器组失败'))
    } finally {
      setBusy(false)
    }
  }

  function askDeleteGroup(group: ServerGroupRow) {
    setConfirm({
      title: `删除服务器组「${group.name}」？`,
      description:
        group.bound_room_count > 0
          ? `该服务器组仍被 ${group.bound_room_count} 个房间动态绑定，请先删除这些房间或解除绑定后再删除。`
          : '删除后客户端将不能再选择该服务器组创建房间。',
      confirmLabel: '删除服务器组',
      run: async () => {
        await api.deleteServerGroup(group.group_id)
        setNotice(`服务器组「${group.name}」已删除。`)
      },
    })
  }

  async function runConfirm() {
    if (!confirm) return
    setConfirmBusy(true)
    setError('')
    try {
      await confirm.run()
      setConfirm(null)
      await load()
    } catch (err) {
      setError(errorText(err, '操作失败'))
      setConfirm(null)
    } finally {
      setConfirmBusy(false)
    }
  }

  const modalTitle =
    modal?.kind === 'create-group'
      ? '新建服务器组'
      : modal?.kind === 'edit-group'
        ? `编辑服务器组「${modal.group.name}」`
        : modal?.kind === 'edit-members'
          ? `管理「${modal.group.name}」成员`
          : ''

  return (
    <div className="page-stack">
      <header className="page-intro">
        <div>
          <p className="eyebrow">EASYTIER INFRASTRUCTURE</p>
          <h1>服务器组</h1>
          <p className="page-sub">
            服务器节点是中心托管的 EasyTier 服务器，只能通过服务器组参与组网而不能单独使用；客户端创建房间时必须选择服务器组，房间会动态跟随组内全部可用节点。
          </p>
        </div>
        <div className="page-actions">
          <button className="btn-primary" onClick={openCreateGroup}>
            <HearthIcon name="plus" size={17} />
            新建服务器组
          </button>
        </div>
      </header>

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

      <section className="server-section">
        <div className="section-head">
          <div>
            <p className="eyebrow">DYNAMIC GROUPS</p>
            <h2>服务器组</h2>
            <p className="page-sub">
              成员或启停变化会立即刷新所有绑定房间的组网配置；客户端只能看到组名与启用节点数量。
            </p>
          </div>
        </div>
        {groups === null ? (
          <div className="server-group-grid">
            <div className="skeleton-card" />
            <div className="skeleton-card" />
          </div>
        ) : groups.length === 0 ? (
          <div className="empty-state paper-card">
            <span className="empty-illustration">
              <HearthIcon name="serverGroups" size={32} />
            </span>
            <h2>暂无服务器组</h2>
            <p>请先在「节点」页登记 EasyTier 服务器节点，再把它们组合成一个可供客户端选择的服务器组。</p>
          </div>
        ) : (
          <div className="server-group-grid">
            {groups.map((group) => (
              <article className="server-group-card paper-card" key={group.group_id}>
                <div className="server-group-head">
                  <div>
                    <h3>{group.name}</h3>
                    <p>{group.description || '未填写说明'}</p>
                  </div>
                  <span
                    className={`tag ${group.enabled_node_count > 0 ? 'safe' : 'readonly'}`}
                  >
                    {group.enabled_node_count} / {group.node_count} 节点可用
                  </span>
                </div>
                <div className="chip-row">
                  {group.nodes.length === 0 ? (
                    <span className="muted-copy">暂未加入节点</span>
                  ) : (
                    group.nodes.map((node) => (
                      <span
                        className={`node-chip${node.enabled ? '' : ' is-off'}`}
                        key={node.node_id}
                      >
                        <i />
                        {node.name}
                      </span>
                    ))
                  )}
                </div>
                <div className="server-group-foot">
                  <span>{group.bound_room_count} 个绑定房间</span>
                  <div className="server-group-actions">
                    <button
                      className="text-link"
                      type="button"
                      onClick={() => openEditMembers(group)}
                    >
                      管理成员
                    </button>
                    <button
                      className="text-link"
                      type="button"
                      onClick={() => openEditGroup(group)}
                    >
                      编辑
                    </button>
                    <button
                      className="text-link danger"
                      type="button"
                      onClick={() => askDeleteGroup(group)}
                    >
                      删除
                    </button>
                  </div>
                </div>
              </article>
            ))}
          </div>
        )}
      </section>

      {modal && (
        <div
          className="modal-layer"
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !busy) setModal(null)
          }}
        >
          <section
            ref={modalRef}
            className="modal-card form-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="server-group-modal-title"
            tabIndex={-1}
          >
            <div className="modal-heading">
              <div>
                <p className="eyebrow">SERVER GROUPS</p>
                <h2 id="server-group-modal-title">{modalTitle}</h2>
              </div>
              <button
                className="icon-button"
                aria-label="关闭"
                disabled={busy}
                onClick={() => setModal(null)}
              >
                <HearthIcon name="x" size={20} />
              </button>
            </div>

            <form className="modal-form" onSubmit={submitGroup}>
                {modal.kind !== 'edit-members' && (
                  <>
                    <label className="field">
                      <span>服务器组名称</span>
                      <input
                        type="text"
                        value={groupName}
                        maxLength={64}
                        onChange={(event) => setGroupName(event.target.value)}
                        placeholder="例如：华南节点"
                        autoFocus
                      />
                    </label>
                    <label className="field">
                      <span>说明（可选）</span>
                      <input
                        type="text"
                        value={groupDescription}
                        maxLength={200}
                        onChange={(event) => setGroupDescription(event.target.value)}
                        placeholder="这个服务器组的用途或覆盖区域"
                      />
                    </label>
                  </>
                )}
                <div className="field">
                  <span>包含的 EasyTier 服务器节点</span>
                  {nodes && nodes.length > 0 ? (
                    <div className="check-list">
                      {nodes.map((node, index) => (
                        <label className="check-row" key={node.node_id}>
                          <input
                            type="checkbox"
                            checked={selectedNodeIds.includes(node.node_id)}
                            onChange={() => toggleSelected(node.node_id)}
                            autoFocus={modal.kind === 'edit-members' && index === 0}
                          />
                          <span>
                            {node.name}
                            {!node.enabled && <em>（已停用）</em>}
                          </span>
                        </label>
                      ))}
                    </div>
                  ) : (
                    <p className="muted-copy">暂无可选的 EasyTier 服务器节点。</p>
                  )}
                  <small>
                    节点只能通过服务器组参与组网；房间会使用组内所有已启用的节点，已绑定房间的组至少保留一个启用节点。
                  </small>
                </div>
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
                    disabled={busy}
                    onClick={() => setModal(null)}
                  >
                    取消
                  </button>
                  <button
                    type="submit"
                    className="btn-primary"
                    disabled={
                      busy ||
                      (modal.kind !== 'edit-members' && !groupName.trim())
                    }
                  >
                    {busy ? '正在保存…' : '保存'}
                  </button>
                </div>
            </form>
          </section>
        </div>
      )}

      <ConfirmDialog
        open={confirm !== null}
        title={confirm?.title ?? ''}
        description={confirm?.description ?? ''}
        confirmLabel={confirm?.confirmLabel ?? '确认'}
        tone="danger"
        busy={confirmBusy}
        onCancel={() => {
          if (!confirmBusy) setConfirm(null)
        }}
        onConfirm={() => void runConfirm()}
      />
    </div>
  )
}
