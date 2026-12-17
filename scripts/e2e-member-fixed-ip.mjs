import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(scriptDir, "..");
const runtimeRoot = path.join(repoRoot, ".runtime");
const stamp = new Date().toISOString().replace(/[-:.TZ]/g, "");
const runDir = path.join(
  runtimeRoot,
  `e2e-member-fixed-ip-${stamp}-${crypto.randomBytes(3).toString("hex")}`,
);
const keepRunning = process.argv.includes("--keep");

const vendorDir = path.join(
  repoRoot,
  "vendor",
  "easytier-2.7.1-win64",
  "easytier-windows-x86_64",
);
const webExe = path.join(vendorDir, "easytier-web.exe");
const coreExe = path.join(vendorDir, "easytier-core.exe");
const apiExe =
  process.env.BINTIER_API_EXE ||
  path.join(repoRoot, "server", "control-api", "target-e2e", "debug", "control-api.exe");
const dbPath = path.join(runDir, "et.db");

for (const required of [webExe, coreExe, apiExe]) {
  if (!fs.existsSync(required)) {
    throw new Error(`缺少验收二进制：${path.relative(repoRoot, required)}`);
  }
}

fs.mkdirSync(runDir, { recursive: true });

const children = [];

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function reservePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close((error) => (error ? reject(error) : resolve(port)));
    });
  });
}

async function choosePorts() {
  const values = [];
  while (values.length < 7) {
    const port = await reservePort();
    if (!values.includes(port)) values.push(port);
  }
  return {
    control: values[0],
    web: values[1],
    config: values[2],
    rpc1: values[3],
    rpc2: values[4],
    rpc3: values[5],
    node: values[6],
  };
}

function startProcess(name, executable, args, cwd = runDir, extraEnv = {}) {
  fs.mkdirSync(cwd, { recursive: true });
  const stdout = fs.openSync(path.join(runDir, `${name}.out.log`), "a");
  const stderr = fs.openSync(path.join(runDir, `${name}.err.log`), "a");
  const child = spawn(executable, args, {
    cwd,
    env: { ...process.env, ...extraEnv },
    stdio: ["ignore", stdout, stderr],
    windowsHide: true,
    detached: keepRunning,
  });
  fs.closeSync(stdout);
  fs.closeSync(stderr);
  child.once("error", () => {});
  if (keepRunning) child.unref();
  const entry = { name, child };
  children.push(entry);
  return entry;
}

function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function stopProcess(entry) {
  const { child } = entry;
  if (!child.pid || !processAlive(child.pid)) return;
  if (process.platform === "win32") {
    spawnSync("taskkill.exe", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } else {
    child.kill("SIGTERM");
  }
  for (let attempt = 0; attempt < 20 && processAlive(child.pid); attempt += 1) {
    await sleep(100);
  }
}

async function cleanup() {
  if (keepRunning) return;
  for (const entry of [...children].reverse()) {
    await stopProcess(entry);
  }
}

async function restartProcess(entryName, entry, executable, args, cwd) {
  await stopProcess(entry);
  const index = children.indexOf(entry);
  if (index >= 0) children.splice(index, 1);
  const offsets = {};
  for (const stream of ["out.log", "err.log"]) {
    const file = path.join(runDir, `${entryName}.${stream}`);
    offsets[stream] = fs.existsSync(file) ? fs.statSync(file).size : 0;
  }
  return { entry: startProcess(entryName, executable, args, cwd), offsets };
}

process.once("SIGINT", async () => {
  await cleanup();
  process.exit(130);
});
process.once("SIGTERM", async () => {
  await cleanup();
  process.exit(143);
});

async function waitPort(port, label, timeoutMs = 20000) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      await new Promise((resolve, reject) => {
        const socket = net.connect({ host: "127.0.0.1", port });
        socket.once("connect", () => {
          socket.destroy();
          resolve();
        });
        socket.once("error", reject);
      });
      return;
    } catch (error) {
      lastError = error;
      await sleep(150);
    }
  }
  throw new Error(`${label} 未在 ${timeoutMs}ms 内就绪：${lastError?.code ?? "timeout"}`);
}

