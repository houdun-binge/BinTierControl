import { mkdir } from 'node:fs/promises'
import { resolve } from 'node:path'
import { expect, test, type Page, type Route } from '@playwright/test'

const TOKEN = 'test-admin-session-token-8c1f'
const SECRETS = [
  'SECRET_MACHINE_ID_58a1',
  'SECRET_PEER_URL_9e2',
  'SECRET_NETWORK_KEY_c73',
  'SECRET_CLIENT_URL_4f1',
  'SECRET_CREDENTIAL_ID_b24',
  'SECRET_NODE_ENDPOINT_7d1',
  TOKEN,
  'SECRET_COOKIE_61d',
]

const now = Math.floor(Date.now() / 1000)

function privateExtras() {
  return {
    machine_id: 'SECRET_MACHINE_ID_58a1',
    peer_urls: ['SECRET_PEER_URL_9e2'],
    network_secret: 'SECRET_NETWORK_KEY_c73',
    client_url: 'SECRET_CLIENT_URL_4f1',
    credential_id: 'SECRET_CREDENTIAL_ID_b24',
    node_endpoint: 'SECRET_NODE_ENDPOINT_7d1',
    token: TOKEN,
    cookie: 'SECRET_COOKIE_61d',
  }
}

async function mockAdminApi(
  page: Page,
  trafficCapability = {
    available: false,
    gateway_enabled: false,
    enforcement_verified: false,
  },
  ownNetwork = false,
  isAdmin = true,
  longAccountName = false,
) {
  let revoked = false
  const tiers = [
    {
      tier_id: 'standard',
      name: '普通',
      description: '默认等级',
      max_owned_rooms: 3,
      max_room_members: 10,
      allow_all_server_groups: false,
      server_group_ids: ['group-south'],
      is_default: true,
      user_count: 8,
      created_at: now - 86400,
      updated_at: now - 3600,
    },
    {
      tier_id: 'plus',
      name: 'Plus',
      description: '扩展等级',
      max_owned_rooms: 10,
      max_room_members: 20,
      allow_all_server_groups: true,
      server_group_ids: [],
      upload_bps: 65536,
      download_bps: 131072,
      quota_bytes: null,
      quota_period: null,
      over_quota: 'block',
      is_default: false,
      user_count: 2,
      created_at: now - 86400,
      updated_at: now - 3600,
    },
  ]
  const group = {
    group_id: 'group-south',
    name: '华南节点',
    description: '华南双机房服务器组',
    node_count: 2,
    enabled_node_count: 2,
    bound_room_count: 1,
    nodes: [],
    created_at: now - 86400,
    updated_at: now - 3600,
  }
  let nextNodeSequence = 2
  let serverNodes = [
    {
      node_id: 'node-1',
      name: '华南一号',
      endpoint: 'tcp://10.8.0.1:11010',
      enabled: true,
      kernel_version: '2.7.1',
      verified: true,
      verified_at: Math.floor(now / 1000) - 120,
      group_count: 1,
      groups: [{ group_id: group.group_id, name: group.name }],
      created_at: now - 3600,
      updated_at: now - 3600,
    },
  ]
  const relayAvailable =
    trafficCapability.available && trafficCapability.gateway_enabled
  let policy = {
    mode: 'p2p_first' as 'p2p_first' | 'relay_required',
    updated_at: now - 3600,
    gateway_enabled: trafficCapability.gateway_enabled,
    traffic_limits_available: trafficCapability.available,
    relay_required_available: relayAvailable,
    relay_required_reason: relayAvailable
      ? null
      : '未启用受管中继网关，无法保证全部流量经过受管路径。',
    bound_room_count: 1,
    unbound_room_count: 0,
    quota_protected_room_count: 0,
  }
  const user = {
    id: 7,
    username: longAccountName ? 'e2e_owner_48bc5f18_very_long_account' : 'alice',
    is_admin: false,
    disabled: false,
    disabled_at: null,
    owned_rooms: 1,
    max_owned_rooms: null,
    effective_max_owned_rooms: 10,
    room_limit_source: 'tier',
    tier: tiers[1],
    tier_expires_at: now + 86400,
    ...privateExtras(),
  }
  const network = {
    user_id: ownNetwork ? 1 : 7,
    network_id: 'net-demo-1',
    display_name: '演示房间',
    network_name: 'demo-room',
    networking_method: 'manual',
    virtual_cidr: '10.144.1.0/24',
    secure_mode: false,
    member_count: 2,
    online_member_count: 1,
    server_group: {
      group_id: 'group-south',
      name: '华南节点',
      enabled_node_count: 2,
      available: true,
    },
    ...privateExtras(),
  }
  const roomMembers = [
    {
      member_ref: 'device:member-1',
      hostname: 'laptop-02',
      alias: '',
      virtual_ipv4: '10.144.1.20',
      allocated_ipv4: null,
      runtime_virtual_ipv4: '10.144.1.20',
      online: true,
      version: '2.7.1',
      os: 'Ubuntu 24.04',
      last_seen_time: '2026-12-16T08:00:00Z',
      note: '研发测试机',
      temporary: false,
      credential_expiry_unix: null,
      ...privateExtras(),
    },
    {
      member_ref: 'device:self-1',
      hostname: 'office-pc',
      alias: '',
      virtual_ipv4: null,
      allocated_ipv4: '10.144.1.2',
      runtime_virtual_ipv4: '10.144.1.2',
      online: true,
      version: '2.7.1',
      os: 'Windows 11',
      last_seen_time: '2026-12-16T09:00:00Z',
      note: null,
      temporary: false,
      credential_expiry_unix: null,
      ...privateExtras(),
    },
  ]
  const server = {
    device_ref: 'server-ref-1',
    user_id: 7,
    current: true,
    online: true,
    hostname: '办公终端',
    alias: '办公终端',
    version: '2.7.1',
    os: 'Windows 11',
    last_seen_time: '2026-12-15 10:00:00',
    ...privateExtras(),
  }
  const detail = () => ({
    user,
    devices: [
      {
        name: '办公终端',
        hostname: 'office-pc',
        os: 'Windows 11',
        version: '2.7.1',
        online: true,
        last_seen_time: '2026-12-15 10:00:00',
        ...privateExtras(),
      },
    ],
    rooms: [
      {
        network_id: 'net-demo-1',
        display_name: '演示房间',
        network_name: 'demo-room',
        member_count: 2,
        online_member_count: 1,
        secure_mode: false,
        ...privateExtras(),
      },
    ],
    sessions: {
      active: revoked ? 1 : 2,
      last_seen: now,
      items: [
        {
          id: 'sess-current',
          label: '管理中心当前会话',
          current: true,
          created_at: now - 7200,
          last_seen: now,
        },
        ...(revoked
          ? []
          : [
              {
                id: 'sess-other',
                label: '备用工作站',
                current: false,
                created_at: now - 86400,
                last_seen: now - 3600,
              },
            ]),
      ],
    },
    logins: [
      {
        ts: '2026-12-15 10:00:00',
        action: 'auth.login',
        result: 'ok',
      },
    ],
    ...privateExtras(),
  })

  const fulfill = (route: Route, body: unknown) => route.fulfill({ json: body })

  await page.route('**/api/**', async (route) => {
    const request = route.request()
    const url = new URL(request.url())
    const method = request.method()
    const path = url.pathname
    if (path === '/api/session/me') {
      return fulfill(route, {
        user_id: isAdmin ? 1 : 7,
        username: isAdmin ? 'admin' : 'alice',
        is_admin: isAdmin,
        ...privateExtras(),
      })
    }
    if (path === '/api/overview') {
      return fulfill(route, {
        online_devices: 1,
        servers: 1,
        web_ok: true,
        ...privateExtras(),
      })
    }
    if (path === '/api/servers') return fulfill(route, [server])
    if (path === '/api/networks' && method === 'GET') {
      return fulfill(route, { networks: [network] })
    }
    if (path === '/api/networks' && method === 'POST') {
      const payload = request.postDataJSON() as {
        display_name?: string
        server_group_id?: string
      }
      if (!payload.display_name?.trim() || payload.server_group_id !== 'group-south') {
        return route.fulfill({
          status: 400,
          json: { error: '创建房间必须选择可用的服务器组' },
        })
      }
      return fulfill(route, {
        ...network,
        network_id: 'net-created-1',
        display_name: payload.display_name.trim(),
        server_group: { ...network.server_group, group_id: payload.server_group_id },
      })
    }
    if (path === '/api/networks/net-demo-1/members' && method === 'GET') {
      return fulfill(route, { members: roomMembers, temporary_peers: [] })
    }
    if (
      path.startsWith('/api/networks/net-demo-1/members/') &&
      method === 'PATCH'
    ) {
      const ref = decodeURIComponent(
        path.slice('/api/networks/net-demo-1/members/'.length),
      )
      const member = roomMembers.find((item) => item.member_ref === ref)
      if (!member) return route.fulfill({ status: 404, json: { error: '房间成员不存在' } })
      const patch = request.postDataJSON() as {
        virtual_ipv4?: string
        note?: string
      }
      if (
        patch.virtual_ipv4 &&
        roomMembers.some(
          (item) =>
            item.member_ref !== ref &&
            (item.virtual_ipv4 ??
              item.allocated_ipv4 ??
              item.runtime_virtual_ipv4 ??
              '') === patch.virtual_ipv4?.trim(),
        )
      ) {
        return route.fulfill({
          status: 409,
          json: { error: '该虚拟 IP 已被房间内其他成员占用' },
        })
      }
      if (patch.virtual_ipv4 !== undefined) {
        const cleared = !patch.virtual_ipv4.trim()
        member.virtual_ipv4 = cleared ? null : patch.virtual_ipv4.trim()
        member.allocated_ipv4 = cleared ? '10.144.1.30' : null
        member.runtime_virtual_ipv4 = cleared ? '10.144.1.30' : member.virtual_ipv4
      }
      if (patch.note !== undefined) {
        member.note = patch.note.trim() || null
      }
      return fulfill(route, { ok: true })
    }
    if (path === '/api/networks/net-demo-1/credentials') {
      return fulfill(route, { credentials: [] })
    }
    if (path === '/api/net-demo-1') return fulfill(route, network)
    if (path === '/api/networks/net-demo-1') return fulfill(route, network)
    if (path === '/api/users') return fulfill(route, { users: [user] })
    if (path === '/api/user-tiers') {
      return fulfill(route, {
        tiers,
        capabilities: { traffic_limits: trafficCapability },
      })
    }
    if (path === '/api/server-groups') return fulfill(route, { groups: [group] })
    if (path === '/api/client/server-groups') {
      return fulfill(route, {
        groups: [
          {
            group_id: group.group_id,
            name: group.name,
            enabled_node_count: group.enabled_node_count,
            available: true,
          },
        ],
      })
    }
    if (path === '/api/online-members') {
      return fulfill(route, {
        total: 1,
        members: [
          {
            member_ref: 'member-ref-online-1',
            network_id: 'net-demo-1',
            room_name: '演示房间',
            account: 'alice',
            display_name: '研发终端',
            os: 'Ubuntu 24.04',
            version: '2.7.1',
            last_seen_time: '2026-12-16T08:00:00Z',
            virtual_ipv4: '10.144.1.20',
            ...privateExtras(),
          },
        ],
      })
    }
    if (path === '/api/network-policy') {
      if (method === 'PUT') {
        const payload = request.postDataJSON() as { mode?: string }
        if (payload.mode !== 'p2p_first' && payload.mode !== 'relay_required') {
          return route.fulfill({ status: 400, json: { error: '不支持的全局组网模式' } })
        }
        if (payload.mode === 'relay_required' && !relayAvailable) {
          return route.fulfill({
            status: 409,
            json: { error: '当前部署未满足强制中继的运行条件' },
          })
        }
        policy = {
          ...policy,
          mode: payload.mode,
          updated_at: Math.floor(Date.now() / 1000),
        }
        return fulfill(route, { policy, refreshed_rooms: 1 })
      }
      return fulfill(route, { policy })
    }
    if (path === '/api/server-nodes' && method === 'GET') {
      return fulfill(route, { nodes: serverNodes.map((node) => ({ ...node, ...privateExtras() })) })
    }
    if (path === '/api/server-nodes' && method === 'POST') {
      const payload = request.postDataJSON() as {
        name?: string
        endpoint?: string
        enabled?: boolean
      }
      if (!payload.name?.trim() || !payload.endpoint?.trim()) {
        return route.fulfill({
          status: 400,
          json: { error: '节点名称与接入端点不能为空' },
        })
      }
      if (/legacy|2\.6/i.test(payload.endpoint)) {
        return route.fulfill({
          status: 409,
          json: {
            error: '目标服务器节点的 EasyTier 内核版本为 2.6.4，仅允许接入 EasyTier 2.7.1',
          },
        })
      }
      const node = {
        node_id: `node-${nextNodeSequence++}`,
        name: payload.name.trim(),
        endpoint: payload.endpoint.trim(),
        enabled: payload.enabled !== false,
        kernel_version: '2.7.1',
        verified: true,
        verified_at: Math.floor(Date.now() / 1000),
        group_count: 0,
        groups: [] as { group_id: string; name: string }[],
        created_at: Math.floor(Date.now() / 1000),
        updated_at: Math.floor(Date.now() / 1000),
      }
      serverNodes.push(node)
      return fulfill(route, { node: { ...node, ...privateExtras() } })
    }
    if (path.startsWith('/api/server-nodes/')) {
      const nodeId = decodeURIComponent(path.slice('/api/server-nodes/'.length))
      const index = serverNodes.findIndex((node) => node.node_id === nodeId)
      if (index < 0) {
        return route.fulfill({ status: 404, json: { error: 'EasyTier 服务器节点不存在' } })
      }
      if (method === 'PATCH') {
        const payload = request.postDataJSON() as {
          name?: string
          enabled?: boolean
          endpoint?: string
        }
        const current = serverNodes[index]
        serverNodes[index] = {
          ...current,
          name: payload.name?.trim() || current.name,
          endpoint: payload.endpoint?.trim() || current.endpoint,
          enabled: payload.enabled ?? current.enabled,
          updated_at: Math.floor(Date.now() / 1000),
        }
        return fulfill(route, {
          node: { ...serverNodes[index], ...privateExtras() },
        })
      }
      if (method === 'DELETE') {
        serverNodes = serverNodes.filter((node) => node.node_id !== nodeId)
        return fulfill(route, { ok: true })
      }
    }
    if (path === '/api/users/7') return fulfill(route, detail())
    if (path === '/api/users/7/sessions/sess-other' && method === 'DELETE') {
      revoked = true
      return fulfill(route, { ok: true, disconnected: 1, forced_offline: 1 })
    }
    if (path === '/api/audit') {
      return fulfill(route, {
        entries: [
          {
            id: 1,
            ts: '2026-12-15 10:00:00',
            actor_id: 1,
            actor: 'admin',
            action: 'user.session.revoke',
            resource: 'alice',
            detail: 'forced_offline:1 disconnected:1',
            result: 'ok',
            ...privateExtras(),
          },
          {
            id: 2,
            ts: '2026-12-15 10:01:00',
            actor_id: 7,
            actor: 'alice',
            action: 'network.member.ip.update',
            resource: '演示房间',
            detail: 'member.ip.fixed',
            result: 'ok',
            ...privateExtras(),
          },
          {
            id: 3,
            ts: '2026-12-15 10:02:00',
            actor_id: 7,
            actor: 'alice',
            action: 'network.member.note.update',
            resource: '演示房间',
            detail: 'member.note.clear',
            result: 'ok',
            ...privateExtras(),
          },
        ],
      })
    }
    return fulfill(route, { ok: true })
  })

  await page.addInitScript((token) => {
    localStorage.setItem('bintier-control-token', token)
    localStorage.setItem('bintier-console-theme', 'light')
  }, TOKEN)
  await page.context().addCookies([
    { name: 'session', value: 'SECRET_COOKIE_61d', url: 'http://127.0.0.1:5197' },
  ])
}

