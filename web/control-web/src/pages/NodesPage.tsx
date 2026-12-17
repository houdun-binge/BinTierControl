import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { api, type ServerNodeRow } from '../api'
import { ConfirmDialog } from '../components/ConfirmDialog'
import { HearthIcon } from '../components/HearthIcon'
import { errorText } from '../utils'

type NodeModal = { kind: 'create' } | { kind: 'edit'; node: ServerNodeRow } | null
type ConfirmState = { kind: 'delete-node'; node: ServerNodeRow } | null

export default function NodesPage() {
  const [nodes, setNodes] = useState<ServerNodeRow[] | null>(null)
  const [search, setSearch] = useState('')
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [confirm, setConfirm] = useState<ConfirmState>(null)
  const [busyKey, setBusyKey] = useState<string | null>(null)
  const [modal, setModal] = useState<NodeModal>(null)
  const [nodeName, setNodeName] = useState('')
  const [nodeEndpoint, setNodeEndpoint] = useState('')
  const [nodeEnabled, setNodeEnabled] = useState(true)
  const [modalBusy, setModalBusy] = useState(false)
  const modalRef = useRef<HTMLElement>(null)

  const loadNodes = useCallback(async () => {
    try {
      const result = await api.serverNodes()
      setNodes(result.nodes)
    } catch (err) {
      setError(errorText(err, 'EasyTier 服务器节点加载失败'))
    }
  }, [])

  useEffect(() => {
    void loadNodes()
  }, [loadNodes])

  useEffect(() => {
    if (!modal) return
    const previous = document.activeElement as HTMLElement | null
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !modalBusy) setModal(null)
    }
    window.addEventListener('keydown', onKeyDown)
    const timer = window.setTimeout(() => modalRef.current?.focus(), 0)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('keydown', onKeyDown)
      previous?.focus?.()
    }
  }, [modal, modalBusy])

  const visibleNodes = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    if (!keyword) return nodes ?? []
    return (nodes ?? []).filter((node) =>
      [node.name, node.endpoint, ...(node.groups ?? []).map((group) => group.name)]
        .join(' ')
        .toLowerCase()
        .includes(keyword),
    )
  }, [nodes, search])

  function openCreateNode() {
    setError('')
    setNodeName('')
    setNodeEndpoint('')
    setNodeEnabled(true)
    setModal({ kind: 'create' })
  }

  function openEditNode(node: ServerNodeRow) {
    setError('')
    setNodeName(node.name)
    setNodeEndpoint(node.endpoint)
    setNodeEnabled(node.enabled)
    setModal({ kind: 'edit', node })
  }

  async function submitNode(event: FormEvent) {
    event.preventDefault()
    if (!modal) return
    const name = nodeName.trim()
    const endpoint = nodeEndpoint.trim()
    if (!name) {
      setError('请填写 EasyTier 服务器节点名称')
      return
    }
    if (!endpoint) {
      setError('请填写 EasyTier 服务器节点接入端点')
      return
    }
    setModalBusy(true)
    setError('')
    try {
      if (modal.kind === 'create') {
        await api.createServerNode({ name, endpoint, enabled: nodeEnabled })
        setNotice(`EasyTier 服务器节点「${name}」已通过 2.7.1 验证并登记。`)
      } else {
        await api.updateServerNode(modal.node.node_id, {
          name,
          enabled: nodeEnabled,
          endpoint,
        })
        setNotice(`EasyTier 服务器节点「${name}」已通过 2.7.1 验证并更新。`)
      }
      setModal(null)
      await loadNodes()
    } catch (err) {
      setError(errorText(err, modal.kind === 'create' ? '登记节点失败' : '更新节点失败'))
    } finally {
      setModalBusy(false)
    }
  }

  async function toggleNode(node: ServerNodeRow) {
    setBusyKey(node.node_id)
    setError('')
    try {
      await api.updateServerNode(node.node_id, { enabled: !node.enabled })
      setNotice(
        node.enabled
          ? `已停用「${node.name}」，绑定房间将使用组内剩余节点。`
          : `已通过 EasyTier 2.7.1 验证并启用「${node.name}」，绑定房间将在下次配置同步时纳入该节点。`,
      )
      await loadNodes()
    } catch (err) {
      setError(errorText(err, '更新服务器节点失败'))
    } finally {
      setBusyKey(null)
    }
  }

  async function deleteNode() {
    if (!confirm) return
    const node = confirm.node
    setBusyKey(node.node_id)
    setError('')
    setNotice('')
    try {
      await api.deleteServerNode(node.node_id)
      setNotice(`EasyTier 服务器节点「${node.name}」已删除。`)
      await loadNodes()
    } catch (err) {
      setError(errorText(err, '删除服务器节点失败'))
    } finally {
      setBusyKey(null)
      setConfirm(null)
    }
  }

  return (
    <div className="page-stack">
      <header className="page-intro">
        <div>
          <p className="eyebrow">EASYTIER SERVERS</p>
          <h1>EasyTier 服务器节点</h1>
          <p className="page-sub">
            登记和管理中心托管的 EasyTier 2.7.1 服务器节点。登记、更换端点或重新启用前均须通过内核版本验证；节点只能通过服务器组参与组网。
          </p>
        </div>
        <div className="page-actions">
          <span className="soft-summary">
            {nodes?.filter((node) => node.enabled).length ?? 0} 已启用 / {nodes?.length ?? 0} 总数
          </span>
          <button className="btn-primary" onClick={openCreateNode}>
            <HearthIcon name="plus" size={17} />
            登记节点
          </button>
        </div>
      </header>

      <div className="filter-bar paper-card">
        <label className="search-field">
          <HearthIcon name="search" size={18} />
          <input
            type="search"
            placeholder="搜索节点名称、接入端点或所属服务器组"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </label>
      </div>

      {error && !modal && (
        <div className="inline-alert danger" role="alert">
          <HearthIcon name="alert" size={18} />
          <span>{error}</span>
        </div>
      )}
      {notice && (
        <div className="inline-alert success" role="status">
          <HearthIcon name="check" size={18} />
          <span>{notice}</span>
          <button className="text-link" onClick={() => setNotice('')}>关闭提示</button>
        </div>
      )}

      {nodes === null ? (
        <div className="server-node-grid">
          <div className="skeleton-card" />
          <div className="skeleton-card" />
        </div>
      ) : visibleNodes.length === 0 ? (
        <div className="empty-state paper-card">
          <span className="empty-illustration"><HearthIcon name="nodes" size={34} /></span>
          <h2>{search.trim() ? '未找到匹配的 EasyTier 服务器节点' : '暂无 EasyTier 服务器节点'}</h2>
          <p>
            {search.trim()
              ? '请调整检索关键词。'
              : '登记节点前须通过 EasyTier 2.7.1 内核版本验证；登记后将其加入服务器组即可供房间动态使用。'}
          </p>
        </div>
      ) : (
        <div className="server-node-grid">
          {visibleNodes.map((node) => (
            <article className={`server-node-card${node.enabled ? '' : ' is-off'}`} key={node.node_id}>
              <div className="server-node-top">
                <span className="server-node-glyph"><HearthIcon name="nodes" size={18} /></span>
                <div className="server-node-copy">
                  <strong>{node.name}</strong>
                  <small>
                    {node.verified && node.kernel_version
                      ? `EasyTier ${node.kernel_version} · `
                      : '内核待验证 · '}
                    {node.group_count > 0 ? `属于 ${node.group_count} 个服务器组` : '尚未加入服务器组'}
                  </small>
                </div>
                <span className={`tag ${node.enabled ? 'safe' : 'readonly'}`}>
                  {node.enabled ? '已启用' : node.verified ? '已停用' : '待验证'}
                </span>
              </div>
              <div className="server-node-endpoint">
                <span>接入端点</span>
                <code>{node.endpoint}</code>
              </div>
              <div className="chip-row">
                {(node.groups ?? []).length === 0 ? (
                  <span className="muted-copy">未分组节点不能参与组网</span>
                ) : (
                  (node.groups ?? []).map((group) => (
                    <span className="node-chip" key={group.group_id}><i />{group.name}</span>
                  ))
                )}
              </div>
              <div className="server-node-actions">
                <button className="text-link" type="button" onClick={() => openEditNode(node)}>编辑</button>
                <button
                  className="text-link"
                  type="button"
                  disabled={busyKey === node.node_id}
                  onClick={() => void toggleNode(node)}
                >
                  {node.enabled ? '停用' : '启用'}
                </button>
                <button
                  className="text-link danger"
                  type="button"
                  disabled={busyKey === node.node_id}
                  onClick={() => setConfirm({ kind: 'delete-node', node })}
                >
                  删除
                </button>
              </div>
            </article>
          ))}
        </div>
      )}

      {modal && (
        <div
          className="modal-layer"
          role="presentation"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !modalBusy) setModal(null)
          }}
        >
          <section
            ref={modalRef}
            className="modal-card form-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="server-node-modal-title"
            tabIndex={-1}
          >
            <div className="modal-heading">
              <div>
                <p className="eyebrow">EASYTIER SERVERS</p>
                <h2 id="server-node-modal-title">
                  {modal.kind === 'create' ? '登记 EasyTier 服务器节点' : `编辑 EasyTier 服务器节点「${modal.node.name}」`}
                </h2>
              </div>
              <button className="icon-button" aria-label="关闭" disabled={modalBusy} onClick={() => setModal(null)}>
                <HearthIcon name="x" size={20} />
              </button>
            </div>
            <form className="modal-form" onSubmit={submitNode}>
              <label className="field">
                <span>节点名称</span>
                <input
                  type="text"
                  value={nodeName}
                  maxLength={64}
                  onChange={(event) => setNodeName(event.target.value)}
                  placeholder="例如：华南一区"
                  autoFocus
                />
              </label>
              <label className="field">
                <span>EasyTier 接入端点</span>
                <input
                  type="text"
                  value={nodeEndpoint}
                  maxLength={512}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => setNodeEndpoint(event.target.value)}
                  placeholder="填写节点 tcp:// 或 udp:// 接入端点"
                />
                <small>
                  登记、更换端点或重新启用前，控制面将启动受控 EasyTier 2.7.1 探针连接目标节点并核对内核版本，仅 2.7.1 节点可以保存。接入端点仅管理员可见；客户端、日志、指标和审计不会返回该端点。
                </small>
              </label>
              <label className="check-row">
                <input type="checkbox" checked={nodeEnabled} onChange={(event) => setNodeEnabled(event.target.checked)} />
                <span>启用该 EasyTier 服务器节点</span>
              </label>
              {error && (
                <div className="inline-alert danger" role="alert">
                  <HearthIcon name="alert" size={18} />
                  <span>{error}</span>
                </div>
              )}
              <div className="modal-actions">
                <button type="button" className="btn-secondary" disabled={modalBusy} onClick={() => setModal(null)}>取消</button>
                <button type="submit" className="btn-primary" disabled={modalBusy}>
                  {modalBusy ? '正在验证并保存…' : modal.kind === 'create' ? '登记节点' : '保存修改'}
                </button>
              </div>
            </form>
          </section>
        </div>
      )}

      <ConfirmDialog
        open={confirm !== null}
        tone="danger"
        title={confirm ? `删除 EasyTier 服务器节点「${confirm.node.name}」？` : ''}
        description="节点会从所属服务器组中移除，绑定房间将使用剩余节点。仍有房间使用的组不能删除最后一个启用节点。"
        confirmLabel="删除节点"
        busy={busyKey !== null}
        onCancel={() => setConfirm(null)}
        onConfirm={() => void deleteNode()}
      />
    </div>
  )
}
