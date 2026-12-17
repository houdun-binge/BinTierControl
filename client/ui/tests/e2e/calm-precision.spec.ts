import { expect, test, type Page } from '@playwright/test'

const DEMO_MACHINE_ID = '018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11'
const MOCK_SERVER_REF = 'server:5b8f0c1d2e3a4b5c'

async function loginDemo(page: Page, path = '/') {
  await page.goto(path)
  await expect(page.getByRole('heading', { name: '登录 BinTierControl' })).toBeVisible()
  await page.locator('input[autocomplete="username"]').fill('demo')
  await page.locator('input[autocomplete="current-password"]').fill('demo123456')
  await page.locator('.hearth-login-submit').click()
  await expect(page.locator('.hearth-app')).toBeVisible()
  await expect(page.locator('.hearth-home-page')).toBeVisible()
}

async function openNav(page: Page, label: string) {
  const order: Record<string, number> = {
    概览: 0,
    房间: 1,
    联系人: 2,
    设备: 3,
    设置: 4,
  }
  await page.locator('.hearth-primary-nav button').nth(order[label]).click()
}

async function expectNoHorizontalOverflow(page: Page) {
  const metric = await page.evaluate(() => ({
    width: window.innerWidth,
    root: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }))
  expect(metric.root, `root overflow at ${metric.width}px`).toBeLessThanOrEqual(metric.width)
  expect(metric.body, `body overflow at ${metric.width}px`).toBeLessThanOrEqual(metric.width)
}

async function expectNoSensitiveText(page: Page) {
  const text = await page.locator('body').innerText()
  expect(text).not.toContain(DEMO_MACHINE_ID)
  expect(text).not.toContain(MOCK_SERVER_REF)
  expect(text).not.toMatch(/peer_urls|network_secret|machine_id|client_url|credential_id/i)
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

async function smallTextOffenders(page: Page, minPx = 11) {
  return page.evaluate((minimum) => {
    const bad: string[] = []
    for (const el of Array.from(document.querySelectorAll<HTMLElement>('body *'))) {
      if (el.closest('[hidden], [aria-hidden="true"]')) continue
      const style = getComputedStyle(el)
      if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) < 0.05) {
        continue
      }
      const rect = el.getBoundingClientRect()
      if (rect.width < 1 || rect.height < 1) continue
      const hasDirectText = Array.from(el.childNodes).some(
        (node) => node.nodeType === Node.TEXT_NODE && (node.textContent ?? '').trim().length > 0,
      )
      if (!hasDirectText && !el.matches('input, select, textarea')) continue
      const size = parseFloat(style.fontSize)
      if (!Number.isFinite(size) || size >= minimum) continue
      const tag = el.tagName.toLowerCase()
      const cls = typeof el.className === 'string' && el.className ? `.${el.className.trim().replace(/\s+/g, '.')}` : ''
      const sample = (el.textContent ?? '').trim().replace(/\s+/g, ' ').slice(0, 18)
      bad.push(`${tag}${cls} ${size}px ${sample}`)
    }
    return [...new Set(bad)].slice(0, 24)
  }, minPx)
}

test('登录门禁不可关闭或绕过', async ({ page }) => {
  await page.goto('/')
  const dialog = page.getByRole('dialog', { name: '登录 BinTierControl' })
  await expect(dialog).toBeVisible()
  await expect(dialog).toContainText('登录门禁不可跳过')
  await page.keyboard.press('Escape')
  await expect(dialog).toBeVisible()
  await expect(page.locator('.hearth-app')).toHaveCount(0)
})