const routes = [
  ['overview', '核心指标'],
  ['global', '全局组网连接模式'],
  ['nodes', 'EasyTier 服务器节点'],
  ['online-members', '当前在线成员'],
  ['server-groups', '成员或启停变化会立即刷新'],
  ['rooms', '演示房间'],
  ['users', '用户等级与权益'],
  ['audit', '下线登录会话'],
] as const

async function expectNoHorizontalOverflow(page: Page) {
  const metric = await page.evaluate(() => ({
    width: window.innerWidth,
    root: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }))
  expect(metric.root, `root overflow at ${metric.width}px`).toBeLessThanOrEqual(metric.width)
  expect(metric.body, `body overflow at ${metric.width}px`).toBeLessThanOrEqual(metric.width)
}

async function expectNoGreen(page: Page) {
  const offenders = await page.evaluate(() => {
    type Rgba = [number, number, number, number]
    const parse = (value: string): Rgba | null => {
      const match = value.match(/rgba?\(([^)]+)\)/)
      if (!match) return null
      const parts = match[1].split(/[,\s/]+/).filter(Boolean).map(Number)
      if (parts.length < 3 || parts.some((part) => Number.isNaN(part))) return null
      return [parts[0], parts[1], parts[2], parts[3] ?? 1]
    }
    const isGreen = (rgba: Rgba | null) =>
      !!rgba &&
      rgba[3] > 0.2 &&
      rgba[1] > rgba[0] + 12 &&
      rgba[1] > rgba[2] + 6

    const bad: string[] = []
    for (const element of Array.from(document.querySelectorAll<HTMLElement>('body *'))) {
      const rect = element.getBoundingClientRect()
      if (rect.width < 1 || rect.height < 1) continue
      const style = getComputedStyle(element)
      if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) < 0.05) {
        continue
      }
      for (const property of [
        'color',
        'backgroundColor',
        'borderTopColor',
        'borderRightColor',
        'borderBottomColor',
        'borderLeftColor',
      ] as const) {
        const value = style[property]
        if (isGreen(parse(value))) {
          bad.push(`${element.tagName}.${element.className} ${property}=${value}`)
        }
      }
      if (element instanceof SVGElement) {
        for (const attribute of ['fill', 'stroke']) {
          const value = element.getAttribute(attribute)
          if (!value) continue
          const hex = value.match(/^#([0-9a-f]{6})$/i)
          const rgba: Rgba | null = hex
            ? [
                parseInt(hex[1].slice(0, 2), 16),
                parseInt(hex[1].slice(2, 4), 16),
                parseInt(hex[1].slice(4, 6), 16),
                1,
              ]
            : parse(value)
          if (isGreen(rgba)) bad.push(`SVG ${attribute}=${value}`)
        }
      }
    }
    return [...new Set(bad)].slice(0, 12)
  })
  expect(offenders).toEqual([])
}

