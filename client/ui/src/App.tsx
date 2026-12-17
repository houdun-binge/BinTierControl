import { useCallback, useEffect, useRef, useState } from 'react';

import {
  api,
  asIpcError,
  checkForUpdate,
  errorCode,
  errorText,
  getBridge,
  updaterEnabled,
} from './api';
import { DiagnosticsModal } from './components/DiagnosticsModal';
import { CommandPalette } from './components/CommandPalette';
import { FaultHumanCard } from './components/FaultHumanCard';
import { BrandMark, HearthIcon } from './components/HearthIcon';
import type { HearthIconName } from './components/HearthIcon';
import { LoginModal } from './components/LoginModal';
import { useNotifications } from './hooks/useNotifications';
import { useTheme } from './theme';
import type { ThemePref } from './theme';
import type { CenterState, IpcError, NotificationItem, SystemView } from './types';
import { CenterView } from './views/CenterView';
import { DevicesView } from './views/DevicesView';
import { FriendsView } from './views/FriendsView';
import { HomeView } from './views/HomeView';
import { KernelCenterView } from './views/KernelCenterView';
import { NotificationsView } from './views/NotificationsView';
import { ProfileView } from './views/ProfileView';
import { SettingsView } from './views/SettingsView';

type View =
  | 'home'
  | 'center'
  | 'friends'
  | 'devices'
  | 'notifications'
  | 'kernels'
  | 'profile'
  | 'settings';
type MainView = Exclude<View, 'notifications' | 'kernels' | 'profile'>;

const MAIN_NAV_ITEMS: {
  key: MainView;
  label: string;
  icon: HearthIconName;
}[] = [
  { key: 'home', label: '概览', icon: 'overview' },
  { key: 'center', label: '房间', icon: 'rooms' },
  { key: 'friends', label: '联系人', icon: 'friends' },
  { key: 'devices', label: '设备', icon: 'device' },
  { key: 'settings', label: '设置', icon: 'settings' },
];

const VIEW_LABEL: Record<View, string> = {
  home: '概览',
  center: '房间',
  friends: '联系人',
  devices: '设备',
  notifications: '通知',
  kernels: '运行组件',
  profile: '个人资料',
  settings: '设置',
};

const THEME_LABEL: Record<ThemePref, string> = {
  system: '跟随系统',
  light: '浅色',
  dark: '深色',
};

interface NavTarget {
  page: View;
  id: string | null;
}

interface Banner {
  kind: 'error' | 'info' | 'update';
  text: string;
  error?: IpcError;
  action?: { label: string; run: () => void };
}

/**
 * BinTierControl 应用外壳。
 *
 * 顶部是品牌、居中胶囊导航与全局操作；主内容区直接承载真实的中心数据视图。
 * 通知、运行组件与诊断仍保留独立入口，不新增任何手动地址或对等配置界面。
 */