test('登录可保存会话并在下次启动自动恢复，未勾选时不会持久化', async ({ page }) => {
  await page.goto('/')
  const remember = page.getByRole('checkbox', { name: /记住登录状态，下次自动登录/ })
  await expect(remember).toBeChecked()
  await remember.uncheck()
  await page.locator('input[autocomplete="username"]').fill('demo')
  await page.locator('input[autocomplete="current-password"]').fill('demo123456')
  await page.locator('.hearth-login-submit').click()
  await expect(page.locator('.hearth-app')).toBeVisible()
  await expect
    .poll(() => page.evaluate(() => localStorage.getItem('bintier.demo.rememberLogin')))
    .toBeNull()

  await page.reload()
  await expect(page.getByRole('dialog', { name: '登录 BinTierControl' })).toBeVisible()
  await expect(page.locator('.hearth-app')).toHaveCount(0)

  await page.getByRole('checkbox', { name: /记住登录状态，下次自动登录/ }).check()
  await page.locator('input[autocomplete="username"]').fill('demo')
  await page.locator('input[autocomplete="current-password"]').fill('demo123456')
  await page.locator('.hearth-login-submit').click()
  await expect(page.locator('.hearth-app')).toBeVisible()
  await expect
    .poll(() => page.evaluate(() => localStorage.getItem('bintier.demo.rememberLogin')))
    .toBe('1')
  const stored = await page.evaluate(() => JSON.stringify(localStorage))
  expect(stored).not.toContain('demo123456')

  await page.reload()
  await expect(page.locator('.hearth-app')).toBeVisible()
  await expect(page.locator('.hearth-home-page')).toBeVisible()
  await expectNoSensitiveText(page)
})

test('右上角账户入口进入独立个人资料页并可跳转安全设置', async ({ page }) => {
  await loginDemo(page)
  await page.locator('.gm-account').click()
  await expect(page.locator('.gm-profile-page')).toBeVisible()
  await expect(page.getByRole('heading', { name: '个人资料' })).toBeVisible()
  await expect(page.locator('.hearth-settings-page')).toHaveCount(0)
  await expect(page.locator('.gm-profile-page')).toContainText('注册时间')
  await expect(page.locator('.gm-profile-page')).toContainText('当前等级')
  await expect(page.locator('.gm-profile-page')).toContainText('房间创建上限')
  await expect(page.locator('.gm-profile-page')).toContainText('剩余可创建')
  await expect(page.locator('.gm-profile-page')).toContainText('可用服务器组')
  await expect(page.locator('.gm-profile-page')).toContainText('Plus')
  await expectNoSensitiveText(page)

  await page.getByRole('button', { name: '账户与安全设置' }).click()
  await expect(page.locator('.hearth-settings-page')).toBeVisible()
})

test('Google 风格外壳保留五项主导航与当前页状态', async ({ page }) => {
  await loginDemo(page)
  await expect(page.locator('.gm-sidebar')).toBeVisible()
  await expect(page.locator('.gm-topbar')).toBeVisible()
  await expect(page.locator('#gm-open-search')).toBeVisible()

  const navItems = page.locator('.gm-primary-nav .gm-nav-item')
  await expect(navItems).toHaveCount(5)
  await expect(navItems.filter({ hasText: '概览' })).toHaveAttribute('aria-current', 'page')

  await openNav(page, '设备')
  await expect(page.locator('.gm-primary-nav .gm-nav-item.is-active')).toContainText('设备')
  await expect(page.locator('.gm-primary-nav .gm-nav-item.is-active')).toHaveAttribute(
    'aria-current',
    'page',
  )
  await expect(page.locator('.hearth-devices-page')).toBeVisible()
})

