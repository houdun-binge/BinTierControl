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
const runDir = path.join(runtimeRoot, `e2e-production-${stamp}-${crypto.randomBytes(3).toString("hex")}`);
const keepRunning = process.argv.includes("--keep");
const fixedPortsArg = process.argv.find((value) => value.startsWith("--ports="));

const vendorDir = path.join(
  repoRoot,
  "vendor",
  "easytier-2.7.1-win64",
  "easytier-windows-x86_64",
);
const webExe = path.join(vendorDir, "easytier-web.exe");
const coreExe = path.join(vendorDir, "easytier-core.exe");
const apiExe = path.join(repoRoot, "server", "control-api", "target-e2e", "debug", "control-api.exe");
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
  if (fixedPortsArg) {
    const values = fixedPortsArg
      .slice("--ports=".length)
      .split(",")
      .map((item) => Number(item));
    assert.equal(values.length, 7, "--ports 需要 control,web,config,rpc1,rpc2,node1,node2 七个端口");
    for (const value of values) {
      assert.ok(Number.isInteger(value) && value > 0 && value <= 65535, "端口值无效");
    }
    return {
      control: values[0],
      web: values[1],
      config: values[2],
      rpc1: values[3],
      rpc2: values[4],
      node1: values[5],
      node2: values[6],
    };
  }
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
    node1: values[5],
    node2: values[6],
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