test('未登录时所有 Hash 路由都停留在登录门禁', async ({ page }) => {
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '登录管理中心' })).toBeVisible()
  await expect(page.getByText('BinTierControl', { exact: true })).toBeVisible()
  await expect(page.getByRole('navigation', { name: '管理中心主导航' })).toHaveCount(0)
  await expect(page.locator('body')).not.toContainText('用户等级与权益')
  await expectNoGreen(page)
})

test('Google Workspace / Material 3 外壳、侧栏路由与响应式预览', async ({ page, browser }) => {
  await mockAdminApi(page)
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.goto('/#/overview')
  await expect(page.getByText('BinTierControl', { exact: true })).toBeVisible()
  const body = await page.locator('body').innerText()
  expect(body).not.toMatch(/Hearth|围炉/i)
  expect(body).toContain('中心运行状态总览')
  expect(body).toContain('标准加密')

  const nav = page.getByRole('navigation', { name: '管理中心主导航' })
  await expect(nav.getByRole('button')).toHaveCount(7)
  await expect(nav.getByRole('button', { name: '总览' })).toHaveAttribute('aria-current', 'page')
  await expect(page.locator('.console-page-meta strong')).toHaveText('总览')
  const shell = await page.evaluate(() => {
    const sidebar = document.querySelector<HTMLElement>('.console-sidebar')
    const header = document.querySelector<HTMLElement>('.console-header')
    const active = document.querySelector<HTMLElement>('.console-nav button.active')
    return {
      sidebarDisplay: sidebar ? getComputedStyle(sidebar).display : '',
      sidebarPosition: sidebar ? getComputedStyle(sidebar).position : '',
      sidebarWidth: sidebar?.getBoundingClientRect().width ?? 0,
      headerPosition: header ? getComputedStyle(header).position : '',
      activeRadius: active ? getComputedStyle(active).borderRadius : '',
      activeBackground: active ? getComputedStyle(active).backgroundColor : '',
    }
  })
  expect(shell.sidebarDisplay).toBe('flex')
  expect(shell.sidebarPosition).toBe('sticky')
  expect(shell.sidebarWidth).toBe(248)
  expect(shell.headerPosition).toBe('sticky')
  expect(shell.activeRadius).toBe('999px')
  expect(shell.activeBackground).not.toBe('rgba(0, 0, 0, 0)')

  if (process.env.CAPTURE_UI === '1') {
    const outDir = resolve(process.cwd(), '../../.runtime/ui-previews/google-admin/actual')
    await mkdir(outDir, { recursive: true })
    for (const [route] of routes) {
      await page.goto(`/#/${route}`)
      await expect(page.locator('body')).toContainText(routes.find(([key]) => key === route)?.[1] ?? '')
      await page.waitForTimeout(300)
      await page.screenshot({
        path: resolve(outDir, `admin-${route}.png`),
        fullPage: true,
        animations: 'disabled',
      })
    }
    await page.goto('/#/overview')
    await page.getByRole('button', { name: '切换到深色主题' }).click()
    await page.waitForTimeout(200)
    await page.screenshot({
      path: resolve(outDir, 'admin-overview-dark.png'),
      fullPage: true,
      animations: 'disabled',
    })
    await page.getByRole('button', { name: '切换到浅色主题' }).click()
    await page.setViewportSize({ width: 375, height: 900 })
    await page.goto('/#/overview')
    await page.waitForTimeout(300)
    await page.screenshot({
      path: resolve(outDir, 'admin-overview-mobile.png'),
      fullPage: true,
      animations: 'disabled',
    })
    await page.goto('/#/users')
    await page.getByRole('button', { name: /alice/ }).click()
    await page.waitForTimeout(200)
    await page.screenshot({
      path: resolve(outDir, 'admin-user-mobile.png'),
      fullPage: true,
      animations: 'disabled',
    })
    await page.getByRole('button', { name: '新建等级' }).click()
    await page.waitForTimeout(200)
    await page.screenshot({
      path: resolve(outDir, 'admin-tier-modal-mobile.png'),
      animations: 'disabled',
    })
    await page.getByRole('dialog').getByRole('button', { name: '关闭' }).click()
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.waitForTimeout(200)
    await page.screenshot({
      path: resolve(outDir, 'admin-user-desktop.png'),
      animations: 'disabled',
    })
    await page.goto('/#/rooms/net-demo-1')
    await expect(page.locator('body')).toContainText('演示房间')
    await page.waitForTimeout(300)
    await page.screenshot({
      path: resolve(outDir, 'admin-room-detail.png'),
      fullPage: true,
      animations: 'disabled',
    })
    const loginContext = await browser.newContext({ viewport: { width: 1440, height: 1000 } })
    const loginPage = await loginContext.newPage()
    await loginPage.goto(new URL('/#/overview', page.url()).toString())
    await expect(loginPage.getByRole('heading', { name: '登录管理中心' })).toBeVisible()
    await loginPage.waitForTimeout(200)
    await loginPage.screenshot({
      path: resolve(outDir, 'admin-login.png'),
      animations: 'disabled',
    })
    await loginContext.close()
  }

  for (const [route, expected] of routes) {
    await page.goto(`/#/${route}`)
    await expect(page.locator('body')).toContainText(expected)
    await expectNoGreen(page)
  }
})