test('Ctrl K 命令面板支持检索、键盘跳转、Esc 关闭与焦点恢复', async ({ page }) => {
  await loginDemo(page)
  await page.locator('#gm-open-search').click()
  const dialog = page.getByRole('dialog', { name: '全局搜索' })
  const input = dialog.getByRole('combobox', { name: '搜索页面、房间、联系人或设备' })
  await expect(dialog).toBeVisible()
  await expect(input).toBeFocused()
  await expect(page.locator('#gm-app-frame')).toHaveAttribute('inert', '')

  await input.fill('演示房间')
  const option = dialog.getByRole('option', { name: /演示房间/ }).first()
  await expect(option).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(dialog).toBeHidden()
  await expect(page.locator('.hearth-room-page')).toBeVisible()
  await expect(page.locator('#gm-app-frame')).not.toHaveAttribute('inert', '')

  await page.locator('#gm-open-search').click()
  await expect(dialog).toBeVisible()
  await expect(input).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(page.locator('#gm-open-search')).toBeFocused()

  await page.keyboard.press('Control+K')
  await expect(dialog).toBeVisible()
  await expect(input).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('通知中心采用统一卡片结构并支持筛选与跳转', async ({ page }) => {
  await loginDemo(page)
  await page.locator('.gm-topbar button[title="通知"]').click()

  const view = page.locator('.gm-notifications-page')
  await expect(view).toBeVisible()
  await expect(view.getByRole('heading', { name: '通知中心' })).toBeVisible()
  await expect(page.locator('.gm-notif-row')).toHaveCount(5)

  const tabs = page.locator('.gm-notif-tab')
  await expect(tabs.filter({ hasText: '全部' })).toHaveAttribute('aria-pressed', 'true')
  await tabs.filter({ hasText: '未读' }).click()
  await expect(tabs.filter({ hasText: '未读' })).toHaveAttribute('aria-pressed', 'true')
  await expect(page.locator('.gm-notif-row')).toHaveCount(4)
  await expect(page.locator('.gm-notif-row.is-unread')).toHaveCount(4)

  await tabs.filter({ hasText: '全部' }).click()
  await page.locator('.gm-notif-row').filter({ hasText: '房间配置同步失败' }).click()
  await expect(page.locator('.hearth-room-page')).toBeVisible()
})

test('运行组件页保留固定版本边界并支持校验', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '设置')
  await page
    .locator('.hearth-settings-page')
    .getByRole('button', { name: '运行组件', exact: true })
    .click()

  const view = page.locator('.gm-kernels-page')
  await expect(view).toBeVisible()
  await expect(view.getByRole('heading', { name: '运行组件' })).toBeVisible()
  await expect(view.locator('.gm-kernel-card')).toHaveCount(3)
  await expect(view.locator('.gm-kernel-ready')).toContainText('EasyTier 2.7.1')

  await view.getByRole('button', { name: '校验', exact: true }).click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText('校验通过')
})

test('房间历史与服务入口弹窗保持统一交互和布局', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')

  const history = page.locator('.gm-history-card')
  await expect(history).toBeVisible()
  await expect(history.locator('.gm-history-stats')).toBeVisible()
  await expect(history.locator('.gm-history-stats > div')).toHaveCount(5)
  await expect(history.locator('.gm-history-range button.is-active')).toContainText('1 小时')
  await expect(history.locator('.gm-history-section')).toHaveCount(3)

  await page.getByRole('button', { name: '添加服务' }).click()
  const dialog = page.getByRole('dialog', { name: '添加服务入口' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByLabel('名称')).toBeVisible()
  await expect(dialog.getByLabel('所在房间')).toBeVisible()
  await dialog.getByRole('button', { name: '取消' }).click()
  await expect(dialog).toBeHidden()
})

test('可读性：登录页与主要页面的可见文字不小于 11px', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByRole('dialog', { name: '登录 BinTierControl' })).toBeVisible()
  expect(await smallTextOffenders(page), '登录页存在小于 11px 的文字').toEqual([])

  await loginDemo(page)
  for (const label of ['概览', '房间', '联系人', '设备', '设置']) {
    await openNav(page, label)
    await expect(page.locator('.hearth-app')).toBeVisible()
    expect(await smallTextOffenders(page), `${label}存在小于 11px 的文字`).toEqual([])
  }

  await openNav(page, '房间')
  const card = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  await card.getByRole('button', { name: /成员/ }).click()
  expect(await smallTextOffenders(page), '房间成员面板存在小于 11px 的文字').toEqual([])
})

test('登录后主要页面无绿色残留、无旧文案且无控制台错误', async ({ page }) => {
  const errors: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(error.message))

  await page.goto('/')
  await expect(page.getByText('BinTierControl', { exact: true })).toBeVisible()
  await expectNoGreen(page)
  await loginDemo(page)

  const pages = [
    ['概览', '.hearth-home-page', '网络概览'],
    ['房间', '.hearth-room-page', '创建、加入并管理虚拟网络房间'],
    ['联系人', '.hearth-friends-page', '管理联系人关系与房间共享权限'],
    ['设备', '.hearth-devices-page', '设备列表'],
    ['设置', '.hearth-settings-page', '管理界面外观、启动行为'],
  ] as const

  for (const [label, selector, expected] of pages) {
    await openNav(page, label)
    await expect(page.locator(selector)).toBeVisible()
    await expect(page.locator('body')).toContainText(expected)
    const text = await page.locator('body').innerText()
    expect(text).not.toMatch(/Hearth|围炉|家里的电脑|不会强制断开/i)
    await expectNoGreen(page)
  }

  expect(errors).toEqual([])
})

