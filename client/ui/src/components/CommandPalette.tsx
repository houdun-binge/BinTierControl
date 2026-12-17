import { useEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent } from 'react';

import { api } from '../api';
import { HearthIcon } from './HearthIcon';
import type { HearthIconName } from './HearthIcon';
import type {
  CenterDeviceState,
  CenterFriendState,
  CenterRoomState,
} from '../types';

export type CommandPage =
  | 'home'
  | 'center'
  | 'friends'
  | 'devices'
  | 'notifications'
  | 'kernels'
  | 'settings';

interface Props {
  open: boolean;
  onClose: () => void;
  onNavigate: (page: CommandPage, id?: string | null) => void;
}

interface Entry {
  id: string;
  kind: string;
  icon: HearthIconName;
  title: string;
  subtitle: string;
  keywords: string;
  page: CommandPage;
  targetId?: string | null;
}

const PAGE_ENTRIES: Entry[] = [
  {
    id: 'page-home',
    kind: '页面',
    icon: 'overview',
    title: '概览',
    subtitle: '查看组网状态、最近房间与动态',
    keywords: 'overview home dashboard gailan 概览',
    page: 'home',
  },
  {
    id: 'page-center',
    kind: '页面',
    icon: 'rooms',
    title: '房间',
    subtitle: '创建、加入并管理虚拟网络房间',
    keywords: 'rooms fangjian 房间 组网',
    page: 'center',
  },
  {
    id: 'page-friends',
    kind: '页面',
    icon: 'friends',
    title: '联系人',
    subtitle: '管理联系人关系与房间共享权限',
    keywords: 'contacts friends lianxiren 联系人 共享',
    page: 'friends',
  },
  {
    id: 'page-devices',
    kind: '页面',
    icon: 'device',
    title: '设备',
    subtitle: '查看已登记设备与配置同步结果',
    keywords: 'devices shebei 设备 终端',
    page: 'devices',
  },
  {
    id: 'page-notifications',
    kind: '页面',
    icon: 'bell',
    title: '通知',
    subtitle: '查看房间、联系人与同步事件',
    keywords: 'notifications notice tongzhi 通知 消息',
    page: 'notifications',
  },
  {
    id: 'page-kernels',
    kind: '页面',
    icon: 'power',
    title: '运行组件',
    subtitle: '查看 EasyTier 组件与安装状态',
    keywords: 'kernel runtime component yunxing 运行组件 easytier',
    page: 'kernels',
  },
  {
    id: 'page-settings',
    kind: '页面',
    icon: 'settings',
    title: '设置',
    subtitle: '调整外观、启动、安全与诊断选项',
    keywords: 'settings shezhi 设置 主题 安全 诊断',
    page: 'settings',
  },
];

function roomEntry(room: CenterRoomState): Entry {
  const readOnly = room.shared && room.share_access === 'view';
  const requested = room.shared && room.share_state === 'requested';
  return {
    id: `room-${room.network_id}`,
    kind: '房间',
    icon: readOnly || requested ? 'lock' : 'rooms',
    title: room.display_name,
    subtitle: readOnly
      ? '只读共享 · 仅查看基础信息'
      : requested
        ? '待房主确认 · 已提交加入申请'
        : room.shared
          ? `联系人共享 · ${room.online_member_count} 位成员在线`
          : `${room.is_owner === false ? '已加入' : '房主'} · ${room.online_member_count} 位成员在线`,
    keywords: `${room.display_name} ${room.shared ? '共享' : '房主'} 房间`,
    page: 'center',
    targetId: room.network_id,
  };
}

function friendEntry(friend: CenterFriendState): Entry {
  return {
    id: `friend-${friend.user_id}`,
    kind: '联系人',
    icon: 'friends',
    title: friend.username,
    subtitle: `${friend.online ? '在线' : '离线'} · 共享 ${friend.shared_rooms.length} 个房间`,
    keywords: `${friend.username} 联系人 共享`,
    page: 'friends',
  };
}

function deviceEntry(device: CenterDeviceState): Entry {
  return {
    id: `device-${device.key}`,
    kind: '设备',
    icon: 'device',
    title: device.name,
    subtitle: `${device.online ? '在线' : '离线'}${device.is_self ? ' · 当前设备' : ''}`,
    keywords: `${device.name} ${device.hostname ?? ''} ${device.os ?? ''} 设备`,
    page: 'devices',
  };
}

/**
 * 全局命令面板。
 *
 * 页面与真实账号数据都来自现有只读 IPC；只展示名称、在线与共享状态，
 * 不读取敏感连接字段。键盘焦点始终留在搜索输入框，结果通过方向键选择。
 */
