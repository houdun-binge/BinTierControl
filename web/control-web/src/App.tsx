import { useCallback, useEffect, useState } from 'react'
import { api, ApiError, getToken, setToken, type Me } from './api'
import { BrandMark, HearthIcon, type IconName } from './components/HearthIcon'
import AuditPage from './pages/AuditPage'
import GlobalPolicyPage from './pages/GlobalPolicyPage'
import LoginView from './pages/LoginView'
import NodesPage from './pages/NodesPage'
import OnlineMembersPage from './pages/OnlineMembersPage'
import OverviewPage from './pages/OverviewPage'
import RoomsPage from './pages/RoomsPage'
import ServerGroupsPage from './pages/ServerGroupsPage'
import UsersPage from './UsersPage'
import { initials } from './utils'

export type Page =
  | 'overview'
  | 'global'
  | 'nodes'
  | 'online-members'
  | 'server-groups'
  | 'rooms'
  | 'users'
  | 'audit'
type Theme = 'light' | 'dark'

interface RouteState {
  page: Page
  roomId: string | null
}

const THEME_KEY = 'bintier-console-theme'

function parseRoute(): RouteState {
  const raw = window.location.hash.replace(/^#\/?/, '')
  const [pagePart, ...rest] = raw.split('/')
  const roomId = rest.length > 0 ? decodeURIComponent(rest.join('/')) : null
  if (
    pagePart === 'global' ||
    pagePart === 'nodes' ||
    pagePart === 'online-members' ||
    pagePart === 'server-groups' ||
    pagePart === 'users' ||
    pagePart === 'audit'
  ) {
    return { page: pagePart, roomId: null }
  }
  if (pagePart === 'rooms') return { page: 'rooms', roomId }
  return { page: 'overview', roomId: null }
}

function initialTheme(): Theme {
  const saved = localStorage.getItem(THEME_KEY)
  if (saved === 'light' || saved === 'dark') return saved
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
}

function navigate(page: Page, roomId?: string) {
  const suffix = page === 'rooms' && roomId ? `/${encodeURIComponent(roomId)}` : ''
  window.location.hash = `#/${page}${suffix}`
}

export default function App() {
  const [authState, setAuthState] = useState<'checking' | 'ready' | 'guest'>(
    getToken() ? 'checking' : 'guest',
  )
  const [me, setMe] = useState<Me | null>(null)
  const [route, setRoute] = useState<RouteState>(parseRoute)
  const [theme, setTheme] = useState<Theme>(initialTheme)

  useEffect(() => {
    document.documentElement.dataset.theme = theme
    localStorage.setItem(THEME_KEY, theme)
  }, [theme])

  useEffect(() => {
    if (!window.location.hash) {
      window.history.replaceState(null, '', '#/overview')
      setRoute({ page: 'overview', roomId: null })
    }
    const onHashChange = () => setRoute(parseRoute())
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  useEffect(() => {
    if (authState !== 'checking') return
    api
      .me()
      .then((profile) => {
        setMe(profile)
        setAuthState('ready')
      })
      .catch((error) => {
        if (error instanceof ApiError && error.status === 401) setToken(null)
        setAuthState('guest')
      })
  }, [authState])

  useEffect(() => {
    const onUnauthorized = () => {
      setToken(null)
      setMe(null)
      setAuthState('guest')
    }
    window.addEventListener('bintier-unauthorized', onUnauthorized)
    return () => window.removeEventListener('bintier-unauthorized', onUnauthorized)
  }, [])

  useEffect(() => {
    if (
      me &&
      !me.is_admin &&
      (route.page === 'nodes' ||
        route.page === 'users' ||
        route.page === 'audit' ||
        route.page === 'global' ||
        route.page === 'server-groups')
    ) {
      navigate('overview')
    }
  }, [me, route.page])

  const logout = useCallback(async () => {
    await api.logout().catch(() => {})
    setToken(null)
    setMe(null)
    setAuthState('guest')
    navigate('overview')
  }, [])

  if (authState === 'checking') {
    return (
      <div className="boot-screen">
        <BrandMark size={54} />
        <span>正在加载中心状态…</span>
      </div>
    )
  }

  if (authState === 'guest' || !me) {
    return (
      <LoginView
        onLogin={(profile) => {
          setMe(profile)
          setAuthState('ready')
          setRoute(parseRoute())
        }}
      />
    )
  }

  const navItems: { page: Page; label: string; icon: IconName; admin?: boolean }[] = [
    { page: 'overview', label: '总览', icon: 'overview' },
    { page: 'global', label: '全局', icon: 'global', admin: true },
    { page: 'nodes', label: '节点', icon: 'nodes', admin: true },
    { page: 'server-groups', label: '服务器组', icon: 'serverGroups', admin: true },
    { page: 'rooms', label: '房间', icon: 'rooms' },
    { page: 'users', label: '用户', icon: 'users', admin: true },
    { page: 'audit', label: '审计', icon: 'audit', admin: true },
  ]
  const visibleNav = navItems.filter((item) => !item.admin || me.is_admin)
  const currentPageLabel =
    route.page === 'rooms' && route.roomId
      ? '房间详情'
      : (visibleNav.find((item) => item.page === route.page)?.label ?? '总览')

  return (
    <div className="console-app">
      <div className="console-ambient" aria-hidden="true">
        <i className="ambient-one" />
        <i className="ambient-two" />
        <i className="ambient-three" />
      </div>
      <div className="console-grain" aria-hidden="true" />

      <aside className="console-sidebar">
        <button className="console-brand" onClick={() => navigate('overview')}>
          <BrandMark size={40} />
          <span>
            <strong>BinTierControl</strong>
            <small>管理中心</small>
          </span>
        </button>

        <div className="console-nav-label">中心管理</div>
        <nav className="console-nav" aria-label="管理中心主导航">
          {visibleNav.map((item) => {
            const active = route.page === item.page
            return (
              <button
                key={item.page}
                className={active ? 'active' : ''}
                aria-current={active ? 'page' : undefined}
                title={item.label}
                onClick={() => navigate(item.page)}
              >
                <HearthIcon name={item.icon} size={21} />
                <span>{item.label}</span>
              </button>
            )
          })}
        </nav>

        <div className="console-sidebar-spacer" />
        <div className="console-sidebar-note">
          <span className="console-sidebar-note-icon">
            <HearthIcon name="shield" size={19} />
          </span>
          <div>
            <strong>中心统一托管</strong>
            <p>服务器配置仅使用中心下发内容，敏感网络信息不会在界面中展示。</p>
          </div>
        </div>
      </aside>

      <div className="console-workspace">
        <header className="console-header">
          <div className="console-page-meta">
            <span>管理中心</span>
            <strong>{currentPageLabel}</strong>
          </div>

          <div className="console-tools">
            <span className="console-trust-pill">
              <HearthIcon name="shield" size={16} />
              中心统一托管
            </span>
            <button
              className="icon-button"
              aria-label={theme === 'dark' ? '切换到浅色主题' : '切换到深色主题'}
              title={theme === 'dark' ? '浅色主题' : '深色主题'}
              onClick={() => setTheme((current) => (current === 'dark' ? 'light' : 'dark'))}
            >
              <HearthIcon name={theme === 'dark' ? 'sun' : 'moon'} size={20} />
            </button>
            <div className="account-pill">
              <span className="avatar-soft">{initials(me.username)}</span>
              <span>
                <strong>{me.username}</strong>
                <small>{me.is_admin ? '中心管理员' : '普通成员'}</small>
              </span>
            </div>
            <button
              className="icon-button logout-button"
              aria-label="退出登录"
              title="退出登录"
              onClick={() => void logout()}
            >
              <HearthIcon name="logout" size={20} />
            </button>
          </div>
        </header>

        <main className="console-main">
          {route.page === 'overview' && (
            <OverviewPage
              me={me}
              onNavigate={(page, roomId) => navigate(page, roomId)}
            />
          )}
          {route.page === 'global' && me.is_admin && <GlobalPolicyPage />}
          {route.page === 'nodes' && me.is_admin && <NodesPage />}
          {route.page === 'online-members' && (
            <OnlineMembersPage onBack={() => navigate('overview')} />
          )}
          {route.page === 'server-groups' && me.is_admin && <ServerGroupsPage />}
          {route.page === 'rooms' && (
            <RoomsPage
              me={me}
              selectedRoomId={route.roomId}
              onSelectRoom={(roomId) => navigate('rooms', roomId ?? undefined)}
            />
          )}
          {route.page === 'users' && me.is_admin && <UsersPage me={me} />}
          {route.page === 'audit' && me.is_admin && <AuditPage />}
        </main>

        <footer className="console-footer">
          <span>
            <HearthIcon name="shield" size={15} />
            中心统一托管配置 · 页面不展示网络地址、密钥、设备标识或令牌
          </span>
          <span>中心管理控制台</span>
        </footer>
      </div>
    </div>
  )
}
