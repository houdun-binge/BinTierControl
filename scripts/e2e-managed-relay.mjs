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
  `e2e-managed-relay-${stamp}-${crypto.randomBytes(3).toString("hex")}`,
);
const vendorDir = path.join(
  repoRoot,
  "vendor",
  "easytier-2.7.1-win64",
  "easytier-windows-x86_64",
);
const webExe = path.join(vendorDir, "easytier-web.exe");
const coreExe = path.join(vendorDir, "easytier-core.exe");
const apiExe = path.join(repoRoot, "server", "control-api", "target-e2e", "debug", "control-api.exe");
const gatewayCandidates = [
  process.env.BINTIER_RELAY_GATEWAY_EXE,
  path.join(repoRoot, "server", "relay-gateway", "target-e2e", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target-alt", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target", "debug", "bintier-relay-gateway.exe"),
].filter(Boolean);
const gatewayExe = gatewayCandidates.find((candidate) => fs.existsSync(candidate));
const dbPath = path.join(runDir, "et.db");

for (const required of [webExe, coreExe, apiExe]) {
  if (!fs.existsSync(required)) {
    throw new Error(`缺少验收二进制：${path.relative(repoRoot, required)}`);
  }
}
if (!gatewayExe) {
  throw new Error("缺少受管中继网关二进制，请先构建 server/relay-gateway 或设置 BINTIER_RELAY_GATEWAY_EXE");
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

async function reservePortBlock(size) {
  for (let attempt = 0; attempt < 80; attempt += 1) {
    const base = 42_000 + Math.floor(Math.random() * 14_000);
    const servers = [];
    let ok = true;
    for (let offset = 0; offset < size; offset += 1) {
      const server = net.createServer();
      try {
        await new Promise((resolve, reject) => {
          server.once("error", reject);
          server.listen(base + offset, "127.0.0.1", resolve);
        });
        servers.push(server);
      } catch {
        ok = false;
        server.close();
        break;
      }
    }
    await Promise.all(
      servers.map(
        (server) =>
          new Promise((resolve) => {
            server.close(() => resolve());
          }),
      ),
    );
    if (ok) return base;
  }
  throw new Error("无法分配连续本地端口");
}

async function choosePorts() {
  const relayStart = await reservePortBlock(4);
  const relayEnd = relayStart + 3;
  const ports = {};
  for (const name of [
    "control",
    "web",
    "config",
    "status",
    "clientRpc",
    "serverRpc",
    "node",
    "serverRpc2",
    "node2",
  ]) {
    let port = await reservePort();
    while (port >= relayStart && port <= relayEnd) port = await reservePort();
    ports[name] = port;
  }
  return { ...ports, relayStart, relayEnd };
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
  });
  fs.closeSync(stdout);
  fs.closeSync(stderr);
  child.once("error", () => {});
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
  for (const entry of [...children].reverse()) {
    await stopProcess(entry);
  }
}

process.once("SIGINT", async () => {
  await cleanup();
  process.exit(130);
});
process.once("SIGTERM", async () => {
  await cleanup();
  process.exit(143);
});