test('只读共享不显示虚拟 IP、实时流量与连接详情', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const readOnlySwitch = page.locator('.hearth-room-switch').filter({ hasText: '只读演示房间' })
  await readOnlySwitch.click()
  await expect(page.locator('.hearth-room-page')).toContainText('只读共享，不显示连接详情')

  const card = page.locator('.room-card').filter({ hasText: '只读演示房间' })
  await expect(card).toBeVisible()
  await expect(card).toContainText('只读共享：可以查看房间信息，不能加入组网')
  await expect(card).not.toContainText('虚拟 IP')
  await expect(card).not.toContainText('流量（收 / 发）')
  await expect(card).not.toContainText('10.144.9.2')
  await expect(card).not.toContainText('实时流量')
})

test('只读共享成员面板始终隐藏地址、系统详情与备注', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  const card = page.locator('.room-card').filter({ hasText: '只读演示房间' })
  await card.getByRole('button', { name: /成员/ }).click()
  const panel = card.locator('.room-members')
  await expect(panel).toContainText('陈默的只读设备')
  const text = await panel.innerText()
  expect(text).not.toContain('10.144.9.9')
  expect(text).not.toContain('Windows 11')
  expect(text).not.toContain('2.7.1')
  expect(text).not.toContain('仅房主可见的备注')
  await expect(panel.getByRole('button', { name: '编辑成员' })).toHaveCount(0)
})

test('房主可查看成员详情并编辑固定 IP、备注与恢复自动分配', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  const card = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  await card.getByRole('button', { name: /成员/ }).click()
  const panel = card.locator('.room-members')
  const laptop = panel.locator('.member-row').filter({ hasText: 'laptop-02' })
  await expect(laptop).toContainText('Ubuntu 24.04')
  await expect(laptop).toContainText('EasyTier 2.7.1')
  await expect(laptop).toContainText('研发测试机')

  await laptop.getByRole('button', { name: '编辑成员' }).click()
  await laptop.locator('input').first().fill('10.144.1.50')
  await laptop.locator('input').nth(1).fill('验收主机')
  await laptop.getByRole('button', { name: '保存', exact: true }).click()
  await expect(panel.locator('.banner-success')).toContainText('成员信息已保存')

  let updated = panel.locator('.member-row').filter({ hasText: 'laptop-02' })
  await expect(updated).toContainText('固定 IP')
  await expect(updated).toContainText('10.144.1.50')
  await expect(updated).toContainText('验收主机')

  await updated.getByRole('button', { name: '编辑成员' }).click()
  await updated.locator('input').first().fill('10.144.1.3')
  await updated.getByRole('button', { name: '保存', exact: true }).click()
  await expect(panel.locator('.banner-error')).toContainText('已被房间内其他成员占用')
  await expect(panel.locator('.banner-error')).not.toContainText('检查账号密码')
  await updated.getByRole('button', { name: '取消' }).click()

  updated = panel.locator('.member-row').filter({ hasText: 'laptop-02' })
  await updated.getByRole('button', { name: '编辑成员' }).click()
  await updated.locator('input').first().fill('')
  await updated.getByRole('button', { name: '保存', exact: true }).click()
  await expect(panel.locator('.banner-success')).toContainText('成员信息已保存')
  updated = panel.locator('.member-row').filter({ hasText: 'laptop-02' })
  await expect(updated).not.toContainText('固定 IP')
  await expect(updated).toContainText('验收主机')
})

test('审批容量不足只显示房间成员上限原因，不附加连接提示', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  const card = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  await card.getByRole('button', { name: /成员/ }).click()
  const panel = card.locator('.room-members')
  const request = panel.locator('.member-row.is-request')
  await expect(request).toBeVisible()

  await request.getByRole('button', { name: '允许', exact: true }).click()
  const error = panel.locator('.banner-error')
  await expect(error).toContainText('B1010 该房间最多可容纳 5 名成员（含房主设备），当前已有 5 名')
  await expect(error).not.toContainText('检查账号密码')
  await expect(request).toBeVisible()
})

