import { useCallback, useEffect, useRef, useState } from 'react';

import { api, errorCode, errorText, getBridge } from '../api';
import type { NotificationItem, NotificationsState } from '../types';

const EMPTY: NotificationsState = { unread: 0, total: 0, items: [] };

/** 通知中心在 App 层的唯一状态：导航徽标与通知页共用，切换页面不丢未读数。 */
export interface NotificationsApi {
  items: NotificationItem[];
  unread: number;
  total: number;
  loading: boolean;
  error: string | null;
  busy: boolean;
  reload: () => Promise<void>;
  refresh: () => Promise<void>;
  markRead: (ids: number[]) => Promise<void>;
  markAllRead: () => Promise<void>;
  clear: () => Promise<void>;
}

export function useNotifications(
  loggedIn: boolean,
  onLoggedOut?: () => void,
): NotificationsApi {
  const [state, setState] = useState<NotificationsState>(EMPTY);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const alive = useRef(true);
  // 同步记录登录态：effect 清理与 Promise 回调之间不留空窗。
  const loggedInRef = useRef(loggedIn);
  loggedInRef.current = loggedIn;
  const refreshing = useRef(false);
  const pendingRefresh = useRef(false);
  const refreshRef = useRef<() => Promise<void>>(async () => {});
  const handledExpiry = useRef<number | null>(null);
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);

  const fail = useCallback((e: unknown) => {
    if (errorCode(e) === 'B1009') {
      setState(EMPTY);
      onLoggedOutRef.current?.();
      return;
    }
    setError(errorText(e));
  }, []);

  /** 只读本地收件箱，用于徽标与页面刷新。 */
  const reload = useCallback(async () => {
    try {
      const next = await api.notifications();
      if (alive.current && loggedInRef.current) {
        setState(next);
        setError(null);
      }
    } catch (e) {
      if (alive.current && loggedInRef.current) fail(e);
    } finally {
      if (alive.current) setLoading(false);
    }
  }, [fail]);

  /** 低频拉取好友申请与共享房间（后端会做跨重启去重）。 */
  const refresh = useCallback(async () => {
    if (refreshing.current) {
      // 推送密集型事件在途时只补一次刷新，避免请求风暴。
      pendingRefresh.current = true;
      return;
    }
    refreshing.current = true;
    try {
      const next = await api.refreshNotifications();
      if (alive.current && loggedInRef.current) {
        setState(next);
        setError(null);
        // 后端在轮询里发现会话失效：同步刷新登录态，让登录弹窗及时出现。
        const expired = next.items.find(
          (item) =>
            !item.read && item.kind === 'center' && item.title === '登录已失效',
        );
        if (expired && handledExpiry.current !== expired.id) {
          handledExpiry.current = expired.id;
          onLoggedOutRef.current?.();
        }
      }
    } catch (e) {
      if (alive.current && loggedInRef.current) fail(e);
    } finally {
      refreshing.current = false;
      if (alive.current) setLoading(false);
      if (pendingRefresh.current) {
        pendingRefresh.current = false;
        if (alive.current && loggedInRef.current) {
          window.setTimeout(() => void refreshRef.current(), 0);
        }
      }
    }
  }, [fail]);

  useEffect(() => {
    refreshRef.current = refresh;
  }, [refresh]);

  // 中心 SSE 推送：只收到主题名，触发既有刷新链路；断线时原 15s/60s 轮询兜底。
  useEffect(() => {
    if (!loggedIn) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void getBridge()
      .then((bridge) =>
        bridge.listen((event) => {
          if (disposed || event.kind !== 'center-sync') return;
          if (event.topic === 'status') {
            // 会话失效提示由 refresh 写入并触发登录弹窗，避免被旧本地列表覆盖。
            void refresh();
            return;
          }
          void reload();
          void refresh();
        }),
      )
      .then((un) => {
        if (disposed) un();
        else unlisten = un;
      })
      .catch(() => {
        /* 监听注册失败时仍有轮询兜底 */
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [loggedIn, refresh, reload]);

  useEffect(() => {
    if (!loggedIn) {
      // 先关掉在途请求的闸门：退出登录后到达的响应不能再把旧账号的
      // 未读数写回导航徽标。
      alive.current = false;
      handledExpiry.current = null;
      setState(EMPTY);
      setLoading(false);
      setError(null);
      return () => {
        alive.current = false;
      };
    }
    alive.current = true;
    handledExpiry.current = null;
    setLoading(true);
    void refresh();
    const summaryTimer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void reload();
    }, 15_000);
    const socialTimer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void refresh();
    }, 60_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') {
        void reload();
        void refresh();
      }
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      alive.current = false;
      window.clearInterval(summaryTimer);
      window.clearInterval(socialTimer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [loggedIn, refresh, reload]);

  const markRead = useCallback(
    async (ids: number[]) => {
      if (ids.length === 0) return;
      setBusy(true);
      try {
        const next = await api.markNotificationsRead(ids);
        if (alive.current) {
          setState(next);
          setError(null);
        }
      } catch (e) {
        if (alive.current && loggedInRef.current) fail(e);
      } finally {
        if (alive.current) setBusy(false);
      }
    },
    [fail],
  );

  const markAllRead = useCallback(async () => {
    setBusy(true);
    try {
      const next = await api.markNotificationsRead();
      if (alive.current && loggedInRef.current) {
        setState(next);
        setError(null);
      }
    } catch (e) {
      if (alive.current && loggedInRef.current) fail(e);
    } finally {
      if (alive.current) setBusy(false);
    }
  }, [fail]);

  const clear = useCallback(async () => {
    setBusy(true);
    try {
      await api.clearNotifications();
      if (alive.current) {
        setState(EMPTY);
        setError(null);
      }
    } catch (e) {
      if (alive.current && loggedInRef.current) fail(e);
    } finally {
      if (alive.current) setBusy(false);
    }
  }, [fail]);

  return {
    items: state.items,
    unread: state.unread,
    total: state.total,
    loading,
    error,
    busy,
    reload,
    refresh,
    markRead,
    markAllRead,
    clear,
  };
}