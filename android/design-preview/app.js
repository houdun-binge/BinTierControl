(() => {
  'use strict';

  const params = new URLSearchParams(window.location.search);
  const TABS = [
    { key: 'home', label: '概览', icon: 'home' },
    { key: 'rooms', label: '房间', icon: 'rooms' },
    { key: 'contacts', label: '联系人', icon: 'contacts' },
    { key: 'devices', label: '设备', icon: 'devices' },
    { key: 'me', label: '我', icon: 'me' },
  ];
  const TAB_LABELS = Object.fromEntries(TABS.map((item) => [item.key, item.label]));
  const ROOM_FILTERS = [
    { key: 'all', label: '全部' },
    { key: 'owned', label: '我创建的' },
    { key: 'joined', label: '已加入' },
    { key: 'shared', label: '共享' },
  ];

  const ICON_PATHS = {
    brand:
      '<circle cx="6" cy="7" r="2.2"/><circle cx="18" cy="7" r="2.2"/><circle cx="12" cy="17.5" r="2.2"/><path d="M8.1 8 10.8 15.4M15.9 8l-2.7 7.4M8.2 7h7.6"/>',
    home:
      '<rect x="3.5" y="3.5" width="7" height="7" rx="2"/><rect x="13.5" y="3.5" width="7" height="7" rx="2"/><rect x="3.5" y="13.5" width="7" height="7" rx="2"/><rect x="13.5" y="13.5" width="7" height="7" rx="2"/>',
    rooms:
      '<path d="M12 3 4.5 7.2v9.6L12 21l7.5-4.2V7.2L12 3Z"/><path d="m4.8 7.4 7.2 4.1 7.2-4.1M12 11.5V21"/>',
    contacts:
      '<circle cx="9" cy="8" r="3.1"/><path d="M3.5 19c.5-3 2.6-5 5.5-5s5 2 5.5 5"/><circle cx="17" cy="9" r="2.3"/><path d="M15.7 14.3c2.6.1 4.4 1.8 4.8 4.4"/>',
    devices:
      '<rect x="2.8" y="4.5" width="13.5" height="9.5" rx="2"/><path d="M7 18h5"/><rect x="16.5" y="8" width="5" height="10.5" rx="1.5"/>',
    me: '<circle cx="12" cy="8" r="3.5"/><path d="M5 20c.6-3.7 3.4-6 7-6s6.4 2.3 7 6"/>',
    bell: '<path d="M18 9.5a6 6 0 0 0-12 0c0 7-2.5 7-2.5 7h17S18 16.5 18 9.5Z"/><path d="M10 20h4"/>',
    search: '<circle cx="10.5" cy="10.5" r="6.5"/><path d="m15.5 15.5 4.4 4.4"/>',
    chevron: '<path d="m9 5 7 7-7 7"/>',
    back: '<path d="m15 5-7 7 7 7"/>',
    plus: '<path d="M12 5v14M5 12h14"/>',
    ticket:
      '<path d="M4 8.5A2.5 2.5 0 0 0 4 15v3.5h16V15a2.5 2.5 0 0 1 0-6.5V5H4v3.5Z"/><path d="M12 7.5v2M12 11v2M12 14.5v2"/>',
    shield:
      '<path d="M12 3 5 6v5.5c0 4.4 2.8 7.7 7 9.5 4.2-1.8 7-5.1 7-9.5V6l-7-3Z"/><path d="m9.2 12 1.9 1.9 3.8-4"/>',
    info: '<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5M12 8h.01"/>',
    logout:
      '<path d="M10 4H5.5A1.5 1.5 0 0 0 4 5.5v13A1.5 1.5 0 0 0 5.5 20H10"/><path d="M14.5 8 19 12l-4.5 4M9 12h9.5"/>',
    close: '<path d="m6 6 12 12M18 6 6 18"/>',
    more: '<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>',
    copy:
      '<rect x="8" y="8" width="11" height="11" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>',
    clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 1.8"/>',
    pulse: '<path d="M3 12h4l2.2-6 4.1 12 2.2-6H21"/>',
    key: '<circle cx="8" cy="15" r="3.5"/><path d="m10.5 12.5 8-8M15.5 7.5l2 2M13.5 9.5l2 2"/>',
    layers:
      '<path d="m12 3 8.5 4.7L12 12.4 3.5 7.7 12 3Z"/><path d="m4.5 12 7.5 4.2 7.5-4.2M4.5 16l7.5 4.2 7.5-4.2"/>',
    userPlus:
      '<circle cx="9" cy="8" r="3.2"/><path d="M3.5 19c.5-3 2.6-5 5.5-5 1.2 0 2.3.3 3.2.8"/><path d="M18 9v6M15 12h6"/>',
    lock:
      '<rect x="5" y="10" width="14" height="10" rx="2.5"/><path d="M8 10V7.5a4 4 0 1 1 8 0V10"/>',
    edit: '<path d="m4 20 4.2-1 10.3-10.3a2.1 2.1 0 0 0-3-3L5.2 16 4 20Z"/><path d="m14.2 6.8 3 3"/>',
    trash: '<path d="M4 7h16M9 7V5h6v2M7 7l.8 12h8.4L17 7"/>',
    ban: '<circle cx="12" cy="12" r="8.5"/><path d="m6 6 12 12"/>',
    phone: '<rect x="7" y="3" width="10" height="18" rx="2.5"/><path d="M10.5 18.5h3"/>',
    laptop: '<rect x="4" y="5" width="16" height="11" rx="2"/><path d="M2.5 19h19"/>',
    refresh:
      '<path d="M20 7v5h-5"/><path d="M4 17v-5h5"/><path d="M6.5 8A7 7 0 0 1 19 10M17.5 16A7 7 0 0 1 5 14"/>',
    power: '<path d="M12 3v8"/><path d="M7.5 6.5a7 7 0 1 0 9 0"/>',
    globe:
      '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.5 2.4 3.8 5.2 3.8 8.5s-1.3 6.1-3.8 8.5c-2.5-2.4-3.8-5.2-3.8-8.5S9.5 5.9 12 3.5Z"/>',
    settings:
      '<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.2"/><circle cx="8" cy="17" r="2.2"/>',
  };

  function icon(name, extraClass = '') {
    return `<svg class="icon ${extraClass}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICON_PATHS[name] || ''}</svg>`;
  }

  function esc(value) {
    return String(value ?? '').replace(/[&<>"']/g, (char) => {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[char];
    });
  }

  const defaultUser = {
    name: '林澈',
    initials: 'LC',
    username: 'lin.chen',
    tier: 'Plus',
    expires: '2027-01-31',
    registered: '2026-03-18',
    roomsLimit: 3,
    memberLimit: 12,
    rate: '不限',
    traffic: '不限',
    groups: ['华南节点', '华东节点'],
  };

  function makeSelfMember() {
    return {
      id: 'member-self',
      name: state.user.name,
      initials: state.user.initials,
      isSelf: true,
      system: 'Android 15',
      kernel: 'EasyTier 2.7.1',
      last: '在线',
      note: '当前设备',
      ip: '10.42.0.2',
      ipMode: '固定',
      online: true,
      tone: 'blue',
    };
  }

  function initialRooms() {
    return [
      {
        id: 'rd-lab',
        name: '研发测试环境',
        group: '华南节点',
        mode: 'P2P 优先',
        role: '房主',
        owner: true,
        tone: 'blue',
        icon: 'layers',
        readOnly: false,
        limit: 12,
        pendingRequest: 1,
        note: '团队日常联调与测试',
        memberList: [
          {
            id: 'member-self',
            name: '林澈',
            initials: 'LC',
            isSelf: true,
            system: 'Android 15',
            kernel: 'EasyTier 2.7.1',
            last: '在线',
            note: '当前设备',
            ip: '10.42.0.2',
            ipMode: '固定',
            online: true,
            tone: 'blue',
          },
          {
            id: 'member-zhou',
            name: '周予',
            initials: 'ZY',
            system: 'Windows 11',
            kernel: 'EasyTier 2.7.1',
            last: '在线',
            note: '测试机',
            ip: '10.42.0.3',
            ipMode: '固定',
            online: true,
            tone: 'violet',
          },
          {
            id: 'member-chen',
            name: '陈墨',
            initials: 'CM',
            system: 'macOS 15',
            kernel: 'EasyTier 2.7.1',
            last: '2 分钟前',
            note: '',
            ip: '',
            ipMode: '自动分配',
            online: true,
            tone: 'amber',
          },
          {
            id: 'member-gu',
            name: '顾言',
            initials: 'GY',
            system: 'Ubuntu 24.04',
            kernel: 'EasyTier 2.7.1',
            last: '1 小时前',
            note: '构建节点',
            ip: '10.42.0.5',
            ipMode: '固定',
            online: false,
            tone: 'slate',
          },
        ],
      },
      {
        id: 'img-build',
        name: '镜像构建协作',
        group: '华东节点',
        mode: 'P2P 优先',
        role: '成员',
        owner: false,
        tone: 'violet',
        icon: 'layers',
        readOnly: false,
        limit: 12,
        pendingRequest: 0,
        note: '镜像构建与发布协作',
        memberList: [
          {
            id: 'member-host',
            name: '秦川',
            initials: 'QC',
            system: 'Windows 11',
            kernel: 'EasyTier 2.7.1',
            last: '在线',
            note: '房主',
            ip: '10.43.0.2',
            ipMode: '固定',
            online: true,
            tone: 'blue',
          },
          {
            id: 'member-self-build',
            name: '林澈',
            initials: 'LC',
            isSelf: true,
            system: 'Android 15',
            kernel: 'EasyTier 2.7.1',
            last: '在线',
            note: '当前设备',
            ip: '10.43.0.3',
            ipMode: '固定',
            online: true,
            tone: 'blue',
          },
          {
            id: 'member-tang',
            name: '唐宁',
            initials: 'TN',
            system: 'Fedora 41',
            kernel: 'EasyTier 2.7.1',
            last: '昨天',
            note: '',
            ip: '',
            ipMode: '自动分配',
            online: false,
            tone: 'amber',
          },
        ],
      },
      {
        id: 'partner-demo',
        name: '合作伙伴演示',
        group: '华南节点',
        mode: '强制中继',
        role: '只读共享',
        owner: false,
        tone: 'amber',
        icon: 'shield',
        readOnly: true,
        limit: 12,
        pendingRequest: 0,
        note: '只读共享，不显示虚拟 IP 与实时流量',
        memberList: [
          { id: 'member-share-1', name: '合作方成员 A', initials: 'A', online: true, tone: 'violet' },
          { id: 'member-share-2', name: '合作方成员 B', initials: 'B', online: true, tone: 'blue' },
        ],
      },
    ];
  }

  function initialDevices() {
    return [
      {
        id: 'dev-phone',
        name: 'Pixel 9',
        system: 'Android 15',
        kernel: 'EasyTier 2.7.1',
        current: true,
        online: true,
        icon: 'phone',
        tone: 'blue',
      },
      {
        id: 'dev-laptop',
        name: '工作台',
        system: 'Windows 11',
        kernel: 'EasyTier 2.7.1',
        current: false,
        online: true,
        icon: 'laptop',
        tone: 'violet',
      },
      {
        id: 'dev-home',
        name: '家用主机',
        system: 'Ubuntu 24.04',
        kernel: 'EasyTier 2.7.1',
        current: false,
        online: false,
        icon: 'laptop',
        tone: 'slate',
      },
      {
        id: 'dev-old',
        name: '旧手机',
        system: 'Android 14',
        kernel: 'EasyTier 2.7.1',
        current: false,
        online: false,
        icon: 'phone',
        tone: 'amber',
      },
    ];
  }

  function initialContacts() {
    return [
      {
        id: 'contact-zhou',
        name: '周予',
        initials: 'ZY',
        username: 'zhou.yu',
        tier: 'Plus',
        shared: 2,
        tone: 'violet',
      },
      {
        id: 'contact-chen',
        name: '陈墨',
        initials: 'CM',
        username: 'chen.mo',
        tier: '普通',
        shared: 1,
        tone: 'amber',
      },
    ];
  }

  function initialNotifications() {
    return [
      {
        id: 'notification-1',
        kind: 'access',
        title: '房间加入申请',
        body: '有新的申请等待房主确认。',
        time: '刚刚',
        unread: true,
        target: 'room',
      },
      {
        id: 'notification-2',
        kind: 'sync',
        title: '配置同步完成',
        body: '服务器组成员变更已同步到房间配置。',
        time: '10 分钟前',
        unread: true,
        target: 'room',
      },
      {
        id: 'notification-3',
        kind: 'tier',
        title: '账号等级已变更',
        body: '当前账号已调整为 Plus，有效期至 2027-01-31。',
        time: '昨天',
        unread: true,
        target: 'me',
      },
      {
        id: 'notification-4',
        kind: 'session',
        title: '组网连接已断开',
        body: '会话已退出，组网连接随即停止；重新登录后可再次连接。',
        time: '12 月 15 日',
        unread: false,
        target: 'me',
      },
    ];
  }

  const initialTab = TABS.some((item) => item.key === params.get('tab')) ? params.get('tab') : 'me';
  const initialAuth = params.get('auth') !== 'out';

  const state = {
    loggedIn: initialAuth,
    tab: initialTab,
    subpage: null,
    selectedRoomId: 'rd-lab',
    connectedRoomId: null,
    connectingRoomId: null,
    roomFilter: 'all',
    notificationFilter: 'all',
    query: { rooms: '', contacts: '', devices: '' },
    sheet: null,
    formError: '',
    invalidField: '',
    rememberLogin: true,
    loginMode: 'login',
    loginForm: { username: 'lin.chen', password: 'preview-demo', confirm: '' },
    settings: {
      dark: params.get('theme') === 'dark',
      autoReconnect: true,
      systemNotifications: true,
    },
    user: { ...defaultUser },
    rooms: initialRooms(),
    devices: initialDevices(),
    blockedDevices: [
      {
        id: 'dev-tablet',
        name: '旧平板',
        system: 'Android 13',
        kernel: 'EasyTier 2.7.1',
      },
    ],
    contactRequest: {
      id: 'friend-request-1',
      name: '沈言',
      initials: 'SY',
      username: 'shen.yan',
      tier: '普通',
    },
    contacts: initialContacts(),
    notifications: initialNotifications(),
    newRoomName: '',
    newRoomGroup: '华南节点',
    inviteInput: '',
    deviceDraftName: '',
    scrollByKey: {},
  };

  let toastTimer = null;

  function unreadCount() {
    return state.notifications.filter((item) => item.unread).length;
  }

  function pendingCount() {
    return state.rooms.reduce((sum, room) => sum + (room.pendingRequest ? 1 : 0), 0);
  }

  function ownedCount() {
    return state.rooms.filter((room) => room.owner).length;
  }

  function connectedRoom() {
    return state.rooms.find((room) => room.id === state.connectedRoomId) || null;
  }

  function selectedRoom() {
    return state.rooms.find((room) => room.id === state.selectedRoomId) || state.rooms[0];
  }

  function screenKey() {
    if (state.subpage === 'room') return `room:${state.selectedRoomId}`;
    if (state.subpage) return `sub:${state.subpage}`;
    return `tab:${state.tab}:${state.loggedIn ? 'in' : 'out'}`;
  }

  function showToast(message) {
    const toast = document.getElementById('toast');
    if (!toast) return;
    toast.textContent = message;
    toast.classList.add('show');
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => toast.classList.remove('show'), 2300);
  }

  async function copyText(text) {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
        return;
      }
    } catch (_error) {
      // Fall back to a temporary textarea when clipboard permission is unavailable.
    }
    const textarea = document.createElement('textarea');
    textarea.value = text;
    textarea.style.position = 'fixed';
    textarea.style.opacity = '0';
    document.body.appendChild(textarea);
    textarea.select();
    try {
      document.execCommand('copy');
    } catch (_error) {
      // Clipboard is optional in the preview.
    }
    textarea.remove();
  }

  function makeInviteCode() {
    const chars = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
    let body = '';
    for (let index = 0; index < 8; index += 1) {
      body += chars[Math.floor(Math.random() * chars.length)];
      if (index === 3) body += '-';
    }
    return `BT-${body}`;
  }

  function deriveInitials(name) {
    const compact = String(name || '').trim();
    if (!compact) return 'BT';
    if (/^[a-zA-Z0-9._-]+$/.test(compact)) {
      return compact.replace(/[^a-zA-Z0-9]/g, '').slice(0, 2).toUpperCase() || 'BT';
    }
    return compact.slice(0, 2).toUpperCase();
  }

  function updatePreviewToolbar() {
    document.querySelectorAll('[data-preview-auth]').forEach((button) => {
      const isLoginState = button.dataset.previewAuth === 'in';
      button.classList.toggle('active', isLoginState === state.loggedIn);
      button.setAttribute('aria-pressed', String(isLoginState === state.loggedIn));
    });
    const themeButton = document.querySelector('[data-preview-theme]');
    if (themeButton) {
      themeButton.textContent = state.settings.dark ? '浅色' : '深色';
      themeButton.classList.toggle('active', state.settings.dark);
      themeButton.setAttribute('aria-pressed', String(state.settings.dark));
    }
  }

  function topbarForSubpage() {
    const titles = { room: '房间详情', notifications: '通知中心', settings: '设置' };
    const title = titles[state.subpage] || 'BinTierControl';
    const right =
      state.subpage === 'notifications' && unreadCount() > 0
        ? '<button class="text-btn" type="button" data-action="mark-all-read">全部已读</button>'
        : '<span></span>';
    return `<header class="topbar-sub">
      <button class="icon-btn" type="button" data-action="back" aria-label="返回">${icon('back')}</button>
      <h1>${esc(title)}</h1>
      ${right}
    </header>`;
  }

  function renderTopbar() {
    if (state.subpage) return topbarForSubpage();
    const unread = state.loggedIn ? unreadCount() : 0;
    const bellLabel = unread ? `通知中心，${unread} 条未读` : '通知中心';
    return `<header class="topbar">
      <button class="brand-btn" type="button" data-action="brand" aria-label="BinTierControl，返回概览">${icon('brand')}</button>
      <div class="top-actions">
        <button class="icon-btn" type="button" data-action="bell" aria-label="${bellLabel}">
          ${icon('bell')}
          ${unread ? `<span class="bell-badge" aria-hidden="true">${unread > 99 ? '99+' : unread}</span>` : ''}
        </button>
        <button class="avatar-btn" type="button" data-action="me" aria-label="个人资料">
          <span class="avatar-face">${state.loggedIn ? esc(state.user.initials) : icon('me', 'icon-sm')}</span>
        </button>
      </div>
    </header>`;
  }

  function renderBottomNav() {
    const pending = pendingCount();
    return `<nav class="bottom-nav" aria-label="主导航">
      ${TABS.map((item) => {
        const active = state.tab === item.key;
        const badge =
          item.key === 'rooms' && state.loggedIn && pending > 0
            ? `<span class="nav-badge" aria-hidden="true">${pending}</span>`
            : '';
        const label =
          item.key === 'rooms' && state.loggedIn && pending > 0
            ? `${item.label}，${pending} 项待确认`
            : item.label;
        return `<button class="nav-item ${active ? 'active' : ''}" type="button" data-action="nav" data-tab="${item.key}" aria-label="${label}" ${active ? 'aria-current="page"' : ''}>
          <span class="nav-icon-wrap">${icon(item.icon)}${badge}</span>
          <span class="nav-label">${item.label}</span>
        </button>`;
      }).join('')}
    </nav>`;
  }

  function renderGate(tab) {
    const label = TAB_LABELS[tab] || '该页面';
    return `<div class="page">
      <div class="gate-wrap">
        <span class="icon-bubble lg tone-blue">${icon('lock')}</span>
        <h2>登录后查看${esc(label)}</h2>
        <p>该页面只展示当前账号在中心登记的数据。未登录时会停留在登录门禁，不会建立组网连接。</p>
        <button class="primary-btn" type="button" data-action="nav" data-tab="me">前往登录</button>
      </div>
    </div>`;
  }

  function renderRoomCard(room) {
    const connecting = state.connectingRoomId === room.id;
    const connected = state.connectedRoomId === room.id;
    let statusText = '已加入 · 进入房间后开始组网';
    let statusClass = 'offline';
    if (room.readOnly) {
      statusText = '只读共享 · 无法加入组网';
    } else if (connecting) {
      statusText = '正在建立组网连接';
    } else if (connected) {
      statusText = '组网运行中';
      statusClass = 'online';
    }
    const roleClass = room.role === '只读共享' ? 'warn' : room.role === '成员' ? 'muted' : '';
    const searchText = `${room.name} ${room.group} ${room.role} ${room.mode}`.toLowerCase();
    return `<button class="room-card" type="button" data-action="open-room" data-id="${room.id}" data-search="${esc(searchText)}">
      <span class="icon-bubble tone-${room.tone}">${icon(room.icon)}</span>
      <span class="room-main">
        <span class="room-title-line">
          <span class="room-name">${esc(room.name)}</span>
          <span class="role-chip ${roleClass}">${esc(room.role)}</span>
        </span>
        <span class="room-meta">
          <span>${esc(room.group)}</span>
          <span class="meta-sep"></span>
          <span>${room.memberList.length} / ${room.limit} 名成员</span>
          <span class="meta-sep"></span>
          <span>${esc(room.mode)}</span>
        </span>
        <span class="room-status">
          <span class="status-dot ${statusClass}"></span>
          ${statusText}
        </span>
      </span>
      ${icon('chevron', 'icon-sm chevron')}
    </button>`;
  }

  function renderHome() {
    const connected = connectedRoom();
    const joined = state.rooms.filter((room) => !room.readOnly).length;
    const pending = pendingCount();
    const recent = state.rooms.slice(0, 2);
    return `<div class="page">
      <div class="page-heading">
        <h1>概览</h1>
        <p>当前组网、房间与待确认申请</p>
      </div>

      <section class="card hero-card" aria-label="组网状态">
        <div class="hero-top">
          <span class="icon-bubble ${connected ? 'tone-blue' : 'tone-slate'}">${icon(connected ? 'pulse' : 'globe')}</span>
          <div class="hero-copy">
            <div class="hero-eyebrow">
              <span class="status-chip ${connected ? '' : 'muted'}">
                <span class="status-dot ${connected ? 'online' : 'offline'}"></span>
                ${connected ? '组网运行中' : '尚未进入房间'}
              </span>
            </div>
            <h2>${connected ? `${esc(connected.name)} 正在组网` : '组网配置由中心统一管理'}</h2>
            <p>${connected ? '本机 TUN 已启动；断开连接或退出登录后会停止组网。' : '登录或启动应用不会自动组网；进入已加入的房间后才开始连接。'}</p>
          </div>
        </div>
        <div class="hero-actions">
          <button class="primary-btn compact" type="button" data-action="home-primary">${connected ? '查看当前房间' : '前往房间'}</button>
        </div>
      </section>

      <div class="card stats-card" aria-label="账号统计">
        <button class="stat-cell" type="button" data-action="nav" data-tab="rooms">
          <strong>${joined}</strong>
          <span>已加入房间</span>
        </button>
        <button class="stat-cell" type="button" data-action="nav" data-tab="devices">
          <strong>${state.devices.length}</strong>
          <span>已登记设备</span>
        </button>
        <button class="stat-cell" type="button" data-action="nav" data-tab="rooms">
          <strong>${pending}</strong>
          <span>待确认申请</span>
        </button>
      </div>

      <div class="section-head">
        <h2>快捷入口</h2>
      </div>
      <section class="card list-card">
        <button class="list-row" type="button" data-action="nav" data-tab="rooms">
          <span class="icon-bubble sm tone-blue">${icon('rooms')}</span>
          <span class="row-body">
            <span class="row-title">创建或加入房间</span>
            <span class="row-sub">选择服务器组，或使用邀请码加入</span>
          </span>
          ${icon('chevron', 'icon-sm chevron')}
        </button>
        <button class="list-row" type="button" data-action="nav" data-tab="rooms">
          <span class="icon-bubble sm tone-violet">${icon('userPlus')}</span>
          <span class="row-body">
            <span class="row-title">处理待确认申请</span>
            <span class="row-sub">${pending > 0 ? `${pending} 项申请等待房主确认` : '暂无待确认申请'}</span>
          </span>
          ${icon('chevron', 'icon-sm chevron')}
        </button>
        <button class="list-row" type="button" data-action="nav" data-tab="devices">
          <span class="icon-bubble sm tone-slate">${icon('devices')}</span>
          <span class="row-body">
            <span class="row-title">查看已登记设备</span>
            <span class="row-sub">别名、系统版本、在线状态与封禁管理</span>
          </span>
          ${icon('chevron', 'icon-sm chevron')}
        </button>
      </section>

      <div class="section-head">
        <h2>最近房间</h2>
        <button class="text-btn" type="button" data-action="nav" data-tab="rooms">全部房间</button>
      </div>
      ${recent.map(renderRoomCard).join('')}

      <div class="privacy-note privacy-note-spaced">
        ${icon('shield', 'icon-sm')}
        <span>房间、服务器组与密钥由中心统一管理；界面不显示服务器地址、网络密钥、peer URL、设备标识或令牌。</span>
      </div>
    </div>`;
  }

  function filteredRooms() {
    switch (state.roomFilter) {
      case 'owned':
        return state.rooms.filter((room) => room.owner);
      case 'joined':
        return state.rooms.filter((room) => !room.owner && !room.readOnly);
      case 'shared':
        return state.rooms.filter((room) => room.readOnly);
      default:
        return state.rooms;
    }
  }

  function renderRooms() {
    const rooms = filteredRooms();
    const emptyMessage = state.rooms.length ? '没有匹配的房间' : '还没有房间，点击右下角创建房间';
    return `<div class="page rooms-page">
      <div class="page-heading">
        <h1>房间</h1>
        <p>管理本人创建、已加入和只读共享的房间</p>
      </div>

      <div class="search-field">
        ${icon('search', 'icon-sm')}
        <input id="rooms-search" type="search" data-search-input="rooms" value="${esc(state.query.rooms)}" placeholder="搜索房间" aria-label="搜索房间" autocomplete="off" />
      </div>

      <div class="tip-card">
        <span class="icon-bubble sm tone-blue">${icon('ticket')}</span>
        <div class="tip-copy">
          <strong>使用邀请码加入房间</strong>
          <span>由中心验证邀请码并下发托管配置</span>
        </div>
        <button class="text-btn" type="button" data-action="open-sheet" data-sheet="join-invite">加入</button>
      </div>

      <div class="chip-row" role="tablist" aria-label="房间筛选">
        ${ROOM_FILTERS.map(
          (filter) =>
            `<button class="filter-chip ${state.roomFilter === filter.key ? 'active' : ''}" type="button" role="tab" aria-selected="${state.roomFilter === filter.key}" data-action="room-filter" data-filter="${filter.key}">${filter.label}</button>`,
        ).join('')}
      </div>

      <div data-search-list="rooms">
        ${rooms.map(renderRoomCard).join('')}
        <div class="empty-inline ${rooms.length ? 'hide' : ''}" data-empty-for="rooms" data-empty-text="${esc(emptyMessage)}">${esc(emptyMessage)}</div>
      </div>
    </div>`;
  }

  function renderContacts() {
    const request = state.contactRequest;
    return `<div class="page">
      <div class="page-heading">
        <h1>联系人</h1>
        <p>管理联系人关系与房间共享授权</p>
      </div>

      <div class="search-field">
        ${icon('search', 'icon-sm')}
        <input id="contacts-search" type="search" data-search-input="contacts" value="${esc(state.query.contacts)}" placeholder="搜索联系人" aria-label="搜索联系人" autocomplete="off" />
      </div>

      ${
        request
          ? `<section class="card card-pad" aria-label="新的联系人申请">
              <div class="row-title-line">
                <span class="avatar-sm tone-violet">${esc(request.initials)}</span>
                <div class="row-body">
                  <p class="row-title">${esc(request.name)} <span class="role-chip muted">${esc(request.tier)}</span></p>
                  <p class="row-sub">@${esc(request.username)} · 请求添加为联系人</p>
                </div>
              </div>
              <div class="detail-actions">
                <button class="secondary-btn compact" type="button" data-action="reject-contact">拒绝</button>
                <button class="primary-btn compact" type="button" data-action="accept-contact">接受</button>
              </div>
            </section>`
          : ''
      }

      <div class="section-head">
        <h2>联系人</h2>
        <span class="section-note">${state.contacts.length} 位</span>
      </div>
      <div class="card list-card" data-search-list="contacts">
        ${state.contacts
          .map(
            (contact) => `<button class="list-row" type="button" data-action="open-share" data-id="${contact.id}" data-search="${esc(
              `${contact.name} ${contact.username} ${contact.tier}`.toLowerCase(),
            )}">
              <span class="avatar-sm tone-${contact.tone}">${esc(contact.initials)}</span>
              <span class="row-body">
                <span class="row-title-line">
                  <span class="row-title">${esc(contact.name)}</span>
                  <span class="role-chip ${contact.tier === '普通' ? 'muted' : ''}">${esc(contact.tier)}</span>
                </span>
                <span class="row-sub">@${esc(contact.username)} · 已共享 ${contact.shared} 个房间</span>
              </span>
              <span class="row-trailing">管理 ${icon('chevron', 'icon-sm chevron')}</span>
            </button>`,
          )
          .join('')}
      </div>
      <div class="empty-inline ${state.contacts.length ? 'hide' : ''}" data-empty-for="contacts" data-empty-text="暂无联系人">暂无联系人</div>

      <div class="privacy-note privacy-note-spaced">
        ${icon('shield', 'icon-sm')}
        <span>共享需经房主明确授权；只读共享不显示虚拟 IP、实时流量与连接详情，未共享的房间不会出现在联系人视图中。</span>
      </div>
    </div>`;
  }

  function renderDevices() {
    const online = state.devices.filter((device) => device.online).length;
    const offline = state.devices.length - online;
    return `<div class="page">
      <div class="page-heading">
        <h1>设备</h1>
        <p>管理已登记设备、当前设备保护与封禁状态</p>
      </div>

      <div class="search-field">
        ${icon('search', 'icon-sm')}
        <input id="devices-search" type="search" data-search-input="devices" value="${esc(state.query.devices)}" placeholder="搜索设备" aria-label="搜索设备" autocomplete="off" />
      </div>

      <div class="card stats-card" aria-label="设备统计">
        <div class="stat-cell">
          <strong>${state.devices.length}</strong>
          <span>已登记</span>
        </div>
        <div class="stat-cell">
          <strong>${online}</strong>
          <span>在线</span>
        </div>
        <div class="stat-cell">
          <strong>${offline}</strong>
          <span>离线</span>
        </div>
      </div>

      <div class="section-head">
        <h2>设备列表</h2>
        <span class="section-note">当前设备受保护</span>
      </div>
      <section class="card list-card" data-search-list="devices">
        ${state.devices
          .map(
            (device) => `<div class="list-row static" data-search="${esc(`${device.name} ${device.system}`.toLowerCase())}">
              <span class="icon-bubble sm tone-${device.tone}">${icon(device.icon)}</span>
              <div class="row-body">
                <div class="row-title-line">
                  <span class="row-title">${esc(device.name)}</span>
                  ${device.current ? '<span class="role-chip">当前设备</span>' : ''}
                  <span class="role-chip ${device.online ? '' : 'muted'}">${device.online ? '在线' : '离线'}</span>
                </div>
                <div class="row-sub">${esc(device.system)} · ${esc(device.kernel)}</div>
                ${device.current ? '<div class="row-sub">当前设备受保护，不可移除或封禁</div>' : ''}
              </div>
              ${
                device.current
                  ? `<span class="row-trailing">${icon('lock', 'icon-sm')}</span>`
                  : `<button class="member-more" type="button" data-action="open-device" data-id="${device.id}" aria-label="管理设备 ${esc(device.name)}">${icon('more', 'icon-sm')}</button>`
              }
            </div>`,
          )
          .join('')}
      </section>
      <div class="empty-inline ${state.devices.length ? 'hide' : ''}" data-empty-for="devices" data-empty-text="暂无已登记设备">暂无已登记设备</div>

      ${
        state.blockedDevices.length
          ? `<div class="section-head">
              <h2>已封禁设备</h2>
              <span class="section-note">${state.blockedDevices.length} 台</span>
            </div>
            <section class="card list-card">
              ${state.blockedDevices
                .map(
                  (device) => `<div class="list-row static">
                    <span class="icon-bubble sm tone-rose">${icon('ban')}</span>
                    <div class="row-body">
                      <div class="row-title">${esc(device.name)}</div>
                      <div class="row-sub">${esc(device.system)} · 已封禁</div>
                    </div>
                    <button class="text-btn" type="button" data-action="unblock-device" data-id="${device.id}">解除封禁</button>
                  </div>`,
                )
                .join('')}
            </section>`
          : ''
      }

      <div class="privacy-note privacy-note-spaced">
        ${icon('shield', 'icon-sm')}
        <span>设备列表仅显示别名、系统、内核版本与在线状态；设备标识只在后台内部使用，不会出现在界面、通知或日志中。</span>
      </div>
    </div>`;
  }

  function renderMeLoggedIn() {
    const user = state.user;
    const owned = ownedCount();
    return `<div class="page me-page">
      <div class="me-hero">
        <h1 class="me-greeting">${esc(user.name)}，您好！</h1>
        <div class="account-pill">
          <span class="mini-avatar">${esc(user.initials)}</span>
          <span>${esc(user.username)}</span>
          <span class="tier-mini">${esc(user.tier)}</span>
        </div>
      </div>

      <div class="me-block">
        <section class="card profile-card" aria-label="用户资料">
          <div class="profile-head">
            <span class="profile-avatar">${esc(user.initials)}</span>
            <div class="profile-id">
              <div class="profile-name-line">
                <h2 class="profile-name">${esc(user.name)}</h2>
                <span class="role-chip">${esc(user.tier)}</span>
              </div>
              <div class="profile-username">@${esc(user.username)} · ${user.tier === '普通' ? '普通等级' : `等级有效期至 ${esc(user.expires)}`}</div>
            </div>
          </div>

          <div class="quota-grid">
            <div class="quota-tile">
              <span>已创建房间</span>
              <strong>${owned}<small>/ ${user.roomsLimit}</small></strong>
            </div>
            <div class="quota-tile">
              <span>单房成员上限</span>
              <strong>${user.memberLimit}</strong>
            </div>
            <div class="quota-tile">
              <span>上下行速率</span>
              <strong>${esc(user.rate)}</strong>
            </div>
            <div class="quota-tile">
              <span>流量额度</span>
              <strong>${esc(user.traffic)}</strong>
            </div>
          </div>

          <div class="profile-rows">
            <div class="profile-row">
              <span>可用服务器组</span>
              <div class="tag-row">${user.groups.map((group) => `<span class="tag">${esc(group)}</span>`).join('')}</div>
            </div>
            <div class="profile-row">
              <span>注册时间</span>
              <strong>${esc(user.registered)}</strong>
            </div>
            <div class="profile-row">
              <span>账号状态</span>
              <strong>正常</strong>
            </div>
          </div>

          <div class="profile-actions">
            <button class="soft-btn compact" type="button" data-action="open-settings">${icon('settings', 'icon-sm')} 客户端设置</button>
            <button class="secondary-btn compact" type="button" data-action="open-sheet" data-sheet="security">${icon('lock', 'icon-sm')} 账号与安全</button>
          </div>
        </section>
        <p class="me-footnote">等级由中心管理员调整，到期后自动恢复普通等级；已有房间不会被删除。</p>
      </div>
    </div>`;
  }

  function renderMeLoggedOut() {
    const isLogin = state.loginMode === 'login';
    return `<div class="page me-page">
      <div class="me-hero">
        <h1 class="me-greeting">${isLogin ? '登录 BinTierControl' : '创建中心账号'}</h1>
        <div class="account-pill">
          <span class="mini-avatar">${icon('brand', 'icon-sm')}</span>
          <span>中心统一账号</span>
        </div>
      </div>

      <div class="me-block">
        <section class="card login-card" aria-label="${isLogin ? '账号登录' : '账号注册'}">
          <h2 class="login-title">${isLogin ? '登录账号' : '注册账号'}</h2>
          <p class="login-desc">登录后使用中心下发的房间、服务器组与托管配置。</p>

          <form data-form="${isLogin ? 'login' : 'register'}" novalidate>
            <div class="form-stack">
              <div>
                <label class="field-label" for="login-username">账号</label>
                <div class="input-wrap ${state.invalidField === 'login-username' ? 'invalid' : ''}">
                  ${icon('me', 'icon-sm')}
                  <input id="login-username" name="username" type="text" data-model="loginForm.username" value="${esc(state.loginForm.username)}" placeholder="请输入中心账号" autocomplete="username" autocapitalize="none" spellcheck="false" aria-invalid="${state.invalidField === 'login-username'}" required />
                </div>
              </div>
              <div>
                <label class="field-label" for="login-password">密码</label>
                <div class="input-wrap ${state.invalidField === 'login-password' ? 'invalid' : ''}">
                  ${icon('lock', 'icon-sm')}
                  <input id="login-password" name="password" type="password" data-model="loginForm.password" value="${esc(state.loginForm.password)}" placeholder="请输入密码" autocomplete="${isLogin ? 'current-password' : 'new-password'}" aria-invalid="${state.invalidField === 'login-password'}" required />
                </div>
              </div>
              ${
                !isLogin
                  ? `<div>
                      <label class="field-label" for="login-confirm">确认密码</label>
                      <div class="input-wrap ${state.invalidField === 'login-confirm' ? 'invalid' : ''}">
                        ${icon('lock', 'icon-sm')}
                        <input id="login-confirm" name="confirm" type="password" data-model="loginForm.confirm" value="${esc(state.loginForm.confirm)}" placeholder="再次输入密码" autocomplete="new-password" aria-invalid="${state.invalidField === 'login-confirm'}" required />
                      </div>
                    </div>`
                  : ''
              }
              ${
                isLogin
                  ? `<button class="toggle-row" type="button" role="switch" aria-checked="${state.rememberLogin}" data-action="toggle-remember">
                      <span class="toggle-copy">
                        <strong>记住登录状态并自动登录</strong>
                        <span>仅保存加密会话令牌，不保存密码</span>
                      </span>
                      <span class="switch ${state.rememberLogin ? 'on' : ''}" aria-hidden="true"></span>
                    </button>`
                  : ''
              }
              ${state.formError ? `<p class="form-error" role="alert">${icon('info', 'icon-sm')} ${esc(state.formError)}</p>` : ''}
              <button class="primary-btn full" type="submit">${isLogin ? '登录' : '注册并登录'}</button>
            </div>
          </form>

          <p class="login-alt">
            ${isLogin ? '还没有账号？' : '已有账号？'}
            <button class="link-btn" type="button" data-action="toggle-login-mode">${isLogin ? '注册新账号' : '返回登录'}</button>
          </p>
        </section>
        <p class="me-footnote">${isLogin ? '登录状态会先经中心校验；未登录时不会建立组网连接。' : '新注册账号默认为普通等级；等级由中心管理员在后台调整。'}</p>
      </div>
    </div>`;
  }

  function renderMe() {
    return state.loggedIn ? renderMeLoggedIn() : renderMeLoggedOut();
  }

  function renderSettings() {
    const toggleRow = (key, title, description) => `<button class="toggle-row" type="button" role="switch" aria-checked="${state.settings[key]}" data-action="toggle-setting" data-key="${key}">
      <span class="toggle-copy">
        <strong>${title}</strong>
        <span>${description}</span>
      </span>
      <span class="switch ${state.settings[key] ? 'on' : ''}" aria-hidden="true"></span>
    </button>`;
    const infoRow = (label, value) => `<div class="settings-row static">
      <span class="row-body"><span class="row-title">${label}</span></span>
      <span class="row-trailing">${value}</span>
    </div>`;
    return `<div class="page">
      <div class="settings-group-title">外观</div>
      <section class="card settings-card">
        ${toggleRow('dark', '深色模式', '使用深色表面与高对比文字配色')}
      </section>

      <div class="settings-group-title">连接</div>
      <section class="card settings-card">
        ${toggleRow('autoReconnect', '进入房间后断线自动重连', '仅在进入已加入的可连接房间后生效；手动断开后不再自动重连。')}
        <div class="settings-row static">
          <span class="icon-bubble sm tone-blue">${icon('power')}</span>
          <span class="row-body">
            <span class="row-title">进入房间即开始连接组网</span>
            <span class="row-sub">接入中心托管配置，启动本机 TUN</span>
          </span>
          <span class="role-chip">已启用</span>
        </div>
        <div class="settings-row static">
          <span class="icon-bubble sm tone-slate">${icon('shield')}</span>
          <span class="row-body">
            <span class="row-title">仅使用中心下发配置</span>
            <span class="row-sub">不提供手动服务器、节点扫描或对等入口</span>
          </span>
          <span class="role-chip">已启用</span>
        </div>
      </section>

      <div class="settings-group-title">通知</div>
      <section class="card settings-card">
        ${toggleRow('systemNotifications', '系统通知', '仅显示不含地址、密钥与令牌的状态提醒')}
        <button class="settings-row" type="button" data-action="bell">
          <span class="icon-bubble sm tone-violet">${icon('bell')}</span>
          <span class="row-body">
            <span class="row-title">通知中心</span>
            <span class="row-sub">${unreadCount() ? `${unreadCount()} 条未读 · 点击查看` : '暂无未读通知'}</span>
          </span>
          <span class="row-trailing">${icon('chevron', 'icon-sm chevron')}</span>
        </button>
      </section>

      <div class="settings-group-title">账号与安全</div>
      <section class="card settings-card">
        <button class="settings-row" type="button" data-action="open-sheet" data-sheet="security">
          <span class="icon-bubble sm tone-blue">${icon('key')}</span>
          <span class="row-body">
            <span class="row-title">修改密码与登录设备</span>
            <span class="row-sub">管理密码、当前会话与其他登录设备</span>
          </span>
          <span class="row-trailing">${icon('chevron', 'icon-sm chevron')}</span>
        </button>
        <button class="settings-row danger" type="button" data-action="open-sheet" data-sheet="logout">
          <span class="icon-bubble sm tone-rose">${icon('logout')}</span>
          <span class="row-body">
            <span class="row-title">退出登录</span>
            <span class="row-sub">停止本机组网并清除内存中的会话与配置</span>
          </span>
          <span class="row-trailing">${icon('chevron', 'icon-sm chevron')}</span>
        </button>
      </section>

      <div class="settings-group-title">关于</div>
      <section class="card settings-card">
        ${infoRow('版本', 'b1.0.0')}
        ${infoRow('组网内核', 'EasyTier 2.7.1')}
        ${infoRow('更新源', '未配置')}
      </section>

      <div class="privacy-note privacy-note-spaced">
        ${icon('shield', 'icon-sm')}
        <span>服务器地址、网络密钥、peer URL、设备标识、令牌与 cookie 仅在后台内部使用，不在界面、通知或日志中显示。</span>
      </div>
    </div>`;
  }

  function notificationVisual(kind) {
    switch (kind) {
      case 'access':
        return { icon: 'userPlus', tone: 'violet' };
      case 'sync':
        return { icon: 'refresh', tone: 'blue' };
      case 'tier':
        return { icon: 'shield', tone: 'amber' };
      case 'session':
        return { icon: 'power', tone: 'rose' };
      default:
        return { icon: 'bell', tone: 'slate' };
    }
  }

  function renderNotifications() {
    const items =
      state.notificationFilter === 'unread'
        ? state.notifications.filter((item) => item.unread)
        : state.notifications;
    const filters = [
      { key: 'all', label: '全部' },
      { key: 'unread', label: '未读' },
    ];
    return `<div class="page">
      <div class="chip-row" role="tablist" aria-label="通知筛选">
        ${filters
          .map(
            (filter) =>
              `<button class="filter-chip ${state.notificationFilter === filter.key ? 'active' : ''}" type="button" role="tab" aria-selected="${state.notificationFilter === filter.key}" data-action="notification-filter" data-filter="${filter.key}">${filter.label}</button>`,
          )
          .join('')}
      </div>
      ${
        items.length
          ? `<section class="card list-card">
              ${items
                .map((item) => {
                  const visual = notificationVisual(item.kind);
                  return `<button class="list-row notification-row" type="button" data-action="open-notification" data-id="${item.id}">
                    <span class="icon-bubble sm tone-${visual.tone}">${icon(visual.icon)}</span>
                    <span class="row-body">
                      <span class="row-title-line">
                        <span class="row-title">${esc(item.title)}</span>
                        ${item.unread ? '<span class="role-chip">未读</span>' : ''}
                      </span>
                      <span class="row-sub">${esc(item.body)}</span>
                      <span class="row-sub">${esc(item.time)}</span>
                    </span>
                    ${icon('chevron', 'icon-sm chevron')}
                  </button>`;
                })
                .join('')}
            </section>`
          : `<div class="card card-pad">
              <div class="empty-inline">没有符合条件的通知</div>
            </div>`
      }
      <div class="privacy-note privacy-note-spaced">
        ${icon('shield', 'icon-sm')}
        <span>通知只包含状态变化摘要；不会包含服务器地址、网络密钥、peer URL、设备标识、令牌或 cookie。</span>
      </div>
    </div>`;
  }

  function renderMemberRow(room, member) {
    const readOnly = room.readOnly;
    const roleClass = member.online ? '' : 'muted';
    return `<div class="member-row">
      <span class="avatar-sm tone-${member.tone || 'slate'}">${esc(member.initials || '?')}</span>
      <div class="member-main">
        <div class="member-line">
          <span class="member-name">${esc(member.name)}</span>
          ${member.isSelf ? '<span class="role-chip">当前设备</span>' : ''}
          ${!readOnly ? `<span class="role-chip ${roleClass}">${member.online ? '在线' : '离线'}</span>` : ''}
          ${readOnly ? '<span class="role-chip muted">只读</span>' : ''}
        </div>
        ${
          readOnly
            ? '<div class="member-meta">只读共享仅显示基础成员信息，不展示系统、版本、最后在线、备注与虚拟地址。</div>'
            : `<div class="member-meta">${esc(member.system || '系统待同步')} · ${esc(member.kernel || 'EasyTier 2.7.1')} · 最后在线：${esc(member.last || '未知')}</div>
               <div class="member-ip">
                 ${member.note ? `<span>备注：${esc(member.note)}</span>` : ''}
                 ${member.ip ? `<code>${esc(member.ip)}</code><span>${esc(member.ipMode)}</span>` : '<span>虚拟地址：自动分配</span>'}
               </div>`
        }
      </div>
      ${
        !readOnly && !member.isSelf
          ? `<button class="member-more" type="button" data-action="open-member" data-id="${member.id}" aria-label="管理成员 ${esc(member.name)}">${icon('more', 'icon-sm')}</button>`
          : ''
      }
    </div>`;
  }

  function renderRoomDetail() {
    const room = selectedRoom();
    if (!room) return renderRooms();
    const connected = state.connectedRoomId === room.id;
    const connecting = state.connectingRoomId === room.id;
    const roleClass = room.role === '只读共享' ? 'warn' : room.role === '成员' ? 'muted' : '';
    return `<div class="page">
      <section class="card detail-hero">
        <div class="detail-title-row">
          <span class="icon-bubble tone-${room.tone}">${icon(room.icon)}</span>
          <div class="row-body">
            <div class="row-title-line">
              <h2>${esc(room.name)}</h2>
              <span class="role-chip ${roleClass}">${esc(room.role)}</span>
            </div>
            <p>${esc(room.group)} · ${room.memberList.length} / ${room.limit} 名成员 · ${esc(room.mode)}</p>
          </div>
        </div>

        ${
          room.readOnly
            ? `<div class="detail-status-box">
                <span class="icon-bubble sm tone-slate">${icon('shield')}</span>
                <div class="detail-status-copy">
                  <strong>只读共享</strong>
                  <span>仅可查看基础房间与成员信息；不显示虚拟 IP、实时流量与连接详情，也不能进入组网。</span>
                </div>
              </div>`
            : `<div class="detail-status-box">
                <span class="icon-bubble sm ${connected ? 'tone-blue' : 'tone-slate'}">${icon(connected ? 'pulse' : 'power')}</span>
                <div class="detail-status-copy">
                  <strong>${connecting ? '正在建立组网连接' : connected ? '组网运行中' : '尚未连接'}</strong>
                  <span>${connecting ? '正在通过中心配置服务领取托管配置…' : connected ? '本机 TUN 已启动，退出登录或被动下线后会立即停止。' : '进入房间即开始连接组网；需要 Android 系统 VPN 授权。'}</span>
                </div>
                <span class="status-dot ${connected ? 'online' : 'offline'}" aria-hidden="true"></span>
              </div>
              <div class="detail-actions">
                ${
                  connected
                    ? `<button class="secondary-btn" type="button" data-action="disconnect">${icon('power', 'icon-sm')} 断开连接</button>`
                    : `<button class="primary-btn" type="button" data-action="connect" ${connecting ? 'disabled' : ''}>${icon('power', 'icon-sm')} ${connecting ? '连接中…' : '进入房间'}</button>`
                }
                <button class="secondary-btn" type="button" data-action="resync-room">${icon('refresh', 'icon-sm')} 同步配置</button>
              </div>`
        }
      </section>

      <div class="section-head">
        <h2>房间成员</h2>
        <span class="section-note">${room.memberList.length} / ${room.limit}</span>
      </div>
      <section class="card member-card">
        <div class="member-card-head">
          <h2>成员详情</h2>
          <span>${room.pendingRequest ? `另有 ${room.pendingRequest} 项待确认，不计入成员数` : '状态以中心下发配置为准'}</span>
        </div>
        ${room.memberList.map((member) => renderMemberRow(room, member)).join('')}
      </section>

      ${
        room.pendingRequest > 0 && !room.readOnly
          ? `<div class="section-head">
              <h2>待确认申请</h2>
              <span class="section-note">${room.pendingRequest} 项</span>
            </div>
            <section class="card card-pad">
              <div class="row-title-line">
                <span class="icon-bubble sm tone-violet">${icon('userPlus')}</span>
                <div class="row-body">
                  <p class="row-title">申请加入本房间</p>
                  <p class="row-sub">确认前不展示申请人、设备或地址信息，也不计入成员数量。</p>
                </div>
              </div>
              <div class="detail-actions">
                <button class="secondary-btn compact" type="button" data-action="reject-request" data-id="${room.id}">拒绝</button>
                <button class="primary-btn compact" type="button" data-action="accept-request" data-id="${room.id}">通过</button>
              </div>
            </section>`
          : ''
      }

      ${
        !room.readOnly
          ? `<div class="section-head">
              <h2>邀请成员</h2>
            </div>
            <section class="card card-pad">
              <div class="row-title-line">
                <span class="icon-bubble sm tone-blue">${icon('ticket')}</span>
                <div class="row-body">
                  <p class="row-title">创建一次性邀请码</p>
                  <p class="row-sub">邀请码明文只在创建响应中显示一次，关闭后不可再次查看。</p>
                </div>
              </div>
              <div class="detail-actions">
                <button class="primary-btn compact full" type="button" data-action="create-invite">${icon('ticket', 'icon-sm')} 创建邀请码</button>
              </div>
            </section>`
          : ''
      }

      <p class="me-footnote">房间所有权不可转让；成员数量由房主等级权益限制。</p>
    </div>`;
  }

  function renderPage() {
    if (state.subpage === 'room') return renderRoomDetail();
    if (state.subpage === 'notifications') return renderNotifications();
    if (state.subpage === 'settings') return renderSettings();
    if (state.tab !== 'me' && !state.loggedIn) return renderGate(state.tab);
    switch (state.tab) {
      case 'home':
        return renderHome();
      case 'rooms':
        return renderRooms();
      case 'contacts':
        return renderContacts();
      case 'devices':
        return renderDevices();
      default:
        return renderMe();
    }
  }

  function renderAppShell() {
    const showFab = state.loggedIn && state.tab === 'rooms' && !state.subpage;
    return `<div class="app-shell">
      ${renderTopbar()}
      <main class="content" id="mainContent">${renderPage()}</main>
      ${
        showFab
          ? `<button class="fab" type="button" data-action="open-sheet" data-sheet="create-room">${icon('plus', 'icon-sm')} 创建房间</button>`
          : ''
      }
      ${renderBottomNav()}
    </div>`;
  }

  function wrapSheet(inner, dialog = false, labelId = 'sheetTitle') {
    return `<div class="sheet-layer ${dialog ? 'dialog' : ''}">
      <button class="sheet-backdrop" type="button" data-action="close-sheet" aria-label="关闭弹层"></button>
      <section class="sheet" role="${dialog ? 'alertdialog' : 'dialog'}" aria-modal="true" aria-labelledby="${labelId}" tabindex="-1">
        ${dialog ? '' : '<div class="sheet-grabber"></div>'}
        ${inner}
      </section>
    </div>`;
  }

  function sheetHeader(title, description = '') {
    return `<div class="sheet-head">
      <div>
        <h2 id="sheetTitle">${esc(title)}</h2>
        ${description ? `<p>${esc(description)}</p>` : ''}
      </div>
      <button class="sheet-close" type="button" data-action="close-sheet" aria-label="关闭">${icon('close', 'icon-sm')}</button>
    </div>`;
  }

  function renderSheet() {
    const sheet = state.sheet;
    if (!sheet) return '';
    switch (sheet.type) {
      case 'create-room': {
        const groups = state.user.groups;
        return wrapSheet(`
          ${sheetHeader('创建房间', '选择当前等级可用的服务器组。')}
          <div class="sheet-body">
            <form data-form="create-room" novalidate>
              <label class="field-label" for="new-room-name">房间名称</label>
              <div class="input-wrap ${state.invalidField === 'new-room-name' ? 'invalid' : ''}">
                ${icon('edit', 'icon-sm')}
                <input id="new-room-name" type="text" data-model="newRoomName" value="${esc(state.newRoomName)}" placeholder="例如：研发测试环境" maxlength="30" autocomplete="off" aria-invalid="${state.invalidField === 'new-room-name'}" />
              </div>
              <label class="field-label" style="margin-top: 14px">服务器组</label>
              <div class="choice-grid">
                ${groups
                  .map(
                    (group, index) => `<label class="choice-card">
                      <input type="radio" name="room-group" value="${esc(group)}" data-group="newRoomGroup" aria-label="${esc(group)} 服务器组" ${state.newRoomGroup === group || (!state.newRoomGroup && index === 0) ? 'checked' : ''} />
                      <span>${esc(group)}</span>
                      <small>由中心下发全部可用节点</small>
                    </label>`,
                  )
                  .join('')}
              </div>
              ${state.formError ? `<p class="form-error" role="alert">${icon('info', 'icon-sm')} ${esc(state.formError)}</p>` : ''}
              <p class="form-hint">组网模式、网段、入口与密钥由中心生成；EasyTier 节点只能通过服务器组使用。</p>
              <div class="sheet-actions">
                <button class="primary-btn full" type="submit">创建房间</button>
              </div>
            </form>
          </div>
        `);
      }
      case 'join-invite':
        return wrapSheet(`
          ${sheetHeader('使用邀请码加入', '中心验证通过后会下发房间托管配置。')}
          <div class="sheet-body">
            <form data-form="join-invite" novalidate>
              <label class="field-label" for="invite-code-input">邀请码</label>
              <div class="input-wrap ${state.invalidField === 'invite-code-input' ? 'invalid' : ''}">
                ${icon('ticket', 'icon-sm')}
                <input id="invite-code-input" type="text" data-model="inviteInput" value="${esc(state.inviteInput)}" placeholder="例如：BT-7K92-MF4Q" autocomplete="off" autocapitalize="characters" spellcheck="false" aria-invalid="${state.invalidField === 'invite-code-input'}" />
              </div>
              ${state.formError ? `<p class="form-error" role="alert">${icon('info', 'icon-sm')} ${esc(state.formError)}</p>` : ''}
              <p class="form-hint">邀请码由房主创建；客户端不会把邀请码明文保存到通知、日志或历史记录。</p>
              <div class="sheet-actions">
                <button class="primary-btn full" type="submit">验证并加入</button>
              </div>
            </form>
          </div>
        `);
      case 'invite-created':
        return wrapSheet(`
          ${sheetHeader('邀请码已创建', '把邀请码发送给要加入房间的成员。')}
          <div class="sheet-body">
            <div class="code-box">
              <code>${esc(sheet.code || '')}</code>
              <button class="soft-btn compact" type="button" data-action="copy-invite">${icon('copy', 'icon-sm')} 复制</button>
            </div>
            <p class="code-warning">邀请码明文仅在本次创建后显示一次，关闭后无法再次查看。</p>
            <div class="sheet-actions">
              <button class="primary-btn full" type="button" data-action="close-sheet">完成</button>
            </div>
          </div>
        `);
      case 'vpn': {
        const room = selectedRoom();
        const inner = `<div class="dialog-icon">${icon('shield')}</div>
          <h2 id="dialogTitle">连接请求</h2>
          <p class="login-desc">BinTierControl 想要创建 VPN 连接并截获网络流量。只有在您同意后，应用才能建立组网连接。</p>
          <div class="info-kv">
            <div class="info-kv-row"><span>房间</span><strong>${esc(room ? room.name : '当前房间')}</strong></div>
            <div class="info-kv-row"><span>授权方式</span><strong>Android 系统 VPN 授权</strong></div>
            <div class="info-kv-row"><span>连接范围</span><strong>仅首次进入房间时建立 TUN</strong></div>
          </div>
          <div class="dialog-actions">
            <button class="secondary-btn compact" type="button" data-action="close-sheet">取消</button>
            <button class="primary-btn compact" type="button" data-action="vpn-allow">确定</button>
          </div>`;
        return wrapSheet(inner, true, 'dialogTitle');
      }
      case 'member': {
        const room = state.rooms.find((item) => item.id === sheet.roomId);
        const member = room ? room.memberList.find((item) => item.id === sheet.memberId) : null;
        if (!room || !member) return '';
        return wrapSheet(`
          ${sheetHeader('成员详情')}
          <div class="sheet-body">
            <div class="row-title-line">
              <span class="avatar-sm tone-${member.tone || 'slate'}">${esc(member.initials || '?')}</span>
              <div class="row-body">
                <p class="row-title">${esc(member.name)}</p>
                <p class="row-sub">${esc(member.system || '待同步')} · ${esc(member.kernel || 'EasyTier 2.7.1')}</p>
              </div>
            </div>
            <div class="info-kv">
              <div class="info-kv-row"><span>最后在线</span><strong>${esc(member.last || '未知')}</strong></div>
              <div class="info-kv-row"><span>房主备注</span><strong>${esc(member.note || '未设置')}</strong></div>
              <div class="info-kv-row"><span>虚拟地址</span><strong>${esc(member.ip || '自动分配')}${member.ip ? ` · ${esc(member.ipMode)}` : ''}</strong></div>
            </div>
            <div class="sheet-actions">
              <button class="danger-btn full" type="button" data-action="remove-member" data-id="${member.id}">${icon('trash', 'icon-sm')} 移出房间</button>
            </div>
            <p class="form-hint sheet-hint">移出后中心会刷新成员配置；已建立的连接将在下次同步或重连时失效。</p>
          </div>
        `);
      }
      case 'device': {
        const device = state.devices.find((item) => item.id === sheet.deviceId);
        if (!device) return '';
        return wrapSheet(`
          ${sheetHeader('管理设备', `${device.name} · ${device.current ? '当前设备' : '其他设备'}`)}
          <div class="sheet-body">
            <form data-form="device-rename" novalidate>
              <label class="field-label" for="device-name">设备名称</label>
              <div class="input-wrap">
                ${icon('edit', 'icon-sm')}
                <input id="device-name" type="text" data-model="deviceDraftName" value="${esc(state.deviceDraftName || device.name)}" maxlength="30" autocomplete="off" />
              </div>
              ${state.formError ? `<p class="form-error" role="alert">${icon('info', 'icon-sm')} ${esc(state.formError)}</p>` : ''}
              <div class="sheet-actions">
                <button class="primary-btn full" type="submit">保存名称</button>
              </div>
            </form>
            <div class="sheet-actions">
              <button class="secondary-btn full" type="button" data-action="remove-device" data-id="${device.id}">移出设备列表</button>
              <button class="danger-btn full" type="button" data-action="block-device" data-id="${device.id}">${icon('ban', 'icon-sm')} 封禁设备</button>
            </div>
            <p class="form-hint sheet-hint">移除或封禁后，设备需要重新连接中心并登记后才能恢复；封禁需要手动解除。</p>
          </div>
        `);
      }
      case 'share': {
        const contact = state.contacts.find((item) => item.id === sheet.contactId);
        if (!contact) return '';
        return wrapSheet(`
          ${sheetHeader('房间共享', `@${contact.username} · ${contact.name}`)}
          <div class="sheet-body">
            <div class="info-kv">
              <div class="info-kv-row"><span>可加入共享</span><strong>${contact.shared} 个房间</strong></div>
              <div class="info-kv-row"><span>只读共享</span><strong>不显示虚拟 IP 与实时流量</strong></div>
              <div class="info-kv-row"><span>授权方式</span><strong>由房主明确授权</strong></div>
            </div>
            <div class="sheet-actions">
              <button class="soft-btn full" type="button" data-action="preview-toast" data-message="已更新房间共享（预览）">更新共享范围</button>
              <button class="secondary-btn full" type="button" data-action="preview-toast" data-message="已撤销共享（预览）">撤销全部共享</button>
            </div>
            <p class="form-hint sheet-hint">未共享的房间不会出现在联系人视图中；只读共享无法加入组网。</p>
          </div>
        `);
      }
      case 'security':
        return wrapSheet(`
          ${sheetHeader('账号与安全', '管理登录凭据与当前会话。')}
          <div class="sheet-body">
            <div class="info-kv">
              <div class="info-kv-row"><span>登录密码</span><button class="link-btn" type="button" data-action="preview-toast" data-message="已打开修改密码流程（预览）">修改</button></div>
              <div class="info-kv-row"><span>已登录设备</span><strong>2 台</strong></div>
              <div class="info-kv-row"><span>当前会话</span><strong>本机 · 有效</strong></div>
            </div>
            <div class="sheet-actions">
              <button class="secondary-btn full" type="button" data-action="preview-toast" data-message="已下线其他会话（预览）">${icon('logout', 'icon-sm')} 下线其他会话</button>
            </div>
            <p class="form-hint sheet-hint">修改密码或下线后，其他已登录设备需要重新登录。</p>
          </div>
        `);
      case 'logout': {
        const inner = `<div class="dialog-icon">${icon('logout')}</div>
          <h2 id="dialogTitle">退出登录</h2>
          <p class="login-desc">退出后将停止本机组网，并清除内存中的会话与托管配置。</p>
          <div class="dialog-actions">
            <button class="secondary-btn compact" type="button" data-action="close-sheet">取消</button>
            <button class="danger-btn compact" type="button" data-action="confirm-logout">退出登录</button>
          </div>`;
        return wrapSheet(inner, true, 'dialogTitle');
      }
      default:
        return '';
    }
  }

  function renderPortal() {
    const portal = document.getElementById('portal');
    if (portal) portal.innerHTML = state.sheet ? renderSheet() : '';
  }

  function applySearch(list) {
    const query = (state.query[list] || '').trim().toLowerCase();
    const root = document.querySelector(`[data-search-list="${list}"]`);
    if (!root) return;
    let visible = 0;
    root.querySelectorAll('[data-search]').forEach((element) => {
      const haystack = element.dataset.search || '';
      const matched = !query || haystack.includes(query);
      element.classList.toggle('hide', !matched);
      if (matched) visible += 1;
    });
    const empty = document.querySelector(`[data-empty-for="${list}"]`);
    if (empty) {
      const hasBaseItems = root.querySelectorAll('[data-search]').length > 0;
      empty.textContent = hasBaseItems ? '没有匹配的结果' : empty.dataset.emptyText || '暂无数据';
      empty.classList.toggle('hide', visible > 0 || !hasBaseItems ? visible > 0 : false);
      if (!hasBaseItems) empty.classList.remove('hide');
    }
  }

  function render() {
    const app = document.getElementById('app');
    if (!app) return;
    const previousContent = app.querySelector('.content');
    const previousKey = app.dataset.screenKey;
    if (previousContent && previousKey) {
      state.scrollByKey[previousKey] = previousContent.scrollTop;
    }

    const key = screenKey();
    document.documentElement.dataset.theme = state.settings.dark ? 'dark' : 'light';
    const themeMeta = document.querySelector('meta[name="theme-color"]');
    if (themeMeta) themeMeta.setAttribute('content', state.settings.dark ? '#0f131c' : '#f1f4fa');
    updatePreviewToolbar();

    app.dataset.screenKey = key;
    app.innerHTML = renderAppShell();
    renderPortal();

    const content = app.querySelector('.content');
    if (content) {
      content.scrollTop = state.scrollByKey[key] || 0;
      content.addEventListener(
        'scroll',
        () => {
          state.scrollByKey[key] = content.scrollTop;
        },
        { passive: true },
      );
    }

    ['rooms', 'contacts', 'devices'].forEach(applySearch);

    if (state.sheet) {
      const sheetElement = document.querySelector('#portal .sheet');
      if (sheetElement) sheetElement.focus({ preventScroll: true });
    }
  }

  function setByPath(object, path, value) {
    const parts = path.split('.');
    let target = object;
    for (let index = 0; index < parts.length - 1; index += 1) {
      target = target[parts[index]];
    }
    target[parts[parts.length - 1]] = value;
  }

  function closeSheet() {
    state.sheet = null;
    state.formError = '';
    state.invalidField = '';
    render();
  }

  function handleAction(action, element) {
    const id = element.dataset.id;
    switch (action) {
      case 'nav': {
        state.tab = element.dataset.tab || 'me';
        state.subpage = null;
        state.sheet = null;
        state.formError = '';
        render();
        break;
      }
      case 'brand': {
        state.sheet = null;
        state.subpage = null;
        state.tab = state.loggedIn ? 'home' : 'me';
        render();
        break;
      }
      case 'bell': {
        state.sheet = null;
        if (!state.loggedIn) {
          state.tab = 'me';
          state.subpage = null;
          showToast('请先登录后查看通知');
          render();
          return;
        }
        state.subpage = 'notifications';
        state.notificationFilter = 'all';
        render();
        break;
      }
      case 'me': {
        state.tab = 'me';
        state.subpage = null;
        state.sheet = null;
        render();
        break;
      }
      case 'back': {
        state.subpage = null;
        state.sheet = null;
        render();
        break;
      }
      case 'home-primary': {
        state.sheet = null;
        if (state.connectedRoomId) {
          state.selectedRoomId = state.connectedRoomId;
          state.tab = 'rooms';
          state.subpage = 'room';
        } else {
          state.subpage = null;
          state.tab = 'rooms';
        }
        render();
        break;
      }
      case 'open-room': {
        state.selectedRoomId = id;
        state.tab = 'rooms';
        state.subpage = 'room';
        state.sheet = null;
        render();
        break;
      }
      case 'room-filter': {
        state.roomFilter = element.dataset.filter || 'all';
        render();
        break;
      }
      case 'open-sheet': {
        const type = element.dataset.sheet;
        state.formError = '';
        state.invalidField = '';
        if (type === 'create-room') {
          state.newRoomName = '';
          state.newRoomGroup = state.user.groups[0] || '华南节点';
        }
        if (type === 'join-invite') state.inviteInput = '';
        state.sheet = { type };
        render();
        break;
      }
      case 'close-sheet': {
        closeSheet();
        break;
      }
      case 'connect': {
        if (!state.loggedIn) return;
        state.sheet = { type: 'vpn' };
        render();
        break;
      }
      case 'vpn-allow': {
        const room = selectedRoom();
        if (!room || room.readOnly) return;
        const roomId = room.id;
        const roomName = room.name;
        state.sheet = null;
        state.connectedRoomId = null;
        state.connectingRoomId = roomId;
        render();
        window.setTimeout(() => {
          if (state.connectingRoomId !== roomId) return;
          state.connectingRoomId = null;
          state.connectedRoomId = roomId;
          showToast(`已连接到「${roomName}」`);
          render();
        }, 900);
        break;
      }
      case 'disconnect': {
        const room = state.rooms.find((item) => item.id === state.connectedRoomId);
        state.connectedRoomId = null;
        state.connectingRoomId = null;
        showToast(room ? `已断开「${room.name}」的组网连接` : '已断开组网连接');
        render();
        break;
      }
      case 'resync-room': {
        showToast(
          state.connectedRoomId === state.selectedRoomId
            ? '已请求中心同步最新配置'
            : '进入房间时将使用中心最新配置',
        );
        break;
      }
      case 'accept-request': {
        const room = state.rooms.find((item) => item.id === id);
        if (room && room.pendingRequest > 0) {
          room.pendingRequest -= 1;
          if (room.memberList.length < room.limit) {
            room.memberList.push({
              id: `member-${Date.now()}`,
              name: '新成员',
              initials: '新',
              system: '等待同步',
              kernel: 'EasyTier 2.7.1',
              last: '刚刚',
              note: '',
              ip: '',
              ipMode: '自动分配',
              online: false,
              tone: 'slate',
            });
          }
        }
        showToast('已通过申请，配置同步中');
        render();
        break;
      }
      case 'reject-request': {
        const room = state.rooms.find((item) => item.id === id);
        if (room && room.pendingRequest > 0) room.pendingRequest -= 1;
        showToast('已拒绝申请');
        render();
        break;
      }
      case 'create-invite': {
        state.sheet = { type: 'invite-created', code: makeInviteCode() };
        render();
        break;
      }
      case 'copy-invite': {
        copyText(state.sheet && state.sheet.code ? state.sheet.code : '');
        showToast('邀请码已复制');
        break;
      }
      case 'open-member': {
        state.sheet = { type: 'member', roomId: state.selectedRoomId, memberId: id };
        render();
        break;
      }
      case 'remove-member': {
        const sheet = state.sheet;
        const room = sheet ? state.rooms.find((item) => item.id === sheet.roomId) : null;
        if (room && sheet) {
          room.memberList = room.memberList.filter((member) => member.id !== sheet.memberId || member.isSelf);
        }
        state.sheet = null;
        showToast('已移出成员，配置将在下次同步或重连时生效');
        render();
        break;
      }
      case 'accept-contact': {
        if (state.contactRequest) {
          const request = state.contactRequest;
          state.contacts.push({
            id: `contact-${Date.now()}`,
            name: request.name,
            initials: request.initials,
            username: request.username,
            tier: request.tier,
            shared: 0,
            tone: 'violet',
          });
          state.contactRequest = null;
        }
        showToast('已接受联系人申请');
        render();
        break;
      }
      case 'reject-contact': {
        state.contactRequest = null;
        showToast('已拒绝联系人申请');
        render();
        break;
      }
      case 'open-share': {
        state.sheet = { type: 'share', contactId: id };
        render();
        break;
      }
      case 'open-device': {
        const device = state.devices.find((item) => item.id === id);
        if (!device || device.current) return;
        state.deviceDraftName = device.name;
        state.formError = '';
        state.sheet = { type: 'device', deviceId: id };
        render();
        break;
      }
      case 'remove-device': {
        state.devices = state.devices.filter((device) => device.id !== id || device.current);
        state.sheet = null;
        showToast('已移出设备列表');
        render();
        break;
      }
      case 'block-device': {
        const device = state.devices.find((item) => item.id === id);
        if (device && !device.current) {
          state.devices = state.devices.filter((item) => item.id !== id);
          state.blockedDevices.unshift({
            id: device.id,
            name: device.name,
            system: device.system,
            kernel: device.kernel,
          });
        }
        state.sheet = null;
        showToast('设备已封禁');
        render();
        break;
      }
      case 'unblock-device': {
        state.blockedDevices = state.blockedDevices.filter((device) => device.id !== id);
        showToast('已解除封禁，设备下次连接中心时会重新登记');
        render();
        break;
      }
      case 'open-settings': {
        state.subpage = 'settings';
        state.sheet = null;
        render();
        break;
      }
      case 'toggle-setting': {
        const key = element.dataset.key;
        if (key && Object.prototype.hasOwnProperty.call(state.settings, key)) {
          state.settings[key] = !state.settings[key];
        }
        render();
        break;
      }
      case 'toggle-remember': {
        state.rememberLogin = !state.rememberLogin;
        render();
        break;
      }
      case 'toggle-login-mode': {
        state.loginMode = state.loginMode === 'login' ? 'register' : 'login';
        state.formError = '';
        state.invalidField = '';
        state.loginForm.confirm = '';
        render();
        break;
      }
      case 'notification-filter': {
        state.notificationFilter = element.dataset.filter || 'all';
        render();
        break;
      }
      case 'mark-all-read': {
        state.notifications.forEach((item) => {
          item.unread = false;
        });
        showToast('已全部标记为已读');
        render();
        break;
      }
      case 'open-notification': {
        const item = state.notifications.find((notification) => notification.id === id);
        if (!item) return;
        item.unread = false;
        state.sheet = null;
        if (item.target === 'room') {
          state.tab = 'rooms';
          state.selectedRoomId = 'rd-lab';
          state.subpage = 'room';
        } else {
          state.tab = 'me';
          state.subpage = null;
        }
        render();
        break;
      }
      case 'confirm-logout': {
        state.loggedIn = false;
        state.connectedRoomId = null;
        state.connectingRoomId = null;
        state.sheet = null;
        state.subpage = null;
        state.tab = 'me';
        state.loginMode = 'login';
        state.loginForm.username = state.user.username || 'lin.chen';
        state.loginForm.password = '';
        state.loginForm.confirm = '';
        state.formError = '';
        state.invalidField = '';
        showToast('已退出登录');
        render();
        break;
      }
      case 'preview-toast': {
        showToast(element.dataset.message || '已完成（预览）');
        break;
      }
      default:
        break;
    }
  }

  function handleSubmit(event) {
    const form = event.target.closest('form[data-form]');
    if (!form) return;
    event.preventDefault();
    const type = form.dataset.form;

    if (type === 'login') {
      const username = state.loginForm.username.trim();
      const password = state.loginForm.password;
      if (!username) {
        state.formError = '请输入中心账号';
        state.invalidField = 'login-username';
        render();
        return;
      }
      if (!password) {
        state.formError = '请输入密码';
        state.invalidField = 'login-password';
        render();
        return;
      }
      state.user = {
        ...defaultUser,
        username,
        name: username === defaultUser.username ? defaultUser.name : username,
        initials: username === defaultUser.username ? defaultUser.initials : deriveInitials(username),
      };
      state.loggedIn = true;
      state.loginMode = 'login';
      state.loginForm.password = '';
      state.formError = '';
      state.invalidField = '';
      state.tab = 'me';
      state.subpage = null;
      showToast('登录成功');
      render();
      return;
    }

    if (type === 'register') {
      const username = state.loginForm.username.trim();
      const password = state.loginForm.password;
      const confirm = state.loginForm.confirm;
      if (!username) {
        state.formError = '请输入要注册的账号';
        state.invalidField = 'login-username';
        render();
        return;
      }
      if (password.length < 8) {
        state.formError = '密码至少需要 8 位';
        state.invalidField = 'login-password';
        render();
        return;
      }
      if (password !== confirm) {
        state.formError = '两次输入的密码不一致';
        state.invalidField = 'login-confirm';
        render();
        return;
      }
      state.user = {
        ...defaultUser,
        username,
        name: username,
        initials: deriveInitials(username),
        tier: '普通',
        expires: '长期有效',
        roomsLimit: 1,
        memberLimit: 4,
      };
      state.loggedIn = true;
      state.loginMode = 'login';
      state.loginForm.password = '';
      state.loginForm.confirm = '';
      state.formError = '';
      state.invalidField = '';
      state.tab = 'me';
      state.subpage = null;
      showToast('注册成功，已自动登录');
      render();
      return;
    }

    if (type === 'create-room') {
      const name = state.newRoomName.trim();
      if (!name) {
        state.formError = '请输入房间名称';
        state.invalidField = 'new-room-name';
        render();
        return;
      }
      if (ownedCount() >= state.user.roomsLimit) {
        state.formError = `当前等级最多可创建 ${state.user.roomsLimit} 个房间`;
        state.invalidField = '';
        render();
        return;
      }
      const group = state.newRoomGroup || state.user.groups[0] || '华南节点';
      const room = {
        id: `room-${Date.now()}`,
        name,
        group,
        mode: 'P2P 优先',
        role: '房主',
        owner: true,
        tone: 'blue',
        icon: 'layers',
        readOnly: false,
        limit: state.user.memberLimit,
        pendingRequest: 0,
        note: '由当前账号创建',
        memberList: [makeSelfMember()],
      };
      state.rooms.unshift(room);
      state.sheet = null;
      state.formError = '';
      state.invalidField = '';
      state.tab = 'rooms';
      state.selectedRoomId = room.id;
      state.subpage = 'room';
      showToast('房间已创建');
      render();
      return;
    }

    if (type === 'join-invite') {
      const code = state.inviteInput.trim();
      if (!code) {
        state.formError = '请输入邀请码';
        state.invalidField = 'invite-code-input';
        render();
        return;
      }
      const room = {
        id: `room-${Date.now()}`,
        name: '受邀加入的房间',
        group: state.user.groups[0] || '华南节点',
        mode: 'P2P 优先',
        role: '成员',
        owner: false,
        tone: 'violet',
        icon: 'layers',
        readOnly: false,
        limit: state.user.memberLimit,
        pendingRequest: 0,
        note: '通过邀请码加入',
        memberList: [
          makeSelfMember(),
          {
            id: 'member-owner-sample',
            name: '房主',
            initials: 'FZ',
            system: 'Windows 11',
            kernel: 'EasyTier 2.7.1',
            last: '在线',
            note: '房主',
            ip: '',
            ipMode: '自动分配',
            online: true,
            tone: 'blue',
          },
        ],
      };
      state.rooms.unshift(room);
      state.sheet = null;
      state.formError = '';
      state.invalidField = '';
      state.tab = 'rooms';
      state.selectedRoomId = room.id;
      state.subpage = 'room';
      showToast('已加入房间，配置同步中');
      render();
      return;
    }

    if (type === 'device-rename') {
      const name = state.deviceDraftName.trim();
      if (!name) {
        state.formError = '请输入设备名称';
        render();
        return;
      }
      const sheet = state.sheet;
      const device = sheet && sheet.type === 'device' ? state.devices.find((item) => item.id === sheet.deviceId) : null;
      if (device && !device.current) device.name = name;
      state.sheet = null;
      state.formError = '';
      showToast('设备名称已更新');
      render();
    }
  }

  document.addEventListener('click', (event) => {
    const previewAuth = event.target.closest('[data-preview-auth]');
    if (previewAuth) {
      const mode = previewAuth.dataset.previewAuth;
      state.loggedIn = mode === 'in';
      state.sheet = null;
      state.subpage = null;
      state.connectedRoomId = null;
      state.connectingRoomId = null;
      state.tab = 'me';
      state.user = { ...defaultUser };
      if (mode === 'out') {
        state.loginMode = 'login';
        state.loginForm.username = defaultUser.username;
        state.loginForm.password = 'preview-demo';
      }
      state.formError = '';
      state.invalidField = '';
      render();
      return;
    }

    const previewTheme = event.target.closest('[data-preview-theme]');
    if (previewTheme) {
      state.settings.dark = !state.settings.dark;
      render();
      return;
    }

    const actionElement = event.target.closest('[data-action]');
    if (!actionElement) return;
    handleAction(actionElement.dataset.action, actionElement);
  });

  document.addEventListener('submit', handleSubmit);

  document.addEventListener('input', (event) => {
    const input = event.target;

    const searchInput = input.closest('[data-search-input]');
    if (searchInput) {
      const list = searchInput.dataset.searchInput;
      if (list && Object.prototype.hasOwnProperty.call(state.query, list)) {
        state.query[list] = searchInput.value;
        applySearch(list);
      }
      return;
    }

    const modelInput = input.closest('[data-model]');
    if (!modelInput) return;
    const path = modelInput.dataset.model;
    if (path) setByPath(state, path, modelInput.value);
    if (path && path.startsWith('loginForm')) {
      state.formError = '';
      state.invalidField = '';
      document.querySelectorAll('.form-error').forEach((node) => node.remove());
      document.querySelectorAll('.input-wrap.invalid').forEach((node) => node.classList.remove('invalid'));
      document.querySelectorAll('[aria-invalid="true"]').forEach((node) => node.removeAttribute('aria-invalid'));
    }
    if (path === 'newRoomName' || path === 'inviteInput' || path === 'deviceDraftName') {
      state.formError = '';
      state.invalidField = '';
      document.querySelectorAll('.form-error').forEach((node) => node.remove());
      document.querySelectorAll('.input-wrap.invalid').forEach((node) => node.classList.remove('invalid'));
    }
  });

  document.addEventListener('change', (event) => {
    const groupInput = event.target.closest('input[data-group]');
    if (groupInput) {
      setByPath(state, groupInput.dataset.group, groupInput.value);
    }
  });

  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      if (state.sheet) {
        closeSheet();
      } else if (state.subpage) {
        state.subpage = null;
        render();
      }
      return;
    }

    if (event.key === 'Tab' && state.sheet) {
      const sheetElement = document.querySelector('#portal .sheet');
      if (!sheetElement) return;
      const focusable = Array.from(
        sheetElement.querySelectorAll('button:not([disabled]), input:not([disabled]), [href]'),
      ).filter((element) => element.offsetParent !== null);
      if (!focusable.length) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }
  });

  render();
})();