test('当前设备不能被移除或封禁', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '设备')
  await expect(page.locator('.hearth-devices-page')).toBeVisible()

  const selfRow = page.locator('.hearth-device-row.is-self')
  await expect(selfRow).toBeVisible()
  await expect(selfRow).toContainText('当前设备不可移除或封禁')
  await expect(selfRow.getByRole('button', { name: '移除', exact: true })).toHaveCount(0)
  await expect(selfRow.getByRole('button', { name: '封禁', exact: true })).toHaveCount(0)
})

test('设备版本与最后在线信息允许换行且不会被省略号截断', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '设备')
  const meta = page.locator('.hearth-device-row').first().locator('.hearth-device-copy p')
  await expect(meta).toBeVisible()
  await meta.evaluate((element) => {
    element.textContent =
      'Windows unknown · EasyTier 2.7.1-0d9c52b1-20261115 · 最后在线 11 分钟前'
  })
  const layout = await meta.evaluate((element) => {
    const style = getComputedStyle(element)
    return {
      whiteSpace: style.whiteSpace,
      textOverflow: style.textOverflow,
      clipped: element.scrollWidth > element.clientWidth,
      lineHeight: parseFloat(style.lineHeight),
      height: element.getBoundingClientRect().height,
    }
  })
  expect(layout.whiteSpace).toBe('normal')
  expect(layout.textOverflow).toBe('clip')
  expect(layout.clipped).toBe(false)
  expect(layout.height).toBeGreaterThan(layout.lineHeight * 1.5)
})

test('登录后不自动组网，进入已加入房间才开始连接', async ({ page }) => {
  await loginDemo(page)
  await expect(page.getByText('组网未连接', { exact: false }).first()).toBeVisible()
  await expect(page.getByRole('button', { name: '连接组网', exact: true })).toHaveCount(0)

  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toContainText('组网未连接')
  await expect(page.getByRole('button', { name: '连接组网', exact: true })).toHaveCount(0)

  await page.locator('.hearth-room-switch').filter({ hasText: '演示房间' }).first().click()
  await expect(page.getByRole('button', { name: '断开组网', exact: true })).toBeVisible()
  await expect(page.locator('.hearth-room-page')).toContainText('组网运行中')
})

test('仅剩一个已加入房间时仍可从房间卡片进入并开始连接', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const friendCard = page.locator('.room-card').filter({ hasText: '周野的测试间' })
  await friendCard.getByRole('button', { name: '退出', exact: true }).click()
  await expect(page.locator('.room-card').filter({ hasText: '周野的测试间' })).toHaveCount(0)

  const viewCard = page.locator('.room-card').filter({ hasText: '只读演示房间' })
  await viewCard.getByRole('button', { name: '移除', exact: true }).click()
  await expect(page.locator('.room-card').filter({ hasText: '只读演示房间' })).toHaveCount(0)

  await expect(page.locator('.hearth-room-switcher')).toHaveCount(0)
  const roomCard = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  const enterButton = roomCard.getByRole('button', { name: '进入房间', exact: true })
  await expect(enterButton).toBeVisible()
  await enterButton.click()
  await expect(page.locator('.gm-room-status-strip')).toContainText('组网运行中')
  await expect(page.getByRole('button', { name: '断开组网', exact: true })).toBeVisible()
})

test('创建房间只能使用可用服务器组并展示动态绑定结果', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const groupSelect = page.getByLabel('选择用于组网的服务器组')
  await expect(groupSelect).toHaveValue('group-demo-south')
  await expect(groupSelect.locator('option', { hasText: '华东备用' })).toBeDisabled()
  await expect(groupSelect.locator('option', { hasText: '华南节点' })).toContainText(
    '2 个 EasyTier 服务器节点',
  )

  await page.locator('#hearth-room-name-input').fill('验收协作房间')
  await page.locator('.hearth-room-form.is-create button[type="submit"]').click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText(
    '已创建房间「验收协作房间」并加入',
  )

  const card = page.locator('.room-card').filter({ hasText: '验收协作房间' })
  await expect(card).toBeVisible()
  await expect(card).toContainText('服务器组：华南节点（2 个节点）')
  await expect(card).toContainText('已加入')
  await expect(card).not.toContainText(/peer_urls|network_secret|machine_id/i)
})

