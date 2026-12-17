import { useCallback, useEffect, useRef, useState } from 'react';
import QRCode from 'qrcode';

import { api, errorText } from '../api';
import { NetworkHistory } from '../components/NetworkHistory';
import { ServiceShortcuts } from '../components/ServiceShortcuts';
import { HearthIcon } from '../components/HearthIcon';
import { formatBytes, formatMs } from '../format';
import { costKind } from '../types';
import type {
  CenterCreatedRoomInviteState,
  CenterNetworkState,
  CenterRoomInviteUseState,
  CenterRoomInviteState,
  CenterRoomMemberState,
  CenterRoomMembersState,
  CenterRoomNetworkState,
  CenterRoomState,
  CenterServerGroupState,
  CenterState,
  RouteCost,
} from '../types';

const COST_LABEL: Record<string, string> = {
  local: '本机',
  p2p: '直连',
  relay: '中继',
  unknown: '未知',
};

function costLabel(cost: RouteCost | undefined): string {
  return COST_LABEL[costKind(cost)] ?? '未知';
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

function inviteTime(unix: number): string {
  if (!unix) return '—';
  return new Date(unix * 1000).toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

function formatLastSeen(raw?: string | null): string {
  const text = raw?.trim();
  if (!text) return '—';
  const parsed = new Date(text);
  if (Number.isNaN(parsed.getTime())) return text;
  return parsed.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

function formatClientVersion(raw?: string | null): string {
  const version = raw?.trim();
  if (!version) return '—';
  return /^easytier\b/i.test(version) ? version : `EasyTier ${version}`;
}

function inviteStateText(invite: CenterRoomInviteState): string {
  if (invite.revoked) return '已吊销';
  if (invite.expires_at * 1000 <= Date.now()) return '已过期';
  if (invite.max_uses > 0 && invite.used_count >= invite.max_uses) return '已用完';
  return `${inviteTime(invite.expires_at)} 到期`;
}

/** 邀请码使用记录的状态文案。 */
function inviteUseStatusText(status: string): string {
  switch (status) {
    case 'active':
      return '已加入';
    case 'pending':
      return '待确认';
    case 'rejected':
      return '已拒绝';
    default:
      return status || '未知';
  }
}

/** 使用记录对应的共享状态文案。 */
function inviteUseShareText(state: string | null | undefined): string {
  switch (state) {
    case 'requested':
      return '等待加入';
    case 'pending':
      return '等待确认';
    case 'active':
      return '共享生效';
    case 'revoked':
      return '已撤销';
    case 'left':
      return '已退出';
    default:
      return '—';
  }
}

function roomStateLabel(room: CenterRoomState): string {
  if (room.shared) {
    if (room.share_access === 'view') return '只读共享';
    if (room.share_state === 'requested') return '待房主确认';
    // 共享房间在「已加入」区展示：共享是否生效用「同步中」区分，
    // 不再是含混的「已共享」。
    return room.share_state === 'active' ? '已加入' : '同步中';
  }
  return room.joined ? '已加入' : '未加入';
}

/** 通过邀请码提交、还在等房主确认的申请。 */
function isRequestedShare(room: CenterRoomState): boolean {
  return room.shared === true && room.share_state === 'requested';
}

/** 只读共享：房间信息可见，但没有下发配置，不能加入组网。 */
function isViewShare(room: CenterRoomState): boolean {
  return room.shared === true && room.share_access === 'view';
}

function canConnectRoom(room: CenterRoomState): boolean {
  return room.joined && !isViewShare(room) && !isRequestedShare(room);
}

interface Props {
  themeKey: 'light' | 'dark';
  onOpenKernels?: () => void;
  onOpenDiagnostics?: () => void;
  onLoggedOut?: () => void;
  /** 组网状态变化时同步顶层连接胶囊。 */
  onCenterChange?: (state: CenterState) => void;
  /** 通知中心点击后要定位的房间；消费后由父组件清空。 */
  navTarget?: string | null;
  onTargetConsumed?: () => void;
}

/**
 * 房间设置：重命名与删除。
 *
 * 只在房主自己的房间渲染；保存后把新视图交给父组件更新列表，
 * 删除成功后由父组件移除卡片并提示。
 */
function RoomSettingsPanel({
  room,
  onRenamed,
  onDeleted,
  onClose,
}: {
  room: CenterRoomState;
  onRenamed?: (room: CenterRoomState) => void;
  onDeleted?: (room: CenterRoomState) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState(room.display_name);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [rotating, setRotating] = useState(false);
  const [rotateMsg, setRotateMsg] = useState<string | null>(null);

  async function rename() {
    const next = name.trim();
    if (!next) {
      setErr('房间名不能为空');
      return;
    }
    if (next === room.display_name) {
      onClose();
      return;
    }
    setBusy(true);
    setErr(null);
    setSaved(false);
    try {
      const updated = await api.centerRoomRename(room.network_id, next);
      setName(updated.display_name);
      setSaved(true);
      onRenamed?.(updated);
      window.setTimeout(() => setSaved(false), 1800);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function rotateSecret() {
    if (
      !window.confirm(
        `轮换「${room.display_name}」的网络密钥？\n\n所有成员与联系人共享需要在重连后使用新密钥；本机已加入时也需断开并重新连接组网。此操作不可撤销。`,
      )
    ) {
      return;
    }
    setRotating(true);
    setErr(null);
    setRotateMsg(null);
    try {
      const outcome = await api.centerRoomRotateSecret(room.network_id);
      const parts = ['密钥已轮换。'];
      if (outcome.shares_synced > 0) {
        parts.push(`已重新下发 ${outcome.shares_synced} 个联系人共享。`);
      }
      if (outcome.share_errors > 0) {
        parts.push(`${outcome.share_errors} 个共享设备同步失败，会在下次同步时重试。`);
      }
      if (outcome.reconnect_required) {
        parts.push('本机或成员需要断开并重新连接组网后才会使用新密钥。');
      }
      setRotateMsg(parts.join(''));
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setRotating(false);
    }
  }

  async function remove() {
    if (
      !window.confirm(
        `删除房间「${room.display_name}」？\n\n所有成员会被移出，联系人共享设备也会同步移除。此操作不可恢复。`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErr(null);
    try {
      await api.centerRoomDelete(room.network_id);
      onDeleted?.(room);
    } catch (e) {
      setErr(errorText(e));
      setBusy(false);
    }
  }

  return (
    <div className="room-settings">
      <p className="dim small">
        此房间归属于你的账号。当前版本不支持转让房主；若账号无法登录，其他成员无法管理该房间。
        请妥善保管密码，忘记密码可联系管理员重置。
      </p>
      <form
        className="room-settings-row"
        onSubmit={(e) => {
          e.preventDefault();
          void rename();
        }}
      >
        <label className="room-settings-field">
          <span className="field-label">房间名称</span>
          <input
            value={name}
            maxLength={40}
            onChange={(e) => setName(e.target.value)}
            aria-label="房间名称"
          />
        </label>
        <button className="primary small" type="submit" disabled={busy || !name.trim()}>
          {busy ? '处理中…' : '保存名称'}
        </button>
        <button className="ghost small" type="button" disabled={busy} onClick={onClose}>
          收起
        </button>
      </form>
      {saved && <p className="dim small">房间名称已更新。</p>}
      {err && <div className="banner banner-error">{err}</div>}
      <div className="room-rotate">
        <div>
          <div className="room-rotate-title">轮换网络密钥</div>
          <p className="dim small">
            重新生成房间密钥；成员与联系人共享会在重连后使用新密钥。
          </p>
          {rotateMsg && <p className="small room-rotate-msg">{rotateMsg}</p>}
        </div>
        <button
          className="ghost small"
          type="button"
          disabled={busy || rotating}
          onClick={() => void rotateSecret()}
        >
          {rotating ? '轮换中…' : '轮换密钥'}
        </button>
      </div>
      <div className="room-danger">
        <div>
          <div className="room-danger-title">删除房间</div>
          <p className="dim small">
            成员会被移出，联系人共享会同步撤销，本机若已加入也会离开该网络。
          </p>
        </div>
        <button className="danger small" type="button" disabled={busy} onClick={() => void remove()}>
          删除房间
        </button>
      </div>
    </div>
  );
}

/** 单个房间的运行态卡片：虚拟 IP、在线设备、直连 / 中继、网关与流量。 */
function RoomCard({
  room,
  live,
  connected,
  busy,
  highlighted,
  onAction,
  onEnter,
  onChanged,
  onRenamed,
  onDeleted,
}: {
  room: CenterRoomState;
  live?: CenterRoomNetworkState;
  connected: boolean;
  busy: boolean;
  highlighted?: boolean;
  onAction: (room: CenterRoomState, action: 'join' | 'leave') => void;
  onEnter?: (room: CenterRoomState) => void;
  onChanged?: () => void;
  onRenamed?: (room: CenterRoomState) => void;
  onDeleted?: (room: CenterRoomState) => void;
}) {
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [membersOpen, setMembersOpen] = useState(false);
  const [members, setMembers] = useState<CenterRoomMembersState | null>(null);
  const [membersBusy, setMembersBusy] = useState(false);
  const [membersErr, setMembersErr] = useState<string | null>(null);
  const [membersNotice, setMembersNotice] = useState<string | null>(null);
  const [editingMember, setEditingMember] = useState<string | null>(null);
  const [editIp, setEditIp] = useState('');
  const [editNote, setEditNote] = useState('');
  const [savingMember, setSavingMember] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [deciding, setDeciding] = useState<Record<string, boolean>>({});
  const [inviteOpen, setInviteOpen] = useState(false);
  const [invites, setInvites] = useState<CenterRoomInviteState[] | null>(null);
  const [inviteBusy, setInviteBusy] = useState(false);
  const [inviteErr, setInviteErr] = useState<string | null>(null);
  const [inviteHours, setInviteHours] = useState(24);
  const [inviteUses, setInviteUses] = useState(1);
  const [inviteApproval, setInviteApproval] = useState(true);
  const [createdInvite, setCreatedInvite] =
    useState<CenterCreatedRoomInviteState | null>(null);
  const [inviteCopied, setInviteCopied] = useState(false);
  const [useOpen, setUseOpen] = useState<string | null>(null);
  const [useList, setUseList] = useState<CenterRoomInviteUseState[] | null>(null);
  const [useBusy, setUseBusy] = useState(false);
  const [useErr, setUseErr] = useState<string | null>(null);
  const [resyncing, setResyncing] = useState(false);
  const [resyncMsg, setResyncMsg] = useState<string | null>(null);
  const inviteQrRef = useRef<HTMLCanvasElement>(null);
  const owner = room.is_owner ?? !room.shared;
  const peers = live?.peers ?? [];
  const userPeers = peers.filter((p) => p.role !== 'server');
  const gateways = peers.length - userPeers.length;
  const direct = userPeers.filter(
    (p) => costKind(p.cost) === 'p2p' || costKind(p.cost) === 'local',
  ).length;
  const relay = userPeers.filter((p) => costKind(p.cost) === 'relay').length;
  const ip = live?.virtual_ipv4 ?? room.virtual_ipv4 ?? '—';
  const peerStats = live
    ? live.peers_sampled
      ? `${userPeers.length}`
      : '—'
    : '—';
  const pathStats = live
    ? live.peers_sampled
      ? `${direct} / ${relay}`
      : '—'
    : '—';
  const gatewayStats = live
    ? live.peers_sampled
      ? `${gateways}`
      : '—'
    : '—';
  const traffic = !live
    ? '—'
    : !live.traffic_sampled
      ? '未采样'
      : `${formatBytes(live.rx_bytes)} ↓ · ${formatBytes(live.tx_bytes)} ↑`;

  // 邀请码明文只在这个组件里保留一次；二维码只编码邀请码本身。
  useEffect(() => {
    const canvas = inviteQrRef.current;
    if (!canvas || !createdInvite?.code) return;
    void QRCode.toCanvas(canvas, createdInvite.code, {
      width: 132,
      margin: 1,
      color: { dark: '#000000', light: '#ffffff' },
    }).catch(() => {
      /* 二维码画不出来时仍可复制邀请码 */
    });
  }, [createdInvite?.code]);

  async function loadInvites() {
    setInvites(await api.centerRoomInvites(room.network_id));
  }

  /** 房主重试房间内所有下发失败的共享。 */
  async function resyncShares() {
    setResyncing(true);
    setResyncMsg(null);
    try {
      const out = await api.centerRoomShareResync(room.network_id);
      const parts = [];
      if (out.synced > 0) parts.push(`已重新下发 ${out.synced} 台设备。`);
      if (out.sync_errors > 0) {
        parts.push(`${out.sync_errors} 台仍失败，请确认对方在线后重试。`);
      }
      if (parts.length === 0) parts.push('没有待同步的设备。');
      setResyncMsg(parts.join(''));
      onChanged?.();
      if (membersOpen) {
        setMembers(await api.centerRoomMembers(room.network_id));
      }
    } catch (e) {
      setResyncMsg(errorText(e));
    } finally {
      setResyncing(false);
    }
  }

  /** 展开/收起某个邀请码的使用记录。 */
  async function toggleUses(inviteId: string) {
    if (useOpen === inviteId) {
      setUseOpen(null);
      return;
    }
    setUseOpen(inviteId);
    setUseList(null);
    setUseErr(null);
    setUseBusy(true);
    try {
      setUseList(await api.centerRoomInviteUses(room.network_id, inviteId));
    } catch (e) {
      setUseErr(errorText(e));
    } finally {
      setUseBusy(false);
    }
  }

  async function toggleInvites() {
    if (inviteOpen) {
      setCreatedInvite(null);
      setInviteCopied(false);
      setInviteOpen(false);
      return;
    }
    setInviteOpen(true);
    setInviteBusy(true);
    setInviteErr(null);
    try {
      await loadInvites();
    } catch (e) {
      setInviteErr(errorText(e));
    } finally {
      setInviteBusy(false);
    }
  }

  async function createInvite() {
    setInviteBusy(true);
    setInviteErr(null);
    setCreatedInvite(null);
    setInviteCopied(false);
    try {
      const next = await api.centerRoomInviteCreate(
        room.network_id,
        inviteHours,
        inviteUses,
        inviteApproval,
      );
      setCreatedInvite(next);
      await loadInvites();
    } catch (e) {
      setInviteErr(errorText(e));
    } finally {
      setInviteBusy(false);
    }
  }

  async function copyInvite() {
    if (!createdInvite) return;
    try {
      await navigator.clipboard.writeText(createdInvite.code);
      setInviteCopied(true);
      window.setTimeout(() => setInviteCopied(false), 1800);
    } catch {
      /* 剪贴板被拒绝时保留明文，用户可手动选中 */
    }
  }

  async function revokeInvite(invite: CenterRoomInviteState) {
    if (!window.confirm('吊销这个邀请码？已通过它加入的设备会被移出房间。')) return;
    setInviteBusy(true);
    setInviteErr(null);
    try {
      await api.centerRoomInviteRevoke(room.network_id, invite.invite_id);
      if (createdInvite?.invite.invite_id === invite.invite_id) {
        setCreatedInvite(null);
        setInviteCopied(false);
      }
      await loadInvites();
      if (membersOpen) {
        setMembers(await api.centerRoomMembers(room.network_id));
      }
      onChanged?.();
    } catch (e) {
      setInviteErr(errorText(e));
    } finally {
      setInviteBusy(false);
    }
  }

  async function toggleMembers() {
    if (membersOpen) {
      setMembersOpen(false);
      setEditingMember(null);
      setMembersNotice(null);
      return;
    }
    setMembersOpen(true);
    setMembersBusy(true);
    setMembersErr(null);
    setMembersNotice(null);
    try {
      setMembers(await api.centerRoomMembers(room.network_id));
    } catch (e) {
      setMembersErr(errorText(e));
    } finally {
      setMembersBusy(false);
    }
  }

  async function removeShare(member: CenterRoomMemberState) {
    if (member.friend_user_id == null) return;
    const who = member.friend_username ?? member.name;
    const prompt =
      member.kind === 'invite'
        ? `将 ${who} 移出房间？中心会刷新成员配置；已建立的连接将在设备下次同步或重连时失效。`
        : `撤销对 ${who} 的共享？中心会从托管配置中移除该设备；已建立的连接将在对方下次同步或重连时失效。`;
    if (!window.confirm(prompt)) return;
    setRemoving(member.key);
    setMembersErr(null);
    setMembersNotice(null);
    try {
      await api.centerRoomUnshare(room.network_id, member.friend_user_id);
      setMembers(await api.centerRoomMembers(room.network_id));
      onChanged?.();
    } catch (e) {
      setMembersErr(errorText(e));
    } finally {
      setRemoving(null);
    }
  }

  /** 官方成员（设备 / 邀请码入网）直接移出；共享成员仍走撤销共享。 */
  async function removeMember(member: CenterRoomMemberState) {
    if (member.friend_user_id != null) {
      await removeShare(member);
      return;
    }
    if (
      !window.confirm(
        `将 ${member.name} 移出房间？中心会刷新成员配置；已建立的连接将在设备下次同步或重连时失效。`,
      )
    ) {
      return;
    }
    setRemoving(member.key);
    setMembersErr(null);
    setMembersNotice(null);
    try {
      await api.centerRoomMemberRemove(room.network_id, member.key);
      setMembers(await api.centerRoomMembers(room.network_id));
      onChanged?.();
    } catch (e) {
      setMembersErr(errorText(e));
    } finally {
      setRemoving(null);
    }
  }

  /** 房主编辑成员的固定虚拟 IP 与备注；只提交发生变化的字段。 */
  async function saveMember(member: CenterRoomMemberState) {
    const nextIp = editIp.trim();
    const nextNote = editNote.trim();
    const patch: { virtualIpv4?: string; note?: string } = {};
    if (nextIp !== (member.fixed_ipv4 ?? '').trim()) patch.virtualIpv4 = nextIp;
    if (nextNote !== (member.note ?? '').trim()) patch.note = nextNote;
    if (Object.keys(patch).length === 0) {
      setEditingMember(null);
      return;
    }
    setSavingMember(member.key);
    setMembersErr(null);
    setMembersNotice(null);
    try {
      const out = await api.centerRoomMemberUpdate(
        room.network_id,
        member.key,
        patch,
      );
      setEditingMember(null);
      setMembers(await api.centerRoomMembers(room.network_id));
      onChanged?.();
      if (out.sync_errors > 0) {
        setMembersNotice(
          `成员信息已保存，但有 ${out.sync_errors} 台共享设备的配置下发失败，可稍后点击「重试下发」。`,
        );
      } else {
        setMembersNotice('成员信息已保存。');
      }
    } catch (e) {
      setMembersErr(errorText(e));
    } finally {
      setSavingMember(null);
    }
  }

  /** 房主处理一条加入申请。通过后才会有配置下发。 */
  async function decideRequest(member: CenterRoomMemberState, approve: boolean) {
    if (!member.share_id) return;
    const who = member.friend_username ?? member.name;
    if (
      !approve &&
      !window.confirm(`拒绝 ${who} 加入「${room.display_name}」？邀请名额会退回。`)
    ) {
      return;
    }
    setDeciding((d) => ({ ...d, [member.key]: true }));
    setMembersErr(null);
    try {
      if (approve) {
        const errors = await api.centerRoomShareApprove(
          room.network_id,
          member.share_id,
        );
        setMembers(await api.centerRoomMembers(room.network_id));
        await loadInvites();
        onChanged?.();
        if (errors > 0) {
          setMembersErr(
            `已通过，但 ${errors} 台设备的配置下发失败，可点击「重试下发」重试。`,
          );
        }
      } else {
        await api.centerRoomShareReject(room.network_id, member.share_id);
        setMembers(await api.centerRoomMembers(room.network_id));
        await loadInvites();
        onChanged?.();
      }
    } catch (e) {
      setMembersErr(errorText(e));
      // 另一台设备已处理/来宾已撤回时，刷新后让过期申请行消失。
      try {
        setMembers(await api.centerRoomMembers(room.network_id));
        await loadInvites();
      } catch {
        /* 会话失效时由上层处理 */
      }
    } finally {
      setDeciding((d) => {
        const next = { ...d };
        delete next[member.key];
        return next;
      });
    }
  }

  return (
    <section
      className={`gm-card gm-room-card room-card${highlighted ? ' is-highlight' : ''}`}
      id={`room-${room.network_id}`}
    >
      <div className="room-card-head">
        <div className="room-card-title">
          <span
            className={`gm-room-card-glyph${
              isRequestedShare(room) ? ' is-amber' : isViewShare(room) ? ' is-muted' : ''
            }`}
            aria-hidden="true"
          >
            <HearthIcon
              name={isRequestedShare(room) || isViewShare(room) ? 'lock' : 'rooms'}
              size={23}
            />
          </span>
          <div className="gm-room-card-heading">
          <div className="room-name-row">
            <span className="room-name">{room.display_name}</span>
            {room.shared && (
              <span className="badge badge-shared">
                {room.invited ? '邀请加入' : '联系人共享'}
              </span>
            )}
            <span className={`badge${room.joined ? ' badge-ok' : ''}`}>
              {roomStateLabel(room)}
            </span>
            {owner && <span className="badge badge-ok">房主</span>}
            {!room.shared && (room.pending_request_count ?? 0) > 0 && (
              <span className="badge badge-shared">
                {room.pending_request_count} 个申请待确认
              </span>
            )}
            {!room.shared && (room.sync_failed_count ?? 0) > 0 && (
              <span className="badge badge-warn">
                {room.sync_failed_count} 台同步失败
              </span>
            )}
          </div>
          <div className="room-meta">
            {room.shared
              ? isRequestedShare(room)
                ? `已申请加入 · 房主 ${room.owner_username ?? '—'}`
                : room.invited
                  ? `受邀加入 · 房主 ${room.owner_username ?? '—'}`
                  : `来自联系人 ${room.owner_username ?? '—'}`
              : owner
                ? '你是房主 · 属于本账号'
                : '属于本账号'}
            {room.shared ? ' · 只有房主可管理' : ''}
            {!room.shared && room.virtual_cidr ? ` · ${room.virtual_cidr}` : ''}
            {room.server_group
              ? ` · 服务器组：${room.server_group.name}（${room.server_group.enabled_node_count} 个节点）`
              : ''}
          </div>
          </div>
        </div>
        <div className="room-card-actions">
          {!room.shared && (
            <button
              className="ghost small"
              type="button"
              onClick={() => setSettingsOpen((open) => !open)}
              aria-expanded={settingsOpen}
            >
              设置
            </button>
          )}
          {!room.shared && (
            <button
              className="ghost small"
              type="button"
              onClick={() => void toggleInvites()}
            >
              邀请
            </button>
          )}
          {canConnectRoom(room) && !connected && onEnter && (
            <button
              className="primary small"
              type="button"
              disabled={busy}
              onClick={() => onEnter(room)}
            >
              进入房间
            </button>
          )}
          {!room.shared && (room.sync_failed_count ?? 0) > 0 && (
            <button
              className="ghost small"
              type="button"
              disabled={resyncing}
              onClick={() => void resyncShares()}
            >
              {resyncing ? '同步中…' : '重试同步'}
            </button>
          )}
          {!isRequestedShare(room) && (
            <button
              className="ghost small"
              type="button"
              onClick={() => void toggleMembers()}
            >
              成员
              {members
                ? ` ${members.members.filter((m) => m.kind !== 'request').length}`
                : room.member_count > 0
                  ? ` ${room.member_count}`
                  : ''}
            </button>
          )}
          {isRequestedShare(room) ? (
            <button
              className="ghost small"
              type="button"
              disabled={busy}
              title="撤回加入申请，邀请名额会退回"
              onClick={() => onAction(room, 'leave')}
            >
              撤回申请
            </button>
          ) : isViewShare(room) ? (
            <button
              className="ghost small"
              type="button"
              disabled={busy}
              title="将此只读共享从列表移除"
              onClick={() => onAction(room, 'leave')}
            >
              移除
            </button>
          ) : room.joined ? (
            <button
              className="ghost small"
              type="button"
              disabled={busy}
              onClick={() => onAction(room, 'leave')}
            >
              退出
            </button>
          ) : (
            <button
              className="primary small"
              type="button"
              disabled={busy}
              onClick={() => onAction(room, 'join')}
            >
              加入
            </button>
          )}
        </div>
      </div>

      {resyncMsg && <p className="room-sync-msg">{resyncMsg}</p>}

      {settingsOpen && !room.shared && (
        <RoomSettingsPanel
          room={room}
          onRenamed={onRenamed}
          onDeleted={onDeleted}
          onClose={() => setSettingsOpen(false)}
        />
      )}

      {!isViewShare(room) && !isRequestedShare(room) && (
        <div className="room-stat-grid">
          <div>
            <div className="field-label">虚拟 IP</div>
            <div className="room-stat-value mono">{ip}</div>
          </div>
          <div>
            <div className="field-label">在线设备</div>
            <div className="room-stat-value">{peerStats}</div>
          </div>
          <div>
            <div className="field-label">直连 / 中继</div>
            <div className="room-stat-value">{pathStats}</div>
          </div>
          <div>
            <div className="field-label">接入网关</div>
            <div className="room-stat-value">{gatewayStats}</div>
          </div>
          <div>
            <div className="field-label">流量（收 / 发）</div>
            <div className="room-stat-value room-stat-traffic">{traffic}</div>
          </div>
        </div>
      )}

      {!isViewShare(room) && !isRequestedShare(room) && userPeers.length > 0 && (
        <div className="peer-list">
          {userPeers.map((peer) => (
            <div className="peer-row" key={peer.key}>
              <span className="peer-dot" aria-hidden="true" />
              <span className="peer-name">{peer.hostname ?? '未命名设备'}</span>
              <span className="peer-meta">
                {costLabel(peer.cost)} · {formatMs(peer.latency_ms)}
              </span>
            </div>
          ))}
        </div>
      )}

      {isViewShare(room) && (
        <p className="dim small">
          只读共享：可以查看房间信息，不能加入组网。需要访问请让房主改为「可加入」。
        </p>
      )}

      {isRequestedShare(room) && (
        <p className="dim small">
          加入申请已提交，等待房主确认。通过后会自动下发配置并显示在已加入房间中。
        </p>
      )}
      {!isViewShare(room) && room.joined && live?.peers_sampled && userPeers.length === 0 && (
        <p className="dim small">暂无其他设备在线。</p>
      )}
      {!isViewShare(room) && room.joined && !live && connected && (
        <p className="dim small">组网已连接，正在等待中心下发该房间配置…</p>
      )}
      {!isViewShare(room) && room.joined && !live && !connected && (
        <p className="dim small">组网未连接。</p>
      )}

      {inviteOpen && (
        <div className="room-invites">
          <div className="room-invites-head">
            <span>邀请码</span>
            <span className="dim small">发给对方，输入后即可加入这个房间</span>
          </div>
          {inviteErr && <div className="banner banner-error">{inviteErr}</div>}

          <div className="invite-create-row">
            <label>
              <span className="field-label">有效期</span>
              <select
                value={inviteHours}
                onChange={(e) => setInviteHours(Number(e.target.value))}
              >
                <option value={1}>1 小时</option>
                <option value={24}>24 小时</option>
                <option value={72}>3 天</option>
                <option value={168}>7 天</option>
              </select>
            </label>
            <label>
              <span className="field-label">可用次数</span>
              <select
                value={inviteUses}
                onChange={(e) => setInviteUses(Number(e.target.value))}
              >
                <option value={1}>1 次</option>
                <option value={2}>2 次</option>
                <option value={5}>5 次</option>
                <option value={10}>10 次</option>
                <option value={50}>50 次</option>
              </select>
            </label>
            <button
              className="primary small"
              type="button"
              disabled={inviteBusy}
              onClick={() => void createInvite()}
            >
              {inviteBusy ? '生成中…' : '生成邀请码'}
            </button>
            <label className="invite-approval-check">
              <input
                type="checkbox"
                checked={inviteApproval}
                onChange={(e) => setInviteApproval(e.target.checked)}
              />
              <span>
                加入需我确认
                <span className="dim small">通过后才下发配置</span>
              </span>
            </label>
          </div>

          {createdInvite && (
            <div className="invite-created">
              <div className="invite-created-main">
                <div className="field-label">邀请码（只显示这一次）</div>
                <div className="invite-code mono">{createdInvite.code}</div>
                <div className="invite-created-actions">
                  <button className="small" type="button" onClick={() => void copyInvite()}>
                    {inviteCopied ? '已复制 ✓' : '复制'}
                  </button>
                  <span className="dim small">
                    {createdInvite.invite.max_uses} 次 ·{' '}
                    {createdInvite.invite.requires_approval
                      ? '加入需确认 · '
                      : ''}
                    {inviteTime(createdInvite.invite.expires_at)} 到期
                  </span>
                </div>
              </div>
              <canvas ref={inviteQrRef} width={132} height={132} />
            </div>
          )}

          {inviteBusy && !invites && <p className="dim small">正在读取邀请码…</p>}
          {invites && invites.length === 0 && (
            <p className="dim small">暂无邀请码。</p>
          )}
          {invites && invites.length > 0 && (
            <div className="invite-list">
              {invites.map((invite) => {
                // 名额用完或已过期时仍允许吊销：吊销会一并取消待确认申请并退回名额。
                const dead = invite.revoked;
                return (
                  <div className="invite-item" key={invite.invite_id}>
                    <div className="invite-row">
                      <div className="invite-main">
                        <span className="invite-usage">
                          已用 {invite.used_count}/{invite.max_uses}
                          {invite.requires_approval && (
                            <span className="badge invite-approval-badge">需确认</span>
                          )}
                        </span>
                        <span className="dim small">{inviteStateText(invite)}</span>
                      </div>
                      <div className="invite-actions">
                        <button
                          className="ghost small"
                          type="button"
                          disabled={useBusy && useOpen === invite.invite_id}
                          onClick={() => void toggleUses(invite.invite_id)}
                        >
                          {useOpen === invite.invite_id ? '收起' : '记录'}
                        </button>
                        {!dead && (
                          <button
                            className="ghost small"
                            type="button"
                            disabled={inviteBusy}
                            onClick={() => void revokeInvite(invite)}
                          >
                            吊销
                          </button>
                        )}
                      </div>
                    </div>
                    {useOpen === invite.invite_id && (
                      <div className="invite-uses">
                        {useBusy && <p className="dim small">正在读取记录…</p>}
                        {useErr && <div className="banner banner-error">{useErr}</div>}
                        {!useBusy && useList && useList.length === 0 && (
                          <p className="dim small">该邀请码暂无使用记录。</p>
                        )}
                        {!useBusy &&
                          useList?.map((use, idx) => (
                            <div
                              className="invite-use-row"
                              key={`${use.username}-${use.created_at}-${idx}`}
                            >
                              <span className="invite-use-name">
                                {use.username}
                                <span className="dim small"> · {use.device_name}</span>
                              </span>
                              <span className="badge">
                                {inviteUseStatusText(use.status)}
                              </span>
                              <span className="dim small">
                                {inviteUseShareText(use.share_state)}
                              </span>
                              <span className="dim small">{inviteTime(use.updated_at)}</span>
                            </div>
                          ))}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {membersOpen && !isRequestedShare(room) && (
        <div className="room-members">
          {membersBusy && <p className="dim small">正在读取成员…</p>}
          {membersNotice && <div className="banner banner-success">{membersNotice}</div>}
          {membersErr && <div className="banner banner-error">{membersErr}</div>}
          {members && members.members.length === 0 && (
            <p className="dim small">该房间暂无成员。</p>
          )}
          {members?.members.map((member) => {
            const peer = userPeers.find(
              (p) => member.virtual_ipv4 && p.ipv4 === member.virtual_ipv4,
            );
            const route = member.is_self
              ? '本机'
              : peer
                ? `${costLabel(peer.cost)} · ${formatMs(peer.latency_ms)}`
                : member.online
                  ? '路径未知'
                  : '—';
            const canEdit =
              members.can_manage &&
              member.editable !== false &&
              !isViewShare(room) &&
              member.kind !== 'request';
            const showAddress = !isViewShare(room);
            const showDetails =
              !isViewShare(room) &&
              member.kind !== 'request' &&
              (members.can_manage ||
                Boolean(member.os || member.version || member.last_seen || member.note));
            const editing = editingMember === member.key;
            return (
              <div
                className={`member-row${
                  member.kind === 'request' ? ' is-request' : ''
                }`}
                key={member.key}
              >
                {member.kind === 'request' ? (
                  <span className="member-request-glyph" aria-hidden="true">
                    <HearthIcon name="rooms" size={17} />
                  </span>
                ) : (
                  <span
                    className={`member-dot${member.online ? ' is-online' : ''}`}
                    aria-hidden="true"
                  />
                )}
                <div className="member-main">
                  {member.kind === 'request' ? (
                    <>
                      <div className="member-name-row">
                        <span className="member-name">新的加入申请</span>
                        <span className="badge badge-shared">待确认</span>
                      </div>
                      <div className="member-meta">
                        申请加入当前房间，需房主确认后才下发配置
                      </div>
                    </>
                  ) : (
                    <>
                      <div className="member-name-row">
                        <span className="member-name">{member.name}</span>
                        {member.is_self && <span className="badge badge-ok">本机</span>}
                        {member.kind === 'friend' && !member.is_self && (
                          <span className="badge badge-shared">联系人共享</span>
                        )}
                        {member.kind === 'friend' && member.share_access === 'view' && (
                          <span className="badge">只读</span>
                        )}
                        {member.kind === 'invite' && <span className="badge">邀请码</span>}
                        {showAddress && member.fixed_ipv4 && (
                          <span className="badge">固定 IP</span>
                        )}
                        {member.kind !== 'device' &&
                          member.share_state === 'pending' && (
                            <span
                              className={`badge${member.sync_failed ? ' badge-warn' : ''}`}
                            >
                              {member.sync_failed ? '同步失败' : '同步中'}
                            </span>
                          )}
                      </div>
                      <div className="member-meta">
                        {member.online ? '在线' : '离线'}
                        {showAddress && (
                          <>
                            {' '}
                            · {member.virtual_ipv4 ?? '—'} · {route}
                          </>
                        )}
                        {!member.is_self && member.friend_username
                          ? ` · ${member.kind === 'friend' ? '联系人' : '账号'} ${member.friend_username}`
                          : ''}
                      </div>
                      {showDetails && (
                        <div className="member-details">
                          <span>
                            <em>系统</em>
                            {member.os || '—'}
                          </span>
                          <span>
                            <em>版本</em>
                            {formatClientVersion(member.version)}
                          </span>
                          <span>
                            <em>最后在线</em>
                            {formatLastSeen(member.last_seen)}
                          </span>
                          {members.can_manage && (
                            <span className="member-note">
                              <em>备注</em>
                              {member.note || '未填写'}
                            </span>
                          )}
                        </div>
                      )}
                      {canEdit && editing && (
                        <div className="member-edit-panel">
                          <div className="member-edit-fields">
                            <label>
                              <span>固定虚拟 IP</span>
                              <input
                                value={editIp}
                                onChange={(event) => setEditIp(event.target.value)}
                                placeholder="留空恢复自动分配"
                                autoComplete="off"
                                spellCheck={false}
                              />
                            </label>
                            <label>
                              <span>成员备注</span>
                              <input
                                value={editNote}
                                onChange={(event) => setEditNote(event.target.value)}
                                placeholder="仅房主可见，最多 60 字"
                                maxLength={60}
                                autoComplete="off"
                              />
                            </label>
                          </div>
                          <p className="member-edit-hint">
                            当前地址 {member.virtual_ipv4 ?? '未分配'}。留空 IP 将恢复自动分配；修改后中心会校验网段与冲突。
                          </p>
                          <div className="member-edit-actions">
                            <button
                              className="primary small"
                              type="button"
                              disabled={savingMember === member.key}
                              onClick={() => void saveMember(member)}
                            >
                              {savingMember === member.key ? '保存中…' : '保存'}
                            </button>
                            <button
                              className="ghost small"
                              type="button"
                              disabled={savingMember === member.key}
                              onClick={() => {
                                setEditingMember(null);
                                setMembersErr(null);
                              }}
                            >
                              取消
                            </button>
                          </div>
                        </div>
                      )}
                    </>
                  )}
                </div>
                {members.can_manage &&
                  member.kind === 'request' &&
                  member.share_id && (
                    <div className="member-actions">
                      <button
                        className="primary small"
                        type="button"
                        disabled={deciding[member.key]}
                        onClick={() => void decideRequest(member, true)}
                      >
                        {deciding[member.key] ? '处理中…' : '允许'}
                      </button>
                      <button
                        className="ghost small"
                        type="button"
                        disabled={deciding[member.key]}
                        onClick={() => void decideRequest(member, false)}
                      >
                        拒绝
                      </button>
                    </div>
                  )}
                {members.can_manage &&
                  member.kind !== 'request' &&
                  member.share_id &&
                  member.share_state === 'pending' && (
                    <div className="member-actions">
                      <button
                        className="ghost small"
                        type="button"
                        disabled={deciding[member.key]}
                        title="重新下发这个房间的配置"
                        onClick={() => void decideRequest(member, true)}
                      >
                        {deciding[member.key] ? '重试中…' : '重试下发'}
                      </button>
                    </div>
                  )}
                {!editing &&
                  (canEdit || (members.can_manage && member.removable)) && (
                    <div className="member-actions">
                      {canEdit && (
                        <button
                          className="ghost small"
                          type="button"
                          onClick={() => {
                            setEditingMember(member.key);
                            setEditIp(member.fixed_ipv4 ?? '');
                            setEditNote(member.note ?? '');
                            setMembersErr(null);
                            setMembersNotice(null);
                          }}
                        >
                          编辑成员
                        </button>
                      )}
                      {members.can_manage && member.removable && (
                        <button
                          className="ghost small"
                          type="button"
                          disabled={removing === member.key}
                          onClick={() => void removeMember(member)}
                        >
                          {removing === member.key
                            ? '处理中…'
                            : member.kind === 'friend'
                              ? '撤销共享'
                              : '移出'}
                        </button>
                      )}
                    </div>
                  )}
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

/**
 * 组网页。
 *
 * 只展示关键信息：账号名（即组网内名称）、连接状态、虚拟 IP、在线设备、
 * 接入网关与我的房间。好友共享房间单独成组，只允许退出。
 */
export function CenterView({
  themeKey,
  onOpenKernels,
  onOpenDiagnostics,
  onLoggedOut,
  onCenterChange,
  navTarget,
  onTargetConsumed,
}: Props) {
  const [state, setState] = useState<CenterState | null>(null);
  const [network, setNetwork] = useState<CenterNetworkState | null>(null);
  const [rooms, setRooms] = useState<CenterRoomState[]>([]);
  const [roomName, setRoomName] = useState('');
  const [serverGroups, setServerGroups] = useState<CenterServerGroupState[]>([]);
  const [serverGroupId, setServerGroupId] = useState('');
  const [inviteCode, setInviteCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [kernelReady, setKernelReady] = useState<boolean | null>(null);
  const [highlightRoom, setHighlightRoom] = useState<string | null>(null);
  const [activeRoomId, setActiveRoomId] = useState<string | null>(null);
  /** 未加入房间的「设置」面板；已加入房间的面板由 RoomCard 自己管理。 */
  const [settingsFor, setSettingsFor] = useState<string | null>(null);
  const firstLoad = useRef(true);
  const connectPromise = useRef<Promise<boolean> | null>(null);
  /** 同一时刻只跑一轮刷新；期间的新请求在末尾补跑一次，避免请求叠加。 */
  const refreshInFlight = useRef<Promise<void> | null>(null);
  const refreshQueued = useRef(false);
  /** 显式连接/断开或状态落盘时递增，旧刷新结果不得覆盖新状态。 */
  const stateEpoch = useRef(0);
  /** 父组件每次渲染都会传新回调；用 ref 固定，避免登录失效时 effect 循环。 */
  const onLoggedOutRef = useRef(onLoggedOut);
  useEffect(() => {
    onLoggedOutRef.current = onLoggedOut;
  }, [onLoggedOut]);
  const onCenterChangeRef = useRef(onCenterChange);
  useEffect(() => {
    onCenterChangeRef.current = onCenterChange;
  }, [onCenterChange]);
  const onTargetConsumedRef = useRef(onTargetConsumed);
  useEffect(() => {
    onTargetConsumedRef.current = onTargetConsumed;
  }, [onTargetConsumed]);

  useEffect(() => {
    let alive = true;
    void api
      .kernels()
      .then((list) => {
        if (alive) setKernelReady(list.some((k) => k.supported && k.version === '2.7.1'));
      })
      .catch(() => {
        if (alive) setKernelReady(null);
      });
    return () => {
      alive = false;
    };
  }, []);

  const applyExplicitState = useCallback((next: CenterState) => {
    stateEpoch.current += 1;
    setState(next);
    onCenterChangeRef.current?.(next);
    if (!next.running) setNetwork(null);
  }, []);

  const refresh = useCallback(async () => {
    if (refreshInFlight.current) {
      refreshQueued.current = true;
      return refreshInFlight.current;
    }
    const run = (async () => {
      do {
        refreshQueued.current = false;
        const epoch = stateEpoch.current;
        try {
          const next = await api.centerStatus();
          // 刷新期间发生了显式连接/断开：丢弃这份旧快照。
          if (stateEpoch.current !== epoch) continue;
          setState(next);
          onCenterChangeRef.current?.(next);
          if (next.logged_in) {
            try {
              const nextRooms = await api.centerRooms();
              if (stateEpoch.current === epoch) setRooms(nextRooms);
            } catch {
              // 会话刚失效时下一轮会反映登录态。
            }
            try {
              const nextGroups = await api.centerServerGroups();
              if (stateEpoch.current === epoch) setServerGroups(nextGroups);
            } catch {
              if (stateEpoch.current === epoch) setServerGroups([]);
            }
          } else if (stateEpoch.current === epoch) {
            setRooms([]);
            setServerGroups([]);
          }
          if (stateEpoch.current !== epoch) continue;
          if (next.running) {
            try {
              const nextNetwork = await api.centerNetwork();
              if (stateEpoch.current === epoch) setNetwork(nextNetwork);
            } catch {
              // 网络尚未下发 / 内核正在启动：保留上一帧。
            }
          } else {
            setNetwork(null);
          }
        } catch (e) {
          if (firstLoad.current && stateEpoch.current === epoch) setErr(errorText(e));
        } finally {
          firstLoad.current = false;
        }
      } while (refreshQueued.current);
    })();
    refreshInFlight.current = run;
    try {
      await run;
    } finally {
      if (refreshInFlight.current === run) refreshInFlight.current = null;
    }
  }, []);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void refresh();
    }, 5_000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refresh();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [refresh]);

  useEffect(() => {
    setServerGroupId((current) => {
      if (
        current &&
        serverGroups.some((g) => g.group_id === current && g.available)
      ) {
        return current;
      }
      return serverGroups.find((g) => g.available)?.group_id ?? '';
    });
  }, [serverGroups]);

  // 通知点击后定位到对应房间。房间列表是异步加载的：找不到时保留 target，
// 等下一次 rooms 更新再试；找到后立刻通知父组件清空，避免 5s 轮询重复滚动。
  useEffect(() => {
    if (!navTarget) return;
    setActiveRoomId(navTarget);
    const el = document.getElementById(`room-${navTarget}`);
    if (!el) return;
    el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    setHighlightRoom(navTarget);
    const targetRoom = rooms.find((room) => room.network_id === navTarget);
    if (targetRoom && canConnectRoom(targetRoom)) void ensureConnected();
    onTargetConsumedRef.current?.();
    window.setTimeout(
      () => setHighlightRoom((current) => (current === navTarget ? null : current)),
      1_800,
    );
  }, [navTarget, rooms]);

  useEffect(() => {
    // 只依赖登录态本身：回调通过 ref 取最新值，避免父组件重渲染触发无限刷新。
    if (state && !state.logged_in) onLoggedOutRef.current?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state?.logged_in]);

  async function run(action: () => Promise<CenterState>, done: string) {
    setBusy(true);
    setErr(null);
    setInfo(null);
    try {
      const next = await action();
      applyExplicitState(next);
      setInfo(next.needs_admin ? null : done);
      await refresh();
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function retryWhileRegistering<T>(action: () => Promise<T>): Promise<T> {
    let last: unknown;
    // 首次连接中心时，内核要先向配置服务注册并等首份配置修订落盘；
    // 冷启动实测约需 3～5 秒，给足约 12 秒窗口再放弃。
    const maxAttempts = 16;
    for (let i = 0; i < maxAttempts; i += 1) {
      try {
        return await action();
      } catch (e) {
        last = e;
        if (
          !/(尚未在中心注册|尚未连接过中心)/.test(errorText(e)) ||
          i === maxAttempts - 1
        ) {
          throw e;
        }
        await delay(800);
      }
    }
    throw last;
  }

  async function ensureConnected(): Promise<boolean> {
    if (state?.running) return true;
    if (kernelReady === false) {
      setErr('运行组件 EasyTier 2.7.1 未安装，请先到「运行组件」页安装');
      return false;
    }
    if (connectPromise.current) return connectPromise.current;
    const attempt = (async () => {
      setConnecting(true);
      setInfo('正在请求管理员授权并启动 TUN 组网内核…');
      try {
        const next = await api.centerConnect();
        applyExplicitState(next);
        if (!next.running) {
          setInfo(null);
          if (!next.needs_admin) setErr('连接组网失败，请稍后重试');
          return false;
        }
        setInfo(null);
        void refresh();
        return true;
      } catch (e) {
        setInfo(null);
        setErr(errorText(e));
        return false;
      } finally {
        setConnecting(false);
      }
    })();
    connectPromise.current = attempt;
    try {
      return await attempt;
    } finally {
      if (connectPromise.current === attempt) connectPromise.current = null;
    }
  }

  async function disconnectCenter() {
    try {
      const next = await api.centerDisconnect();
      applyExplicitState(next);
    } catch {
      // 断开失败时保留上一帧真实运行态，用户可继续手动断开或重试。
    }
  }

  async function disconnectIfNoConnectableRooms(nextRooms: CenterRoomState[]) {
    if (nextRooms.some(canConnectRoom)) return;
    await disconnectCenter();
  }

  function enterRoom(room: CenterRoomState, scrollToCard = false) {
    setActiveRoomId(room.network_id);
    if (scrollToCard) {
      window.requestAnimationFrame(() => {
        document
          .getElementById(`room-${room.network_id}`)
          ?.scrollIntoView({ behavior: 'smooth', block: 'center' });
      });
    }
    if (canConnectRoom(room)) void ensureConnected();
  }

  async function createRoom() {
    const name = roomName.trim();
    if (!name) return;
    if (!serverGroupId) {
      setErr('请选择一个可用的服务器组');
      return;
    }
    const wasRunning = state?.running === true;
    setBusy(true);
    setErr(null);
    setInfo(null);
    try {
      if (!(await ensureConnected())) return;
      let room = await retryWhileRegistering(() =>
        api.centerRoomCreate(name, serverGroupId),
      );
      if (!room.joined) {
        try {
          room = await retryWhileRegistering(() => api.centerRoomJoin(room.network_id));
        } catch {
          // 创建成功但自动加入失败时，仍保留房间。
        }
      }
      setRoomName('');
      const nextRooms = [
        ...rooms.filter((r) => r.network_id !== room.network_id),
        room,
      ];
      setRooms(nextRooms);
      setInfo(
        room.joined
          ? `已创建房间「${room.display_name}」并加入`
          : `已创建房间「${room.display_name}」，请稍后点「加入」`,
      );
      await refresh();
      if (!room.joined && !wasRunning) await disconnectCenter();
    } catch (e) {
      setErr(errorText(e));
      if (!wasRunning) void disconnectCenter();
    } finally {
      setBusy(false);
    }
  }

  async function redeemInvite() {
    const code = inviteCode.trim();
    if (!code) return;
    const wasRunning = state?.running === true;
    setBusy(true);
    setErr(null);
    setInfo(null);
    try {
      if (!(await ensureConnected())) return;
      const room = await retryWhileRegistering(() =>
        api.centerRoomInviteRedeem(code),
      );
      setInviteCode('');
      const nextRooms = [
        ...rooms.filter((r) => r.network_id !== room.network_id),
        room,
      ];
      setRooms(nextRooms);
      setInfo(
        isRequestedShare(room)
          ? `已申请加入「${room.display_name}」，等待房主确认`
          : room.joined
            ? `已通过邀请加入「${room.display_name}」`
            : `邀请码已兑换，正在同步「${room.display_name}」`,
      );
      await refresh();
      if (!canConnectRoom(room) && !wasRunning) await disconnectCenter();
    } catch (e) {
      setErr(errorText(e));
      if (!wasRunning) void disconnectCenter();
    } finally {
      setBusy(false);
    }
  }

  async function roomAction(room: CenterRoomState, action: 'join' | 'leave') {
    const ownsRoom = room.is_owner ?? !room.shared;
    const wasRunning = state?.running === true;
    if (
      action === 'leave' &&
      ownsRoom &&
      !window.confirm(
        `退出「${room.display_name}」？退出后本机离开房间，但你仍是房主，可以随时重新加入或在设置中删除房间。`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErr(null);
    setInfo(null);
    try {
      if (action === 'join' && !(await ensureConnected())) return;
      const call =
        action === 'join'
          ? () => api.centerRoomJoin(room.network_id)
          : () => api.centerRoomLeave(room.network_id);
      const next = action === 'join' ? await retryWhileRegistering(call) : await call();
      let nextRooms: CenterRoomState[];
      if (room.shared) {
        nextRooms = rooms.filter((r) => r.network_id !== room.network_id);
        setRooms(nextRooms);
        setInfo(
          isRequestedShare(room)
            ? `已撤回加入「${room.display_name}」的申请`
            : `已退出「${room.display_name}」`,
        );
      } else {
        nextRooms = rooms.map((r) => (r.network_id === next.network_id ? next : r));
        setRooms(nextRooms);
        setInfo(
          action === 'join'
            ? `已加入「${room.display_name}」`
            : ownsRoom
              ? `已退出「${room.display_name}」（你仍是房主）`
              : `已退出「${room.display_name}」`,
        );
      }
      if (action === 'leave' && activeRoomId === room.network_id) {
        setActiveRoomId(null);
      }
      await refresh();
      if (action === 'leave') await disconnectIfNoConnectableRooms(nextRooms);
    } catch (e) {
      setErr(errorText(e));
      if (action === 'join' && !wasRunning) void disconnectCenter();
    } finally {
      setBusy(false);
    }
  }

  function roomRenamed(next: CenterRoomState) {
    setRooms((list) =>
      list.map((r) => (r.network_id === next.network_id ? next : r)),
    );
    setInfo(`房间已重命名为「${next.display_name}」`);
    void refresh();
  }

  function roomDeleted(room: CenterRoomState) {
    const nextRooms = rooms.filter((r) => r.network_id !== room.network_id);
    setRooms(nextRooms);
    if (activeRoomId === room.network_id) setActiveRoomId(null);
    setSettingsFor(null);
    setInfo(`已删除房间「${room.display_name}」`);
    void refresh();
    void disconnectIfNoConnectableRooms(nextRooms);
  }

  if (!state) {
    return (
      <main className="hearth-page hearth-room-page gm-page gm-room-page">
        <section className="hearth-panel hearth-loading-panel">
          <span className="hearth-soft-icon">
            <HearthIcon name="refresh" size={19} />
          </span>
          <div>
            <strong>正在读取房间与连接状态…</strong>
            <p>只会展示中心下发并允许展示的信息。</p>
          </div>
        </section>
        {err && <div className="hearth-inline-notice is-error">{err}</div>}
      </main>
    );
  }

  const liveRooms = network?.rooms ?? [];
  // 只读共享也要出现在「好友共享」分组里，按已加入展示；但它没有下发配置，
  // 不参与组网统计与采样完整性判断。
  const joinedRooms = rooms.filter(
    (r) => r.joined || isViewShare(r) || isRequestedShare(r),
  );
  const joinableRooms = rooms.filter(
    (r) => !r.joined && !isViewShare(r) && !isRequestedShare(r),
  );
  const ownJoined = joinedRooms.filter((r) => !r.shared);
  const sharedJoined = joinedRooms.filter((r) => r.shared);
  const orderedJoined = [...ownJoined, ...sharedJoined];

  const liveFor = (room: CenterRoomState): CenterRoomNetworkState | undefined => {
    const exact = liveRooms.find(
      (live) => live.network_name && live.network_name === room.network_name,
    );
    if (exact) return exact;
    // 只有实例名缺失时才敢按唯一实例兜底。名字不同说明它很可能是
    // 另一个房间（刚退出/刚切换）的残留，不能拿来填当前房间。
    if (joinedRooms.length === 1 && liveRooms.length === 1) {
      const only = liveRooms[0];
      if (!only.network_name) return only;
    }
    return undefined;
  };

  // 顶部汇总只统计「已加入且拿到了对应运行态」的房间，避免把刚退出的
  // 残留实例算进来；任一房间未采样时显示「— / 未采样」，不把缺失当 0。
  const joinedLive = joinedRooms
    .filter(canConnectRoom)
    .map((room) => ({ room, live: liveFor(room) }));
  const controlReady = !!network?.sampled;
  const allPeersSampled =
    joinedLive.length > 0 && joinedLive.every((item) => item.live?.peers_sampled);
  const allTrafficSampled =
    joinedLive.length > 0 && joinedLive.every((item) => item.live?.traffic_sampled);
  const totalUsers = joinedLive.reduce(
    (sum, item) =>
      sum +
      (item.live?.peers_sampled
        ? item.live.peers.filter((p) => p.role !== 'server').length
        : 0),
    0,
  );
  const totalRx = joinedLive.reduce(
    (sum, item) => sum + (item.live?.traffic_sampled ? item.live.rx_bytes : 0),
    0,
  );
  const totalTx = joinedLive.reduce(
    (sum, item) => sum + (item.live?.traffic_sampled ? item.live.tx_bytes : 0),
    0,
  );
  const metricsReady = state.running && controlReady;
  const usersText = metricsReady && allPeersSampled ? `${totalUsers}` : '—';
  const anyTrafficSampled = joinedLive.some((item) => item.live?.traffic_sampled);
  const trafficText =
    joinedLive.length === 0 || !state.running
      ? '—'
      : !controlReady
        ? '等待下发'
        : allTrafficSampled
          ? `${formatBytes(totalRx)} ↓ · ${formatBytes(totalTx)} ↑`
          : anyTrafficSampled
            ? '部分未采样'
            : '未采样';

  const activeRoom =
    joinedRooms.find((room) => room.network_id === activeRoomId) ??
    joinedRooms[0] ??
    null;
  const activeLive = activeRoom ? liveFor(activeRoom) : undefined;
  const pendingTotal =
    rooms
      .filter((room) => !room.shared)
      .reduce((sum, room) => sum + (room.pending_request_count ?? 0), 0) +
    rooms.filter(isRequestedShare).length;
  const ownerCount = rooms.filter((room) => room.is_owner ?? !room.shared).length;
  const activeOnline = activeLive?.peers_sampled
    ? activeLive.peers.filter((peer) => peer.role !== 'server').length
    : activeRoom?.online_member_count ?? 0;
  const activeRole = !activeRoom
    ? '未选择房间'
    : activeRoom.shared
      ? activeRoom.share_access === 'view'
        ? '只读共享'
        : `来自 ${activeRoom.owner_username ?? '联系人'}`
      : activeRoom.is_owner ?? !activeRoom.shared
        ? '房主 · 当前账号创建'
        : '账号房间';

  return (
    <main className="hearth-page hearth-room-page gm-page gm-room-page">
      {!state.logged_in ? (
        <section className="hearth-panel hearth-loading-panel">
          <span className="hearth-soft-icon">
            <HearthIcon name="lock" size={19} />
          </span>
          <div>
            <strong>请先登录中心</strong>
            <p>房间与连接信息只会在登录后读取。</p>
          </div>
        </section>
      ) : (
        <>
          <header className="gm-page-head">
            <div>
              <h1>房间</h1>
              <p>创建、加入并管理虚拟网络房间，配置始终由中心下发。</p>
            </div>
            <div className="gm-head-actions">
              <button
                className="hearth-soft-button"
                type="button"
                onClick={() => document.getElementById('hearth-room-invite-input')?.focus()}
              >
                <HearthIcon name="mail" size={17} />
                加入房间
              </button>
              <button
                className="hearth-button"
                type="button"
                onClick={() => document.getElementById('hearth-room-name-input')?.focus()}
              >
                <HearthIcon name="plus" size={17} />
                创建房间
              </button>
            </div>
          </header>

          <div className="gm-room-toolbar">
            <div className="gm-filter-chips" aria-label="房间统计">
              <span className="gm-filter-chip is-active">
                全部 <strong>{rooms.length}</strong>
              </span>
              <span className="gm-filter-chip">
                已加入 <strong>{joinedLive.length}</strong>
              </span>
              <span className="gm-filter-chip">
                待确认 <strong>{pendingTotal}</strong>
              </span>
            </div>
            <span className="gm-soft-note">
              <HearthIcon name="shield" size={16} />
              仅使用中心下发的服务器组
            </span>
          </div>

          <section className={`gm-room-status-strip${state.running ? ' is-connected' : ''}`}>
            <div className="gm-room-status-main">
              <span className="gm-room-status-icon">
                <HearthIcon name={state.running ? 'activity' : 'wifi'} size={23} />
              </span>
              <div>
                <strong>
                  {state.running ? '组网运行中' : '组网未连接'}
                  {activeRoom ? ` · ${activeRoom.display_name}` : ' · 尚未选择房间'}
                </strong>
                <p>
                  {activeRoom
                    ? isViewShare(activeRoom)
                      ? '只读共享，不显示连接详情'
                      : isRequestedShare(activeRoom)
                        ? `来自 ${activeRoom.owner_username ?? '联系人'} · 等待房主确认`
                        : `${activeRole} · ${activeOnline} 位成员在线`
                    : '进入已加入的房间后开始连接，登录不会自动发起组网。'}
                </p>
              </div>
            </div>
            <dl className="gm-room-status-metrics">
              <div>
                <dt>已加入房间</dt>
                <dd>{joinedLive.length}</dd>
              </div>
              <div>
                <dt>在线设备</dt>
                <dd>{usersText}</dd>
              </div>
              <div>
                <dt>待确认申请</dt>
                <dd>{pendingTotal}</dd>
              </div>
              <div>
                <dt>收发流量</dt>
                <dd>{trafficText}</dd>
              </div>
            </dl>
            <div className="gm-room-status-actions">
              {onOpenDiagnostics && (
                <button
                  className="hearth-text-action"
                  type="button"
                  onClick={onOpenDiagnostics}
                >
                  运行连接诊断
                </button>
              )}
              {state.running && (
                <button
                  className="hearth-soft-button hearth-button-compact"
                  type="button"
                  disabled={busy}
                  onClick={() => void run(api.centerDisconnect, '已断开组网')}
                >
                  <HearthIcon name="wifi" size={16} />
                  断开组网
                </button>
              )}
            </div>
          </section>

          {err && <div className="hearth-inline-notice is-error">{err}</div>}
          {info && <div className="hearth-inline-notice is-info">{info}</div>}

          {kernelReady === false && (
            <div className="hearth-inline-notice is-error has-action">
              <span>
                <strong>运行组件未安装。</strong>
                客户端固定使用 EasyTier 2.7.1，安装后才能连接组网。
              </span>
              {onOpenKernels && (
                <button
                  className="hearth-button hearth-button-warm hearth-button-compact"
                  type="button"
                  onClick={onOpenKernels}
                >
                  安装运行组件
                </button>
              )}
            </div>
          )}

          {state.needs_admin && !state.running && (
            <div className="hearth-inline-notice is-error has-action">
              <span>
                <strong>TUN 组网内核尚未启动。</strong>
                进入房间时会按需申请管理员授权，无需重启客户端；若已取消授权，请重新授权并连接。若仍失败，请检查内核目录中的 wintun.dll 与残留虚拟网卡。
              </span>
              <button
                className="hearth-button hearth-button-warm hearth-button-compact"
                disabled={busy || connecting}
                type="button"
                onClick={() => void ensureConnected()}
              >
                {connecting ? '等待系统授权…' : '重新授权并连接'}
              </button>
            </div>
          )}

          <div className="gm-room-layout hearth-room-layout">
            <div className="gm-room-main-column hearth-room-main-column">
              <section className="gm-card gm-room-creator hearth-panel hearth-room-creator">
                <div className="hearth-section-top">
                  <div>
                    <span className="hearth-section-kicker">房间接入</span>
                    <h2>创建或加入房间</h2>
                  </div>
                  <span className="hearth-soft-count">{rooms.length} 个房间</span>
                </div>

                <div className="hearth-room-forms">
                  <form
                    className="hearth-room-form is-create"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void createRoom();
                    }}
                  >
                    <span className="hearth-form-icon">
                      <HearthIcon name="plus" size={17} />
                    </span>
                    <div className="hearth-room-fields">
                      <label>
                        <span>新房间名称</span>
                        <input
                          id="hearth-room-name-input"
                          value={roomName}
                          onChange={(e) => setRoomName(e.target.value)}
                          placeholder="例如：研发协作"
                          maxLength={40}
                        />
                      </label>
                      <label>
                        <span>服务器组</span>
                        <select
                          required
                          value={serverGroupId}
                          onChange={(e) => setServerGroupId(e.target.value)}
                          aria-label="选择用于组网的服务器组"
                        >
                          <option value="" disabled>
                            {serverGroups.length === 0
                              ? '中心暂未配置服务器组'
                              : '请选择可用的服务器组'}
                          </option>
                          {serverGroups.map((group) => (
                            <option
                              key={group.group_id}
                              value={group.group_id}
                              disabled={!group.available}
                            >
                              {group.name} ·{' '}
                              {group.available
                                ? `${group.enabled_node_count} 个 EasyTier 服务器节点`
                                : '暂无可用节点'}
                            </option>
                          ))}
                        </select>
                        <small>
                          {serverGroups.some((group) => group.available)
                            ? '服务器节点只能通过服务器组使用；房间会动态跟随组内全部可用节点。'
                            : '需要管理员先配置至少一个包含启用节点的服务器组。'}
                        </small>
                      </label>
                    </div>
                    <button
                      className="hearth-button hearth-button-warm hearth-button-compact"
                      type="submit"
                      disabled={busy || !roomName.trim() || !serverGroupId}
                    >
                      创建房间
                    </button>
                  </form>

                  <form
                    className="hearth-room-form"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void redeemInvite();
                    }}
                  >
                    <span className="hearth-form-icon is-butter">
                      <HearthIcon name="key" size={17} />
                    </span>
                    <label>
                      <span>房间邀请码</span>
                      <input
                        id="hearth-room-invite-input"
                        value={inviteCode}
                        onChange={(e) => setInviteCode(e.target.value)}
                        placeholder="输入邀请码"
                        maxLength={40}
                        autoComplete="off"
                        spellCheck={false}
                      />
                    </label>
                    <button
                      className="hearth-soft-button"
                      type="submit"
                      disabled={busy || !inviteCode.trim()}
                    >
                      加入房间
                    </button>
                  </form>
                </div>

                <p className="hearth-panel-note">
                  <HearthIcon name="shield" size={14} />
                  房间只使用中心下发的配置；邀请码由房主生成，兑换时不需要填写任何服务器地址。
                </p>
              </section>

              {joinedRooms.length > 1 && (
                <section className="gm-room-switcher hearth-room-switcher" aria-label="切换当前房间">
                  {orderedJoined.map((room, index) => (
                    <button
                      key={room.network_id}
                      type="button"
                      className={`hearth-room-switch${
                        activeRoom?.network_id === room.network_id ? ' is-active' : ''
                      }`}
                      onClick={() => enterRoom(room)}
                    >
                      <span className={`hearth-switch-glyph tone-${index % 3}`}>
                        <HearthIcon
                          name={isViewShare(room) ? 'lock' : 'rooms'}
                          size={17}
                        />
                      </span>
                      <span>
                        <strong>{room.display_name}</strong>
                        <small>
                          {isViewShare(room)
                            ? '只读共享'
                            : isRequestedShare(room)
                              ? '待确认'
                              : `${room.online_member_count} 位成员在线`}
                        </small>
                      </span>
                    </button>
                  ))}
                </section>
              )}

              {rooms.length === 0 && (
                <section className="gm-card gm-empty-panel hearth-empty-panel">
                  <span>
                    <HearthIcon name="rooms" size={28} />
                  </span>
                  <h2>暂无房间</h2>
                  <p>可在上方创建房间，或使用邀请码加入已有房间。创建后将在此处显示。</p>
                </section>
              )}

              {orderedJoined.length > 0 && (
                <div className="room-card-list hearth-room-card-list">
                  {orderedJoined.map((room) => (
                    <RoomCard
                      key={room.network_id}
                      room={room}
                      live={liveFor(room)}
                      connected={state.running}
                      busy={busy}
                      highlighted={
                        highlightRoom === room.network_id ||
                        (!highlightRoom && activeRoom?.network_id === room.network_id)
                      }
                      onAction={(r, action) => void roomAction(r, action)}
                      onEnter={(r) => enterRoom(r, true)}
                      onChanged={() => void refresh()}
                      onRenamed={roomRenamed}
                      onDeleted={roomDeleted}
                    />
                  ))}
                </div>
              )}

              {joinableRooms.length > 0 && (
                <section className="gm-card gm-unjoined-panel hearth-panel hearth-unjoined-panel">
                  <div className="hearth-section-top">
                    <div>
                      <span className="hearth-section-kicker">尚未加入</span>
                      <h2>可加入的房间</h2>
                    </div>
                    <span className="hearth-soft-count">{joinableRooms.length} 个</span>
                  </div>
                  <div className="hearth-unjoined-list">
                    {joinableRooms.map((room) => (
                      <div className="room-row-wrap" key={room.network_id}>
                        <div
                          className={`room-row hearth-unjoined-row${
                            highlightRoom === room.network_id ? ' is-highlight' : ''
                          }`}
                          id={`room-${room.network_id}`}
                        >
                          <span className="hearth-switch-glyph">
                            <HearthIcon name="rooms" size={18} />
                          </span>
                          <div className="room-main">
                            <div className="room-name">{room.display_name}</div>
                            <div className="room-meta">
                              {room.shared
                                ? '共享配置正在同步，请稍候'
                                : `${room.online_member_count} 位成员在线 · 共 ${room.member_count} 位成员`}
                              {!room.shared && (room.friend_share_count ?? 0) > 0
                                ? ` · 已共享给 ${room.friend_share_count} 位联系人`
                                : ''}
                            </div>
                          </div>
                          <span className="badge">
                            {room.shared ? '同步中' : '未加入'}
                          </span>
                          {!room.shared && <span className="badge badge-ok">房主</span>}
                          {!room.shared && (
                            <div className="room-row-actions">
                              <button
                                className="hearth-soft-button"
                                type="button"
                                aria-expanded={settingsFor === room.network_id}
                                onClick={() =>
                                  setSettingsFor((cur) =>
                                    cur === room.network_id ? null : room.network_id,
                                  )
                                }
                              >
                                设置
                              </button>
                              <button
                                className="hearth-button hearth-button-warm hearth-button-compact"
                                type="button"
                                disabled={busy}
                                onClick={() => void roomAction(room, 'join')}
                              >
                                加入房间
                              </button>
                            </div>
                          )}
                        </div>
                        {!room.shared && settingsFor === room.network_id && (
                          <RoomSettingsPanel
                            room={room}
                            onRenamed={roomRenamed}
                            onDeleted={roomDeleted}
                            onClose={() => setSettingsFor(null)}
                          />
                        )}
                      </div>
                    ))}
                  </div>
                </section>
              )}

              {ownerCount > 0 && (
                <p className="hearth-ownership-note">
                  <HearthIcon name="lock" size={14} />
                  你是 {ownerCount} 个房间的房主。房主身份绑定当前账号，当前版本不支持转让；账号异常时这些房间将无人管理。
                </p>
              )}
            </div>

            <aside className="gm-room-side-column hearth-room-side-column">
              <ServiceShortcuts
                rooms={rooms}
                connected={state.running}
                onNotice={setInfo}
                onLoggedOut={onLoggedOut}
              />
              <section className="gm-tip-card">
                <span className="gm-tip-icon">
                  <HearthIcon name="shield" size={24} />
                </span>
                <h2>配置由中心统一下发</h2>
                <p>
                  邀请码由房主生成。加入房间无需填写服务器地址或网络密钥，客户端也不会展示节点连接参数。
                </p>
                <div className="gm-tip-points">
                  <span>
                    <HearthIcon name="check" size={15} />
                    仅使用中心下发的配置
                  </span>
                  <span>
                    <HearthIcon name="check" size={15} />
                    进入房间后开始连接组网
                  </span>
                </div>
              </section>
              <div className="gm-room-utility hearth-room-utility">
                <button
                  className="hearth-soft-button"
                  type="button"
                  disabled={busy || state.running}
                  title={state.running ? '先断开组网再退出登录' : '退出中心登录'}
                  onClick={() => void run(api.centerLogout, '已退出中心登录')}
                >
                  <HearthIcon name="logout" size={15} />
                  退出登录
                </button>
                <span>退出登录前会先断开组网</span>
              </div>
            </aside>
          </div>

          {joinedLive.length === 0 && state.running && (
            <p className="hearth-room-hint">已连接，正在等待中心下发房间配置…</p>
          )}
          {state.running &&
            controlReady &&
            joinedLive.length > 0 &&
            (!allPeersSampled || !allTrafficSampled) && (
              <p className="hearth-room-hint">
                部分房间本轮未采样，设备与流量以各房间卡片为准。
              </p>
            )}

          <NetworkHistory
            loggedIn={state.logged_in}
            connected={state.running}
            rooms={rooms}
            themeKey={themeKey}
          />
        </>
      )}
    </main>
  );
}