test('总览在线成员指标整卡可点击并进入隐私安全的成员明细', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/overview')
  const card = page.locator('button.metric-card').filter({ hasText: '在线成员' })
  await expect(card).toHaveCount(1)
  await expect(card).toHaveAttribute('aria-label', /查看在线成员明细，当前 1 人/)
  await expect(card.locator('button')).toHaveCount(0)
  await expect(page.getByText('在线设备', { exact: true }).first()).toBeVisible()
  await expect(page.getByRole('button', { name: '全部节点' })).toHaveCount(0)
  await card.focus()
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/#\/online-members$/)
  await expect(page.getByRole('heading', { name: '在线成员', exact: true })).toBeVisible()
  const pageText = page.locator('.online-members-page')
  await expect(pageText).toContainText('研发终端')
  await expect(pageText).toContainText('演示房间')
  await expect(pageText).toContainText('成员在线状态来源于官方中心活动会话')
  const content = await page.content()
  expect(content).not.toContain('10.144.1.20')
  for (const secret of SECRETS) {
    expect(content, `online members leaked ${secret}`).not.toContain(secret)
  }
})

test('节点页支持登记、编辑、启停和删除 EasyTier 服务器节点', async ({ page }) => {
  const requestedPaths: string[] = []
  page.on('request', (request) => requestedPaths.push(new URL(request.url()).pathname))
  await mockAdminApi(page)
  await page.goto('/#/nodes')
  await expect(page.getByRole('heading', { name: 'EasyTier 服务器节点' })).toBeVisible()
  await expect(page.locator('.node-page-tabs')).toHaveCount(0)
  await expect(page.locator('.node-card')).toHaveCount(0)
  await expect(page.getByText('已连接设备')).toHaveCount(0)
  await expect(page.locator('.console-main')).not.toContainText('办公终端')
  expect(requestedPaths).toContain('/api/server-nodes')
  expect(requestedPaths).not.toContain('/api/servers')
  await expect(page.locator('.server-node-card').first()).toContainText('EasyTier 2.7.1')

  await page.getByRole('button', { name: '登记节点' }).click()
  let dialog = page.getByRole('dialog')
  await dialog.getByLabel(/节点名称/).fill('旧版本节点')
  await dialog.getByLabel(/EasyTier 接入端点/).fill('tcp://legacy.example.invalid:11010')
  await dialog.getByRole('button', { name: '登记节点' }).click()
  await expect(dialog.getByRole('alert')).toContainText('仅允许接入 EasyTier 2.7.1')
  await expect(page.locator('.server-node-card').filter({ hasText: '旧版本节点' })).toHaveCount(0)
  await dialog.getByRole('button', { name: '取消' }).click()

  await page.getByRole('button', { name: '登记节点' }).click()
  dialog = page.getByRole('dialog')
  await dialog.getByLabel(/节点名称/).fill('华东一号')
  await dialog.getByLabel(/EasyTier 接入端点/).fill('tcp://10.9.0.18:22020')
  await dialog.getByRole('button', { name: '登记节点' }).click()
  await expect(page.locator('.inline-alert.success')).toContainText('华东一号')

  let card = page.locator('.server-node-card').filter({ hasText: '华东一号' })
  await expect(card).toContainText('尚未加入服务器组')
  await expect(card).toContainText('tcp://10.9.0.18:22020')
  await card.getByRole('button', { name: '编辑' }).click()
  dialog = page.getByRole('dialog')
  await expect(dialog.getByLabel(/EasyTier 接入端点/)).toHaveValue('tcp://10.9.0.18:22020')
  await dialog.getByLabel(/节点名称/).fill('华东一区')
  await dialog.getByLabel(/EasyTier 接入端点/).fill('tcp://10.9.0.19:22020')
  await dialog.getByRole('button', { name: '保存修改' }).click()
  await expect(page.locator('.inline-alert.success')).toContainText('华东一区')

  card = page.locator('.server-node-card').filter({ hasText: '华东一区' })
  await expect(card).toContainText('tcp://10.9.0.19:22020')
  await expect(card).toContainText('EasyTier 2.7.1')
  const content = await page.content()
  expect(content).toContain('tcp://10.9.0.19:22020')
  expect(content).not.toContain('SECRET_NODE_ENDPOINT_7d1')
  await card.getByRole('button', { name: '停用', exact: true }).click()
  await expect(card).toContainText('已停用')
  await card.getByRole('button', { name: '删除', exact: true }).click()
  const confirm = page.getByRole('alertdialog')
  await expect(confirm).toContainText('删除 EasyTier 服务器节点「华东一区」')
  await confirm.getByRole('button', { name: '删除节点' }).click()
  await expect(page.locator('.inline-alert.success')).toContainText('已删除')
  await expect(page.locator('.server-node-card').filter({ hasText: '华东一区' })).toHaveCount(0)
  expect(await page.content()).not.toContain('tcp://10.9.0.19:22020')
})