test('邀请码直接加入与待确认申请使用不同的成员状态', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const inviteInput = page.locator('.hearth-room-form:not(.is-create) input')
  const inviteSubmit = page.locator('.hearth-room-form:not(.is-create) button[type="submit"]')

  await inviteInput.fill('9F8E-7D6C-5B4A-3928-1706-F5E4')
  await inviteSubmit.click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText(
    '已通过邀请加入「林可的协作间」',
  )
  const joined = page.locator('.room-card').filter({ hasText: '林可的协作间' })
  await expect(joined).toContainText('邀请加入')
  await expect(joined).toContainText('已加入')
  await expect(joined).not.toContainText('待房主确认')

  await inviteInput.fill('8A7B-6C5D-4E3F-2A1B-0C9D-8E7F')
  await inviteSubmit.click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText(
    '已申请加入「周野的协作间」，等待房主确认',
  )
  const pending = page.locator('.room-card').filter({ hasText: '周野的协作间' })
  await expect(pending).toContainText('待房主确认')
  await expect(pending).toContainText('已申请加入')
  await expect(pending).toContainText('只有房主可管理')
})

test('首次邀请码兑换遇到设备尚未连接中心时自动重试成功', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const inviteInput = page.locator('.hearth-room-form:not(.is-create) input')
  await inviteInput.fill('7A6B-5C4D-3E2F-1A0B-9C8D-7E6F')
  await page.locator('.hearth-room-form:not(.is-create) button[type="submit"]').click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText(
    '已通过邀请加入「林可的协作间」',
    { timeout: 10_000 },
  )
  await expect(page.locator('.room-card').filter({ hasText: '林可的协作间' })).toContainText(
    '已加入',
  )
})

test('待确认申请不计入已加入房间且兑换后停止组网', async ({ page }) => {
  const pendingCode = '8A7B-6C5D-4E3F-2A1B-0C9D-8E7F'
  await loginDemo(page)
  await openNav(page, '房间')
  await expect(page.locator('.hearth-room-page')).toBeVisible()

  const chips = page.locator('.gm-filter-chip')
  await expect(chips.filter({ hasText: '已加入' })).toHaveText(/已加入\s*2/)
  await expect(chips.filter({ hasText: '待确认' })).toHaveText(/待确认\s*1/)

  const inviteInput = page.locator('.hearth-room-form:not(.is-create) input')
  await inviteInput.fill(pendingCode)
  await page.locator('.hearth-room-form:not(.is-create) button[type="submit"]').click()
  await expect(page.locator('.hearth-inline-notice.is-info')).toContainText(
    '已申请加入「周野的协作间」，等待房主确认',
  )

  await expect(chips.filter({ hasText: '全部' })).toHaveText(/全部\s*4/)
  await expect(chips.filter({ hasText: '已加入' })).toHaveText(/已加入\s*2/)
  await expect(chips.filter({ hasText: '待确认' })).toHaveText(/待确认\s*2/)

  const metric = (label: string) =>
    page.locator('.gm-room-status-metrics > div').filter({ hasText: label }).locator('dd')
  await expect(metric('已加入房间')).toHaveText('2')
  await expect(metric('待确认申请')).toHaveText('2')
  await expect(page.locator('.gm-room-status-strip')).toContainText('组网未连接')
  await expect(page.locator('.gm-room-status-strip')).not.toContainText('组网运行中')
  await expect(page.getByRole('button', { name: '断开组网', exact: true })).toHaveCount(0)

  const pending = page.locator('.room-card').filter({ hasText: '周野的协作间' })
  await expect(pending).toContainText('待房主确认')
  await expect(pending).not.toContainText('虚拟 IP')
  await expect(pending).not.toContainText('位成员在线')
  await expect(pending).not.toContainText('成员详情')
  expect(await page.locator('body').innerText()).not.toContain(pendingCode)

  await openNav(page, '概览')
  await expect(page.locator('.gm-stat-card').filter({ hasText: '已加入房间' })).toContainText('2')
  await expect(
    page.locator('.gm-stat-card').filter({ hasText: '已加入房间' }),
  ).not.toContainText('3')
  await expect(page.locator('.gm-request-list')).toContainText('申请加入「周野的协作间」')
  await expect(page.locator('.gm-request-list')).toContainText('等待房主确认')
})

