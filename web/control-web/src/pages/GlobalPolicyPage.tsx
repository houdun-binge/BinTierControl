import { useCallback, useEffect, useState, type FormEvent } from 'react'
import {
  api,
  type GlobalNetworkingMode,
  type NetworkPolicyRow,
} from '../api'
import { HearthIcon } from '../components/HearthIcon'
import { errorText } from '../utils'

export default function GlobalPolicyPage() {
  const [policy, setPolicy] = useState<NetworkPolicyRow | null>(null)
  const [draft, setDraft] = useState<GlobalNetworkingMode>('p2p_first')
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')

  const load = useCallback(async () => {
    setLoading(true)
    setError('')
    try {
      const result = await api.networkPolicy()
      setPolicy(result.policy)
      setDraft(result.policy.mode)
    } catch (err) {
      setError(errorText(err, '全局组网策略加载失败'))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  async function save(event: FormEvent) {
    event.preventDefault()
    if (!policy || draft === policy.mode || saving) return
    setSaving(true)
    setError('')
    setNotice('')
    try {
      const result = await api.updateNetworkPolicy(draft)
      setPolicy(result.policy)
      setDraft(result.policy.mode)
      setNotice(
        result.refreshed_rooms > 0
          ? `全局模式已保存，并完成 ${result.refreshed_rooms} 个房间的策略对账。`
          : '全局模式已保存，当前没有需要刷新的房间。',
      )
    } catch (err) {
      setError(errorText(err, '全局组网策略保存失败'))
    } finally {
      setSaving(false)
    }
  }

  const relayAvailable = policy?.relay_required_available === true
  const changed = policy !== null && draft !== policy.mode
  const blockedReason = !relayAvailable
    ? policy?.relay_required_reason || '当前部署未满足强制中继的运行条件。'
    : ''

  return (
    <div className="page-stack global-policy-page">
      <header className="page-intro">
        <div>
          <p className="eyebrow">GLOBAL NETWORKING POLICY</p>
          <h1>全局</h1>
          <p className="page-sub">
            统一设置所有房间的组网连接模式。保存后由中心重新对账已有房间，新策略将用于后续配置同步与重连。
          </p>
        </div>
        <div className="page-actions">
          <button
            className="btn-secondary"
            type="button"
            disabled={loading || saving}
            onClick={() => void load()}
          >
            <HearthIcon name="refresh" size={17} />
            刷新状态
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
          <button className="text-link" type="button" onClick={() => setNotice('')}>
            关闭提示
          </button>
        </div>
      )}

      {loading && !policy ? (
        <div className="global-policy-layout">
          <div className="skeleton-card" />
          <div className="skeleton-card" />
        </div>
      ) : policy ? (
        <>
          <section className="global-policy-summary" aria-label="全局策略状态">
            <article className="global-summary-card paper-card">
              <span className="mini-symbol blue">
                <HearthIcon name="global" size={19} />
              </span>
              <div>
                <span>当前模式</span>
                <strong>{policy.mode === 'relay_required' ? '强制中继' : 'P2P 优先'}</strong>
              </div>
            </article>
            <article className="global-summary-card paper-card">
              <span className={`mini-symbol ${policy.gateway_enabled ? 'blue' : 'neutral'}`}>
                <HearthIcon name="shield" size={19} />
              </span>
              <div>
                <span>受管中继网关</span>
                <strong>{policy.gateway_enabled ? '已启用' : '未启用'}</strong>
              </div>
            </article>
            <article className="global-summary-card paper-card">
              <span className="mini-symbol blue">
                <HearthIcon name="rooms" size={19} />
              </span>
              <div>
                <span>已绑定服务器组房间</span>
                <strong>{policy.bound_room_count}</strong>
              </div>
            </article>
            <article className="global-summary-card paper-card">
              <span className={`mini-symbol ${policy.unbound_room_count > 0 ? 'warning' : 'neutral'}`}>
                <HearthIcon name="activity" size={19} />
              </span>
              <div>
                <span>未绑定服务器组房间</span>
                <strong>{policy.unbound_room_count}</strong>
              </div>
            </article>
          </section>

          <form className="paper-card global-policy-form" onSubmit={(event) => void save(event)}>
            <div className="card-heading">
              <div>
                <p className="eyebrow">CONNECTION MODE</p>
                <h2>全局组网连接模式</h2>
                <p>
                  该设置应用于中心内全部房间。房间等级中的速率与流量权益仍独立生效，不会因切换模式被移除。
                </p>
              </div>
            </div>

            <div className="global-mode-options" role="radiogroup" aria-label="全局组网连接模式">
              <label
                className={`global-mode-card${draft === 'p2p_first' ? ' is-selected' : ''}`}
              >
                <input
                  type="radio"
                  name="global-networking-mode"
                  value="p2p_first"
                  checked={draft === 'p2p_first'}
                  onChange={() => setDraft('p2p_first')}
                />
                <span className="global-mode-mark" aria-hidden="true">
                  <i />
                </span>
                <span className="global-mode-copy">
                  <span className="global-mode-title">
                    <strong>P2P 优先</strong>
                    <em>默认</em>
                  </span>
                  <span>
                    未配置附加速率或流量额度的房间优先建立点对点直连，降低转发延迟。
                  </span>
                  <small>
                    已配置等级速率或流量额度的房间仍强制经过受管中继，确保计量策略不被切换绕过。
                  </small>
                </span>
              </label>

              <label
                className={`global-mode-card${draft === 'relay_required' ? ' is-selected' : ''}${
                  !relayAvailable && policy.mode !== 'relay_required' ? ' is-disabled' : ''
                }`}
              >
                <input
                  type="radio"
                  name="global-networking-mode"
                  value="relay_required"
                  checked={draft === 'relay_required'}
                  disabled={!relayAvailable && policy.mode !== 'relay_required'}
                  onChange={() => setDraft('relay_required')}
                />
                <span className="global-mode-mark" aria-hidden="true">
                  <i />
                </span>
                <span className="global-mode-copy">
                  <span className="global-mode-title">
                    <strong>强制中继</strong>
                    <em>受管路径</em>
                  </span>
                  <span>
                    所有已绑定服务器组的房间均关闭 P2P，并统一经过受管中继网关转发。
                  </span>
                  <small>
                    强制中继只调整组网路径，不等于放开或绕过等级速率、流量额度策略。
                  </small>
                </span>
              </label>
            </div>

            {!relayAvailable && (
              <div className="global-policy-blocked" role="note">
                <HearthIcon name="shield" size={18} />
                <div>
                  <strong>当前不能切换到强制中继</strong>
                  <p>{blockedReason}</p>
                </div>
              </div>
            )}

            <div className="global-policy-facts">
              <div>
                <span>已受额度策略保护房间</span>
                <strong>{policy.quota_protected_room_count}</strong>
                <small>无论全局模式如何切换，均保留受管中继约束。</small>
              </div>
              <div>
                <span>强制中继能力</span>
                <strong>{relayAvailable ? '可用' : '不可用'}</strong>
                <small>需启用网关，且所有服务器组与已有房间均满足受管中继条件。</small>
              </div>
              <div>
                <span>流量额度能力</span>
                <strong>{policy.traffic_limits_available ? '已验证' : '未开放'}</strong>
                <small>影响等级速率与周期流量额度的强制计量能力。</small>
              </div>
            </div>

            <div className="global-policy-actions">
              <button
                className="btn-secondary"
                type="button"
                disabled={saving || !changed}
                onClick={() => setDraft(policy.mode)}
              >
                重置选择
              </button>
              <button className="btn-primary" type="submit" disabled={saving || !changed}>
                <HearthIcon name="check" size={17} />
                {saving ? '正在应用…' : '应用全局模式'}
              </button>
            </div>
          </form>
        </>
      ) : null}
    </div>
  )
}