async function waitFor(label, condition, timeoutMs = 20000, intervalMs = 250) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await condition();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    await sleep(intervalMs);
  }
  throw new Error(`${label} 超时${lastError ? `：${lastError.message}` : ""}`);
}

async function httpJson(base, method, endpoint, options = {}) {
  const headers = { ...(options.headers ?? {}) };
  if (options.token) headers.Authorization = `Bearer ${options.token}`;
  if (options.body !== undefined) headers["Content-Type"] = "application/json";
  const response = await fetch(`${base}${endpoint}`, {
    method,
    headers,
    body: options.body === undefined ? undefined : JSON.stringify(options.body),
    signal: AbortSignal.timeout(options.timeoutMs ?? 15000),
  });
  const text = await response.text();
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = null;
    }
  }
  return { status: response.status, data, text, headers: response.headers };
}

function openDb() {
  const db = new DatabaseSync(dbPath, { timeout: 5000 });
  db.exec("PRAGMA busy_timeout = 5000");
  return db;
}

function query(sql, params = []) {
  const db = openDb();
  try {
    return db.prepare(sql).all(...params);
  } finally {
    db.close();
  }
}

function queryOne(sql, params = []) {
  return query(sql, params)[0] ?? null;
}

function execute(sql, params = []) {
  const db = openDb();
  try {
    return db.prepare(sql).run(...params);
  } finally {
    db.close();
  }
}

function assertNoLeak(value, forbidden, message) {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  for (const needle of forbidden) {
    assert.equal(text.includes(needle), false, `${message}不得包含禁止字段或值`);
  }
}

const deviceRef = (machineId) =>
  `dev_${crypto
    .createHash("sha256")
    .update(`bintier-admin:dev:${machineId}`)
    .digest("hex")
    .slice(0, 24)}`;

function deviceConfigs(userId, machineId) {
  return query(
    "SELECT network_instance_id, network_config FROM user_running_network_configs \
     WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
    [userId, machineId],
  ).map((row) => {
    let config = null;
    try {
      config = JSON.parse(String(row.network_config ?? "{}"));
    } catch {
      config = null;
    }
    return {
      instanceId: String(row.network_instance_id ?? ""),
      config,
    };
  });
}

function roomConfig(userId, machineId, networkName) {
  return (
    deviceConfigs(userId, machineId).find(
      (item) => item.config?.network_name === networkName,
    )?.config ?? null
  );
}

function shareConfig(userId, machineId, shareId) {
  return (
    deviceConfigs(userId, machineId).find(
      (item) => item.instanceId === shareId || item.config?.instance_id === shareId,
    )?.config ?? null
  );
}

function instanceIdFor(userId, machineId, networkName) {
  return (
    deviceConfigs(userId, machineId).find(
      (item) => item.config?.network_name === networkName,
    )?.instanceId ?? null
  );
}

function logContainsSince(entryName, offsets, needles) {
  for (const stream of ["out.log", "err.log"]) {
    const file = path.join(runDir, `${entryName}.${stream}`);
    if (!fs.existsSync(file)) continue;
    const buffer = fs.readFileSync(file);
    const start = Math.min(offsets[stream] ?? 0, buffer.length);
    const text = buffer.subarray(start).toString("utf8");
    if (needles.every((needle) => text.includes(needle))) return true;
  }
  return false;
}

function coreLoadedSince(entryName, offsets, userId, machineId, networkName, endpoint) {
  const instanceId = instanceIdFor(userId, machineId, networkName);
  if (!instanceId) return false;
  const instanceSeen =
    logContainsSince(entryName, offsets, [`[${instanceId}]`]) ||
    logContainsSince(entryName, offsets, [`instance_id=${instanceId}`]);
  if (!instanceSeen) return false;
  return logContainsSince(entryName, offsets, [endpoint]);
}