test('全局页可切换全部房间的连接模式并关闭 P2P 优先', async ({ page }) => {
  await mockAdminApi(page, {
    available: true,
    gateway_enabled: true,
    enforcement_verified: true,
  })
  await page.goto('/#/global')
  await expect(page.getByRole('heading', { name: '全局', exact: true })).toBeVisible()
  await expect(page.locator('.global-summary-card').filter({ hasText: '当前模式' })).toContainText(
    'P2P 优先',
  )

  const relay = page.getByRole('radio', { name: /强制中继/ })
  await expect(relay).toBeEnabled()
  await page.locator('.global-mode-card').filter({ hasText: '强制中继' }).click()
  await expect(relay).toBeChecked()
  await page.getByRole('button', { name: '应用全局模式' }).click()
  await expect(page.locator('.inline-alert.success')).toContainText('全局模式已保存')
  await expect(page.locator('.global-summary-card').filter({ hasText: '当前模式' })).toContainText(
    '强制中继',
  )

  await page.locator('.global-mode-card').filter({ hasText: 'P2P 优先' }).click()
  await expect(page.getByRole('radio', { name: /P2P 优先/ })).toBeChecked()
  await page.getByRole('button', { name: '应用全局模式' }).click()
  await expect(page.locator('.global-summary-card').filter({ hasText: '当前模式' })).toContainText(
    'P2P 优先',
  )
})

