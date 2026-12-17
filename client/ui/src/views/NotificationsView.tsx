import { useState } from 'react';

import { sinceMsText } from '../format';
import { HearthIcon } from '../components/HearthIcon';
import type { HearthIconName } from '../components/HearthIcon';
import type { NotificationItem } from '../types';

interface Props {
  items: NotificationItem[];
  unread: number;
  total: number;
  loading: boolean;
  error: string | null;
  busy: boolean;
  onReload: () => void;
  onMarkAllRead: () => void;
  onClear: () => void;
  onOpen: (item: NotificationItem) => void;
}

const KIND_LABEL: Record<string, string> = {
  friend_request: '联系人',
  room_shared: '共享',
  room_invited: '邀请',
  room_request: '申请',
  room_sync_failed: '同步',
  center: '组网',
  invite: '邀请码',
  system: '系统',
};

const TARGET_LABEL: Record<string, string> = {
  center: '打开房间',
  friends: '打开联系人',
  settings: '打开设置',
};

const KIND_ICON: Record<string, HearthIconName> = {
  friend_request: 'friends',
  room_shared: 'share',
  room_invited: 'mail',
  room_request: 'rooms',
  room_sync_failed: 'refresh',
  center: 'wifi',
  invite: 'key',
  system: 'bell',
};

/**
 * 通知中心。
 *
 * 只做展示与筛选；轮询、已读与跳转都在 `App` 的 `useNotifications` 与
 * `openNotification` 里。这样导航徽标在离开本页后仍然保留未读数。
 */
export function NotificationsView({
  items,
  unread,
  total,
  loading,
  error,
  busy,
  onReload,
  onMarkAllRead,
  onClear,
  onOpen,
}: Props) {
  const [filter, setFilter] = useState<'all' | 'unread'>('all');
  const shown = filter === 'unread' ? items.filter((item) => !item.read) : items;

  return (
    <main className="hearth-page hearth-subpage gm-page gm-notifications-page">
      <header className="gm-page-head">
        <div>
          <h1>通知中心</h1>
          <p>
            汇总房间申请、联系人申请、共享变更与组网配置同步结果；点击通知可进入对应页面。
          </p>
        </div>
        <div className="gm-head-actions">
          <span className={`gm-badge${unread > 0 ? ' is-blue' : ''}`}>
            <HearthIcon name="bell" size={15} />
            {unread > 0 ? `${unread} 条未读` : '全部已读'}
          </span>
        </div>
      </header>

      {error && (
        <div className="hearth-inline-notice is-error has-action" role="alert">
          <span>{error}</span>
          <button className="gm-quiet-button" type="button" onClick={onReload}>
            重试
          </button>
        </div>
      )}

      <section className="gm-card gm-notifications-card">
        <div className="gm-notif-toolbar">
          <div className="gm-notif-tabs" role="group" aria-label="通知筛选">
            <button
              type="button"
              aria-pressed={filter === 'all'}
              className={`gm-notif-tab${filter === 'all' ? ' is-active' : ''}`}
              onClick={() => setFilter('all')}
            >
              全部 <span>{total}</span>
            </button>
            <button
              type="button"
              aria-pressed={filter === 'unread'}
              className={`gm-notif-tab${filter === 'unread' ? ' is-active' : ''}`}
              onClick={() => setFilter('unread')}
            >
              未读 <span>{unread}</span>
            </button>
          </div>
          <div className="gm-notif-actions">
            <button
              className="gm-quiet-button"
              type="button"
              disabled={busy || unread === 0}
              onClick={onMarkAllRead}
            >
              全部已读
            </button>
            <button
              className="gm-quiet-button is-danger"
              type="button"
              disabled={busy || total === 0}
              onClick={() => {
                if (window.confirm('清空全部通知？此操作不会影响房间、联系人关系或组网状态。')) {
                  onClear();
                }
              }}
            >
              清空
            </button>
          </div>
        </div>

        {loading && items.length === 0 && (
          <div className="gm-empty-state gm-notif-empty">
            <span className="gm-icon-tile">
              <HearthIcon name="refresh" size={20} />
            </span>
            <div>
              <strong>正在读取通知…</strong>
              <p>正在同步当前账号的通知记录。</p>
            </div>
          </div>
        )}
        {!loading && shown.length === 0 && (
          <div className="gm-empty-state gm-notif-empty">
            <span className="gm-icon-tile">
              <HearthIcon name="bell" size={20} />
            </span>
            <div>
              <strong>{filter === 'unread' ? '没有未读通知' : '暂无通知'}</strong>
              <p>新的申请、共享或同步结果会显示在此处。</p>
            </div>
          </div>
        )}

        <div className="gm-notif-list">
          {shown.map((item) => {
            const target = item.target_page
              ? (TARGET_LABEL[item.target_page] ?? '查看')
              : null;
            return (
              <button
                className={`gm-notif-row${item.read ? '' : ' is-unread'}`}
                type="button"
                key={item.id}
                onClick={() => onOpen(item)}
              >
                <span
                  className={`gm-notif-icon is-${item.level}`}
                  aria-hidden="true"
                >
                  <HearthIcon name={KIND_ICON[item.kind] ?? 'bell'} size={19} />
                </span>
                <span className="gm-notif-copy">
                  <span className="gm-notif-title-row">
                    <span className="gm-notif-title">{item.title}</span>
                    {!item.read && <span className="gm-unread-chip">未读</span>}
                    <span className="gm-notif-kind">
                      {KIND_LABEL[item.kind] ?? '通知'}
                    </span>
                  </span>
                  <span className="gm-notif-body">{item.body}</span>
                  <span className="gm-notif-meta">
                    {sinceMsText(item.at_ms)}
                    {target ? ` · ${target}` : ''}
                  </span>
                </span>
                {target && (
                  <span className="gm-notif-go">
                    查看
                    <HearthIcon name="chevron" size={14} />
                  </span>
                )}
              </button>
            );
          })}
        </div>

        {!loading && shown.length > 0 && unread > 0 && (
          <p className="gm-inline-note">
            <HearthIcon name="info" size={15} />
            点击通知后自动标记为已读，也可使用“全部已读”统一处理。
          </p>
        )}
      </section>

      <span className="sr-only" aria-live="polite">
        {unread} 条未读通知
      </span>
    </main>
  );
}