export function CommandPalette({ open, onClose, onNavigate }: Props) {
  const [query, setQuery] = useState('');
  const [selected, setSelected] = useState(0);
  const [dynamic, setDynamic] = useState<Entry[]>([]);
  const [loadingData, setLoadingData] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const lastFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!open) return;
    lastFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setQuery('');
    setSelected(0);
    setDynamic([]);
    setLoadingData(true);
    const appFrame = document.getElementById('gm-app-frame');
    appFrame?.setAttribute('inert', '');
    const focusFrame = window.requestAnimationFrame(() => inputRef.current?.focus());

    let alive = true;
    void Promise.allSettled([
      api.centerRooms(),
      api.centerFriends(),
      api.centerDevices(),
    ]).then(([roomsResult, friendsResult, devicesResult]) => {
      if (!alive) return;
      const next: Entry[] = [];
      if (roomsResult.status === 'fulfilled') {
        next.push(...roomsResult.value.map(roomEntry));
      }
      if (friendsResult.status === 'fulfilled') {
        next.push(...friendsResult.value.friends.map(friendEntry));
      }
      if (devicesResult.status === 'fulfilled') {
        next.push(...devicesResult.value.map(deviceEntry));
      }
      setDynamic(next);
      setLoadingData(false);
    });

    return () => {
      alive = false;
      window.cancelAnimationFrame(focusFrame);
      appFrame?.removeAttribute('inert');
      const previous = lastFocusRef.current;
      if (previous?.isConnected) {
        window.requestAnimationFrame(() => previous.focus({ preventScroll: true }));
      }
    };
  }, [open]);

  const entries = useMemo(() => [...PAGE_ENTRIES, ...dynamic], [dynamic]);
  const results = useMemo(() => {
    const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    if (tokens.length === 0) return entries.slice(0, 12);
    return entries
      .filter((entry) => {
        const haystack = `${entry.title} ${entry.subtitle} ${entry.kind} ${entry.keywords}`.toLowerCase();
        return tokens.every((token) => haystack.includes(token));
      })
      .slice(0, 12);
  }, [entries, query]);

  useEffect(() => {
    setSelected(0);
  }, [query, dynamic]);

  if (!open) return null;

  function choose(index = selected) {
    const entry = results[index];
    if (!entry) return;
    onNavigate(entry.page, entry.targetId ?? null);
  }

  function onKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === 'Escape') {
      event.preventDefault();
      onCloseRef.current();
      return;
    }
    if (event.key === 'ArrowDown' && results.length > 0) {
      event.preventDefault();
      setSelected((current) => (current + 1) % results.length);
      return;
    }
    if (event.key === 'ArrowUp' && results.length > 0) {
      event.preventDefault();
      setSelected((current) => (current - 1 + results.length) % results.length);
      return;
    }
    if (event.key === 'Enter' && document.activeElement === inputRef.current) {
      event.preventDefault();
      choose();
      return;
    }
    if (event.key !== 'Tab') return;
    const dialog = dialogRef.current;
    if (!dialog) return;
    const focusable = Array.from(
      dialog.querySelectorAll<HTMLElement>('button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])'),
    ).filter((element) => element.getClientRects().length > 0);
    if (focusable.length === 0) {
      event.preventDefault();
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (document.activeElement === last || !dialog.contains(document.activeElement))) {
      event.preventDefault();
      first.focus();
    }
  }

  const activeId = results.length > 0 ? `gm-palette-option-${selected}` : undefined;

  return (
    <div
      className="gm-palette-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onCloseRef.current();
      }}
    >
      <div
        className="gm-palette"
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="gm-palette-title"
        onKeyDown={onKeyDown}
      >
        <h2 className="sr-only" id="gm-palette-title">
          全局搜索
        </h2>
        <div className="gm-palette-input-row">
          <HearthIcon name="search" size={22} />
          <input
            ref={inputRef}
            type="search"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded="true"
            aria-controls="gm-palette-results"
            aria-activedescendant={activeId}
            aria-label="搜索页面、房间、联系人或设备"
            placeholder="搜索页面、房间、联系人或设备"
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
          <kbd>Esc</kbd>
          <button
            className="gm-icon-btn gm-palette-close"
            type="button"
            aria-label="关闭搜索"
            onClick={() => onCloseRef.current()}
          >
            <HearthIcon name="x" size={20} />
          </button>
        </div>

        <div className="gm-palette-summary" aria-live="polite">
          {loadingData && dynamic.length === 0
            ? '正在读取房间、联系人与设备…'
            : query.trim()
              ? `找到 ${results.length} 个匹配项目`
              : `可快速打开 ${results.length} 个项目`}
        </div>

        {results.length > 0 ? (
          <ul
            className="gm-palette-results"
            id="gm-palette-results"
            role="listbox"
            aria-label="搜索结果"
          >
            {results.map((entry, index) => (
              <li
                id={`gm-palette-option-${index}`}
                className="gm-palette-result"
                role="option"
                aria-selected={index === selected}
                key={entry.id}
                onPointerMove={() => setSelected(index)}
                onClick={() => choose(index)}
              >
                <span className="gm-palette-icon">
                  <HearthIcon name={entry.icon} size={20} />
                </span>
                <span className="gm-palette-copy">
                  <strong>{entry.title}</strong>
                  <small>{entry.subtitle}</small>
                </span>
                <span className="gm-palette-kind">{entry.kind}</span>
                <HearthIcon className="gm-palette-arrow" name="arrow" size={17} />
              </li>
            ))}
          </ul>
        ) : (
          <p className="gm-palette-empty">未找到匹配项目，请尝试其他关键词。</p>
        )}

        <footer className="gm-palette-footer" aria-hidden="true">
          <span>
            <kbd>↑</kbd>
            <kbd>↓</kbd> 选择
          </span>
          <span>
            <kbd>Enter</kbd> 打开
          </span>
          <span>
            <kbd>Esc</kbd> 关闭
          </span>
        </footer>
      </div>
    </div>
  );
}