function pickFreeFixedIps(cidr, count) {
  const base = String(cidr ?? "").split(".").slice(0, 3).join(".");
  assert.match(base, /^\d+\.\d+\.\d+$/);
  const used = new Set();
  for (const row of query(
    "SELECT virtual_ipv4 AS ip FROM network_members WHERE virtual_ipv4 IS NOT NULL \
     UNION ALL SELECT allocated_ipv4 AS ip FROM network_members WHERE allocated_ipv4 IS NOT NULL \
     UNION ALL SELECT allocated_ipv4 AS ip FROM bintier_room_shares WHERE allocated_ipv4 IS NOT NULL",
  )) {
    if (row.ip) used.add(String(row.ip).trim());
  }
  const picked = [];
  for (let host = 60; host <= 250 && picked.length < count; host += 1) {
    const candidate = `${base}.${host}`;
    if (!used.has(candidate)) picked.push(candidate);
  }
  assert.equal(picked.length, count, "房间内空闲地址不足");
  return picked;
}

async function main() {
  const ports = await choosePorts();
  const apiBase = `http://127.0.0.1:${ports.control}`;
  const webBase = `http://127.0.0.1:${ports.web}`;
  const internalToken = `e2e_${crypto.randomBytes(24).toString("hex")}`;
  const password = `E2e-${crypto.randomBytes(18).toString("base64url")}`;
  const suffix = crypto.randomBytes(4).toString("hex");
  const adminUsername = `e2e_member_admin_${suffix}`;
  const ownerName = `e2e_member_owner_${suffix}`;
  const guestName = `e2e_member_guest_${suffix}`;
  const adminMachine = crypto.randomUUID();
  const ownerMachine = crypto.randomUUID();
  const ownerSecondMachine = crypto.randomUUID();
  const guestMachine = crypto.randomUUID();
  const nodeEndpoint = `tcp://127.0.0.1:${ports.node}`;
  const passes = [];

  const mark = (name) => {
    passes.push(name);
    console.log(`PASS ${name}`);
  };
  const api = (method, endpoint, options = {}) =>
    httpJson(apiBase, method, endpoint, options);
  const apiOk = async (method, endpoint, options = {}) => {
    const response = await api(method, endpoint, options);
    const reason = response.data?.error ? `：${response.data.error}` : "";
    assert.ok(
      response.status >= 200 && response.status < 300,
      `${method} ${endpoint} 返回 ${response.status}${reason}`,
    );
    return response;
  };
  const webSessions = async () => {
    const response = await httpJson(webBase, "GET", "/api/internal/sessions", {
      headers: { "X-Internal-Auth": internalToken },
    });
    assert.equal(response.status, 200, "读取官方会话失败");
    return Array.isArray(response.data) ? response.data : [];
  };
  const sessionExists = async (userId, machineId) =>
    (await webSessions()).some(
      (item) =>
        Number(item.user_id ?? item.userId) === Number(userId) &&
        String(item.machine_id ?? item.machineId ?? "").toLowerCase() ===
          machineId.toLowerCase(),
    );

  let handles = null;

  try {
    startProcess("easytier-web", webExe, [
      "--db",
      dbPath,
      "--config-server-protocol",
      "udp",
      "--config-server-port",
      String(ports.config),
      "--api-server-port",
      String(ports.web),
      "--api-server-addr",
      "127.0.0.1",
      "--allow-auto-create-user",
      "--internal-auth-token",
      internalToken,
    ]);
    await waitPort(ports.web, "easytier-web");

    startProcess("control-api", apiExe, [], runDir, {
      BINTIER_EASYTIER_WEB_URL: webBase,
      BINTIER_INTERNAL_TOKEN: internalToken,
      BINTIER_WEB_DB: dbPath,
      BINTIER_CONFIG_SERVER_URL: `udp://127.0.0.1:${ports.config}`,
      BINTIER_AUDIT_RETENTION_DAYS: "180",
      BINTIER_LISTEN: `127.0.0.1:${ports.control}`,
    });
    await waitFor(
      "control-api 健康检查",
      async () => {
        const response = await fetch(`${apiBase}/api/health`, {
          signal: AbortSignal.timeout(2000),
        });
        return response.ok;
      },
      15000,
    );
    mark("真实 easytier-web 与 control-api 启动");

    const adminRegister = await apiOk("POST", "/api/register", {
      body: { username: adminUsername, password, machine_id: adminMachine },
    });
    const adminId = adminRegister.data.user_id;
    execute(
      "INSERT INTO users_groups(user_id, group_id) SELECT ?1, id FROM groups WHERE name = 'admins' AND NOT EXISTS (SELECT 1 FROM users_groups WHERE user_id = ?1 AND group_id = groups.id)",
      [adminId],
    );
    const adminLogin = await apiOk("POST", "/api/session", {
      body: { username: adminUsername, password, machine_id: adminMachine },
    });
    assert.equal(adminLogin.data.is_admin, true);
    const adminToken = adminLogin.data.token;

    const ownerRegister = await apiOk("POST", "/api/register", {
      body: { username: ownerName, password, machine_id: ownerMachine },
    });
    const ownerId = ownerRegister.data.user_id;
    const ownerToken = ownerRegister.data.token;
    const guestRegister = await apiOk("POST", "/api/register", {
      body: { username: guestName, password, machine_id: guestMachine },
    });
    const guestId = guestRegister.data.user_id;
    const guestToken = guestRegister.data.token;
    mark("注册管理员、房主与受邀账号并登录");

    const core = (name, username, machineId, hostname, rpcPort) => ({
      name,
      dir: path.join(runDir, name),
      args: [
        "--config-server",
        `udp://127.0.0.1:${ports.config}/${username}`,
        "--machine-id",
        machineId,
        "--hostname",
        hostname,
        "--no-tun",
        "--no-listener",
        "--rpc-portal",
        String(rpcPort),
        "--rpc-portal-whitelist",
        "127.0.0.1/32",
        "--console-log-level",
        "info",
      ],
    });
    const coreOwner = core("core-owner", ownerName, ownerMachine, "e2e-owner", ports.rpc1);
    const coreOwner2 = core(
      "core-owner-2",
      ownerName,
      ownerSecondMachine,
      "e2e-owner-2",
      ports.rpc2,
    );
    const coreGuest = core("core-guest", guestName, guestMachine, "e2e-guest", ports.rpc3);
    let ownerEntry = startProcess(coreOwner.name, coreExe, coreOwner.args, coreOwner.dir);
    let owner2Entry = startProcess(coreOwner2.name, coreExe, coreOwner2.args, coreOwner2.dir);
    let guestEntry = startProcess(coreGuest.name, coreExe, coreGuest.args, coreGuest.dir);
    await waitFor(
      "三台真实 easytier-core 注册到官方配置服务",
      async () =>
        (await sessionExists(ownerId, ownerMachine)) &&
        (await sessionExists(ownerId, ownerSecondMachine)) &&
        (await sessionExists(guestId, guestMachine)),
      30000,
    );
    await waitFor(
      "三台真实设备产生管理配置修订记录",
      () =>
        query(
          "SELECT COUNT(*) AS count FROM managed_config_revisions \
           WHERE lower(device_id) IN (lower(?1), lower(?2), lower(?3))",
          [ownerMachine, ownerSecondMachine, guestMachine],
        )[0].count === 3,
      40000,
    );
    mark("三台真实 easytier-core 接入配置服务");

    const serverNode = startProcess(
      "core-server",
      coreExe,
      [
        "--network-name",
        `e2e-member-server-${suffix}`,
        "--network-secret",
        `e2e-member-server-secret-${crypto.randomBytes(16).toString("hex")}`,
        "--hostname",
        "e2e-member-server",
        "--no-tun",
        "true",
        "--bind-device",
        "false",
        "--secure-mode",
        "false",
        "--disable-upnp",
        "true",
        "--stun-servers",
        "",
        "--listeners",
        nodeEndpoint,
        "--rpc-portal",
        "0",
        "--rpc-portal-whitelist",
        "127.0.0.1/32",
        "--console-log-level",
        "info",
        "--machine-id",
        crypto.randomUUID(),
      ],
      path.join(runDir, "core-server"),
    );
    await waitPort(ports.node, "真实验收服务器节点");
    await sleep(500);
    assert.ok(processAlive(serverNode.child.pid), "真实 EasyTier 验收服务器节点提前退出");

    const node = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "成员验收节点", endpoint: nodeEndpoint, enabled: true },
    });
    const group = await apiOk("POST", "/api/server-groups", {
      token: adminToken,
      body: {
        name: "成员验收组",
        description: "成员详情与固定 IP 验收",
        node_ids: [node.data.node.node_id],
      },
    });
    const groupId = group.data.group.group_id;
    const created = await apiOk("POST", "/api/client/networks", {
      token: ownerToken,
      body: {
        machine_id: ownerMachine,
        display_name: "成员验收房间",
        server_group_id: groupId,
      },
    });
    const roomId = created.data.room.network_id;
    const roomRow = queryOne(
      "SELECT network_name, virtual_cidr FROM networks WHERE user_id = ?1 AND id = ?2",
      [ownerId, roomId],
    );
    assert.ok(roomRow?.network_name && roomRow?.virtual_cidr, "房间缺少网络名或网段");
    const networkName = String(roomRow.network_name);
    const cidr = String(roomRow.virtual_cidr);
    await waitFor(
      "真实中心发布房主房间配置",
      () =>
        roomConfig(ownerId, ownerMachine, networkName)?.peer_urls?.includes(nodeEndpoint) === true,
      25000,
    );
    mark("创建绑定服务器组的真实房间并由中心发布配置");

    await apiOk("POST", `/api/networks/${roomId}/members`, {
      token: ownerToken,
      body: { member_refs: [deviceRef(ownerSecondMachine)] },
    });
    await waitFor(
      "第二台房主设备加入官方成员表",
      () =>
        query(
          "SELECT COUNT(*) AS count FROM network_members \
           WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
          [ownerId, roomId, ownerSecondMachine],
        )[0].count === 1,
      15000,
    );
    mark("房主第二台设备通过官方成员链路加入房间");

    const invite = await apiOk("POST", `/api/client/networks/${roomId}/invites`, {
      token: ownerToken,
      body: { expires_hours: 1, max_uses: 1, requires_approval: false },
    });
    await apiOk("POST", "/api/client/invites/redeem", {
      token: guestToken,
      body: { code: invite.data.code, machine_id: guestMachine },
    });
    await waitFor(
      "受邀真实内核收到共享配置",
      () => {
        const shares = query(
          "SELECT share_id FROM bintier_room_shares \
           WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
             AND state IN ('pending','active')",
          [ownerId, roomId, guestId],
        );
        return shares.length === 1 && shareConfig(guestId, guestMachine, shares[0].share_id) !== null;
      },
      25000,
    );
    const shareId = queryOne(
      "SELECT share_id FROM bintier_room_shares \
       WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
         AND state IN ('pending','active')",
      [ownerId, roomId, guestId],
    ).share_id;
    mark("邀请码兑换后真实中心向受邀设备下发共享配置");

    const membersUri = `/api/client/networks/${roomId}/members?machine_id=${ownerMachine}`;
    const initialMembers = await apiOk("GET", membersUri, { token: ownerToken });
    assert.equal(initialMembers.data.can_manage, true);
    const ownerRow = initialMembers.data.members.find(
      (item) => item.kind === "device" && item.is_self === true,
    );
    const owner2Row = initialMembers.data.members.find(
      (item) => item.kind === "device" && item.is_self === false,
    );
    const shareRow = initialMembers.data.members.find(
      (item) => item.share_id === shareId,
    );
    assert.ok(ownerRow && owner2Row && shareRow, "成员列表缺少设备或共享成员");
    for (const row of [ownerRow, owner2Row, shareRow]) {
      assert.ok(row.os && row.version && row.last_seen, "成员详情缺少系统、版本或最后在线");
      assert.equal(row.editable, true, "房主应可编辑可连接成员");
    }
    assert.equal(shareRow.key, `share:${shareId}`);
    assert.ok(shareRow.virtual_ipv4, "共享成员应有已分配地址");
    mark("成员列表返回真实系统、EasyTier 版本与最后在线时间");

    const [fixedDevice, fixedShare] = pickFreeFixedIps(cidr, 2);
    const owner2Uri = `/api/client/networks/${roomId}/members/device%3A${ownerSecondMachine}`;
    const ownerUri = `/api/client/networks/${roomId}/members/device%3A${ownerMachine}`;
    const shareUri = `/api/client/networks/${roomId}/members/share%3A${shareId}`;

    const patchDevice = await apiOk("PATCH", owner2Uri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedDevice, note: "验收备注仅房主可见" },
    });
    assert.equal(patchDevice.data.sync_errors ?? 0, 0);
    await waitFor(
      "固定虚拟 IP 写入真实官方成员表并编译进配置",
      () => roomConfig(ownerId, ownerSecondMachine, networkName)?.virtual_ipv4 === fixedDevice,
      20000,
    );
    assert.equal(
      roomConfig(ownerId, ownerSecondMachine, networkName)?.dhcp,
      false,
      "固定地址后的配置不应继续 DHCP",
    );
    const deviceRestart = await restartProcess(
      coreOwner2.name,
      owner2Entry,
      coreExe,
      coreOwner2.args,
      coreOwner2.dir,
    );
    owner2Entry = deviceRestart.entry;
    await waitFor(
      "真实内核重连后载入固定 IP 配置",
      () =>
        coreLoadedSince(
          "core-owner-2",
          deviceRestart.offsets,
          ownerId,
          ownerSecondMachine,
          networkName,
          nodeEndpoint,
        ),
      20000,
      500,
    );
    const membersAfterFix = await apiOk("GET", membersUri, { token: ownerToken });
    const owner2FixedRow = membersAfterFix.data.members.find(
      (item) => item.key === `device:${ownerSecondMachine}`,
    );
    assert.equal(owner2FixedRow.fixed_ipv4, fixedDevice);
    assert.equal(owner2FixedRow.virtual_ipv4, fixedDevice);
    assert.equal(owner2FixedRow.note, "验收备注仅房主可见");
    mark("设置固定虚拟 IP 与备注后真实中心修订配置、真实内核重连载入");

    const conflictDevice = await api("PATCH", ownerUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedDevice },
    });
    assert.equal(conflictDevice.status, 409, "其他设备占用同一固定 IP 应返回 409");
    const conflictShare = await api("PATCH", shareUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedDevice },
    });
    assert.equal(conflictShare.status, 409, "共享成员占用同一固定 IP 应返回 409");
    const badGateway = await api("PATCH", ownerUri, {
      token: ownerToken,
      body: { virtual_ipv4: `${String(cidr).split(".").slice(0, 3).join(".")}.1` },
    });
    assert.equal(badGateway.status, 400, "网关地址不能作为固定虚拟 IP");
    mark("固定虚拟 IP 冲突返回 409，保留地址返回 400");

    const clearDevice = await apiOk("PATCH", owner2Uri, {
      token: ownerToken,
      body: { virtual_ipv4: "" },
    });
    assert.equal(clearDevice.data.sync_errors ?? 0, 0);
    await waitFor(
      "清空固定 IP 后恢复自动分配地址",
      () => {
        const row = queryOne(
          "SELECT virtual_ipv4, allocated_ipv4 FROM network_members \
           WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
          [ownerId, roomId, ownerSecondMachine],
        );
        const cfg = roomConfig(ownerId, ownerSecondMachine, networkName);
        return (
          row &&
          String(row.virtual_ipv4 ?? "") === "" &&
          Boolean(row.allocated_ipv4) &&
          cfg?.virtual_ipv4 === row.allocated_ipv4 &&
          cfg.virtual_ipv4 !== fixedDevice
        );
      },
      20000,
    );
    assert.equal(
      roomConfig(ownerId, ownerSecondMachine, networkName)?.dhcp,
      false,
      "自动分配地址仍由中心编译为非 DHCP 配置",
    );
    mark("清空固定 IP 后恢复自动分配并更新编译配置");

    const removeDevice = await apiOk("DELETE", owner2Uri, { token: ownerToken });
    assert.equal(removeDevice.data.ok, true);
    await waitFor(
      "移出成员后官方成员表不再包含该设备",
      () =>
        query(
          "SELECT COUNT(*) AS count FROM network_members \
           WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
          [ownerId, roomId, ownerSecondMachine],
        )[0].count === 0,
      15000,
    );
    await apiOk("PATCH", ownerUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedDevice },
    });
    assert.equal(
      queryOne(
        "SELECT virtual_ipv4 FROM network_members \
         WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
        [ownerId, roomId, ownerMachine],
      ).virtual_ipv4,
      fixedDevice,
      "被移出设备的原固定地址应可被复用",
    );
    mark("移出设备后其固定虚拟 IP 可被其他成员复用");

    await apiOk("PATCH", shareUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedShare, note: "共享成员备注" },
    });
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM bintier_room_member_notes \
         WHERE owner_user_id = ?1 AND network_id = ?2 AND member_key = ?3",
        [ownerId, roomId, `share:${shareId}`],
      )[0].count,
      1,
      "共享成员备注应已写入",
    );
    await waitFor(
      "共享成员固定 IP 进入真实 managed config",
      () => shareConfig(guestId, guestMachine, shareId)?.virtual_ipv4 === fixedShare,
      20000,
    );
    const guestRestart = await restartProcess(
      coreGuest.name,
      guestEntry,
      coreExe,
      coreGuest.args,
      coreGuest.dir,
    );
    guestEntry = guestRestart.entry;
    await waitFor(
      "受邀真实内核重连后载入固定 IP 共享配置",
      () => {
        const instanceId = shareConfig(guestId, guestMachine, shareId)?.instance_id ?? shareId;
        return (
          logContainsSince("core-guest", guestRestart.offsets, [`[${instanceId}]`]) ||
          logContainsSince("core-guest", guestRestart.offsets, [`instance_id=${instanceId}`])
        );
      },
      20000,
      500,
    );
    const conflictAfterShare = await api("PATCH", ownerUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedShare },
    });
    assert.equal(conflictAfterShare.status, 409, "共享成员的固定 IP 也参与冲突校验");
    const guestMembersUri = `/api/client/networks/${roomId}/members?machine_id=${guestMachine}`;
    const guestView = await apiOk("GET", guestMembersUri, { token: guestToken });
    assert.equal(guestView.data.can_manage, false);
    assert.ok(
      guestView.data.members.every(
        (item) => item.note === null && item.editable === false,
      ),
      "非房主不得看到备注或获得编辑能力",
    );
    const guestOwnRow = guestView.data.members.find((item) => item.share_id === shareId);
    assert.ok(guestOwnRow, "受邀成员应能在成员列表中看到自己");
    assert.equal(guestOwnRow.virtual_ipv4, fixedShare);
    assert.ok(
      guestOwnRow.os && guestOwnRow.version && guestOwnRow.last_seen,
      "受邀成员应看到可连接成员的系统、版本与最后在线",
    );
    assertNoLeak(
      guestView.text,
      ["验收备注仅房主可见", "共享成员备注", '"device_id"', '"machine_id"'],
      "非房主成员列表",
    );
    mark("非房主可看基础成员详情但看不到房主备注且不能编辑");
    mark("共享成员固定虚拟 IP 写入 managed config 并经真实内核载入");

    await apiOk("POST", `/api/client/networks/${roomId}/leave`, {
      token: guestToken,
      body: { machine_id: guestMachine },
    });
    await waitFor(
      "共享成员退出并清理共享记录",
      () =>
        query(
          "SELECT COUNT(*) AS count FROM bintier_room_shares WHERE share_id = ?1",
          [shareId],
        )[0].count === 0,
      20000,
    );
    const ownerMembersAfterLeave = await apiOk("GET", membersUri, { token: ownerToken });
    assert.equal(
      ownerMembersAfterLeave.data.members.some((item) => item.key === `share:${shareId}`),
      false,
      "退出后的共享成员不应继续出现在成员列表",
    );
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM bintier_room_member_notes \
         WHERE owner_user_id = ?1 AND network_id = ?2 AND member_key = ?3",
        [ownerId, roomId, `share:${shareId}`],
      )[0].count,
      0,
      "共享成员退出后应清理其备注",
    );
    const ownerUriTarget = await apiOk("PATCH", ownerUri, {
      token: ownerToken,
      body: { virtual_ipv4: fixedShare },
    });
    assert.equal(ownerUriTarget.data.ok, true);
    assert.equal(
      queryOne(
        "SELECT virtual_ipv4 FROM network_members \
         WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
        [ownerId, roomId, ownerMachine],
      ).virtual_ipv4,
      fixedShare,
      "共享成员退出后其原固定地址应可被复用",
    );
    mark("共享成员退出后固定虚拟 IP 与备注回收并可复用");

    const auditApi = await apiOk("GET", "/api/audit?limit=200", { token: adminToken });
    assertNoLeak(
      auditApi.text,
      [
        fixedDevice,
        fixedShare,
        "验收备注仅房主可见",
        "共享成员备注",
        ownerMachine,
        ownerSecondMachine,
        guestMachine,
      ],
      "管理台审计响应",
    );
    const auditRows = query(
      "SELECT action, detail FROM bintier_audit_log \
       WHERE action IN ('network.member.ip.update','network.member.note.update')",
    );
    for (const detail of [
      "member.ip.fixed",
      "member.ip.auto",
      "member.note.set",
    ]) {
      assert.ok(
        auditRows.some((row) => row.detail === detail),
        `审计缺少 ${detail} 事件`,
      );
    }
    const allAuditText = JSON.stringify(
      query("SELECT action, detail, resource FROM bintier_audit_log"),
    );
    assertNoLeak(
      allAuditText,
      [
        fixedDevice,
        fixedShare,
        "验收备注仅房主可见",
        "共享成员备注",
        ownerMachine,
        ownerSecondMachine,
        guestMachine,
      ],
      "审计库记录",
    );
    mark("固定 IP 与备注变更写入脱敏审计，不含地址、备注原文或设备标识");

    handles = {
      run_dir: runDir,
      api_base: apiBase,
      web_base: webBase,
      ports,
      admin_username: adminUsername,
      owner_username: ownerName,
      guest_username: guestName,
      passes,
    };
    fs.writeFileSync(
      path.join(runDir, "handles.json"),
      JSON.stringify(handles, null, 2),
    );
    console.log(`PASS 全部 ${passes.length} 个真实进程验收阶段`);
  } finally {
    await cleanup();
  }
}

main().catch((error) => {
  console.error(`FAIL ${error?.message ?? "unknown error"}`);
  process.exitCode = 1;
});
