import { useCallback, useEffect, useMemo, useState } from 'react';

import { api, errorText } from '../api';
import { HearthIcon } from '../components/HearthIcon';
import type {
  CenterDeviceState,
  CenterFriendsState,
  CenterRoomState,
  CenterState,
} from '../types';

interface Props {
  center: CenterState | null;
  onOpenRoom: (networkId?: string | null) => void;
  onOpenFriends: () => void;
  onOpenDevices: () => void;
  onOpenNotifications: () => void;
  onOpenSettings: () => void;
}

interface PendingRoomRequest {
  key: string;
  roomId: string;
  roomName: string;
  shareId: string;
}

function isViewShare(room: CenterRoomState): boolean {
  return room.shared === true && room.share_access === 'view';
}

function isRequestedShare(room: CenterRoomState): boolean {
  return room.shared === true && room.share_state === 'requested';
}

/**
 * 概览页。
 *
 * 只汇总当前账号的真实房间、设备与申请。待确认的房间申请只显示目标房间和
 * 操作，不展示申请人、设备名、成员地址，也不把它计入成员数量。
 */
export function HomeView({
  center,
  onOpenRoom,
  onOpenFriends,
  onOpenDevices,
  onOpenNotifications,
  onOpenSettings,
}: Props) {
  const [rooms, setRooms] = useState<CenterRoomState[]>([]);
  const [friends, setFriends] = useState<CenterFriendsState | null>(null);
  const [devices, setDevices] = useState<CenterDeviceState[]>([]);
  const [pendingRooms, setPendingRooms] = useState<PendingRoomRequest[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ kind: 'info' | 'error'; text: string } | null>(null);

  const load = useCallback(async (quiet = false) => {
    try {
      const [roomList, friendState, deviceList] = await Promise.all([
        api.centerRooms(),
        api.centerFriends(),
        api.centerDevices(),
      ]);
      setRooms(roomList);
      setFriends(friendState);
      setDevices(deviceList);

      const ownedWithRequests = roomList.filter(
        (room) => !room.shared && (room.pending_request_count ?? 0) > 0,
      );
      const settled = await Promise.allSettled(
        ownedWithRequests.map(async (room) => {
          const members = await api.centerRoomMembers(room.network_id);
          return members.members
            .filter((member) => member.kind === 'request' && member.share_id)
            .map<PendingRoomRequest>((member) => ({
              key: `${room.network_id}:${member.key}`,
              roomId: room.network_id,
              roomName: room.display_name,
              shareId: member.share_id as string,
            }));
        }),
      );
      setPendingRooms(
        settled.flatMap((item) => (item.status === 'fulfilled' ? item.value : [])),
      );
      if (!quiet) setNotice(null);
    } catch (e) {
      if (!quiet) setNotice({ kind: 'error', text: errorText(e) });
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load(true);
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [load]);

  const showcaseSource = useMemo(
    () =>
      rooms.filter(
        (room) => room.joined || isViewShare(room) || isRequestedShare(room),
      ),
    [rooms],
  );
  const outgoingRequests = useMemo(() => rooms.filter(isRequestedShare), [rooms]);
  const joinedCount = rooms.filter(
    (room) => room.joined && !isViewShare(room) && !isRequestedShare(room),
  ).length;
  const onlineDevices = devices.filter((device) => device.online).length;
  const incomingFriends = friends?.incoming ?? [];
  const pendingCount =
    pendingRooms.length + incomingFriends.length + outgoingRequests.length;
  const showcaseRooms = showcaseSource.slice(0, 3);
  const visibleFriends = (friends?.friends ?? []).slice(0, 3);
  const onlineFriends = (friends?.friends ?? []).filter((friend) => friend.online).length;

  const now = new Date();
  const dateLabel = now.toLocaleDateString('zh-CN', {
    year: 'numeric',
    month: 'long',
    day: 'numeric',
    weekday: 'long',
  });
  const connected = center?.running === true;
  const connectionText = connected ? '组网运行中' : '组网未连接';

  const lead = !connected
    ? `当前组网未连接。${devices.length} 台已登记设备，${joinedCount} 个已加入房间；房间与联系人信息仍可查看。`
    : pendingCount > 0
      ? `当前组网运行正常。${devices.length} 台设备中 ${onlineDevices} 台在线，${joinedCount} 个房间已加入，另有 ${pendingCount} 项申请待确认。`
      : `当前组网运行正常。${devices.length} 台设备中 ${onlineDevices} 台在线，${joinedCount} 个房间已加入，无待确认申请。`;

  async function decideRoom(item: PendingRoomRequest, approve: boolean) {
    if (!approve && !window.confirm(`拒绝加入「${item.roomName}」的申请？邀请名额会退回。`)) {
      return;
    }
    setBusy(item.key);
    setNotice(null);
    try {
      if (approve) {
        const errors = await api.centerRoomShareApprove(item.roomId, item.shareId);
        setNotice(
          errors > 0
            ? {
                kind: 'error',
                text: `申请已通过，但 ${errors} 台设备配置下发失败，可在房间页重试。`,
              }
            : { kind: 'info', text: '申请已通过，房间配置正在同步。' },
        );
      } else {
        await api.centerRoomShareReject(item.roomId, item.shareId);
        setNotice({ kind: 'info', text: '申请已拒绝，邀请名额已退回。' });
      }
      await load(true);
    } catch (e) {
      setNotice({ kind: 'error', text: errorText(e) });
    } finally {
      setBusy(null);
    }
  }

  async function decideFriend(requestId: number, usernameToDecide: string, accept: boolean) {
    setBusy(`friend:${requestId}`);
    setNotice(null);
    try {
      setFriends(await api.centerFriendRespond(requestId, accept));
      setNotice({
        kind: 'info',
        text: accept
          ? `你和 ${usernameToDecide} 已成为联系人。`
          : `已拒绝 ${usernameToDecide} 的联系人申请。`,
      });
      await load(true);
    } catch (e) {
      setNotice({ kind: 'error', text: errorText(e) });
    } finally {
      setBusy(null);
    }
  }

  return (
    <main className="hearth-page hearth-home-page gm-page gm-home-page">
      {notice && (
        <div className={`hearth-inline-notice is-${notice.kind}`} role="status">
          <span>{notice.text}</span>
          <button type="button" onClick={() => setNotice(null)} aria-label="关闭提示">
            <HearthIcon name="x" size={15} />
          </button>
        </div>
      )}

      <header className="gm-page-head">
        <div>
          <h1>网络概览</h1>
          <p>查看当前组网、账号房间与设备状态。</p>
        </div>
        <div className="gm-head-actions">
          <button className="hearth-soft-button" type="button" onClick={onOpenDevices}>
            <HearthIcon name="device" size={17} />
            查看设备
          </button>
          <button className="hearth-button" type="button" onClick={() => onOpenRoom()}>
            进入房间管理
            <HearthIcon name="arrow" size={17} />
          </button>
        </div>
      </header>

      <div className="gm-overview-grid">
        <section className="gm-hero-card">
          <div className="gm-hero-copy">
            <span className="gm-status-kicker">
              <i className={connected ? 'gm-status-dot' : 'gm-status-dot is-idle'} aria-hidden="true" />
              当前状态
              <strong>{connectionText}</strong>
            </span>
            <h2>
              {connected ? (
                <>
                  组网已连接，
                  <br />
                  <span>房间配置运行中。</span>
                </>
              ) : (
                <>
                  组网尚未连接，
                  <br />
                  <span>配置仍可管理。</span>
                </>
              )}
            </h2>
            <p>{lead}</p>
            <div className="gm-hero-actions">
              <button
                className="hearth-button"
                type="button"
                onClick={() =>
                  pendingCount > 0
                    ? document
                        .getElementById('hearth-home-responses')
                        ?.scrollIntoView({ behavior: 'smooth', block: 'center' })
                    : onOpenRoom()
                }
              >
                {pendingCount > 0 ? '处理待确认申请' : '打开房间'}
                <HearthIcon name="arrow" size={17} />
              </button>
              <button className="hearth-text-action" type="button" onClick={onOpenFriends}>
                查看联系人
                <HearthIcon name="chevron" size={16} />
              </button>
            </div>
            <p className="gm-hero-footnote">
              <HearthIcon name="shield" size={15} />
              登录不会自动发起组网；进入已加入的房间后开始连接。
            </p>
          </div>
          <div className="gm-hero-art" aria-hidden="true">
            <svg viewBox="0 0 390 250">
              <circle cx="258" cy="126" r="114" fill="var(--gm-art-orb)" />
              <circle
                cx="258"
                cy="126"
                r="84"
                fill="none"
                stroke="var(--gm-art-ring)"
                strokeWidth="1.5"
                strokeDasharray="3 8"
              />
              <circle cx="258" cy="126" r="55" fill="var(--gm-art-core)" />
              <path
                d="M131 76 208 122 298 85 318 171 236 204 208 122 131 76Z M208 122 236 204 M208 122 298 85"
                fill="none"
                stroke="var(--gm-art-line)"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
              <circle cx="131" cy="76" r="12" fill="var(--gm-surface)" />
              <circle cx="131" cy="76" r="6.5" fill="#fbbc04" />
              <circle cx="298" cy="85" r="12" fill="var(--gm-surface)" />
              <circle cx="298" cy="85" r="6.5" fill="#ea6b62" />
              <circle cx="236" cy="204" r="12" fill="var(--gm-surface)" />
              <circle cx="236" cy="204" r="6.5" fill="#8e6be8" />
              <circle cx="318" cy="171" r="12" fill="var(--gm-surface)" />
              <circle cx="318" cy="171" r="6.5" fill="#1a73e8" />
              <circle cx="208" cy="122" r="25" fill="var(--gm-art-surface)" />
              <circle cx="208" cy="122" r="15" fill="var(--gm-art-primary)" />
              <path
                d="M202 122h12M208 116v12"
                fill="none"
                stroke="#fff"
                strokeWidth="2.2"
                strokeLinecap="round"
              />
            </svg>
          </div>
        </section>

        <aside className="gm-card gm-control-card">
          <div className="gm-card-head gm-control-head">
            <span className="gm-icon-tile">
              <HearthIcon name="shield" size={22} />
            </span>
            <div>
              <h2>控制面</h2>
              <p>中心服务连接状态</p>
            </div>
            <span className="gm-badge is-blue">
              <i aria-hidden="true" />
              已连接
            </span>
          </div>
          <dl className="gm-info-list">
            <div>
              <dt>配置来源</dt>
              <dd>仅使用中心下发</dd>
            </div>
            <div>
              <dt>当前会话</dt>
              <dd>已登录</dd>
            </div>
            <div>
              <dt>组网状态</dt>
              <dd>{connectionText}</dd>
            </div>
          </dl>
        </aside>

        <div className="gm-stat-row">
          <article className="gm-card gm-stat-card">
            <span className="gm-icon-tile is-purple">
              <HearthIcon name="rooms" size={23} />
            </span>
            <div>
              <div className="gm-stat-line">
                <strong>{joinedCount}</strong>
                <span>间</span>
              </div>
              <p>已加入房间</p>
              <small>只读共享与待确认申请不计入</small>
            </div>
          </article>
          <article className="gm-card gm-stat-card">
            <span className="gm-icon-tile is-purple">
              <HearthIcon name="device" size={23} />
            </span>
            <div>
              <div className="gm-stat-line">
                <strong>{devices.length}</strong>
                <span>台</span>
              </div>
              <p>已登记设备</p>
              <small>
                {onlineDevices} 台在线 · {Math.max(0, devices.length - onlineDevices)} 台离线
              </small>
            </div>
          </article>
          <article className="gm-card gm-stat-card">
            <span className="gm-icon-tile is-amber">
              <HearthIcon name="clock" size={23} />
            </span>
            <div>
              <div className="gm-stat-line">
                <strong>{pendingCount}</strong>
                <span>项</span>
              </div>
              <p>待确认申请</p>
              <small>{pendingCount > 0 ? '需要房主或你确认' : '当前无需处理'}</small>
            </div>
          </article>
        </div>

        <section className="gm-card gm-recent-card">
          <div className="gm-card-head">
            <div>
              <h2>最近使用的房间</h2>
              <p>快速回到当前已加入的房间</p>
            </div>
            <button className="hearth-text-action" type="button" onClick={() => onOpenRoom()}>
              全部房间
              <HearthIcon name="chevron" size={15} />
            </button>
          </div>

          {showcaseRooms.length > 0 ? (
            <div className="gm-recent-list">
              {showcaseRooms.map((room) => {
                const onlyView = isViewShare(room);
                const requested = isRequestedShare(room);
                return (
                  <button
                    className="gm-recent-room"
                    type="button"
                    key={room.network_id}
                    onClick={() => onOpenRoom(room.network_id)}
                  >
                    <span className="gm-room-glyph" aria-hidden="true">
                      <HearthIcon
                        name={onlyView || requested ? 'lock' : room.shared ? 'friends' : 'rooms'}
                        size={22}
                      />
                    </span>
                    <span className="gm-recent-copy">
                      <span className="gm-recent-title">
                        <strong>{room.display_name}</strong>
                        <em className="gm-badge is-blue">
                          {onlyView ? '只读共享' : requested ? '待确认' : '已加入'}
                        </em>
                        {!room.shared && <em className="gm-badge is-purple">房主</em>}
                      </span>
                      <small>
                        {onlyView
                          ? '只读共享 · 不显示连接详情'
                          : requested
                            ? '等待房主确认'
                            : `${room.online_member_count} / ${room.member_count} 位成员在线`}
                      </small>
                    </span>
                    <span className="gm-recent-action">管理房间</span>
                  </button>
                );
              })}
            </div>
          ) : (
            <button className="gm-empty-row" type="button" onClick={() => onOpenRoom()}>
              <span className="gm-room-glyph">
                <HearthIcon name="plus" size={22} />
              </span>
              <span>
                <strong>尚未加入房间</strong>
                <small>前往房间页创建房间，或使用邀请码加入。</small>
              </span>
              <HearthIcon name="chevron" size={18} />
            </button>
          )}

          <p className="gm-inline-note">
            <HearthIcon name="info" size={15} />
            待确认申请不显示成员、地址或连接详情，也不计入房间成员数量。
          </p>
        </section>

        <section
          className="gm-card gm-response-card"
          id="hearth-home-responses"
          aria-labelledby="hearth-response-title"
        >
          <div className="gm-card-head">
            <div>
              <h2 id="hearth-response-title">
                待确认申请
                {pendingCount > 0 && <span className="gm-count-badge">{pendingCount}</span>}
              </h2>
              <p>房间加入申请与联系人申请</p>
            </div>
            <button className="hearth-text-action" type="button" onClick={onOpenNotifications}>
              全部通知
              <HearthIcon name="chevron" size={15} />
            </button>
          </div>

          <div className="gm-request-list">
            {pendingRooms.slice(0, 3).map((item) => (
              <article className="gm-request-item is-amber" key={item.key}>
                <span className="gm-icon-tile is-amber">
                  <HearthIcon name="clock" size={19} />
                </span>
                <div className="gm-request-copy">
                  <strong>申请加入「{item.roomName}」</strong>
                  <small>房主确认后才会下发房间配置</small>
                </div>
                <div className="gm-request-actions">
                  <button
                    className="hearth-button hearth-button-compact"
                    type="button"
                    disabled={busy === item.key}
                    onClick={() => void decideRoom(item, true)}
                  >
                    {busy === item.key ? '处理中' : '允许'}
                  </button>
                  <button
                    className="hearth-decide-button"
                    type="button"
                    disabled={busy === item.key}
                    onClick={() => void decideRoom(item, false)}
                  >
                    拒绝
                  </button>
                </div>
              </article>
            ))}

            {outgoingRequests
              .slice(0, Math.max(0, 3 - pendingRooms.length))
              .map((room) => (
                <article className="gm-request-item is-amber" key={`outgoing:${room.network_id}`}>
                  <span className="gm-icon-tile is-amber">
                    <HearthIcon name="clock" size={19} />
                  </span>
                  <div className="gm-request-copy">
                    <strong>申请加入「{room.display_name}」</strong>
                    <small>等待房主确认 · 通过后才会下发房间配置</small>
                  </div>
                  <div className="gm-request-actions">
                    <button
                      className="hearth-decide-button"
                      type="button"
                      onClick={() => onOpenRoom(room.network_id)}
                    >
                      查看
                    </button>
                  </div>
                </article>
              ))}

            {incomingFriends
              .slice(
                0,
                Math.max(1, 4 - pendingRooms.length - outgoingRequests.length),
              )
              .map((request) => (
                <article className="gm-request-item" key={`friend:${request.request_id}`}>
                  <span
                    className="gm-avatar"
                    aria-hidden="true"
                  >
                    {request.username.slice(0, 1)}
                  </span>
                  <div className="gm-request-copy">
                    <strong>{request.username}</strong>
                    <small>{request.message || '申请添加你为联系人'}</small>
                  </div>
                  <div className="gm-request-actions">
                    <button
                      className="hearth-button hearth-button-compact"
                      type="button"
                      disabled={busy === `friend:${request.request_id}`}
                      onClick={() =>
                        void decideFriend(request.request_id, request.username, true)
                      }
                    >
                      接受
                    </button>
                    <button
                      className="hearth-decide-button"
                      type="button"
                      disabled={busy === `friend:${request.request_id}`}
                      onClick={() =>
                        void decideFriend(request.request_id, request.username, false)
                      }
                    >
                      拒绝
                    </button>
                  </div>
                </article>
              ))}

            {!loading && pendingCount === 0 && (
              <div className="gm-empty-state">
                <span className="gm-icon-tile">
                  <HearthIcon name="check" size={20} />
                </span>
                <div>
                  <strong>当前无待确认申请</strong>
                  <p>新的加入申请会显示在此处，确认前不计入房间成员。</p>
                </div>
              </div>
            )}
            {loading && pendingCount === 0 && (
              <div className="gm-empty-state">
                <div>
                  <strong>正在读取申请…</strong>
                </div>
              </div>
            )}
          </div>

          <div className="gm-response-summary">
            <button type="button" onClick={onOpenFriends}>
              <span className="gm-avatar-stack" aria-hidden="true">
                {visibleFriends.length === 0 ? (
                  <i>你</i>
                ) : (
                  visibleFriends.map((friend) => (
                    <i key={friend.user_id}>{friend.username.slice(0, 1)}</i>
                  ))
                )}
              </span>
              <span>
                <strong>{friends?.friends.length ?? 0} 位联系人</strong>
                <small>{onlineFriends} 位在线</small>
              </span>
              <HearthIcon name="chevron" size={15} />
            </button>
            <button type="button" onClick={onOpenSettings}>
              <HearthIcon name="settings" size={16} />
              客户端设置
            </button>
          </div>
        </section>
      </div>

      <p className="gm-page-footnote">
        <span>{dateLabel}</span>
        <span>客户端只使用中心下发的服务器组与配置。</span>
      </p>
    </main>
  );
}