test('账号安全的强制下线确认说明会断连并阻止自动重连', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '设置')
  await expect(page.locator('.hearth-settings-page')).toBeVisible()
  await expect(page.getByText('账号安全', { exact: true })).toBeVisible()
  const description = page.locator('.security-section')
  await expect(description).toContainText('阻止其在重新登录中心前自动重连')
  await expect(description).not.toContainText('不会强制断开')

  let confirmText = ''
  page.once('dialog', async (dialog) => {
    confirmText = dialog.message()
    await dialog.dismiss()
  })
  await page.locator('.security-row').filter({ hasText: '备用工作站' }).getByRole('button', { name: '终止' }).click()
  await expect.poll(() => confirmText).toContain('当前 EasyTier 组网连接将被断开')
  expect(confirmText).toContain('阻止自动重连')
  expect(confirmText).not.toContain('不会被强制断开')
})

test('客户端主要页面不渲染中心设备标识、对等内部引用与敏感字段名', async ({ page }) => {
  await loginDemo(page)
  for (const label of ['概览', '房间', '联系人', '设备', '设置']) {
    await openNav(page, label)
    await expectNoSensitiveText(page)
  }

  await page.locator('.gm-topbar button[title="通知"]').click()
  await expect(page.locator('.gm-notifications-page')).toBeVisible()
  await expectNoSensitiveText(page)

  await openNav(page, '设置')
  await page
    .locator('.hearth-settings-page')
    .getByRole('button', { name: '运行组件', exact: true })
    .click()
  await expect(page.locator('.gm-kernels-page')).toBeVisible()
  await expectNoSensitiveText(page)
})

test('375、900、1280 视口下五个一级页面无横向溢出', async ({ page }) => {
  await loginDemo(page)
  const pages = [
    ['概览', '.hearth-home-page'],
    ['房间', '.hearth-room-page'],
    ['联系人', '.hearth-friends-page'],
    ['设备', '.hearth-devices-page'],
    ['设置', '.hearth-settings-page'],
  ] as const

  for (const width of [375, 900, 1280]) {
    await page.setViewportSize({ width, height: 900 })
    for (const [label, selector] of pages) {
      await openNav(page, label)
      await expect(page.locator(selector)).toBeVisible()
      await expectNoHorizontalOverflow(page)
    }
  }
})

test('375px 移动端顶部操作与底部导航保持 44px 触控热区', async ({ page }) => {
  await loginDemo(page)
  await page.setViewportSize({ width: 375, height: 812 })
  await expect(page.locator('.gm-primary-nav')).toBeVisible()

  const undersized = await page
    .locator('.gm-topbar button, .gm-primary-nav button')
    .evaluateAll((nodes) =>
      nodes.flatMap((node) => {
        const element = node as HTMLElement
        const rect = element.getBoundingClientRect()
        if (rect.width < 1 || rect.height < 1) return []
        if (rect.width >= 44 && rect.height >= 44) return []
        return [
          `${element.getAttribute('aria-label') ?? element.textContent?.trim() ?? 'button'}: ${Math.round(rect.width)}x${Math.round(rect.height)}`,
        ]
      }),
    )
  expect(undersized).toEqual([])
})

