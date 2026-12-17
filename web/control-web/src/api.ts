const TOKEN_KEY = 'bintier-control-token'

export function getToken(): string | null {
  return localStorage.getItem(TOKEN_KEY)
}

export function setToken(token: string | null) {
  if (token) localStorage.setItem(TOKEN_KEY, token)
  else localStorage.removeItem(TOKEN_KEY)
}

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers)
  headers.set('Content-Type', 'application/json')
  const token = getToken()
  if (token) headers.set('Authorization', `Bearer ${token}`)

  const resp = await fetch(path, { ...init, headers })
  if (!resp.ok) {
    if (resp.status === 401 && token && path !== '/api/session') {
      window.dispatchEvent(new Event('bintier-unauthorized'))
    }
    let message = `请求失败 (${resp.status})`
    try {
      const body = await resp.json()
      if (body?.error) message = body.error
    } catch {
      /* 非 JSON 响应，保留默认文案 */
    }
    throw new ApiError(resp.status, message)
  }
  if (resp.status === 204) return undefined as T
  return (await resp.json()) as T
}

export interface Overview {
  online_devices: number
  servers: number
  web_ok: boolean
}

export interface ServerRow {
  device_ref: string
  user_id: number
  current: boolean
  online: boolean
  hostname: string | null
  alias: string | null
  version: string | null
  os: string | null
  last_seen_time: string | null
}

export interface ServerRoomInstance {
  network_id: string
  running: boolean
}

export interface Me {
  user_id: number
  username: string
  is_admin: boolean
}

export interface NetworkRow {
  user_id: number
  network_id: string
  display_name: string
  network_name: string
  networking_method: string
  virtual_cidr: string | null
  secure_mode: boolean
  member_count: number
  online_member_count: number
  server_group?: RoomServerGroupRow | null
}

export interface RoomServerGroupRow {
  group_id: string
  name: string
  enabled_node_count: number
  available: boolean
}

export interface ServerNodeRow {
  node_id: string
  name: string
  endpoint: string
  enabled: boolean
  kernel_version: string | null
  verified: boolean
  verified_at: number | null
  group_count: number
  groups?: { group_id: string; name: string }[]
  created_at: number
  updated_at: number
}

export type GlobalNetworkingMode = 'p2p_first' | 'relay_required'

export interface NetworkPolicyRow {
  mode: GlobalNetworkingMode
  updated_at: number | null
  gateway_enabled: boolean
  traffic_limits_available: boolean
  relay_required_available: boolean
  relay_required_reason: string | null
  bound_room_count: number
  unbound_room_count: number
  quota_protected_room_count: number
}

export interface OnlineMemberRow {
  member_ref: string
  network_id: string
  room_name: string
  account: string
  display_name: string
  os: string | null
  version: string | null
  last_seen_time: string | null
}

export interface ServerGroupNodeRow {
  node_id: string
  name: string
  enabled: boolean
}

export interface ServerGroupRow {
  group_id: string
  name: string
  description: string
  node_count: number
  enabled_node_count: number
  bound_room_count: number
  nodes: ServerGroupNodeRow[]
  created_at: number
  updated_at: number
}

export interface CreateNetworkInput {
  display_name: string
  server_group_id: string
}

export interface UpdateNetworkInput {
  display_name: string
}

export interface Member {
  member_ref: string
  hostname: string | null
  alias: string | null
  virtual_ipv4: string | null
  allocated_ipv4: string | null
  runtime_virtual_ipv4: string | null
  online: boolean
  version: string | null
  os: string | null
  last_seen_time: string | null
  note: string | null
  temporary: boolean
  credential_expiry_unix: number | null
  latency_ms?: number | null
  rx_bytes?: number
  tx_bytes?: number
}

export interface Credential {
  credential_ref: string
  expiry_unix: number
  reusable: boolean
  online_peers: number
}

export interface GeneratedInvite {
  ok: boolean
  credential_ref: string
  invite_code: string
  expiry_unix: number
  reusable: boolean
}

export interface AuditEntry {
  id: number
  ts: string
  actor_id: number | null
  actor: string
  action: string
  resource: string | null
  detail: string | null
  result: string
}

export interface AuditExportParams {
  from?: string
  to?: string
  format?: 'csv' | 'jsonl'
  limit?: number
}