test('强制中继能力不可用时全局页锁定选项并显示原因', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/global')
  await expect(page.getByRole('radio', { name: /强制中继/ })).toBeDisabled()
  await expect(page.locator('.global-policy-blocked')).toContainText('当前不能切换到强制中继')
  await expect(page.locator('.global-policy-blocked')).toContainText('未启用受管中继网关')
  await expect(page.getByRole('button', { name: '应用全局模式' })).toBeDisabled()
})

test('普通用户不显示节点、全局、服务器组、用户与审计管理入口', async ({ page }) => {
  await mockAdminApi(page, undefined, false, false)
  await page.goto('/#/nodes')
  await expect(page).toHaveURL(/#\/overview$/)
  const nav = page.getByRole('navigation', { name: '管理中心主导航' })
  await expect(nav.getByRole('button')).toHaveCount(2)
  await expect(nav.getByRole('button', { name: '总览' })).toHaveAttribute('aria-current', 'page')
  await expect(nav).not.toContainText('节点')
  await expect(nav).not.toContainText('全局')
  await expect(nav).not.toContainText('服务器组')
  await expect(nav).not.toContainText('用户')
  await expect(nav).not.toContainText('审计')
})

test('普通用户创建房间时可以选择中心下发的可用服务器组', async ({ page }) => {
  await mockAdminApi(page, undefined, false, false)
  await page.goto('/#/rooms')
  await page.getByRole('button', { name: /创建房间/ }).first().click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  const select = dialog.locator('select')
  await expect(select).toHaveValue('group-south')
  await expect(select).toContainText('华南节点')
  await expect(select).toContainText('2 个 EasyTier 服务器节点')
  await dialog.locator('input').first().fill('研发协作')
  await dialog.getByRole('button', { name: '创建房间' }).click()
  await expect(page.getByRole('status')).toContainText('已创建并绑定服务器组「华南节点」')
  await expect(page.locator('#create-room-title')).toHaveCount(0)
})

test('长账号名不会撑破用户详情卡片或挤压账号操作按钮', async ({ page }) => {
  await mockAdminApi(page, undefined, false, true, true)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/#/users')
  const row = page
    .locator('.user-row')
    .filter({ hasText: 'e2e_owner_48bc5f18_very_long_account' })
  await row.click()
  const title = page.locator('.user-hero-title h2')
  await expect(title).toHaveText('e2e_owner_48bc5f18_very_long_account')
  const desktop = await page.evaluate(() => {
    const card = document.querySelector<HTMLElement>('.user-detail-head')!.getBoundingClientRect()
    const titleElement = document.querySelector<HTMLElement>('.user-hero-title h2')!.getBoundingClientRect()
    const button = document.querySelector<HTMLElement>('.user-detail-head > button')!
    const style = getComputedStyle(button)
    return {
      cardRight: card.right,
      titleRight: titleElement.right,
      buttonWidth: button.getBoundingClientRect().width,
      buttonWhiteSpace: style.whiteSpace,
    }
  })
  expect(desktop.titleRight).toBeLessThanOrEqual(desktop.cardRight)
  expect(desktop.buttonWidth).toBeGreaterThanOrEqual(72)
  expect(desktop.buttonWhiteSpace).toBe('nowrap')

  await page.setViewportSize({ width: 375, height: 900 })
  await page.waitForTimeout(120)
  const mobile = await page.evaluate(() => {
    const card = document.querySelector<HTMLElement>('.user-detail-head')!.getBoundingClientRect()
    const titleElement = document.querySelector<HTMLElement>('.user-hero-title h2')!.getBoundingClientRect()
    return {
      cardRight: card.right,
      titleRight: titleElement.right,
      viewport: window.innerWidth,
      scrollWidth: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth),
    }
  })
  expect(mobile.viewport).toBe(375)
  expect(mobile.scrollWidth).toBeLessThanOrEqual(375)
  expect(mobile.cardRight).toBeLessThanOrEqual(375)
  expect(mobile.titleRight).toBeLessThanOrEqual(mobile.cardRight)
})