function connectSse(base, token) {
  const abort = new AbortController();
  const events = [];
  let closed = false;
  let failure = null;
  const listeners = new Set();

  const notify = () => {
    for (const listener of listeners) listener();
  };

  const done = (async () => {
    try {
      const response = await fetch(`${base}/api/client/events`, {
        headers: { Authorization: `Bearer ${token}`, Accept: "text/event-stream" },
        signal: abort.signal,
      });
      if (!response.ok || !response.body) {
        throw new Error(`SSE 状态 ${response.status}`);
      }
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";
      while (true) {
        const { value, done: streamDone } = await reader.read();
        if (streamDone) break;
        buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
        while (buffer.includes("\n\n")) {
          const boundary = buffer.indexOf("\n\n");
          const frame = buffer.slice(0, boundary);
          buffer = buffer.slice(boundary + 2);
          const lines = frame.split("\n");
          let event = "message";
          const dataLines = [];
          for (const line of lines) {
            if (line.startsWith("event:")) event = line.slice(6).trim();
            if (line.startsWith("data:")) dataLines.push(line.slice(5).trim());
          }
          if (!lines.every((line) => line.startsWith(":") || !line)) {
            events.push({ event, data: dataLines.join("\n") });
            notify();
          }
        }
      }
    } catch (error) {
      if (error?.name !== "AbortError") failure = error;
    } finally {
      closed = true;
      notify();
    }
  })();

  async function waitUntil(predicate, timeoutMs, label) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (predicate()) return true;
      if (closed && failure) throw failure;
      await new Promise((resolve) => {
        const timer = setTimeout(resolve, Math.min(200, Math.max(1, deadline - Date.now())));
        listeners.add(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
    throw new Error(`${label} 超时`);
  }

  return {
    events,
    waitForEvent: (name, timeoutMs = 10000) =>
      waitUntil(() => events.some((item) => item.event === name), timeoutMs, `SSE ${name}`),
    waitClosed: (timeoutMs = 10000) => waitUntil(() => closed, timeoutMs, "SSE 关闭"),
    close: async () => {
      abort.abort();
      await done.catch(() => {});
    },
  };
}

async function fetchSseStatus(base, token) {
  const abort = new AbortController();
  try {
    const response = await fetch(`${base}/api/client/events`, {
      headers: { Authorization: `Bearer ${token}`, Accept: "text/event-stream" },
      signal: abort.signal,
    });
    await response.body?.cancel().catch(() => {});
    return response.status;
  } finally {
    abort.abort();
  }
}

async function main() {
  const ports = await choosePorts();
  let secondaryControlPort = await reservePort();
  while (Object.values(ports).includes(secondaryControlPort)) {
    secondaryControlPort = await reservePort();
  }
  const apiBase = `http://127.0.0.1:${ports.control}`;
  const api2Base = `http://127.0.0.1:${secondaryControlPort}`;
  const webBase = `http://127.0.0.1:${ports.web}`;
  const internalToken = `e2e_${crypto.randomBytes(24).toString("hex")}`;
  const password = `E2e-${crypto.randomBytes(18).toString("base64url")}`;
  const suffix = crypto.randomBytes(4).toString("hex");
  const adminUsername = `e2e_admin_${suffix}`;
  const user1Name = `e2e_owner_${suffix}`;
  const user2Name = `e2e_member_${suffix}`;
  const adminMachine = crypto.randomUUID();
  const machine1 = crypto.randomUUID();
  const machine2 = crypto.randomUUID();
  const node1Endpoint = `tcp://127.0.0.1:${ports.node1}`;
  const node2Endpoint = `udp://127.0.0.1:${ports.node2}`;
  let node3Port = await reservePort();
  while (Object.values(ports).includes(node3Port) || node3Port === secondaryControlPort) {
    node3Port = await reservePort();
  }
  const node3Endpoint = `tcp://127.0.0.1:${node3Port}`;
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
        String(item.machine_id ?? item.machineId ?? "").toLowerCase() === machineId.toLowerCase(),
    );
  const compiledConfig = (userId, machineId) =>
    query(
      "SELECT network_config FROM user_running_network_configs WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [userId, machineId],
    )
      .map((row) => String(row.network_config ?? ""))
      .join("\n");
  const revision = (userId, machineId) =>
    queryOne(
      "SELECT config_revision FROM managed_config_revisions WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [userId, machineId],
    )?.config_revision ?? null;
  const instanceIdFor = (userId, machineId) =>
    queryOne(
      "SELECT network_instance_id FROM user_running_network_configs WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [userId, machineId],
    )?.network_instance_id ?? null;
  const logContainsSince = (entryName, offsets, needles) => {
    for (const stream of ["out.log", "err.log"]) {
      const file = path.join(runDir, `${entryName}.${stream}`);
      if (!fs.existsSync(file)) continue;
      const buffer = fs.readFileSync(file);
      const start = Math.min(offsets[stream] ?? 0, buffer.length);
      const text = buffer.subarray(start).toString("utf8");
      if (needles.every((needle) => text.includes(needle))) return true;
    }
    return false;
  };
  const coreLoadedSince = (entryName, offsets, userId, machineId, endpoints) => {
    const instanceId = instanceIdFor(userId, machineId);
    if (!instanceId) return false;
    const instanceSeen =
      logContainsSince(entryName, offsets, [`[${instanceId}]`]) ||
      logContainsSince(entryName, offsets, [`instance_id=${instanceId}`]);
    if (!instanceSeen) return false;
    const wanted = Array.isArray(endpoints) ? endpoints : [endpoints];
    return logContainsSince(entryName, offsets, wanted);
  };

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

    const controlEnv = {
      BINTIER_EASYTIER_WEB_URL: webBase,
      BINTIER_INTERNAL_TOKEN: internalToken,
      BINTIER_WEB_DB: dbPath,
      BINTIER_CONFIG_SERVER_URL: `udp://127.0.0.1:${ports.config}`,
      BINTIER_AUDIT_RETENTION_DAYS: "180",
    };
    startProcess("control-api", apiExe, [], runDir, {
      ...controlEnv,
      BINTIER_LISTEN: `127.0.0.1:${ports.control}`,
    });
    startProcess("control-api-secondary", apiExe, [], runDir, {
      ...controlEnv,
      BINTIER_LISTEN: `127.0.0.1:${secondaryControlPort}`,
    });
    await waitFor(
      "双控制面健康检查",
      async () => {
        const [primary, secondary] = await Promise.all([
          fetch(`${apiBase}/api/health`, { signal: AbortSignal.timeout(2000) }),
          fetch(`${api2Base}/api/health`, { signal: AbortSignal.timeout(2000) }),
        ]);
        return primary.ok && secondary.ok;
      },
      15000,
    );
    mark("真实 easytier-web 与双 control-api 启动");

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
      body: { username: user1Name, password, machine_id: machine1 },
    });
    const ownerId = ownerRegister.data.user_id;
    let ownerToken = ownerRegister.data.token;
    const memberRegister = await apiOk("POST", "/api/register", {
      body: { username: user2Name, password, machine_id: machine2 },
    });
    const memberId = memberRegister.data.user_id;
    const memberToken = memberRegister.data.token;
    mark("真实账号注册、管理员提升与登录");

    const coreOwnerArgs = [
      "--config-server",
      `udp://127.0.0.1:${ports.config}/${user1Name}`,
      "--machine-id",
      machine1,
      "--hostname",
      "e2e-owner",
      "--no-tun",
      "--no-listener",
      "--rpc-portal",
      String(ports.rpc1),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
    ];
    const coreMemberArgs = [
      "--config-server",
      `udp://127.0.0.1:${ports.config}/${user2Name}`,
      "--machine-id",
      machine2,
      "--hostname",
      "e2e-member",
      "--no-tun",
      "--no-listener",
      "--rpc-portal",
      String(ports.rpc2),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
    ];
    const coreOwnerDir = path.join(runDir, "core-owner");
    const coreMemberDir = path.join(runDir, "core-member");
    let coreOwner = startProcess("core-owner", coreExe, coreOwnerArgs, coreOwnerDir);
    let coreMember = startProcess("core-member", coreExe, coreMemberArgs, coreMemberDir);
    await waitFor(
      "真实 core 注册到官方配置服务",
      async () => (await sessionExists(ownerId, machine1)) && (await sessionExists(memberId, machine2)),
      25000,
    );
    mark("两台真实 easytier-core 接入官方配置服务");

    const serverNodeArgs = (name, listener) => [
      "--network-name",
      `e2e-server-${name}-${suffix}`,
      "--network-secret",
      `e2e-server-secret-${crypto.randomBytes(16).toString("hex")}`,
      "--hostname",
      `e2e-server-${name}`,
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
      "0",
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
      "--machine-id",
      crypto.randomUUID(),
    ];
    const serverNode1 = startProcess(
      "core-server-1",
      coreExe,
      serverNodeArgs("one", node1Endpoint),
      path.join(runDir, "core-server-1"),
    );
    await waitPort(ports.node1, "真实验收服务器节点一");
    const serverNode2 = startProcess(
      "core-server-2",
      coreExe,
      serverNodeArgs("two", node2Endpoint),
      path.join(runDir, "core-server-2"),
    );
    const serverNode3 = startProcess(
      "core-server-3",
      coreExe,
      serverNodeArgs("three", node3Endpoint),
      path.join(runDir, "core-server-3"),
    );
    await waitPort(node3Port, "真实验收服务器节点三");
    await sleep(900);
    assert.ok(
      processAlive(serverNode1.child.pid) &&
        processAlive(serverNode2.child.pid) &&
        processAlive(serverNode3.child.pid),
      "真实 EasyTier 验收服务器节点提前退出",
    );

    const node1 = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "验收节点一", endpoint: node1Endpoint, enabled: true },
    });
    const node2 = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "验收节点二", endpoint: node2Endpoint, enabled: true },
    });
    const node3 = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "验收节点三", endpoint: node3Endpoint, enabled: true },
    });
    const node1Id = node1.data.node.node_id;
    const node2Id = node2.data.node.node_id;
    const node3Id = node3.data.node.node_id;
    const groupSouth = await apiOk("POST", "/api/server-groups", {
      token: adminToken,
      body: { name: "验收华南组", description: "真实链路验收", node_ids: [node1Id] },
    });
    const groupNorth = await apiOk("POST", "/api/server-groups", {
      token: adminToken,
      body: { name: "验收北区组", description: "等级范围验收", node_ids: [node3Id] },
    });
    const southId = groupSouth.data.group.group_id;
    const northId = groupNorth.data.group.group_id;
    assert.ok(
      node1.text.includes(node1Endpoint) &&
        node2.text.includes(node2Endpoint) &&
        node3.text.includes(node3Endpoint),
      "管理员节点管理响应应回显接入端点",
    );
    assertNoLeak(
      groupSouth.text + groupNorth.text,
      [node1Endpoint, node2Endpoint, node3Endpoint],
      "管理员服务器组响应",
    );
    assertNoLeak(
      node1.text + node2.text + node3.text,
      ["peer_urls", "network_secret", "machine_id"],
      "管理员节点响应不得返回房间秘密或设备标识",
    );

    const visibleGroups = await apiOk("GET", "/api/client/server-groups", {
      token: ownerToken,
    });
    assertNoLeak(
      visibleGroups.text,
      [node1Endpoint, node2Endpoint, node3Endpoint, "验收节点一", "peer_urls", "machine_id"],
      "客户端服务器组响应",
    );
    mark("管理台登记节点与服务器组，客户端只看到安全字段");

    const createdRoom = await apiOk("POST", "/api/client/networks", {
      token: ownerToken,
      body: {
        machine_id: machine1,
        display_name: "验收房间",
        server_group_id: southId,
      },
    });
    const roomId = createdRoom.data.room.network_id;
    assertNoLeak(
      createdRoom.text,
      [node1Endpoint, node2Endpoint, "peer_urls", "network_secret", "machine_id"],
      "创建房间响应",
    );

    const initialPeers = query(
      "SELECT peer_urls FROM networks WHERE user_id = ?1 AND id = ?2",
      [ownerId, roomId],
    )[0]?.peer_urls;
    assert.ok(String(initialPeers).includes(node1Endpoint));
    await waitFor(
      "真实中心发布房主房间的 managed config",
      () =>
        revision(ownerId, machine1) !== null &&
        compiledConfig(ownerId, machine1).includes(node1Endpoint),
      25000,
    );
    const ownerFirst = await restartProcess(
      "core-owner",
      coreOwner,
      coreExe,
      coreOwnerArgs,
      coreOwnerDir,
    );
    coreOwner = ownerFirst.entry;
    await waitFor(
      "房主真实内核载入房间实例",
      () => coreLoadedSince("core-owner", ownerFirst.offsets, ownerId, machine1, node1Endpoint),
      20000,
      500,
    );
    const firstRevision = revision(ownerId, machine1);
    mark("真实中心编译配置并由真实 core 载入房间实例");

    const updatedGroup = await apiOk("PUT", `/api/server-groups/${southId}/nodes`, {
      token: adminToken,
      body: { node_ids: [node1Id, node2Id] },
    });
    assert.ok(updatedGroup.data.refreshed_rooms >= 1);
    const bothPeers = query(
      "SELECT peer_urls FROM networks WHERE user_id = ?1 AND id = ?2",
      [ownerId, roomId],
    )[0]?.peer_urls;
    assert.ok(String(bothPeers).includes(node1Endpoint) && String(bothPeers).includes(node2Endpoint));
    await waitFor(
      "真实中心发布新增节点后的 managed config",
      () => {
        const text = compiledConfig(ownerId, machine1);
        const nextRevision = revision(ownerId, machine1);
        return (
          nextRevision !== null &&
          nextRevision !== firstRevision &&
          text.includes(node1Endpoint) &&
          text.includes(node2Endpoint)
        );
      },
      20000,
    );
    const ownerSecond = await restartProcess(
      "core-owner",
      coreOwner,
      coreExe,
      coreOwnerArgs,
      coreOwnerDir,
    );
    coreOwner = ownerSecond.entry;
    await waitFor(
      "真实内核重连后使用新增节点",
      () =>
        coreLoadedSince("core-owner", ownerSecond.offsets, ownerId, machine1, [
          node1Endpoint,
          node2Endpoint,
        ]),
      20000,
      500,
    );
    mark("服务器组新增成员后真实中心修订并下发全部节点");

    const secondRevision = revision(ownerId, machine1);
    await apiOk("PUT", `/api/server-groups/${southId}/nodes`, {
      token: adminToken,
      body: { node_ids: [node1Id] },
    });
    await waitFor(
      "真实中心发布移除节点后的 managed config",
      () => {
        const text = compiledConfig(ownerId, machine1);
        const nextRevision = revision(ownerId, machine1);
        return (
          nextRevision !== null &&
          nextRevision !== secondRevision &&
          text.includes(node1Endpoint) &&
          !text.includes(node2Endpoint)
        );
      },
      20000,
    );
    const ownerThird = await restartProcess(
      "core-owner",
      coreOwner,
      coreExe,
      coreOwnerArgs,
      coreOwnerDir,
    );
    coreOwner = ownerThird.entry;
    await waitFor(
      "真实内核重连后仅使用移除后的剩余节点",
      () => coreLoadedSince("core-owner", ownerThird.offsets, ownerId, machine1, node1Endpoint),
      20000,
      500,
    );
    await sleep(1000);
    assert.equal(
      logContainsSince("core-owner", ownerThird.offsets, [node2Endpoint]),
      false,
      "移除节点后的新配置不应再出现旧节点",
    );
    mark("服务器组移除成员后真实中心修订并移除旧节点");

    const inviteCreated = await apiOk("POST", `/api/client/networks/${roomId}/invites`, {
      token: ownerToken,
      body: { expires_hours: 1, max_uses: 1, requires_approval: false },
    });
    const inviteCode = inviteCreated.data.code;
    assert.ok(typeof inviteCode === "string" && inviteCode.length > 10);
    const inviteList = await apiOk("GET", `/api/client/networks/${roomId}/invites`, {
      token: ownerToken,
    });
    assertNoLeak(
      inviteList.text,
      [inviteCode, node1Endpoint, node2Endpoint, "peer_urls", "network_secret"],
      "邀请码列表响应",
    );
    const redeemed = await apiOk("POST", "/api/client/invites/redeem", {
      token: memberToken,
      body: { code: inviteCode, machine_id: machine2 },
    });
    assertNoLeak(
      redeemed.text,
      [node1Endpoint, node2Endpoint, "peer_urls", "network_secret", "machine_id"],
      "邀请兑换响应",
    );
    await waitFor(
      "受邀真实内核收到 managed config",
      () =>
        revision(memberId, machine2) !== null &&
        compiledConfig(memberId, machine2).includes(node1Endpoint),
      25000,
    );
    const memberFirst = await restartProcess(
      "core-member",
      coreMember,
      coreExe,
      coreMemberArgs,
      coreMemberDir,
    );
    coreMember = memberFirst.entry;
    await waitFor(
      "受邀真实内核载入房间实例",
      () => coreLoadedSince("core-member", memberFirst.offsets, memberId, machine2, node1Endpoint),
      20000,
      500,
    );
    mark("邀请码兑换、跨账号共享与真实 core 配置下发");

    const restrictedTier = await apiOk("POST", "/api/user-tiers", {
      token: adminToken,
      body: {
        name: "验收限时等级",
        description: "仅允许指定组且短时生效",
        max_owned_rooms: 1,
        max_room_members: 2,
        allow_all_server_groups: false,
        server_group_ids: [southId],
      },
    });
    const tierId = restrictedTier.data.tier.tier_id;
    const crossInstanceEvents = connectSse(api2Base, memberToken);
    await crossInstanceEvents.waitForEvent("ready", 10000);
    await apiOk("PUT", `/api/users/${memberId}/tier`, {
      token: adminToken,
      body: { tier_id: tierId, duration_seconds: 3 },
    });
    await crossInstanceEvents.waitForEvent("rooms", 10000);
    await crossInstanceEvents.close();
    const filteredGroups = await apiOk("GET", "/api/client/server-groups", {
      token: memberToken,
    });
    assert.deepEqual(
      filteredGroups.data.groups.map((group) => group.group_id),
      [southId],
    );
    await waitFor(
      "限时等级到期即时恢复普通等级",
      async () => {
        const response = await api("GET", "/api/client/server-groups", {
          token: memberToken,
        });
        const ids = (response.data?.groups ?? []).map((group) => group.group_id);
        return response.status === 200 && ids.includes(southId) && ids.includes(northId);
      },
      12000,
    );
    const memberDetail = await apiOk("GET", `/api/users/${memberId}`, {
      token: adminToken,
    });
    assert.equal(memberDetail.data.user.tier.tier_id, "normal");
    mark("主实例变更事件经共享通道推送至备实例 SSE");
    mark("限时等级限制可用服务器组并在到期后恢复默认等级");

    const quotaConnections = [];
    for (let index = 0; index < 4; index += 1) {
      quotaConnections.push(connectSse(apiBase, ownerToken));
      quotaConnections.push(connectSse(api2Base, ownerToken));
    }
    for (const connection of quotaConnections) {
      await connection.waitForEvent("ready", 10000);
    }
    const quotaDb = openDb();
    try {
      const rows = quotaDb
        .prepare("SELECT COUNT(*) AS count FROM bintier_control_sse_leases WHERE user_id = ?")
        .get(ownerId);
      assert.equal(Number(rows.count), 8, "两个实例应合计占用 8 个 SSE 名额");
    } finally {
      quotaDb.close();
    }
    assert.equal(
      await fetchSseStatus(apiBase, ownerToken),
      429,
      "跨实例第 9 条 SSE 在主实例必须被拒绝",
    );
    assert.equal(
      await fetchSseStatus(api2Base, ownerToken),
      429,
      "跨实例第 9 条 SSE 在备实例必须被拒绝",
    );
    await Promise.all(quotaConnections.map((connection) => connection.close()));
    const releasedAt = Date.now();
    await waitFor(
      "关闭连接后跨实例 SSE 名额归零",
      async () => {
        const db = openDb();
        try {
          const row = db
            .prepare("SELECT COUNT(*) AS count FROM bintier_control_sse_leases WHERE user_id = ?")
            .get(ownerId);
          return Number(row.count) === 0;
        } finally {
          db.close();
        }
      },
      25000,
      250,
    );
    mark(`跨实例 SSE 名额上限为 8，关闭释放耗时 ${Date.now() - releasedAt}ms`);

    const ownerDetail = await apiOk("GET", `/api/users/${ownerId}`, {
      token: adminToken,
    });
    const ownerSession = ownerDetail.data.sessions.items.find((item) => !item.current) ??
      ownerDetail.data.sessions.items[0];
    assert.ok(ownerSession?.id);
    const events = connectSse(apiBase, ownerToken);
    await events.waitForEvent("ready", 10000);
    const secondaryEvents = connectSse(api2Base, ownerToken);
    await secondaryEvents.waitForEvent("ready", 10000);
    const kicked = await apiOk(
      "DELETE",
      `/api/users/${ownerId}/sessions/${ownerSession.id}`,
      { token: adminToken },
    );
    assert.ok(kicked.data.forced_offline >= 1);
    assert.ok(kicked.data.disconnected >= 1);
    await events.waitForEvent("session", 10000);
    await events.waitClosed(10000);
    await secondaryEvents.waitForEvent("session", 10000);
    await secondaryEvents.waitClosed(10000);
    await waitFor(
      "下线后官方配置会话消失",
      async () => !(await sessionExists(ownerId, machine1)),
      12000,
    );
    await sleep(10000);
    assert.equal(await sessionExists(ownerId, machine1), false);
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM blocked_devices WHERE user_id = ?1 AND lower(machine_id) = lower(?2)",
        [ownerId, machine1],
      )[0].count,
      1,
    );
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM bintier_forced_offline WHERE user_id = ?1 AND lower(machine_id) = lower(?2)",
        [ownerId, machine1],
      )[0].count,
      1,
    );
    const relogin = await apiOk("POST", "/api/session", {
      body: { username: user1Name, password, machine_id: machine1 },
    });
    ownerToken = relogin.data.token;
    await waitFor(
      "重新登录后官方配置会话恢复",
      () => sessionExists(ownerId, machine1),
      20000,
    );
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM bintier_forced_offline WHERE user_id = ?1 AND lower(machine_id) = lower(?2)",
        [ownerId, machine1],
      )[0].count,
      0,
    );
    assert.equal(
      query(
        "SELECT COUNT(*) AS count FROM blocked_devices WHERE user_id = ?1 AND lower(machine_id) = lower(?2)",
        [ownerId, machine1],
      )[0].count,
      0,
    );
    mark("SSE 即时关闭、强制下线阻止自动重连、重新登录后恢复");

    const disableEvents = connectSse(apiBase, ownerToken);
    await disableEvents.waitForEvent("ready", 10000);
    const disabled = await apiOk("POST", `/api/users/${ownerId}/disable`, {
      token: adminToken,
    });
    assert.ok(disabled.data.forced_offline >= 1);
    await disableEvents.waitForEvent("session", 10000);
    await disableEvents.waitClosed(10000);
    await waitFor(
      "禁用后官方配置会话消失",
      async () => !(await sessionExists(ownerId, machine1)),
      12000,
    );
    await sleep(8000);
    assert.equal(await sessionExists(ownerId, machine1), false);
    const denied = await api("POST", "/api/session", {
      body: { username: user1Name, password, machine_id: machine1 },
    });
    assert.equal(denied.status, 403);
    const enabled = await apiOk("POST", `/api/users/${ownerId}/enable`, {
      token: adminToken,
    });
    assert.ok(enabled.data.released_forced_offline >= 1);
    await waitFor(
      "重新启用后官方配置会话恢复",
      () => sessionExists(ownerId, machine1),
      20000,
    );
    await apiOk("POST", "/api/session", {
      body: { username: user1Name, password, machine_id: machine1 },
    });
    mark("禁用拒绝登录与自动重连，重新启用后恢复");

    handles = {
      run_dir: runDir,
      api_base: apiBase,
      api2_base: api2Base,
      web_base: webBase,
      internal_token: internalToken,
      ports,
      admin_username: adminUsername,
      owner_username: user1Name,
      member_username: user2Name,
      password,
      owner_machine_id: machine1,
      member_machine_id: machine2,
      room_id: roomId,
      pids: children.map((entry) => ({
        name: entry.name,
        pid: entry.child.pid,
      })),
    };
    fs.writeFileSync(path.join(runDir, "handles.json"), `${JSON.stringify(handles, null, 2)}\n`);
    console.log(`SUMMARY ${passes.length} phases passed; artifacts=${path.relative(repoRoot, runDir)}`);
  } finally {
    const retainedHandles = handles ?? {
      run_dir: runDir,
      api_base: apiBase,
      api2_base: api2Base,
      web_base: webBase,
      internal_token: internalToken,
      ports,
      admin_username: adminUsername,
      owner_username: user1Name,
      member_username: user2Name,
      password,
      owner_machine_id: machine1,
      member_machine_id: machine2,
      pids: children.map((entry) => ({
        name: entry.name,
        pid: entry.child.pid,
      })),
    };
    fs.writeFileSync(
      path.join(runDir, "handles.json"),
      `${JSON.stringify(retainedHandles, null, 2)}\n`,
    );
    if (!keepRunning) {
      await cleanup();
    }
  }
}

try {
  await main();
} catch (error) {
  console.error(`FAIL ${error.message}; artifacts=${path.relative(repoRoot, runDir)}`);
  process.exitCode = 1;
}