export interface AuditExportFile {
  blob: Blob
  filename: string
  truncated: boolean
}

export interface UserRow {
  id: number
  username: string
  is_admin: boolean
  disabled?: boolean
  disabled_at?: string | null
  owned_rooms?: number
  max_owned_rooms?: number | null
  effective_max_owned_rooms?: number | null
  room_limit_source?: 'user' | 'tier'
  tier?: UserTier
  tier_expires_at?: number | null
}

export interface UserTier {
  tier_id: string
  name: string
  description: string
  max_owned_rooms: number
  max_room_members: number
  allow_all_server_groups: boolean
  server_group_ids: string[]
  upload_bps?: number | null
  download_bps?: number | null
  quota_bytes?: number | null
  quota_period?: 'daily' | 'monthly' | null
  over_quota?: 'block'
  is_default: boolean
  user_count: number
  created_at: number
  updated_at: number
}

export interface TrafficLimitCapability {
  available: boolean
  gateway_enabled: boolean
  enforcement_verified: boolean
}

export interface UserTierListResponse {
  tiers: UserTier[]
  capabilities?: {
    traffic_limits?: TrafficLimitCapability
  }
}

export interface UserTierInput {
  name: string
  description: string
  max_owned_rooms: number
  max_room_members: number
  allow_all_server_groups: boolean
  server_group_ids: string[]
  upload_bps?: number | null
  download_bps?: number | null
  quota_bytes?: number | null
  quota_period?: 'daily' | 'monthly' | null
}

export interface UserDevice {
  name: string
  hostname: string
  os: string
  version: string
  online: boolean
  last_seen_time: string
}

export interface UserRoom {
  network_id: string
  display_name: string
  network_name: string
  member_count: number
  online_member_count: number
  secure_mode: boolean
}

export interface UserLogin {
  ts: string
  action: string
  result: string
}

export interface UserSession {
  id: string
  label: string
  current: boolean
  created_at: number
  last_seen: number
}

export interface UserDetail {
  user: UserRow
  devices: UserDevice[]
  rooms: UserRoom[]
  sessions: { active: number; last_seen: number; items: UserSession[] }
  logins: UserLogin[]
}