async function waitPort(port, label, timeoutMs = 20_000) {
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

async function waitFor(label, condition, timeoutMs = 30_000, intervalMs = 200) {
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
    signal: AbortSignal.timeout(options.timeoutMs ?? 15_000),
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

function assertNoLeak(value, forbidden, label) {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  for (const needle of forbidden) {
    assert.equal(text.includes(needle), false, `${label}不得包含禁止字段或值`);
  }
}

function usageBytes(roomKey) {
  return Number(
    queryOne(
      "SELECT COALESCE(SUM(used_bytes), 0) AS used FROM bintier_relay_usage WHERE room_key = ?1",
      [roomKey],
    )?.used ?? 0,
  );
}

function metricValue(text, name, labels = "") {
  const prefix = `${name}${labels}`;
  const line = text
    .split(/\r?\n/)
    .find((item) => item.startsWith(prefix));
  return line ? Number(line.slice(prefix.length).trim()) : 0;
}

async function main() {
  const ports = await choosePorts();
  const apiBase = `http://127.0.0.1:${ports.control}`;
  const webBase = `http://127.0.0.1:${ports.web}`;
  const statusBase = `http://127.0.0.1:${ports.status}`;
  const internalToken = `e2e_${crypto.randomBytes(24).toString("hex")}`;
  const statusToken = `status_${crypto.randomBytes(24).toString("hex")}`;
  const password = `E2e-${crypto.randomBytes(18).toString("base64url")}`;
  const suffix = crypto.randomBytes(4).toString("hex");
  const adminUsername = `relay_admin_${suffix}`;
  const ownerUsername = `relay_owner_${suffix}`;
  const adminMachine = crypto.randomUUID();
  const ownerMachine = crypto.randomUUID();
  const nodeEndpoint = `tcp://127.0.0.1:${ports.node}`;
  const node2Endpoint = `tcp://127.0.0.1:${ports.node2}`;
  const passes = [];

  const mark = (name) => {
    passes.push(name);
    console.log(`PASS ${name}`);
  };
  const api = (method, endpoint, options = {}) => httpJson(apiBase, method, endpoint, options);
  const apiOk = async (method, endpoint, options = {}) => {
    const response = await api(method, endpoint, options);
    const reason = response.data?.error ? `：${response.data.error}` : "";
    assert.ok(
      response.status >= 200 && response.status < 300,
      `${method} ${endpoint} 返回 ${response.status}${reason}`,
    );
    return response;
  };
  const statusGet = (endpoint, token) =>
    httpJson(statusBase, "GET", endpoint, token ? { token } : {});
  const metrics = async () => {
    const response = await statusGet("/metrics", statusToken);
    assert.equal(response.status, 200, "读取网关指标失败");
    return response.text;
  };
  const sessionExists = async (userId) => {
    const response = await httpJson(webBase, "GET", "/api/internal/sessions", {
      headers: { "X-Internal-Auth": internalToken },
    });
    assert.equal(response.status, 200, "读取官方会话失败");
    const sessions = Array.isArray(response.data) ? response.data : [];
    return sessions.some(
      (item) =>
        Number(item.user_id ?? item.userId) === Number(userId) &&
        String(item.machine_id ?? item.machineId ?? "").toLowerCase() ===
          ownerMachine.toLowerCase(),
    );
  };
  const compiledConfig = () =>
    query(
      "SELECT network_config FROM user_running_network_configs WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [ownerUserId, ownerMachine],
    )
      .map((row) => String(row.network_config ?? ""))
      .join("\n");

  let ownerUserId;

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

    const controlEnv = {
      BINTIER_LISTEN: `127.0.0.1:${ports.control}`,
      BINTIER_EASYTIER_WEB_URL: webBase,
      BINTIER_INTERNAL_TOKEN: internalToken,
      BINTIER_WEB_DB: dbPath,
      BINTIER_CONFIG_SERVER_URL: `udp://127.0.0.1:${ports.config}`,
      BINTIER_AUDIT_RETENTION_DAYS: "180",
      BINTIER_RELAY_ENABLED: "true",
      BINTIER_RELAY_TRAFFIC_LIMITS_ENABLED: "true",
      BINTIER_RELAY_BIND_HOST: "127.0.0.1",
      BINTIER_RELAY_PUBLIC_HOST: "127.0.0.1",
      BINTIER_RELAY_PORT_START: String(ports.relayStart),
      BINTIER_RELAY_PORT_END: String(ports.relayEnd),
    };
    startProcess("control-api", apiExe, [], runDir, controlEnv);
    await waitFor(
      "控制面健康检查",
      async () => (await fetch(`${apiBase}/api/health`)).ok,
      15_000,
    );

    startProcess("relay-gateway", gatewayExe, [], runDir, {
      BINTIER_RELAY_DB: dbPath,
      BINTIER_RELAY_RECONCILE_MS: "100",
      BINTIER_RELAY_STATUS_LISTEN: `127.0.0.1:${ports.status}`,
      BINTIER_RELAY_STATUS_TOKEN: statusToken,
      BINTIER_RELAY_CONNECT_TIMEOUT_MS: "1000",
      BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS: "1500",
    });
    await waitPort(ports.status, "relay-gateway");
    mark("真实 easytier-web、control-api 与受管中继网关启动");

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
      body: { username: ownerUsername, password, machine_id: ownerMachine },
    });
    ownerUserId = ownerRegister.data.user_id;
    const ownerToken = ownerRegister.data.token;
    const ownerCoreArgs = [
      "--config-server",
      `udp://127.0.0.1:${ports.config}/${ownerUsername}`,
      "--machine-id",
      ownerMachine,
      "--hostname",
      "e2e-relay-owner",
      "--no-tun",
      "--no-listener",
      "--rpc-portal",
      String(ports.clientRpc),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
    ];
    const ownerCoreDir = path.join(runDir, "core-owner");
    let ownerCore = startProcess("core-owner", coreExe, ownerCoreArgs, ownerCoreDir);
    await waitFor("真实 core 注册到官方配置服务", () => sessionExists(ownerUserId), 25_000);
    mark("账号、设备与真实 easytier-core 接入真实中心");

    const serverNodeArgs = (hostname, listener, rpcPort) => [
      "--network-name",
      `e2e-relay-server-${suffix}`,
      "--network-secret",
      `e2e-relay-server-secret-${crypto.randomBytes(16).toString("hex")}`,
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
      listener,
      "--rpc-portal",
      String(rpcPort),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--hostname",
      hostname,
      "--console-log-level",
      "info",
      "--machine-id",
      crypto.randomUUID(),
    ];
    const serverCore = startProcess(
      "core-server",
      coreExe,
      serverNodeArgs("e2e-relay-server", nodeEndpoint, ports.serverRpc),
      path.join(runDir, "core-server"),
    );
    await waitPort(ports.node, "真实 EasyTier 服务器节点");
    const serverCore2 = startProcess(
      "core-server-2",
      coreExe,
      serverNodeArgs("e2e-relay-server-2", node2Endpoint, ports.serverRpc2),
      path.join(runDir, "core-server-2"),
    );
    await waitPort(ports.node2, "第二台真实 EasyTier 服务器节点");
    await sleep(500);
    assert.ok(
      processAlive(serverCore.child.pid) && processAlive(serverCore2.child.pid),
      "真实 EasyTier 验收服务器节点提前退出",
    );

    const node = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "受管中继验收节点", endpoint: nodeEndpoint, enabled: true },
    });
    const nodeId = node.data.node.node_id;
    const node2 = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "受管中继验收节点二", endpoint: node2Endpoint, enabled: true },
    });
    const node2Id = node2.data.node.node_id;
    const group = await apiOk("POST", "/api/server-groups", {
      token: adminToken,
      body: {
        name: "受管中继验收组",
        description: "真实进程双节点验收",
        node_ids: [nodeId, node2Id],
      },
    });
    const groupId = group.data.group.group_id;
    assert.ok(
      node.text.includes(nodeEndpoint) && node2.text.includes(node2Endpoint),
      "管理员节点管理响应应回显接入端点",
    );
    assertNoLeak(
      group.text,
      [nodeEndpoint, node2Endpoint],
      "管理员服务器组响应",
    );
    assertNoLeak(
      node.text + node2.text,
      ["peer_urls", "network_secret", "machine_id"],
      "管理员节点响应不得返回房间秘密或设备标识",
    );

    const baseTier = {
      name: "受管中继验收等级",
      description: "真实网关计量与额度验收",
      max_owned_rooms: 5,
      max_room_members: 5,
      allow_all_server_groups: true,
      server_group_ids: [],
      upload_bps: 65_536,
      download_bps: 65_536,
      quota_bytes: 1_048_576,
      quota_period: "daily",
    };
    const tier = await apiOk("POST", "/api/user-tiers", {
      token: adminToken,
      body: baseTier,
    });
    const tierId = tier.data.tier.tier_id;
    await apiOk("PUT", `/api/users/${ownerUserId}/tier`, {
      token: adminToken,
      body: { tier_id: tierId, duration_seconds: null },
    });

    const createdRoom = await apiOk("POST", "/api/client/networks", {
      token: ownerToken,
      body: {
        machine_id: ownerMachine,
        display_name: "受管中继验收房间",
        server_group_id: groupId,
      },
    });
    const roomId = createdRoom.data.room.network_id;
    assertNoLeak(
      createdRoom.text,
      [nodeEndpoint, node2Endpoint, "peer_urls", "network_secret", "machine_id", ownerToken],
      "创建房间响应",
    );
    const roomKey = `${ownerUserId}:${roomId}`;
    await waitFor(
      "控制面生成受管策略与路由",
      () => {
        const policy = queryOne(
          "SELECT quota_bytes FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        );
        const routes = query(
          "SELECT bind_port, upstream_endpoint FROM bintier_relay_routes \
           WHERE user_id = ?1 AND network_id = ?2 ORDER BY bind_port",
          [ownerUserId, roomId],
        );
        return (
          policy?.quota_bytes === 1_048_576 &&
          routes.length === 2 &&
          routes.every(
            (item) =>
              Number(item.bind_port) >= ports.relayStart &&
              Number(item.bind_port) <= ports.relayEnd,
          )
        );
      },
      10_000,
    );
    const routes = query(
      "SELECT bind_port FROM bintier_relay_routes \
       WHERE user_id = ?1 AND network_id = ?2 ORDER BY bind_port",
      [ownerUserId, roomId],
    );
    assert.equal(routes.length, 2, "双节点服务器组必须生成两条网关路由");
    const route = routes[0];
    const mainRoutePorts = new Set(routes.map((item) => Number(item.bind_port)));
    const gatewayPeers = routes
      .map((item) => `tcp://127.0.0.1:${item.bind_port}`)
      .sort();
    const gatewayPeer = gatewayPeers[0];
    const gatewayPeer2 = gatewayPeers[1];
    const storedPeers = JSON.parse(
      queryOne(
        "SELECT peer_urls FROM networks WHERE user_id = ?1 AND id = ?2",
        [ownerUserId, roomId],
      ).peer_urls,
    );
    assert.deepEqual([...storedPeers].sort(), gatewayPeers);
    assert.equal(storedPeers.includes(nodeEndpoint), false);
    assert.equal(storedPeers.includes(node2Endpoint), false);
    await waitFor(
      "网关监听与策略就绪",
      async () => {
        const response = await statusGet("/readyz", statusToken);
        return (
          response.status === 200 &&
          response.data?.ready === true &&
          response.data?.desired_routes === 2 &&
          response.data?.active_listeners === 2
        );
      },
      10_000,
    );
    const ownerMember = queryOne(
      "SELECT id, override_config FROM network_members WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
      [ownerUserId, roomId, ownerMachine],
    );
    assert.ok(ownerMember, "创建房间后应存在房主成员记录");
    const ownerOverride = ownerMember.override_config
      ? JSON.parse(ownerMember.override_config)
      : {};
    ownerOverride.no_tun = true;
    ownerOverride.bind_device = false;
    execute("UPDATE network_members SET override_config = ?1 WHERE id = ?2", [
      JSON.stringify(ownerOverride),
      ownerMember.id,
    ]);

    const networkRow = queryOne(
      "SELECT network_name, network_secret FROM networks WHERE user_id = ?1 AND id = ?2",
      [ownerUserId, roomId],
    );
    assert.ok(networkRow?.network_name && networkRow?.network_secret);
    await waitFor(
      "官方中心编译受管入口配置",
      () => {
        const config = compiledConfig();
        return (
          config.includes(gatewayPeer) &&
          config.includes(gatewayPeer2) &&
          !config.includes(nodeEndpoint) &&
          !config.includes(node2Endpoint) &&
          config.includes('"no_tun":true') &&
          config.includes('"bind_device":false')
        );
      },
      25_000,
      400,
    );

    const beforeRestart = metricValue(
      await metrics(),
      "bintier_relay_connections_accepted_total",
    );
    await stopProcess(ownerCore);
    children.splice(children.indexOf(ownerCore), 1);
    ownerCore = startProcess("core-owner", coreExe, ownerCoreArgs, ownerCoreDir);
    await waitFor(
      "真实内核通过受管网关连接真实服务器节点",
      async () => {
        const text = await metrics();
        return (
          metricValue(text, "bintier_relay_connections_accepted_total") >=
            beforeRestart + 2 &&
          usageBytes(roomKey) > 0
        );
      },
      25_000,
      250,
    );
    mark("真实 EasyTier 内核流量经过受管网关并进入计量账本");

    const clientRooms = await apiOk(
      "GET",
      `/api/client/networks?machine_id=${encodeURIComponent(ownerMachine)}`,
      { token: ownerToken },
    );
    assertNoLeak(
      clientRooms.text,
      [
        nodeEndpoint,
        node2Endpoint,
        gatewayPeer,
        gatewayPeer2,
        String(networkRow.network_secret),
        "peer_urls",
        "machine_id",
      ],
      "客户端房间列表响应",
    );

    await stopProcess(ownerCore);
    children.splice(children.indexOf(ownerCore), 1);

    const orphanRoom = await apiOk("POST", "/api/client/networks", {
      token: ownerToken,
      body: {
        machine_id: ownerMachine,
        display_name: "受管中继中断清理验收",
        server_group_id: groupId,
      },
    });
    const orphanRoomId = orphanRoom.data.room.network_id;
    let orphanPort;
    await waitFor(
      "第二个受管房间的路由与监听就绪",
      async () => {
        const orphanRoutes = query(
          "SELECT bind_port FROM bintier_relay_routes \
           WHERE user_id = ?1 AND network_id = ?2 ORDER BY bind_port",
          [ownerUserId, orphanRoomId],
        );
        if (orphanRoutes.length !== 2) return false;
        const orphanPorts = orphanRoutes.map((item) => Number(item.bind_port));
        if (orphanPorts.some((port) => mainRoutePorts.has(port))) return false;
        orphanPort = orphanPorts[0];
        const response = await statusGet("/readyz", statusToken);
        return (
          response.status === 200 &&
          response.data?.ready === true &&
          response.data?.desired_routes === 4 &&
          response.data?.active_listeners === 4
        );
      },
      10_000,
      100,
    );
    const orphanClient = net.connect({ host: "127.0.0.1", port: orphanPort });
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        orphanClient.destroy();
        reject(new Error("无法连接第二个受管房间的网关监听"));
      }, 4000);
      orphanClient.once("connect", () => {
        clearTimeout(timer);
        resolve();
      });
      orphanClient.once("error", reject);
    });
    const orphanClosed = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        orphanClient.destroy();
        reject(new Error("官方房间消失后受管网关未关闭现有连接"));
      }, 5000);
      orphanClient.once("error", () => {});
      orphanClient.once("close", () => {
        clearTimeout(timer);
        resolve();
      });
    });

    const control = children.find((entry) => entry.name === "control-api");
    assert.ok(control, "未找到本次验收启动的控制面进程");
    await stopProcess(control);
    children.splice(children.indexOf(control), 1);
    execute("DELETE FROM networks WHERE user_id = ?1 AND id = ?2", [
      ownerUserId,
      orphanRoomId,
    ]);
    await orphanClosed;
    await waitFor(
      "网关独立停止已删除官方房间的监听",
      async () => {
        const response = await statusGet("/readyz", statusToken);
        return (
          response.status === 200 &&
          response.data?.ready === true &&
          response.data?.desired_routes === 2 &&
          response.data?.active_listeners === 2
        );
      },
      5000,
      100,
    );
    assert.equal(
      Number(
        queryOne(
          "SELECT COUNT(*) AS count FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, orphanRoomId],
        ).count,
      ),
      1,
      "控制面停机时策略应保持原样，以证明网关不依赖周期清理停止监听",
    );
    assert.equal(
      Number(
        queryOne(
          "SELECT COUNT(*) AS count FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, orphanRoomId],
        ).count,
      ),
      2,
      "控制面停机时路由应保持原样，以证明网关独立校验官方房间",
    );
    execute("DELETE FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2", [
      ownerUserId,
      orphanRoomId,
    ]);
    execute("DELETE FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2", [
      ownerUserId,
      orphanRoomId,
    ]);
    execute("DELETE FROM bintier_room_server_groups WHERE user_id = ?1 AND network_id = ?2", [
      ownerUserId,
      orphanRoomId,
    ]);
    execute(
      "DELETE FROM bintier_relay_member_overrides WHERE user_id = ?1 AND network_id = ?2",
      [ownerUserId, orphanRoomId],
    );
    execute("DELETE FROM network_members WHERE user_id = ?1 AND network_id = ?2", [
      ownerUserId,
      orphanRoomId,
    ]);
    startProcess("control-api", apiExe, [], runDir, controlEnv);
    await waitFor(
      "受管中继验收控制面恢复",
      async () => (await fetch(`${apiBase}/api/health`)).ok,
      15_000,
    );
    mark("官方房间消失后真实网关独立停止监听并关闭活动连接");

    execute("DELETE FROM bintier_relay_usage WHERE room_key = ?1", [roomKey]);
    await apiOk("PATCH", `/api/user-tiers/${tierId}`, {
      token: adminToken,
      body: { ...baseTier, quota_bytes: 64, quota_period: "daily" },
    });
    await waitFor(
      "策略配额刷新",
      () =>
        queryOne(
          "SELECT quota_bytes FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        )?.quota_bytes === 64,
      10_000,
    );
    await sleep(350);

    await new Promise((resolve, reject) => {
      const socket = net.connect({ host: "127.0.0.1", port: route.bind_port });
      const timer = setTimeout(() => {
        socket.destroy();
        reject(new Error("受管网关未在额度耗尽后关闭连接"));
      }, 4000);
      socket.once("connect", () => socket.write(Buffer.alloc(4096, 0x5a)));
      socket.once("close", () => {
        clearTimeout(timer);
        resolve();
      });
      socket.once("error", () => {});
    });
    assert.equal(usageBytes(roomKey), 64, "真实网关进程必须严格停在上限字节数");
    await waitFor(
      "额度命中指标",
      async () =>
        metricValue(await metrics(), "bintier_relay_connections_quota_blocked_total") >= 1,
      5000,
    );
    mark("真实网关进程在周期额度耗尽后关闭连接且不超发");

    await apiOk("PUT", `/api/users/${ownerUserId}/tier`, {
      token: adminToken,
      body: { tier_id: tierId, duration_seconds: 2 },
    });
    await waitFor(
      "限时等级到期退回默认等级",
      async () => {
        const detail = await api("GET", `/api/users/${ownerUserId}`, { token: adminToken });
        return detail.status === 200 && detail.data?.user?.tier?.tier_id === "normal";
      },
      25_000,
      400,
    );
    await waitFor(
      "等级到期后撤销受管策略、路由与覆盖配置",
      () => {
        const policy = queryOne(
          "SELECT COUNT(*) AS count FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        ).count;
        const routes = queryOne(
          "SELECT COUNT(*) AS count FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        ).count;
        const peers = JSON.parse(
          queryOne(
            "SELECT peer_urls FROM networks WHERE user_id = ?1 AND id = ?2",
            [ownerUserId, roomId],
          ).peer_urls,
        );
        return (
          policy === 0 &&
          routes === 0 &&
          peers.length === 2 &&
          [...peers].sort().join("|") === [nodeEndpoint, node2Endpoint].sort().join("|")
        );
      },
      25_000,
    );
    await waitFor(
      "网关撤销旧监听",
      async () => {
        for (const item of routes) {
          try {
            await new Promise((resolve, reject) => {
              const socket = net.connect({ host: "127.0.0.1", port: item.bind_port });
              socket.once("connect", () => {
                socket.destroy();
                reject(new Error("旧受管监听仍在接受连接"));
              });
              socket.once("error", resolve);
            });
          } catch {
            return false;
          }
        }
        return true;
      },
      8000,
    );
    mark("限时等级到期后自动恢复直连服务器组配置并撤销网关监听");

    console.log(`SUMMARY ${passes.length} stages passed; artifacts=${path.relative(repoRoot, runDir)}`);
  } finally {
    await cleanup();
  }
}

try {
  await main();
} catch (error) {
  console.error(`FAIL ${error.message}; artifacts=${path.relative(repoRoot, runDir)}`);
  process.exitCode = 1;
}
