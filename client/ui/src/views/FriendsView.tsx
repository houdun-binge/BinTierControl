import { useCallback, useEffect, useRef, useState } from 'react';

import { api, errorCode, errorText } from '../api';
import { HearthIcon } from '../components/HearthIcon';
import type {
  CenterFriendState,
  CenterFriendsState,
  CenterRoomState,
} from '../types';

interface Props {
  selfUsername?: string;
  onLoggedOut?: () => void;
  /** 通知中心点击后要定位的好友申请。 */
  focusRequestId?: string | null;
  onTargetConsumed?: () => void;
}

function stateLabel(state: string): string {
  return state === 'active' ? '已共享' : state === 'pending' ? '同步中' : state;
}

/**
 * 联系人页。
 *
 * 联系人关系、申请与房间共享配置都在这里；共享房间会出现在组网页的
 * 「联系人共享」分组，联系人需要退出时也在组网页操作。
 */
export function FriendsView({
  selfUsername,
  onLoggedOut,
  focusRequestId,
  onTargetConsumed,
}: Props) {
  const [snapshot, setSnapshot] = useState<CenterFriendsState | null>(null);
  const [rooms, setRooms] = useState<CenterRoomState[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [addName, setAddName] = useState('');
  const [addOpen, setAddOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [expandedFriend, setExpandedFriend] = useState<number | null>(null);
  const [choices, setChoices] = useState<Record<number, string>>({});
  /** 分享新房间时的访问级别；默认「可加入」保持旧行为。 */
  const [accessChoices, setAccessChoices] = useState<Record<number, 'connect' | 'view'>>({});
  const [highlightRequest, setHighlightRequest] = useState<string | null>(null);
  const seq = useRef(0);
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);
  const onTargetConsumedRef = useRef(onTargetConsumed);
  useEffect(() => {
    onTargetConsumedRef.current = onTargetConsumed;
  }, [onTargetConsumed]);

  const load = useCallback(
    async (quiet = false) => {
      const ticket = ++seq.current;
      try {
        const [friends, list] = await Promise.all([api.centerFriends(), api.centerRooms()]);
        if (ticket !== seq.current) return;
        setSnapshot(friends);
        setRooms(list);
        if (!quiet) setErr(null);
      } catch (e) {
        if (ticket !== seq.current) return;
        if (errorCode(e) === 'B1009') {
          onLoggedOutRef.current?.();
          return;
        }
        if (!quiet) setErr(errorText(e));
      } finally {
        if (ticket === seq.current) setLoading(false);
      }
    },
    // 父组件每次渲染都会传新回调；用 ref 固定，避免 10s 轮询被反复重启。
    [],
  );

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load(true);
    }, 10_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void load(true);
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [load]);

  // 通知点击后定位到好友申请；申请已被处理时退回好友申请区/页面顶部。
  useEffect(() => {
    if (!focusRequestId || !snapshot) return;
    const row = document.getElementById(`friend-request-${focusRequestId}`);
    const el = row ?? document.getElementById('friend-requests') ?? document.querySelector('.page');
    if (!el) return;
    el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    if (row) {
      setHighlightRequest(focusRequestId);
      window.setTimeout(
        () => setHighlightRequest((current) => (current === focusRequestId ? null : current)),
        1_800,
      );
    }
    onTargetConsumedRef.current?.();
  }, [focusRequestId, snapshot]);

  const ownRooms = rooms.filter((r) => !r.shared);

  async function run(action: () => Promise<CenterFriendsState>, done: string, key: string) {
    setBusy(key);
    setErr(null);
    setInfo(null);
    try {
      const next = await action();
      seq.current += 1;
      setSnapshot(next);
      setInfo(done);
      void load(true);
    } catch (e) {
      if (errorCode(e) === 'B1009') {
        onLoggedOutRef.current?.();
        return;
      }
      setErr(errorText(e));
    } finally {
      setBusy(null);
    }
  }

  function availableRooms(friend: CenterFriendState): CenterRoomState[] {
    const sharedIds = new Set(friend.shared_rooms.map((r) => r.network_id));
    return ownRooms.filter((r) => !sharedIds.has(r.network_id));
  }

  function choiceFor(friend: CenterFriendState): string {
    return choices[friend.user_id] ?? availableRooms(friend)[0]?.network_id ?? '';
  }

  function accessFor(friend: CenterFriendState): 'connect' | 'view' {
    return accessChoices[friend.user_id] ?? 'connect';
  }

  function invite(friend: CenterFriendState) {
    const roomId = choiceFor(friend);
    if (!roomId) return;
    const access = accessFor(friend);
    const room = ownRooms.find((r) => r.network_id === roomId);
    void run(
      () => api.centerRoomShare(roomId, friend.user_id, access),
      access === 'view'
        ? `已把「${room?.display_name ?? '房间'}」只读共享给 ${friend.username}`
        : `已把房间共享给 ${friend.username}`,
      `friend:${friend.user_id}`,
    );
  }

  /** 已有共享直接切换权限；服务端会对该好友的所有设备生效。 */
  function toggleAccess(
    friend: CenterFriendState,
    room: CenterFriendState['shared_rooms'][number],
  ) {
    const next = room.access === 'view' ? 'connect' : 'view';
    void run(
      () => api.centerRoomShare(room.network_id, friend.user_id, next),
      `「${room.display_name}」已改为${next === 'view' ? '只读查看' : '可加入组网'}`,
      `friend:${friend.user_id}`,
    );
  }

  function unshare(friend: CenterFriendState, networkId: string, roomName: string) {
    void run(
      () => api.centerRoomUnshare(networkId, friend.user_id),
      `已撤销「${roomName}」的共享`,
      `friend:${friend.user_id}`,
    );
  }

  function removeFriend(friend: CenterFriendState) {
    if (!window.confirm(`移除联系人 ${friend.username}？已建立的房间共享会一并撤销。`)) return;
    void run(
      () => api.centerFriendRemove(friend.user_id),
      `已移除联系人 ${friend.username}`,
      `friend:${friend.user_id}`,
    );
  }

  const sendAdd = () => {
    if (!addName.trim() || busy === 'add') return;
    void run(
      () => api.centerFriendAdd(addName.trim()),
      '联系人申请已发送',
      'add',
    ).then(() => {
      setAddName('');
      setAddOpen(false);
    });
  };

  const normalizedQuery = query.trim().toLowerCase();
  const visibleFriends = (snapshot?.friends ?? []).filter((friend) =>
    normalizedQuery ? friend.username.toLowerCase().includes(normalizedQuery) : true,
  );

  return (
    <main className="hearth-page hearth-simple-page hearth-friends-page gm-page gm-friends-page">
      {err && <div className="hearth-inline-notice is-error">{err}</div>}
      {info && <div className="hearth-inline-notice is-info">{info}</div>}

      <header className="gm-page-head">
        <div>
          <h1>联系人</h1>
          <p>管理联系人关系与房间共享权限，房间加入申请仍由房主确认。</p>
        </div>
        <div className="gm-head-actions">
          <button
            className="hearth-soft-button"
            type="button"
            aria-expanded={addOpen}
            onClick={() => setAddOpen((open) => !open)}
          >
            <HearthIcon name="plus" size={17} />
            添加联系人
          </button>
        </div>
      </header>

      {addOpen && (
        <form
          className="gm-card gm-add-contact-panel hearth-add-contact"
          onSubmit={(event) => {
            event.preventDefault();
            sendAdd();
          }}
        >
          <span className="gm-icon-tile">
            <HearthIcon name="friends" size={22} />
          </span>
          <label>
            <strong>添加联系人</strong>
            <span>输入对方的中心账号名称发送申请。</span>
            <input
              value={addName}
              onChange={(event) => setAddName(event.target.value)}
              placeholder="中心账号名称"
              maxLength={64}
              autoFocus
            />
          </label>
          <div className="gm-add-contact-actions">
            <button
              className="hearth-text-action"
              type="button"
              onClick={() => {
                setAddOpen(false);
                setAddName('');
              }}
            >
              取消
            </button>
            <button
              className="hearth-button hearth-button-compact"
              type="submit"
              disabled={busy === 'add' || !addName.trim()}
            >
              {busy === 'add' ? '发送中…' : '发送申请'}
            </button>
          </div>
        </form>
      )}

      <div className="gm-friends-layout">
        <div className="gm-friends-main">
          {(snapshot?.incoming.length ?? 0) > 0 && (
            <section
              className="gm-incoming-card"
              id="friend-requests"
              aria-label="待处理联系人申请"
            >
              {snapshot!.incoming.map((request) => (
                <article
                  className={`gm-incoming-row${
                    highlightRequest === String(request.request_id) ? ' is-highlight' : ''
                  }`}
                  id={`friend-request-${request.request_id}`}
                  key={request.request_id}
                >
                  <span className="gm-icon-tile is-amber">
                    <HearthIcon name="friends" size={22} />
                  </span>
                  <div className="gm-incoming-copy">
                    <strong>新的联系人申请</strong>
                    <p>{request.message || `${request.username} 请求添加你为联系人。`}</p>
                    <small>{request.username}</small>
                  </div>
                  <div className="gm-request-actions">
                    <button
                      className="hearth-button hearth-button-compact"
                      type="button"
                      disabled={busy === `req:${request.request_id}`}
                      onClick={() =>
                        void run(
                          () => api.centerFriendRespond(request.request_id, true),
                          `你和 ${request.username} 已成为联系人`,
                          `req:${request.request_id}`,
                        )
                      }
                    >
                      接受
                    </button>
                    <button
                      className="hearth-decide-button"
                      type="button"
                      disabled={busy === `req:${request.request_id}`}
                      onClick={() =>
                        void run(
                          () => api.centerFriendRespond(request.request_id, false),
                          `已拒绝 ${request.username} 的联系人申请`,
                          `req:${request.request_id}`,
                        )
                      }
                    >
                      忽略
                    </button>
                  </div>
                </article>
              ))}
            </section>
          )}

          <section className="gm-card gm-contacts-card">
            <div className="gm-card-head gm-contacts-head">
              <div>
                <h2>联系人</h2>
                <p>共 {snapshot?.friends.length ?? 0} 位联系人</p>
              </div>
              <label className="gm-inline-search">
                <HearthIcon name="search" size={18} />
                <input
                  type="search"
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder="搜索联系人"
                  aria-label="搜索联系人"
                  autoComplete="off"
                />
              </label>
            </div>

            {(snapshot?.outgoing.length ?? 0) > 0 && (
              <div className="gm-outgoing-list">
                <span className="gm-mini-label">已发送的联系人申请</span>
                {snapshot!.outgoing.map((request) => (
                  <div className="gm-outgoing-row" key={request.request_id}>
                    <span className="gm-avatar">{request.username.slice(0, 1)}</span>
                    <span>
                      <strong>{request.username}</strong>
                      <small>申请已发送，等待对方处理</small>
                    </span>
                    <em className="gm-badge">等待中</em>
                  </div>
                ))}
              </div>
            )}

            {loading && !snapshot ? (
              <div className="gm-empty-state">
                <div>
                  <strong>正在读取联系人…</strong>
                </div>
              </div>
            ) : (snapshot?.friends.length ?? 0) === 0 ? (
              <div className="gm-empty-state">
                <span className="gm-icon-tile">
                  <HearthIcon name="friends" size={21} />
                </span>
                <div>
                  <strong>暂无联系人</strong>
                  <p>点击“添加联系人”，输入对方的中心账号名称发送申请。</p>
                </div>
              </div>
            ) : visibleFriends.length === 0 ? (
              <div className="gm-empty-state">
                <div>
                  <strong>未找到匹配的联系人</strong>
                  <p>请尝试其他名称或清除搜索条件。</p>
                </div>
              </div>
            ) : (
              <div className="gm-contact-list">
                {visibleFriends.map((friend, index) => {
                  const options = availableRooms(friend);
                  const key = `friend:${friend.user_id}`;
                  const expanded = expandedFriend === friend.user_id;
                  return (
                    <article className="gm-contact-row hearth-friend-card" key={friend.user_id}>
                      <div className="gm-contact-main">
                        <span className={`gm-contact-avatar tone-${index % 3}`}>
                          {friend.username.slice(0, 1)}
                          <i className={friend.online ? 'is-online' : ''} aria-hidden="true" />
                        </span>
                        <div className="gm-contact-copy">
                          <strong>
                            {friend.username}
                            <span className={`gm-presence${friend.online ? ' is-online' : ''}`}>
                              {friend.online ? '在线' : '离线'}
                            </span>
                          </strong>
                          <p>
                            {friend.device_count > 0
                              ? `${friend.device_count} 台设备 · ${
                                  friend.shared_rooms.length > 0
                                    ? `已共享 ${friend.shared_rooms.length} 个房间`
                                    : '尚未共享房间'
                                }`
                              : '尚未连接中心'}
                          </p>
                          {friend.shared_rooms.length > 0 && (
                            <span className="gm-badge is-blue">共享中</span>
                          )}
                        </div>
                        <div className="gm-contact-actions">
                          <button
                            className="hearth-soft-button hearth-button-compact"
                            type="button"
                            aria-expanded={expanded}
                            onClick={() =>
                              setExpandedFriend((current) =>
                                current === friend.user_id ? null : friend.user_id,
                              )
                            }
                          >
                            {friend.shared_rooms.length > 0 ? '管理共享' : '共享房间'}
                          </button>
                          <button
                            className="gm-quiet-button is-danger"
                            type="button"
                            disabled={busy === key}
                            onClick={() => removeFriend(friend)}
                          >
                            移除
                          </button>
                        </div>
                      </div>

                      {expanded && (
                        <div className="gm-contact-detail">
                          {friend.shared_rooms.length > 0 && (
                            <div className="gm-shared-list">
                              {friend.shared_rooms.map((room) => (
                                <span
                                  className={`gm-shared-chip${
                                    room.access === 'view' ? ' is-view' : ''
                                  }`}
                                  key={room.network_id}
                                >
                                  <span>
                                    <strong>{room.display_name}</strong>
                                    <small>{stateLabel(room.state)}</small>
                                  </span>
                                  <button
                                    type="button"
                                    aria-label={`切换 ${room.display_name} 的共享权限`}
                                    title="点击切换：可加入房间 / 只读查看"
                                    disabled={busy === key}
                                    onClick={() => toggleAccess(friend, room)}
                                  >
                                    {room.access === 'view' ? '只读' : '可加入'}
                                  </button>
                                  <button
                                    className="gm-chip-remove"
                                    type="button"
                                    aria-label={`撤销 ${room.display_name} 的共享`}
                                    disabled={busy === key}
                                    onClick={() =>
                                      unshare(friend, room.network_id, room.display_name)
                                    }
                                  >
                                    <HearthIcon name="x" size={14} />
                                  </button>
                                </span>
                              ))}
                            </div>
                          )}

                          {ownRooms.length === 0 ? (
                            <p className="gm-inline-note">当前账号暂无可共享的房间。</p>
                          ) : options.length === 0 ? (
                            <p className="gm-inline-note">
                              所有房间都已共享给这位联系人。
                            </p>
                          ) : (
                            <div className="gm-share-form">
                              <label>
                                <span>共享房间</span>
                                <select
                                  value={choiceFor(friend)}
                                  aria-label="选择共享房间"
                                  onChange={(event) =>
                                    setChoices((previous) => ({
                                      ...previous,
                                      [friend.user_id]: event.target.value,
                                    }))
                                  }
                                >
                                  {options.map((room) => (
                                    <option key={room.network_id} value={room.network_id}>
                                      {room.display_name}
                                    </option>
                                  ))}
                                </select>
                              </label>
                              <label>
                                <span>访问权限</span>
                                <select
                                  value={accessFor(friend)}
                                  aria-label="共享权限"
                                  onChange={(event) =>
                                    setAccessChoices((previous) => ({
                                      ...previous,
                                      [friend.user_id]: event.target.value as
                                        | 'connect'
                                        | 'view',
                                    }))
                                  }
                                >
                                  <option value="connect">可加入房间</option>
                                  <option value="view">只读查看</option>
                                </select>
                              </label>
                              <button
                                className="hearth-button hearth-button-compact"
                                type="button"
                                disabled={busy === key || friend.device_count === 0}
                                title={
                                  friend.device_count === 0
                                    ? '对方暂无可用设备，请对方先连接中心'
                                    : '把选中的房间共享给联系人'
                                }
                                onClick={() => invite(friend)}
                              >
                                {busy === key ? '处理中…' : '共享房间'}
                              </button>
                            </div>
                          )}
                          {friend.device_count === 0 && (
                            <p className="gm-inline-note">
                              对方连接一次中心并登记设备后，才能接受房间共享。
                            </p>
                          )}
                        </div>
                      )}
                    </article>
                  );
                })}
              </div>
            )}
          </section>
        </div>

        <aside className="gm-boundary-card">
          <span className="gm-boundary-icon">
            <HearthIcon name="shield" size={27} />
          </span>
          <span className="gm-eyebrow">共享边界</span>
          <h2>房间共享需经明确授权。</h2>
          <p>
            联系人仅可查看你明确共享的房间。只读共享不显示虚拟地址、实时流量或连接详情。
          </p>
          <div className="gm-boundary-facts">
            <div>
              <span className="gm-fact-check">
                <HearthIcon name="check" size={15} />
              </span>
              <p>
                <strong>仅限已授权房间</strong>
                <small>未共享的房间不会出现在联系人视图中。</small>
              </p>
            </div>
            <div>
              <span className="gm-fact-check">
                <HearthIcon name="check" size={15} />
              </span>
              <p>
                <strong>只读共享隐藏连接详情</strong>
                <small>虚拟地址、实时流量与成员备注仅房主可见。</small>
              </p>
            </div>
            <div>
              <span className="gm-fact-check">
                <HearthIcon name="check" size={15} />
              </span>
              <p>
                <strong>仅管理联系人与共享权限</strong>
                <small>不包含聊天、文件传输或手动服务器配置。</small>
              </p>
            </div>
          </div>
          {selfUsername && (
            <span className="gm-account-chip">当前账号 · {selfUsername}</span>
          )}
        </aside>
      </div>
    </main>
  );
}