export const api = {
  login: (username: string, password: string) =>
    request<{ token: string; user_id: number; username: string; is_admin: boolean }>(
      '/api/session',
      {
        method: 'POST',
        body: JSON.stringify({ username, password }),
      },
    ),
  register: (username: string, password: string) =>
    request<{ token: string; user_id: number; username: string; is_admin: boolean }>(
      '/api/register',
      {
        method: 'POST',
        body: JSON.stringify({ username, password }),
      },
    ),
  me: () => request<Me>('/api/session/me'),
  users: () => request<{ users: UserRow[] }>('/api/users'),
  userTiers: () => request<UserTierListResponse>('/api/user-tiers'),
  createUserTier: (input: UserTierInput) =>
    request<{ tier: UserTier }>('/api/user-tiers', {
      method: 'POST',
      body: JSON.stringify(input),
    }),
  updateUserTier: (tierId: string, input: UserTierInput) =>
    request<{ tier: UserTier }>(`/api/user-tiers/${encodeURIComponent(tierId)}`, {
      method: 'PATCH',
      body: JSON.stringify(input),
    }),
  deleteUserTier: (tierId: string) =>
    request<{ ok: boolean }>(`/api/user-tiers/${encodeURIComponent(tierId)}`, {
      method: 'DELETE',
    }),
  createUser: (username: string, password: string) =>
    request<{ user: UserRow }>('/api/users', {
      method: 'POST',
      body: JSON.stringify({ username, password }),
    }),
  userDetail: (id: number) => request<UserDetail>(`/api/users/${id}`),
  resetUserPassword: (id: number, newPassword: string) =>
    request<{ ok: boolean; revoked: number; forced_offline?: number; disconnected?: number }>(`/api/users/${id}/password`, {
      method: 'POST',
      body: JSON.stringify({ new_password: newPassword }),
    }),
  revokeUserSession: (id: number, sessionId: string) =>
    request<{ ok: boolean; disconnected: number; forced_offline?: number }>(
      `/api/users/${id}/sessions/${encodeURIComponent(sessionId)}`,
      { method: 'DELETE' },
    ),
  revokeUserSessions: (id: number) =>
    request<{ ok: boolean; revoked: number; disconnected: number; forced_offline?: number }>(
      `/api/users/${id}/sessions/revoke-all`,
      { method: 'POST' },
    ),
  setUserDisabled: (id: number, disabled: boolean) =>
    request<{
      ok: boolean
      revoked?: number
      disconnected?: number
      forced_offline?: number
      released_forced_offline?: number
    }>(
      `/api/users/${id}/${disabled ? 'disable' : 'enable'}`,
      { method: 'POST' },
    ),
  setUserRoomLimit: (id: number, maxOwnedRooms: number | null) =>
    request<{ ok: boolean; user: UserRow }>(`/api/users/${id}/room-limit`, {
      method: 'PUT',
      body: JSON.stringify({ max_owned_rooms: maxOwnedRooms }),
    }),
  setUserTier: (id: number, tierId: string, durationSeconds: number | null) =>
    request<{ ok: boolean; user: UserRow }>(`/api/users/${id}/tier`, {
      method: 'PUT',
      body: JSON.stringify({ tier_id: tierId, duration_seconds: durationSeconds }),
    }),
  audit: (limit = 200, offset = 0) =>
    request<{ entries: AuditEntry[] }>(`/api/audit?limit=${limit}&offset=${offset}`),
  exportAudit: async (params: AuditExportParams): Promise<AuditExportFile> => {
    const q = new URLSearchParams()
    if (params.from) q.set('from', params.from)
    if (params.to) q.set('to', params.to)
    q.set('format', params.format ?? 'csv')
    if (params.limit) q.set('limit', String(params.limit))
    const headers = new Headers()
    const token = getToken()
    if (token) headers.set('Authorization', `Bearer ${token}`)
    const resp = await fetch(`/api/audit/export?${q.toString()}`, { headers })
    if (!resp.ok) {
      let message = `导出失败 (${resp.status})`
      try {
        const body = await resp.json()
        if (body?.error) message = body.error
      } catch {
        /* 保留默认文案 */
      }
      throw new ApiError(resp.status, message)
    }
    const disposition = resp.headers.get('content-disposition') ?? ''
    const match = /filename="?([^";]+)"?/.exec(disposition)
    return {
      blob: await resp.blob(),
      filename:
        match?.[1] ??
        `bintier-audit.${params.format === 'jsonl' ? 'jsonl' : 'csv'}`,
      truncated: resp.headers.get('x-audit-truncated') === 'true',
    }
  },
  logout: () => request<{ ok: boolean }>('/api/session', { method: 'DELETE' }),
  overview: () => request<Overview>('/api/overview'),
  servers: () => request<ServerRow[]>('/api/servers'),
  serverRooms: (deviceRef: string) =>
    request<{ instances: ServerRoomInstance[] }>(
      `/api/servers/${encodeURIComponent(deviceRef)}/rooms`,
    ),
  disconnectServer: (deviceRef: string) =>
    request<{ ok: boolean }>(
      `/api/servers/${encodeURIComponent(deviceRef)}/disconnect`,
      { method: 'POST' },
    ),
  blockServer: (deviceRef: string) =>
    request<{ ok: boolean }>(
      `/api/servers/${encodeURIComponent(deviceRef)}/block`,
      { method: 'POST' },
    ),
  networks: () => request<{ networks: NetworkRow[] }>('/api/networks'),
  networkDetail: (id: string) =>
    request<NetworkRow>(`/api/networks/${encodeURIComponent(id)}`),
  updateNetwork: (id: string, input: UpdateNetworkInput) =>
    request<{ ok: boolean }>(`/api/networks/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify({ display_name: input.display_name }),
    }),
  deleteNetwork: (id: string) =>
    request<{ ok: boolean }>(`/api/networks/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  createNetwork: (input: CreateNetworkInput) =>
    request<{ ok: boolean }>('/api/networks', {
      method: 'POST',
      body: JSON.stringify({
        display_name: input.display_name,
        server_group_id: input.server_group_id,
      }),
    }),
  serverNodes: () => request<{ nodes: ServerNodeRow[] }>('/api/server-nodes'),
  networkPolicy: () => request<{ policy: NetworkPolicyRow }>('/api/network-policy'),
  updateNetworkPolicy: (mode: GlobalNetworkingMode) =>
    request<{ policy: NetworkPolicyRow; refreshed_rooms: number }>('/api/network-policy', {
      method: 'PUT',
      body: JSON.stringify({ mode }),
    }),
  onlineMembers: () =>
    request<{ total: number; members: OnlineMemberRow[] }>('/api/online-members'),
  createServerNode: (input: { name: string; endpoint: string; enabled?: boolean }) =>
    request<{ node: ServerNodeRow }>('/api/server-nodes', {
      method: 'POST',
      body: JSON.stringify(input),
    }),
  updateServerNode: (
    nodeId: string,
    patch: { name?: string; endpoint?: string; enabled?: boolean },
  ) =>
    request<{ node: ServerNodeRow }>(
      `/api/server-nodes/${encodeURIComponent(nodeId)}`,
      { method: 'PATCH', body: JSON.stringify(patch) },
    ),
  deleteServerNode: (nodeId: string) =>
    request<{ ok: boolean }>(`/api/server-nodes/${encodeURIComponent(nodeId)}`, {
      method: 'DELETE',
    }),
  serverGroups: () => request<{ groups: ServerGroupRow[] }>('/api/server-groups'),
  clientServerGroups: () =>
    request<{ groups: RoomServerGroupRow[] }>('/api/client/server-groups'),
  createServerGroup: (input: { name: string; description?: string; node_ids?: string[] }) =>
    request<{ group: ServerGroupRow }>('/api/server-groups', {
      method: 'POST',
      body: JSON.stringify(input),
    }),
  updateServerGroup: (groupId: string, patch: { name?: string; description?: string }) =>
    request<{ group: ServerGroupRow }>(
      `/api/server-groups/${encodeURIComponent(groupId)}`,
      { method: 'PATCH', body: JSON.stringify(patch) },
    ),
  deleteServerGroup: (groupId: string) =>
    request<{ ok: boolean }>(
      `/api/server-groups/${encodeURIComponent(groupId)}`,
      { method: 'DELETE' },
    ),
  setServerGroupNodes: (groupId: string, nodeIds: string[]) =>
    request<{ group: ServerGroupRow; refreshed_rooms: number }>(
      `/api/server-groups/${encodeURIComponent(groupId)}/nodes`,
      { method: 'PUT', body: JSON.stringify({ node_ids: nodeIds }) },
    ),
  members: (id: string) =>
    request<{ members: Member[]; temporary_peers: unknown[] }>(
      `/api/networks/${encodeURIComponent(id)}/members`,
    ),
  addMembers: (id: string, memberRefs: string[]) =>
    request<{ ok: boolean }>(`/api/networks/${encodeURIComponent(id)}/members`, {
      method: 'POST',
      body: JSON.stringify({ member_refs: memberRefs }),
    }),
  updateMember: (
    id: string,
    memberRef: string,
    patch: { virtual_ipv4?: string; hostname_override?: string; note?: string },
  ) =>
    request<{ ok: boolean }>(
      `/api/networks/${encodeURIComponent(id)}/members/${encodeURIComponent(memberRef)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(patch),
      },
    ),
  removeMember: (id: string, memberRef: string) =>
    request<{ ok: boolean }>(
      `/api/networks/${encodeURIComponent(id)}/members/${encodeURIComponent(memberRef)}`,
      { method: 'DELETE' },
    ),
  credentials: (id: string) =>
    request<{ credentials: Credential[] }>(
      `/api/networks/${encodeURIComponent(id)}/credentials`,
    ),
  generateCredential: (id: string, ttlSeconds: number, reusable: boolean) =>
    request<GeneratedInvite>(
      `/api/networks/${encodeURIComponent(id)}/credentials`,
      {
        method: 'POST',
        body: JSON.stringify({ ttl_seconds: ttlSeconds, reusable }),
      },
    ),
  revokeCredential: (id: string, credentialRef: string) =>
    request<{ ok: boolean }>(
      `/api/networks/${encodeURIComponent(id)}/credentials/${encodeURIComponent(credentialRef)}`,
      { method: 'DELETE' },
    ),
}
