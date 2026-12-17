import { useState, type FormEvent } from 'react'
import { api, ApiError, setToken, type Me } from '../api'
import { BrandMark, HearthIcon } from '../components/HearthIcon'

export default function LoginView({ onLogin }: { onLogin: (me: Me) => void }) {
  const [mode, setMode] = useState<'login' | 'register'>('login')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  const registerMismatch = mode === 'register' && confirm.length > 0 && password !== confirm
  const passwordInvalid =
    mode === 'register' && password.length > 0 && (password.length < 6 || password.length > 128)
  const canSubmit =
    !busy &&
    username.trim().length > 0 &&
    password.length > 0 &&
    (mode === 'login' || (password === confirm && !passwordInvalid))

  function switchMode(next: 'login' | 'register') {
    setMode(next)
    setError('')
    setConfirm('')
  }

  async function submit(event: FormEvent) {
    event.preventDefault()
    if (!canSubmit) return
    setBusy(true)
    setError('')
    try {
      const result =
        mode === 'login'
          ? await api.login(username.trim(), password)
          : await api.register(username.trim(), password)
      setToken(result.token)
      onLogin({
        user_id: result.user_id,
        username: result.username,
        is_admin: result.is_admin,
      })
    } catch (err) {
      setError(err instanceof ApiError ? err.message : '操作失败，请稍后重试')
    } finally {
      setBusy(false)
    }
  }

  return (
    <main className="login-screen">
      <div className="login-ambient ambient-one" />
      <div className="login-ambient ambient-two" />
      <section className="login-story">
        <div className="login-brand">
          <BrandMark size={46} />
          <div>
            <strong>BinTierControl</strong>
            <span>管理中心</span>
          </div>
        </div>

        <div className="login-story-copy">
          <p className="eyebrow light">CONTROL CONSOLE</p>
          <h1>中心化组网，统一配置与运维。</h1>
          <p>
            集中管理 EasyTier 服务器节点、房间、用户与会话。连接配置仅由中心下发，敏感网络信息不在界面展示。
          </p>
        </div>

        <div className="login-constellation" aria-hidden="true">
          <svg viewBox="0 0 560 310" fill="none">
            <path
              d="M84 182c80-105 162-106 234-20 64 76 127 92 194 24"
              stroke="rgba(228,237,252,.24)"
              strokeWidth="1.5"
              strokeDasharray="5 8"
            />
            <path
              d="M130 225c80-23 135-77 166-161 34 80 89 132 157 156"
              stroke="rgba(228,237,252,.16)"
              strokeWidth="1.5"
            />
            <circle cx="89" cy="178" r="21" fill="#D29A78" />
            <circle cx="89" cy="178" r="7" fill="#F4F7FF" />
            <circle cx="319" cy="64" r="15" fill="#91AFE0" />
            <circle cx="453" cy="186" r="18" fill="#7F9BC7" />
            <circle cx="299" cy="230" r="25" fill="rgba(228,237,252,.13)" />
            <circle cx="299" cy="230" r="10" fill="#F4F7FF" />
            <rect x="228" y="124" width="146" height="58" rx="29" fill="rgba(228,237,252,.1)" />
            <rect x="255" y="144" width="92" height="18" rx="9" fill="rgba(228,237,252,.18)" />
          </svg>
        </div>

        <div className="login-trust-row">
          <span>
            <HearthIcon name="shield" size={18} />
            中心统一配置
          </span>
          <span>
            <HearthIcon name="lock" size={18} />
            会话安全隔离
          </span>
          <span>
            <HearthIcon name="activity" size={18} />
            运行状态清晰
          </span>
        </div>
      </section>

      <section className="login-panel">
        <div className="login-card paper-card">
          <div className="login-card-head">
            <p className="eyebrow">{mode === 'login' ? 'ADMINISTRATOR SIGN IN' : 'ACCOUNT REGISTRATION'}</p>
            <h2>{mode === 'login' ? '登录管理中心' : '创建中心账号'}</h2>
            <p>
              {mode === 'login'
                ? '使用中心账号登录，管理节点、服务器组、房间与用户权限。'
                : '新账号默认归入普通等级，等级与时限由管理员在管理中心调整。'}
            </p>
          </div>

          <div className="segmented" role="tablist" aria-label="账号方式">
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'login'}
              className={mode === 'login' ? 'active' : ''}
              onClick={() => switchMode('login')}
            >
              登录
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'register'}
              className={mode === 'register' ? 'active' : ''}
              onClick={() => switchMode('register')}
            >
              注册
            </button>
          </div>

          <form className="login-form" onSubmit={submit}>
            <label className="field">
              <span>用户名</span>
              <input
                type="text"
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                placeholder="输入中心账号"
                autoComplete="username"
                autoFocus
              />
            </label>
            <label className="field">
              <span>口令</span>
              <input
                type="password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                placeholder={mode === 'register' ? '至少 6 位' : '输入账号口令'}
                autoComplete={mode === 'login' ? 'current-password' : 'new-password'}
              />
              {passwordInvalid && <small className="field-error">口令长度需为 6–128 位</small>}
            </label>
            {mode === 'register' && (
              <label className="field">
                <span>确认口令</span>
                <input
                  type="password"
                  value={confirm}
                  onChange={(event) => setConfirm(event.target.value)}
                  placeholder="再次输入口令"
                  autoComplete="new-password"
                />
                {registerMismatch && <small className="field-error">两次输入的口令不一致</small>}
              </label>
            )}

            {error && (
              <div className="inline-alert danger" role="alert">
                <HearthIcon name="alert" size={18} />
                <span>{error}</span>
              </div>
            )}

            <button className="btn-primary btn-wide" type="submit" disabled={!canSubmit}>
              {busy ? '正在验证…' : mode === 'login' ? '进入管理中心' : '创建并进入'}
              {!busy && <HearthIcon name="arrow" size={18} />}
            </button>
          </form>

          <div className="login-footnote">
            <HearthIcon name="shield" size={16} />
            <span>身份验证与网络配置均由中心统一提供。页面不展示服务器地址、网络密钥、设备标识或令牌。</span>
          </div>
        </div>
      </section>
    </main>
  )
}