test('浅色与深色主题切换后均无绿色残留', async ({ page }) => {
  await loginDemo(page)
  const switcher = page.locator('button[title^="外观："]').first()
  for (let index = 0; index < 3; index += 1) {
    const current = await page.evaluate(() => document.documentElement.getAttribute('data-theme'))
    if (current === 'dark') break
    await switcher.click()
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.getAttribute('data-theme')))
    .toBe('dark')
  await expectNoGreen(page)

  await page.locator('.gm-topbar button[title="通知"]').click()
  await expect(page.locator('.gm-notifications-page')).toBeVisible()
  await expectNoGreen(page)

  await openNav(page, '设置')
  await page
    .locator('.hearth-settings-page')
    .getByRole('button', { name: '运行组件', exact: true })
    .click()
  await expect(page.locator('.gm-kernels-page')).toBeVisible()
  await expectNoGreen(page)

  await openNav(page, '房间')
  await expect(page.locator('.gm-history-card')).toBeVisible()
  await expectNoGreen(page)

  for (let index = 0; index < 3; index += 1) {
    const current = await page.evaluate(() => document.documentElement.getAttribute('data-theme'))
    if (current === 'light') break
    await switcher.click()
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.getAttribute('data-theme')))
    .toBe('light')
  await expectNoGreen(page)
})

test('成员详情与编辑面板在窄屏下不产生横向溢出', async ({ page }) => {
  await loginDemo(page)
  await openNav(page, '房间')
  const card = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  await card.getByRole('button', { name: /成员/ }).click()
  const laptop = card.locator('.member-row').filter({ hasText: 'laptop-02' })
  for (const width of [375, 900]) {
    await page.setViewportSize({ width, height: 900 })
    await expectNoHorizontalOverflow(page)
    if (await laptop.getByRole('button', { name: '编辑成员' }).count()) {
      await laptop.getByRole('button', { name: '编辑成员' }).click()
    }
    await expectNoHorizontalOverflow(page)
    await laptop.getByRole('button', { name: '取消' }).click()
  }
})

test('通知、运行组件与房间历史在窄屏下无横向溢出且保持可读', async ({ page }) => {
  await loginDemo(page)

  for (const width of [375, 900, 1280]) {
    await page.setViewportSize({ width, height: 900 })

    await page.locator('.gm-topbar button[title="通知"]').click()
    await expect(page.locator('.gm-notifications-page')).toBeVisible()
    await expect(page.locator('.gm-notif-row')).toHaveCount(5)
    await expectNoHorizontalOverflow(page)
    expect(await smallTextOffenders(page), `通知中心 @${width}px 存在小于 11px 的文字`).toEqual([])

    await openNav(page, '设置')
    await page
      .locator('.hearth-settings-page')
      .getByRole('button', { name: '运行组件', exact: true })
      .click()
    await expect(page.locator('.gm-kernels-page')).toBeVisible()
    await expect(page.locator('.gm-kernel-card')).toHaveCount(3)
    await expectNoHorizontalOverflow(page)
    expect(await smallTextOffenders(page), `运行组件 @${width}px 存在小于 11px 的文字`).toEqual([])

    await openNav(page, '房间')
    await expect(page.locator('.gm-history-card')).toBeVisible()
    await expect(page.locator('.gm-history-stats')).toBeVisible()
    await expectNoHorizontalOverflow(page)
    expect(await smallTextOffenders(page), `房间历史 @${width}px 存在小于 11px 的文字`).toEqual([])
  }
})

test('取消管理员授权后在房间页重新授权并连接，不要求重启客户端', async ({ page }) => {
  await loginDemo(page, '/?deny-elevation=1')
  await openNav(page, '房间')
  const room = page.locator('.room-card').filter({ hasText: '演示房间' }).first()
  await room.getByRole('button', { name: '进入房间' }).click()

  const banner = page
    .locator('.hearth-inline-notice')
    .filter({ hasText: 'TUN 组网内核尚未启动' })
  await expect(banner).toBeVisible()
  const text = await page.locator('body').innerText()
  expect(text).not.toContain('以管理员重启')
  expect(text).not.toContain('重启 BinTierControl')
  expect(text).toContain('无需重启客户端')

  const retry = banner.getByRole('button', { name: '重新授权并连接' })
  await expect(retry).toBeVisible()
  for (const width of [375, 900, 1280]) {
    await page.setViewportSize({ width, height: 900 })
    await expectNoHorizontalOverflow(page)
  }
  await retry.click()
  await expect(banner).toBeVisible()
  await expectNoSensitiveText(page)
})