test('管理弹窗打开后焦点位于弹窗内并支持 Escape 关闭', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/server-groups')
  await page.getByRole('button', { name: '管理成员' }).click()
  const serverGroupDialog = page.getByRole('dialog')
  await expect(serverGroupDialog).toBeVisible()
  expect(
    await serverGroupDialog.evaluate((element) => element.contains(document.activeElement)),
  ).toBe(true)
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)

  await page.goto('/#/users')
  await page.getByRole('button', { name: '新建等级' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)

  await page.getByRole('button', { name: '创建账号' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('375px 底部导航满足 44px 触控热区且不横向溢出', async ({ page }) => {
  await mockAdminApi(page)
  await page.setViewportSize({ width: 375, height: 900 })
  await page.goto('/#/overview')
  const nav = page.getByRole('navigation', { name: '管理中心主导航' })
  await expect(nav.getByRole('button')).toHaveCount(7)
  await expectNoHorizontalOverflow(page)
  const scrollable = await nav.evaluate(
    (element) => element.scrollWidth > element.clientWidth,
  )
  expect(scrollable).toBe(true)
  const geometry = await nav.getByRole('button').evaluateAll((elements) =>
    elements.map((element) => {
      const rect = element.getBoundingClientRect()
      return { width: rect.width, height: rect.height, bottom: rect.bottom }
    }),
  )
  for (const item of geometry) {
    expect(item.width).toBeGreaterThanOrEqual(44)
    expect(item.height).toBeGreaterThanOrEqual(44)
    expect(item.bottom).toBeLessThanOrEqual(900)
  }
  await nav.getByRole('button', { name: '房间' }).click()
  await expect(page).toHaveURL(/#\/rooms$/)
  await expect(nav.getByRole('button', { name: '房间' })).toHaveAttribute('aria-current', 'page')
})

test('深色主题下八个页面均保持 Material 配色且无绿色残留', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/overview')
  await page.getByRole('button', { name: '切换到深色主题' }).click()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  for (const [route, expected] of routes) {
    await page.goto(`/#/${route}`)
    await expect(page.locator('body')).toContainText(expected)
    await expectNoGreen(page)
  }
})

test('八个页面的可见交互与辅助文字保持可读性基线', async ({ page }) => {
  await mockAdminApi(page)
  for (const [route, expected] of routes) {
    await page.goto(`/#/${route}`)
    await expect(page.locator('body')).toContainText(expected)
    const tiny = await page.evaluate(() => {
      const selectors =
        'button, a, .tag, .status-pill, .eyebrow, .field > span, .field small, .check-row, .section-note, .page-sub, .soft-summary, .avatar-tiny'
      const offenders: string[] = []
      for (const element of Array.from(document.querySelectorAll<HTMLElement>(selectors))) {
        const rect = element.getBoundingClientRect()
        const style = getComputedStyle(element)
        const text = element.textContent?.trim() ?? ''
        if (
          !text ||
          rect.width < 1 ||
          rect.height < 1 ||
          style.display === 'none' ||
          style.visibility === 'hidden' ||
          Number(style.opacity) < 0.05
        ) {
          continue
        }
        if (Number.parseFloat(style.fontSize) < 11.5) {
          offenders.push(`${element.tagName}.${element.className} ${style.fontSize} ${text.slice(0, 24)}`)
        }
      }
      return [...new Set(offenders)]
    })
    expect(tiny, `可见文字小于 11.5px: ${route}`).toEqual([])
  }
})

test('隐私红线：八个页面均不渲染接口附带的多余敏感字段', async ({ page }) => {
  await mockAdminApi(page)
  for (const [route, expected] of routes) {
    await page.goto(`/#/${route}`)
    await expect(page.locator('body')).toContainText(expected)
    const content = await page.content()
    for (const secret of SECRETS) {
      expect(content, `${route} leaked ${secret}`).not.toContain(secret)
    }
  }
})

test('审计页以中文显示成员固定 IP 与备注变更摘要', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/audit')
  await expect(page.getByRole('heading', { name: '审计', exact: true })).toBeVisible()
  await expect(page.locator('body')).toContainText('更新成员固定 IP')
  await expect(page.locator('body')).toContainText('已设为固定地址')
  await expect(page.locator('body')).toContainText('更新成员备注')
  await expect(page.locator('body')).toContainText('已清空备注')
  await expect(page.locator('body')).not.toContainText('member.ip.fixed')
  await expect(page.locator('body')).not.toContainText('member.note.clear')
})

test('强制下线使用“阻止自动重连”的准确提示且不泄露设备标识', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  await page.getByRole('button', { name: /alice/ }).click()
  await expect(page.getByRole('heading', { name: 'alice', exact: true })).toBeVisible()

  const session = page.locator('.session-row').filter({ hasText: '备用工作站' })
  await session.getByRole('button', { name: '下线' }).click()
  const dialog = page.getByRole('alertdialog')
  await expect(dialog).toContainText('阻止其在重新登录中心前自动重连')
  await expect(dialog).not.toContainText('尝试断开')
  await dialog.getByRole('button', { name: '确认下线并断开' }).click()

  const status = page.getByRole('status')
  await expect(status).toContainText('阻止对应设备在重新登录中心前自动重连')
  await expect(status).not.toContainText('SECRET_MACHINE_ID_58a1')
  await expect(status).not.toContainText('SECRET_TOKEN')
})

test('用户等级数字输入框与密码输入框采用统一控件样式', async ({ page }) => {
  await mockAdminApi(page)
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  await page.getByRole('button', { name: /alice/ }).click()
  await expect(page.getByRole('heading', { name: 'alice', exact: true })).toBeVisible()

  const shape = async (locator: ReturnType<Page['locator']>) =>
    locator.evaluate((element) => {
      const style = getComputedStyle(element)
      return {
        height: style.height,
        borderRadius: style.borderRadius,
        backgroundColor: style.backgroundColor,
        borderTopWidth: style.borderTopWidth,
      }
    })

  const numberInput = page.locator('.room-limit-section input[type="number"]')
  const passwordInput = page.locator('.password-section input[type="password"]').first()
  expect(await shape(numberInput)).toEqual(await shape(passwordInput))
})

test('速率与流量额度表单在强制能力未验证时锁定并给出准确提示', async ({ page }) => {
  await mockAdminApi(page, {
    available: false,
    gateway_enabled: true,
    enforcement_verified: false,
  })
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  await expect(page.getByRole('note')).toContainText(
    '受管网关已启用，但强制能力尚未通过部署验证',
  )
  await page.getByRole('button', { name: '新建等级' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText(
    '受管网关已启用，但强制能力尚未通过部署验证',
  )
  const traffic = dialog.locator('.tier-traffic-fieldset')
  await expect(traffic.locator('input')).toHaveCount(3)
  for (const input of await traffic.locator('input').all()) {
    await expect(input).toBeDisabled()
  }
  await expect(traffic.locator('select')).toBeDisabled()
})

test('能力关闭时已配置速率与流量的等级保持只读并阻止保存', async ({ page }) => {
  await mockAdminApi(page, {
    available: false,
    gateway_enabled: true,
    enforcement_verified: false,
  })
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  const plusCard = page.locator('.tier-card', { hasText: 'Plus' })
  await plusCard.getByRole('button', { name: '编辑' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('该等级已保存速率或流量额度')
  await expect(dialog.getByRole('button', { name: '保存等级' })).toBeDisabled()
  await expect(dialog.locator('input[type="text"]').first()).toBeDisabled()
  await expect(dialog.locator('.tier-traffic-fieldset input').first()).toBeDisabled()
})

test('强制能力通过验证后速率与流量额度表单可编辑', async ({ page }) => {
  await mockAdminApi(page, {
    available: true,
    gateway_enabled: true,
    enforcement_verified: true,
  })
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  await expect(page.getByRole('note')).toContainText('按房间聚合计量上下行速率与流量')
  await page.getByRole('button', { name: '新建等级' }).click()
  const traffic = page.getByRole('dialog').locator('.tier-traffic-fieldset')
  await expect(traffic.locator('input').first()).toBeEnabled()
  await expect(traffic.locator('select')).toBeEnabled()
})

test('375px 视口下等级编辑弹窗和流量字段不发生横向溢出', async ({ page }) => {
  await mockAdminApi(page, {
    available: true,
    gateway_enabled: true,
    enforcement_verified: true,
  })
  await page.setViewportSize({ width: 375, height: 900 })
  await page.goto('/#/users')
  await expect(page.getByRole('heading', { name: '用户等级与权益' })).toBeVisible()
  await page.getByRole('button', { name: '新建等级' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await expectNoHorizontalOverflow(page)
  const navCoveredByDialog = await page.evaluate(() => {
    const button = document.querySelector<HTMLElement>('.console-nav button')
    if (!button) return false
    const rect = button.getBoundingClientRect()
    const top = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2)
    return top !== null && !button.contains(top)
  })
  expect(navCoveredByDialog).toBe(true)
  const geometry = await dialog.evaluate((element) => {
    const rect = element.getBoundingClientRect()
    const controls = Array.from(element.querySelectorAll<HTMLElement>('input, select, button'))
      .map((control) => control.getBoundingClientRect())
      .filter((item) => item.width > 0 && item.height > 0)
    return {
      left: rect.left,
      right: rect.right,
      minControlLeft: Math.min(...controls.map((item) => item.left)),
      maxControlRight: Math.max(...controls.map((item) => item.right)),
      viewport: window.innerWidth,
    }
  })
  expect(geometry.left).toBeGreaterThanOrEqual(0)
  expect(geometry.right).toBeLessThanOrEqual(geometry.viewport)
  expect(geometry.minControlLeft).toBeGreaterThanOrEqual(geometry.left)
  expect(geometry.maxControlRight).toBeLessThanOrEqual(geometry.right)
})

test('375、900、1280 视口下八个页面无横向溢出', async ({ page }) => {
  await mockAdminApi(page)
  for (const width of [375, 900, 1280]) {
    await page.setViewportSize({ width, height: 900 })
    for (const [route, expected] of routes) {
      await page.goto(`/#/${route}`)
      await expect(page.locator('body')).toContainText(expected)
      await expectNoHorizontalOverflow(page)
    }
  }
})

test('房间成员详情、固定虚拟 IP 校验与备注编辑', async ({ page }) => {
  await mockAdminApi(page, undefined, true)
  await page.goto('/#/rooms/net-demo-1')
  await expect(page.getByRole('heading', { name: '演示房间' })).toBeVisible()
  let row = page.locator('.member-card').filter({ hasText: 'laptop-02' })
  await expect(row).toContainText('Ubuntu 24.04')
  await expect(row).toContainText('EasyTier 2.7.1')
  await expect(row).toContainText('2026')
  await expect(row).toContainText('研发测试机')

  await row.getByRole('button', { name: '编辑' }).click()
  let panel = row.locator('.member-edit-panel')
  await panel.locator('input').first().fill('10.144.1.50')
  await panel.locator('input').nth(1).fill('验收主机')
  await panel.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.getByRole('status')).toContainText('成员信息已更新')

  row = page.locator('.member-card').filter({ hasText: 'laptop-02' })
  await expect(row).toContainText('10.144.1.50')
  await expect(row).toContainText('固定')
  await expect(row).toContainText('验收主机')

  await row.getByRole('button', { name: '编辑' }).click()
  panel = row.locator('.member-edit-panel')
  await panel.locator('input').first().fill('10.144.1.2')
  await panel.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('已被房间内其他成员占用')
  await panel.getByRole('button', { name: '取消' }).click()

  row = page.locator('.member-card').filter({ hasText: 'laptop-02' })
  await row.getByRole('button', { name: '编辑' }).click()
  panel = row.locator('.member-edit-panel')
  await panel.locator('input').first().fill('')
  await panel.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.getByRole('status')).toContainText('成员信息已更新')
  row = page.locator('.member-card').filter({ hasText: 'laptop-02' })
  await expect(row).toContainText('10.144.1.30')
  await expect(row).toContainText('自动')
  await expect(row).toContainText('验收主机')
})

test('375px 视口下房间成员编辑面板不横向溢出', async ({ page }) => {
  await mockAdminApi(page, undefined, true)
  await page.setViewportSize({ width: 375, height: 900 })
  await page.goto('/#/rooms/net-demo-1')
  await expect(page.getByRole('heading', { name: '演示房间' })).toBeVisible()
  const row = page.locator('.member-card').filter({ hasText: 'laptop-02' })
  await row.getByRole('button', { name: '编辑' }).click()
  await expect(row.locator('.member-edit-panel')).toBeVisible()
  await expectNoHorizontalOverflow(page)
})