export default function App() {
  const [system, setSystem] = useState<SystemView | null>(null);
  const [view, setView] = useState<View>('home');
  const [banner, setBanner] = useState<Banner | null>(null);
  const theme = useTheme();
  const [knownUpdate, setKnownUpdate] = useState<{
    version: string;
    notes: string;
    at: string;
  } | null>(null);
  const [demo, setDemo] = useState(false);
  const [closeAsk, setCloseAsk] = useState(false);
  const [center, setCenter] = useState<CenterState | null>(null);
  const [centerErr, setCenterErr] = useState<string | null>(null);
  const [restoringCenter, setRestoringCenter] = useState(true);
  const [navTarget, setNavTarget] = useState<NavTarget | null>(null);
  const [diagOpen, setDiagOpen] = useState(false);
  const [quitBusy, setQuitBusy] = useState(false);
  const [roomPending, setRoomPending] = useState(0);
  const [searchOpen, setSearchOpen] = useState(false);
  /** 后台状态轮询与显式登录/连接/断开并发时，只接受最新一次结果。 */
  const centerEpoch = useRef(0);

  const refreshCenter = useCallback(async () => {
    const epoch = centerEpoch.current;
    try {
      const next = await api.centerStatus();
      if (centerEpoch.current !== epoch) return;
      setCenter(next);
      setCenterErr(null);
    } catch (e) {
      if (centerEpoch.current !== epoch) return;
      setCenterErr(errorText(e));
    }
  }, []);

  const applyCenterState = useCallback((next: CenterState) => {
    centerEpoch.current += 1;
    setCenter(next);
    setCenterErr(null);
    setRestoringCenter(false);
  }, []);

  const restoreCenter = useCallback(async () => {
    const epoch = centerEpoch.current;
    setRestoringCenter(true);
    try {
      const next = await api.centerRestore();
      if (centerEpoch.current !== epoch) return;
      setCenter(next);
      setCenterErr(null);
    } catch (e) {
      if (centerEpoch.current !== epoch) return;
      try {
        const local = await api.centerStatus();
        if (centerEpoch.current === epoch) setCenter(local);
      } catch {
        /* 保留空状态，登录门禁继续显示恢复错误 */
      }
      if (centerEpoch.current !== epoch) return;
      setCenterErr(errorText(e));
    } finally {
      if (centerEpoch.current === epoch) setRestoringCenter(false);
    }
  }, []);

  useEffect(() => {
    void restoreCenter();
  }, [restoreCenter]);

  useEffect(() => {
    if (!system) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      void updaterEnabled()
        .then((on) => (on ? checkForUpdate() : null))
        .then((found) => {
          if (!found || cancelled) return;
          const at = new Date().toLocaleTimeString('zh-CN', {
            hour: '2-digit',
            minute: '2-digit',
          });
          setKnownUpdate({ version: found.version, notes: found.notes, at });
          setBanner((prev) =>
            prev?.kind === 'error'
              ? prev
              : {
                  kind: 'update',
                  text: `有新版本 v${found.version}`,
                  action: { label: '查看更新', run: () => setView('settings') },
                },
          );
        })
        .catch(() => {
          /* 检查更新失败不打扰 */
        });
    }, 5000);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [system]);

  const authorizeCenter = useCallback(async () => {
    setBanner({ kind: 'info', text: '正在请求管理员授权并启动 TUN 组网内核…' });
    try {
      const next = await api.centerConnect();
      applyCenterState(next);
      if (next.running) {
        setBanner(null);
      } else if (next.needs_admin) {
        setBanner({
          kind: 'error',
          text: '未获得管理员授权，TUN 组网内核未启动；请在房间页点击「重新授权并连接」。',
        });
      } else {
        setBanner({ kind: 'error', text: '连接组网失败，请稍后重试。' });
      }
    } catch (e) {
      setBanner({ kind: 'error', text: errorText(e) });
    }
  }, [applyCenterState]);

  const showError = useCallback(
    (e: unknown) => {
      const code = errorCode(e);
      const error = asIpcError(e);
      if (code === 'E5001') {
        setBanner({
          kind: 'error',
          text: errorText(e),
          error,
          action: { label: '前往房间', run: () => setView('center') },
        });
        return;
      }
      setBanner({ kind: 'error', text: errorText(e), error });
    },
    [],
  );

  const minimizeToTray = useCallback(async () => {
    setCloseAsk(false);
    try {
      await api.hideMainWindow();
    } catch (e) {
      showError(e);
    }
  }, [showError]);

  const quitAndDisconnect = useCallback(async () => {
    if (quitBusy) return;
    setQuitBusy(true);
    try {
      await api.quitAndStopAll();
    } catch (e) {
      setQuitBusy(false);
      setCloseAsk(false);
      showError(e);
    }
  }, [quitBusy, showError]);

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const bridge = await getBridge();
        if (!alive) return;
        setDemo(bridge.demo);
        const sys = await api.systemInfo();
        if (!alive) return;
        setSystem(sys);
      } catch (e) {
        showError(e);
      }
    })();
    return () => {
      alive = false;
    };
  }, [showError]);

  useEffect(() => {
    let un: (() => void) | undefined;
    let alive = true;
    const fire = () => setCloseAsk(true);
    (window as unknown as Record<string, unknown>).__bintierOnCloseAsk = fire;
    (async () => {
      const bridge = await getBridge();
      if (!alive) return;
      un = await bridge.onCloseAsk(fire);
    })().catch(() => {
      // listen 失败时 eval 兜底仍能叫起弹窗。
    });
    return () => {
      alive = false;
      un?.();
      delete (window as unknown as Record<string, unknown>).__bintierOnCloseAsk;
    };
  }, []);

  useEffect(() => {
    if (!closeAsk) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setCloseAsk(false);
      if (e.key === 'Enter') void minimizeToTray();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [closeAsk, minimizeToTray]);

  const loggedIn = center?.logged_in === true;
  const username = center?.username ?? '';
  const connected = center?.running === true;
  const notifications = useNotifications(loggedIn, () => void refreshCenter());

  useEffect(() => {
    if (!loggedIn) {
      setSearchOpen(false);
      setRoomPending(0);
      return;
    }
    let alive = true;
    const load = async () => {
      try {
        const list = await api.centerRooms();
        if (!alive) return;
        setRoomPending(
          list
            .filter((room) => !room.shared)
            .reduce((sum, room) => sum + (room.pending_request_count ?? 0), 0),
        );
      } catch {
        /* 主导航徽标读取失败不影响页面 */
      }
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load();
    }, 15_000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [loggedIn, notifications.unread]);

  useEffect(() => {
    if (!loggedIn) return;
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') {
        return;
      }
      const otherDialog = document.querySelector(
        '.hearth-modal-backdrop, .modal-backdrop, [role="alertdialog"]',
      );
      if (otherDialog) return;
      event.preventDefault();
      setSearchOpen((current) => !current);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [loggedIn]);

  useEffect(() => {
    document
      .querySelector<HTMLElement>('.hearth-viewport')
      ?.scrollTo({ top: 0 });
  }, [view]);

  const openNotification = useCallback(
    (item: NotificationItem) => {
      if (!item.read) void notifications.markRead([item.id]);
      if (
        item.target_page === 'center' ||
        item.target_page === 'friends' ||
        item.target_page === 'settings'
      ) {
        setNavTarget({ page: item.target_page, id: item.target_id ?? null });
        setView(item.target_page);
      }
    },
    [notifications.markRead],
  );

  if (!loggedIn) {
    return (
      <LoginModal
        open
        checking={center === null || restoringCenter}
        statusError={centerErr}
        onRetry={() => void restoreCenter()}
        onSuccess={(next) => {
          applyCenterState(next);
          setView('home');
        }}
      />
    );
  }

  const connectionLabel = connected ? '组网运行中' : '组网未连接';

  return (
    <div className="hearth-app gm-app">
      <div className="gm-app-frame" id="gm-app-frame">
        <aside className="gm-sidebar">
          <button
            className="gm-brand"
            type="button"
            aria-label="回到概览"
            onClick={() => {
              setNavTarget(null);
              setView('home');
            }}
          >
            <BrandMark size={40} />
            <span className="gm-brand-copy">
              <strong>
                BinTierControl
                {demo && <em title="演示模式">演示</em>}
              </strong>
              <small>安全组网控制台</small>
            </span>
          </button>

          <div className="gm-nav-label">工作台</div>
          <nav className="hearth-primary-nav gm-primary-nav" aria-label="主导航">
            {MAIN_NAV_ITEMS.map((item) => (
              <button
                key={item.key}
                type="button"
                className={`gm-nav-item${view === item.key ? ' is-active' : ''}`}
                aria-current={view === item.key ? 'page' : undefined}
                onClick={() => {
                  setNavTarget(null);
                  setView(item.key);
                }}
              >
                <HearthIcon name={item.icon} size={21} />
                <span>{item.label}</span>
                {item.key === 'center' && roomPending > 0 && (
                  <i className="gm-nav-count">{roomPending > 99 ? '99+' : roomPending}</i>
                )}
              </button>
            ))}
          </nav>

          <div className="gm-sidebar-spacer" />
          <button
            type="button"
            className={`gm-sidebar-status${connected ? ' is-connected' : ''}`}
            aria-label={`组网状态：${connectionLabel}，前往房间管理`}
            onClick={() => {
              setNavTarget(null);
              setView('center');
            }}
          >
            <span className="gm-sidebar-status-title">
              <i className="gm-status-dot" aria-hidden="true" />
              <strong>{connectionLabel}</strong>
            </span>
            <span className="gm-sidebar-status-copy">
              {connected
                ? '当前房间正通过中心下发的服务器组运行。'
                : '进入已加入的房间后开始连接，登录不会自动发起组网。'}
            </span>
            <span className="gm-sidebar-status-link">
              前往房间管理
              <HearthIcon name="arrow" size={16} />
            </span>
          </button>
        </aside>

        <div className="gm-workspace">
          <header className="gm-topbar">
            <button
              id="gm-open-search"
              className="gm-search-pill"
              type="button"
              aria-haspopup="dialog"
              aria-keyshortcuts="Control+K Meta+K"
              onClick={() => setSearchOpen(true)}
            >
              <HearthIcon name="search" size={20} />
              <span>搜索房间、联系人或设备</span>
              <kbd>Ctrl K</kbd>
            </button>
            <div className="gm-topbar-spacer" />

            <button
              type="button"
              className={`gm-status-pill${connected ? ' is-connected' : ''}`}
              aria-label={`组网状态：${connectionLabel}，前往房间管理`}
              onClick={() => {
                setNavTarget(null);
                setView('center');
              }}
            >
              <i className="gm-status-dot" aria-hidden="true" />
              <span>{connectionLabel}</span>
            </button>

            <button
              id="gm-mobile-search"
              type="button"
              className="gm-icon-btn gm-mobile-search"
              aria-label="全局搜索"
              aria-haspopup="dialog"
              onClick={() => setSearchOpen(true)}
            >
              <HearthIcon name="search" size={21} />
            </button>

            <button
              type="button"
              className={`gm-icon-btn${view === 'notifications' ? ' is-active' : ''}`}
              aria-label={
                notifications.unread
                  ? `通知，${notifications.unread} 条未读`
                  : '通知'
              }
              title="通知"
              onClick={() => {
                setNavTarget(null);
                setView('notifications');
              }}
            >
              <HearthIcon name="bell" size={21} />
              {notifications.unread > 0 && (
                <span className="gm-notify-dot" aria-hidden="true">
                  {notifications.unread > 99 ? '99+' : notifications.unread}
                </span>
              )}
            </button>

            <button
              type="button"
              className="gm-icon-btn"
              title={`外观：${THEME_LABEL[theme.pref]}（点击切换）`}
              aria-label={`外观：${THEME_LABEL[theme.pref]}，点击切换`}
              onClick={() => {
                const order: ThemePref[] = ['system', 'light', 'dark'];
                const index = order.indexOf(theme.pref);
                theme.setPref(order[(index + 1) % order.length]);
              }}
            >
              <HearthIcon
                name={theme.resolved === 'dark' ? 'sun' : 'moon'}
                size={21}
              />
            </button>

            <button
              type="button"
              className="gm-account"
              title={`${username} · 个人资料`}
              onClick={() => {
                setNavTarget(null);
                setView('profile');
              }}
            >
              <span className="gm-avatar" aria-hidden="true">
                {username ? username.slice(0, 1) : '—'}
              </span>
              <span className="gm-account-copy">
                <strong>{username || '—'}</strong>
                <small>个人账户</small>
              </span>
              <HearthIcon name="chevron" size={14} />
            </button>
          </header>

          <main className="hearth-viewport gm-viewport" aria-label={VIEW_LABEL[view]}>
            <div className="hearth-container gm-container">
          {banner && (
            <div
              className={`hearth-banner banner-${banner.kind}${
                banner.error ? ' banner-fault' : ''
              }`}
            >
              {banner.error ? (
                <>
                  <FaultHumanCard
                    error={banner.error}
                    compact
                    action={
                      banner.action
                        ? {
                            label: banner.action.label,
                            run: () => {
                              banner.action?.run();
                              setBanner(null);
                            },
                          }
                        : undefined
                    }
                  />
                  <button
                    className="hearth-soft-button"
                    type="button"
                    onClick={() => setBanner(null)}
                  >
                    关闭
                  </button>
                </>
              ) : (
                <>
                  <span className="hearth-banner-main">
                    {banner.kind === 'update' && (
                      <span className="hearth-banner-icon">
                        <HearthIcon name="arrow" size={16} />
                      </span>
                    )}
                    <span>{banner.text}</span>
                  </span>
                  <span className="hearth-banner-actions">
                    {banner.action && (
                      <button
                        className="hearth-button hearth-button-warm hearth-button-compact"
                        type="button"
                        onClick={() => {
                          banner.action?.run();
                          setBanner(null);
                        }}
                      >
                        {banner.action.label}
                      </button>
                    )}
                    <button
                      className="hearth-icon-button"
                      type="button"
                      aria-label="关闭提示"
                      onClick={() => setBanner(null)}
                    >
                      <HearthIcon name="x" size={16} />
                    </button>
                  </span>
                </>
              )}
            </div>
          )}

          {view === 'home' ? (
            <HomeView
              center={center}
              onOpenRoom={(networkId) => {
                setNavTarget(
                  networkId ? { page: 'center', id: networkId } : null,
                );
                setView('center');
              }}
              onOpenFriends={() => {
                setNavTarget(null);
                setView('friends');
              }}
              onOpenDevices={() => {
                setNavTarget(null);
                setView('devices');
              }}
              onOpenNotifications={() => {
                setNavTarget(null);
                setView('notifications');
              }}
              onOpenSettings={() => {
                setNavTarget(null);
                setView('settings');
              }}
            />
          ) : view === 'center' ? (
            <CenterView
              key="center-in"
              themeKey={theme.resolved}
              onOpenKernels={() => setView('kernels')}
              onOpenDiagnostics={() => setDiagOpen(true)}
              onLoggedOut={() => void refreshCenter()}
              onCenterChange={applyCenterState}
              navTarget={navTarget?.page === 'center' ? navTarget.id : null}
              onTargetConsumed={() => setNavTarget(null)}
            />
          ) : view === 'friends' ? (
            <FriendsView
              selfUsername={username || undefined}
              onLoggedOut={() => void refreshCenter()}
              focusRequestId={navTarget?.page === 'friends' ? navTarget.id : null}
              onTargetConsumed={() => setNavTarget(null)}
            />
          ) : view === 'devices' ? (
            <DevicesView
              currentMachineId={center?.machine_id}
              onLoggedOut={() => void refreshCenter()}
            />
          ) : view === 'notifications' ? (
            <NotificationsView
              items={notifications.items}
              unread={notifications.unread}
              total={notifications.total}
              loading={notifications.loading}
              error={notifications.error}
              busy={notifications.busy}
              onReload={() => void notifications.refresh()}
              onMarkAllRead={() => void notifications.markAllRead()}
              onClear={() => void notifications.clear()}
              onOpen={openNotification}
            />
          ) : view === 'kernels' ? (
            <KernelCenterView />
          ) : view === 'profile' ? (
            <ProfileView
              onLoggedOut={() => void refreshCenter()}
              onOpenSettings={() => {
                setNavTarget(null);
                setView('settings');
              }}
            />
          ) : (
            <SettingsView
              loggedIn={loggedIn}
              system={system}
              knownUpdate={knownUpdate}
              themePref={theme.pref}
              onThemeChange={theme.setPref}
              onOpenDiagnostics={() => setDiagOpen(true)}
              onOpenKernels={() => {
                setNavTarget(null);
                setView('kernels');
              }}
            />
          )}
            </div>
          </main>
        </div>
      </div>

      <CommandPalette
        open={searchOpen}
        onClose={() => setSearchOpen(false)}
        onNavigate={(page, id) => {
          setSearchOpen(false);
          setNavTarget(id ? { page, id } : null);
          setView(page);
        }}
      />

      <DiagnosticsModal
        open={diagOpen}
        onClose={() => setDiagOpen(false)}
        onOpenKernels={() => {
          setView('kernels');
          setDiagOpen(false);
        }}
        onOpenCenter={() => {
          setView('center');
          setDiagOpen(false);
        }}
        onOpenSettings={() => {
          setView('settings');
          setDiagOpen(false);
        }}
        onElevate={() => {
          setDiagOpen(false);
          setView('center');
          void authorizeCenter();
        }}
        onLogin={() => {
          setDiagOpen(false);
          void refreshCenter();
        }}
      />

      {closeAsk && (
        <div
          className="hearth-modal-backdrop"
          onClick={() => setCloseAsk(false)}
        >
          <div
            className="hearth-modal hearth-close-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="hearth-close-title"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="hearth-modal-head">
              <span className="hearth-modal-icon">
                <HearthIcon name="shield" size={22} />
              </span>
              <div>
                <span className="hearth-section-kicker">关闭窗口</span>
                <h2 id="hearth-close-title">
                  {connected ? '组网将在后台继续运行' : '退出或最小化到托盘'}
                </h2>
              </div>
            </div>
            <p className="hearth-modal-copy">
              {connected
                ? '关闭窗口后，托盘进程与当前组网连接会继续保持。如需停止组网并完全退出，请选择“退出应用”。'
                : '当前未运行组网。关闭窗口后托盘进程会继续保留；选择“退出应用”将完全结束 BinTierControl。'}
            </p>
            <div className="hearth-modal-actions">
              <button
                className="hearth-soft-button"
                type="button"
                disabled={quitBusy}
                onClick={() => setCloseAsk(false)}
              >
                取消
              </button>
              <button
                className="hearth-soft-button is-danger"
                type="button"
                disabled={quitBusy}
                onClick={() => void quitAndDisconnect()}
              >
                {quitBusy ? '正在退出…' : '退出应用'}
              </button>
              <button
                className="hearth-button hearth-button-warm hearth-button-compact"
                type="button"
                disabled={quitBusy}
                onClick={() => void minimizeToTray()}
              >
                最小化到托盘
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
