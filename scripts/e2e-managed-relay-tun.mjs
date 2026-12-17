import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

if (process.env.BINTIER_E2E_CONSOLE_LOG) {
  const sink = (args) => {
    const line = args
      .map((value) => (typeof value === "string" ? value : String(value)))
      .join(" ");
    fs.appendFileSync(process.env.BINTIER_E2E_CONSOLE_LOG, `${line}\n`, "utf8");
  };
  console.log = (...args) => sink(args);
  console.error = (...args) => sink(args);
}

const scriptPath = fileURLToPath(import.meta.url);
const scriptDir = path.dirname(scriptPath);
const repoRoot = path.resolve(scriptDir, "..");
const runtimeRoot = path.join(repoRoot, ".runtime");
const stamp = new Date().toISOString().replace(/[-:.TZ]/g, "");

function isElevated() {
  if (process.platform !== "win32") return false;
  const result = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-Command",
      "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)",
    ],
    { encoding: "utf8", windowsHide: true },
  );
  return result.status === 0 && result.stdout.trim().toLowerCase() === "true";
}

if (!process.env.BINTIER_E2E_RUN_DIR) {
  if (process.platform !== "win32") {
    throw new Error("真实 TUN 验收只支持 Windows");
  }
  if (!isElevated()) {
    const runDir = path.join(
      runtimeRoot,
      `e2e-managed-relay-tun-${stamp}-${crypto.randomBytes(3).toString("hex")}`,
    );
    fs.mkdirSync(runDir, { recursive: true });
    const outputLog = path.join(runDir, "elevated-console.log");
    fs.writeFileSync(outputLog, "", "utf8");
    const quote = (value) => value.replaceAll("'", "''");
    const childCommand = [
      `$env:BINTIER_E2E_RUN_DIR='${quote(runDir)}'`,
      `$env:BINTIER_E2E_CONSOLE_LOG='${quote(outputLog)}'`,
      `Set-Location -LiteralPath '${quote(repoRoot)}'`,
      `& '${quote(process.execPath)}' '${quote(scriptPath)}' *> $null`,
      "exit $LASTEXITCODE",
    ].join("; ");
    const encoded = Buffer.from(childCommand, "utf16le").toString("base64");
    const launcher = [
      '$ErrorActionPreference="Stop"',
      `$p=Start-Process -FilePath "powershell.exe" -ArgumentList @("-NoProfile","-EncodedCommand","${encoded}") -Verb RunAs -WindowStyle Hidden -Wait -PassThru`,
      "exit $p.ExitCode",
    ].join("; ");
    const launched = spawnSync("powershell.exe", ["-NoProfile", "-Command", launcher], {
      encoding: "utf8",
      windowsHide: true,
    });
    if (fs.existsSync(outputLog)) {
      const text = fs.readFileSync(outputLog, "utf8");
      if (text.trim()) {
        process.stdout.write(text);
        process.exit(launched.status ?? 1);
      }
    }
    if (launched.status !== 0) {
      console.error("FAIL 无法以管理员权限运行真实 TUN 验收：提权启动失败");
      process.exit(launched.status || 1);
    }
    process.exit(0);
  }
}

const runDir =
  process.env.BINTIER_E2E_RUN_DIR ??
  path.join(runtimeRoot, `e2e-managed-relay-tun-${stamp}-${crypto.randomBytes(3).toString("hex")}`);
const vendorDir = path.join(
  repoRoot,
  "vendor",
  "easytier-2.7.1-win64",
  "easytier-windows-x86_64",
);
const webExe = path.join(vendorDir, "easytier-web.exe");
const coreExe = path.join(vendorDir, "easytier-core.exe");
const cliExe = path.join(vendorDir, "easytier-cli.exe");
const apiExe = path.join(repoRoot, "server", "control-api", "target-e2e", "debug", "control-api.exe");
const gatewayCandidates = [
  process.env.BINTIER_RELAY_GATEWAY_EXE,
  path.join(repoRoot, "server", "relay-gateway", "target-e2e", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target-alt", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target", "debug", "bintier-relay-gateway.exe"),
].filter(Boolean);
const gatewayExe = gatewayCandidates.find((candidate) => fs.existsSync(candidate));
const dbPath = path.join(runDir, "et.db");
const targetIp = "198.51.100.1";
const proxyMapping = `127.0.0.1/32->${targetIp}/32`;
const payloadBytes = 512 * 1024;
const rateBytesPerSecond = 64 * 1024;
const quotaBytes = 256 * 1024;

for (const required of [webExe, coreExe, cliExe, apiExe]) {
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
  for (let attempt = 0; attempt < 100; attempt += 1) {
    const base = 42_000 + Math.floor(Math.random() * 14_000);
    const servers = [];
    let available = true;
    for (let offset = 0; offset < size; offset += 1) {
      const server = net.createServer();
      try {
        await new Promise((resolve, reject) => {
          server.once("error", reject);
          server.listen(base + offset, "127.0.0.1", resolve);
        });
        servers.push(server);
      } catch {
        available = false;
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
    if (available) return base;
  }
  throw new Error("无法分配连续本地中继端口");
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
    "ownerRpc",
    "guestRpc",
    "serverRpc",
    "serverRpc2",
    "node",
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
  if (!entry) return;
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
  for (let attempt = 0; attempt < 30 && processAlive(child.pid); attempt += 1) {
    await sleep(100);
  }
}

async function cleanup() {
  for (const entry of [...children].reverse()) {
    await stopProcess(entry);
  }
  children.length = 0;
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
  let response;
  try {
    response = await fetch(`${base}${endpoint}`, {
      method,
      headers,
      body: options.body === undefined ? undefined : JSON.stringify(options.body),
      signal: AbortSignal.timeout(options.timeoutMs ?? 15_000),
    });
  } catch {
    throw new Error("本地验收服务请求失败");
  }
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

function runPowerShell(command, timeout = 10_000) {
  const result = spawnSync("powershell.exe", ["-NoProfile", "-Command", command], {
    encoding: "utf8",
    timeout,
    windowsHide: true,
  });
  if (result.status !== 0) {
    throw new Error("系统网络状态查询失败");
  }
  return result.stdout.trim();
}

function adapterSnapshot() {
  const raw = runPowerShell(
    "$items=@(Get-NetAdapter -ErrorAction SilentlyContinue | Select-Object Name,InterfaceDescription,InterfaceIndex,InterfaceGuid,Status); if($items.Count -eq 0){'[]'}else{@($items)|ConvertTo-Json -Compress}",
  );
  const parsed = JSON.parse(raw);
  return Array.isArray(parsed) ? parsed : [parsed];
}

function findRoute(ipAddress) {
  const raw = runPowerShell(
    `$r=Find-NetRoute -RemoteIPAddress '${ipAddress}' -ErrorAction Stop | Select-Object -First 1; @{InterfaceIndex=[int]$r.InterfaceIndex; DestinationPrefix=[string]$r.DestinationPrefix; NextHop=[string]$r.NextHop} | ConvertTo-Json -Compress`,
  );
  return JSON.parse(raw);
}

function coreCliJson(rpcPort, command) {
  const result = spawnSync(
    cliExe,
    ["-p", `127.0.0.1:${rpcPort}`, "-o", "json", command],
    { encoding: "utf8", timeout: 6000, windowsHide: true },
  );
  if (result.status !== 0) throw new Error("真实内核控制查询暂不可用");
  try {
    return JSON.parse(result.stdout);
  } catch {
    throw new Error("真实内核控制查询返回无法解析");
  }
}

function peerHostnames(rpcPort) {
  const peers = coreCliJson(rpcPort, "peer");
  if (!Array.isArray(peers)) throw new Error("真实内核 peer 查询格式异常");
  return peers.map((peer) => String(peer.hostname ?? ""));
}

function peerIds(rpcPort) {
  const peers = coreCliJson(rpcPort, "peer");
  if (!Array.isArray(peers)) throw new Error("真实内核 peer 查询格式异常");
  return peers.map((peer) => String(peer.id ?? ""));
}

function logOffsets() {
  const offsets = {};
  for (const stream of ["out", "err"]) {
    const file = path.join(runDir, `core-guest.${stream}.log`);
    offsets[stream] = fs.existsSync(file) ? fs.statSync(file).size : 0;
  }
  return offsets;
}

function logContainsSince(entryName, offsets, needle) {
  for (const stream of ["out", "err"]) {
    const file = path.join(runDir, `${entryName}.${stream}.log`);
    if (!fs.existsSync(file)) continue;
    const buffer = fs.readFileSync(file);
    const start = Math.min(offsets[stream] ?? 0, buffer.length);
    if (buffer.subarray(start).toString("utf8").includes(needle)) return true;
  }
  return false;
}

function resetProcess(name, previous, executable, args, cwd = runDir, env = {}) {
  return (async () => {
    await stopProcess(previous);
    const index = children.indexOf(previous);
    if (index >= 0) children.splice(index, 1);
    return startProcess(name, executable, args, cwd, env);
  })();
}

function makePayload(size) {
  const data = Buffer.allocUnsafe(size);
  for (let index = 0; index < size; index += 1) {
    data[index] = (index * 31 + (index >>> 8) * 17 + 7) & 0xff;
  }
  return data;
}

const deviceRef = (machineId) =>
  `dev_${crypto
    .createHash("sha256")
    .update(`bintier-admin:dev:${machineId}`)
    .digest("hex")
    .slice(0, 24)}`;

function downloadHttp(port, size, timeoutMs = 45_000) {
  return new Promise((resolve) => {
    const startedAt = Date.now();
    let settled = false;
    let received = 0;
    const chunks = [];
    const samples = [];
    let response = null;

    const finish = (error) => {
      if (settled) return;
      settled = true;
      const data = Buffer.concat(chunks);
      resolve({
        ok: !error && received === size,
        error: error ? String(error.code ?? error.message ?? error) : null,
        bytes: received,
        elapsedMs: Date.now() - startedAt,
        sha256: crypto.createHash("sha256").update(data).digest("hex"),
        samples,
      });
    };

    const request = http.get(
      {
        host: targetIp,
        port,
        path: `/download?size=${size}`,
        agent: false,
        timeout: timeoutMs,
      },
      (incoming) => {
        response = incoming;
        response.on("data", (chunk) => {
          const now = Date.now();
          if (samples.length === 0) samples.push({ bytes: 0, at: startedAt });
          received += chunk.length;
          chunks.push(chunk);
          samples.push({ bytes: received, at: now });
        });
        response.once("aborted", () => finish(new Error("response aborted")));
        response.once("error", (error) => finish(error));
        response.once("end", () => {
          if (response.complete && received === size) finish(null);
          else finish(new Error("incomplete response"));
        });
      },
    );
    request.once("timeout", () => request.destroy(new Error("timeout")));
    request.once("error", (error) => finish(error));
  });
}

function uploadHttp(port, payload, timeoutMs = 45_000) {
  return new Promise((resolve) => {
    const startedAt = Date.now();
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      resolve({
        elapsedMs: Date.now() - startedAt,
        ...result,
      });
    };
    const request = http.request(
      {
        host: targetIp,
        port,
        path: "/upload",
        method: "POST",
        agent: false,
        timeout: timeoutMs,
        headers: {
          "content-type": "application/octet-stream",
          "content-length": String(payload.length),
        },
      },
      (response) => {
        const chunks = [];
        response.on("data", (chunk) => chunks.push(chunk));
        response.once("error", (error) => finish({ ok: false, error: String(error.code ?? error.message) }));
        response.once("end", () => {
          try {
            const body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
            finish({
              ok: response.statusCode === 200 && body.received === payload.length,
              status: response.statusCode,
              body,
              error: null,
            });
          } catch {
            finish({ ok: false, status: response.statusCode, error: "invalid response" });
          }
        });
      },
    );
    request.once("timeout", () => request.destroy(new Error("timeout")));
    request.once("error", (error) => finish({ ok: false, error: String(error.code ?? error.message) }));
    request.end(payload);
  });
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
  const adminUsername = `tun_admin_${suffix}`;
  const ownerUsername = `tun_owner_${suffix}`;
  const guestUsername = `tun_guest_${suffix}`;
  const adminMachine = crypto.randomUUID();
  const ownerMachine = crypto.randomUUID();
  const guestMachine = crypto.randomUUID();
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
  const statusGet = (endpoint, token) => httpJson(statusBase, "GET", endpoint, token ? { token } : {});
  const metrics = async () => {
    const response = await statusGet("/metrics", statusToken);
    assert.equal(response.status, 200, "读取网关指标失败");
    return response.text;
  };
  const sessionExists = async (userId, machineId) => {
    const response = await httpJson(webBase, "GET", "/api/internal/sessions", {
      headers: { "X-Internal-Auth": internalToken },
    });
    assert.equal(response.status, 200, "读取官方会话失败");
    const sessions = Array.isArray(response.data) ? response.data : [];
    return sessions.some(
      (item) =>
        Number(item.user_id ?? item.userId) === Number(userId) &&
        String(item.machine_id ?? item.machineId ?? "").toLowerCase() === machineId.toLowerCase(),
    );
  };
  const compiledConfig = (userId, machineId) =>
    query(
      "SELECT network_config FROM user_running_network_configs WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [userId, machineId],
    )
      .map((row) => String(row.network_config ?? ""))
      .join("\n");
  const compiledConfigObject = (userId, machineId) => {
    const raw = compiledConfig(userId, machineId);
    if (!raw) return null;
    return JSON.parse(raw);
  };

  let ownerCore;
  let guestCore;
  let serverCore;
  let serverCore2;
  let server;
  let createdAdapterGuid = null;
  let baselineAdapters = [];
  let ownerUserId;
  let guestUserId;
  let roomId;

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
      BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS: "3000",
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
    const guestRegister = await apiOk("POST", "/api/register", {
      body: { username: guestUsername, password, machine_id: guestMachine },
    });
    guestUserId = guestRegister.data.user_id;
    const guestToken = guestRegister.data.token;

    const ownerCoreArgs = [
      "--config-server",
      `udp://127.0.0.1:${ports.config}/${ownerUsername}`,
      "--machine-id",
      ownerMachine,
      "--hostname",
      "e2e-tun-proxy",
      "--no-listener",
      "--rpc-portal",
      String(ports.ownerRpc),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
    ];
    const guestInitialArgs = [
      "--config-server",
      `udp://127.0.0.1:${ports.config}/${guestUsername}`,
      "--machine-id",
      guestMachine,
      "--hostname",
      "e2e-tun-guest",
      "--no-listener",
      "--no-tun",
      "--rpc-portal",
      String(ports.guestRpc),
      "--rpc-portal-whitelist",
      "127.0.0.1/32",
      "--console-log-level",
      "info",
    ];
    const guestArgs = guestInitialArgs.filter((value) => value !== "--no-tun");
    const ownerCoreDir = path.join(runDir, "core-owner");
    const guestCoreDir = path.join(runDir, "core-guest");
    ownerCore = startProcess("core-owner", coreExe, ownerCoreArgs, ownerCoreDir);
    guestCore = startProcess("core-guest", coreExe, guestInitialArgs, guestCoreDir);
    await waitFor(
      "房主内核接入真实中心",
      () => sessionExists(ownerUserId, ownerMachine),
      25_000,
    );
    await waitFor(
      "受邀账号内核接入真实中心",
      () => sessionExists(guestUserId, guestMachine),
      25_000,
    );
    await waitFor(
      "房主与受邀设备生成配置修订",
      () =>
        query(
          "SELECT COUNT(*) AS count FROM managed_config_revisions \
           WHERE (user_id = ?1 AND lower(device_id) = lower(?2)) \
              OR (user_id = ?3 AND lower(device_id) = lower(?4))",
          [ownerUserId, ownerMachine, guestUserId, guestMachine],
        )[0].count === 2,
      40_000,
    );
    mark("房主、管理员与独立受邀设备内核接入真实中心");

    const serverNodeArgs = (hostname, listener, rpcPort) => [
      "--network-name",
      `e2e-tun-server-${suffix}`,
      "--network-secret",
      `e2e-tun-server-secret-${crypto.randomBytes(16).toString("hex")}`,
      "--secure-mode",
      "false",
      "--no-tun",
      "true",
      "--bind-device",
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
    serverCore = startProcess(
      "core-server",
      coreExe,
      serverNodeArgs("e2e-tun-server-1", nodeEndpoint, ports.serverRpc),
      path.join(runDir, "core-server"),
    );
    await waitPort(ports.node, "第一台真实 EasyTier 服务器节点");
    serverCore2 = startProcess(
      "core-server-2",
      coreExe,
      serverNodeArgs("e2e-tun-server-2", node2Endpoint, ports.serverRpc2),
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
      body: { name: "真实 TUN 验收节点一", endpoint: nodeEndpoint, enabled: true },
    });
    const node2 = await apiOk("POST", "/api/server-nodes", {
      token: adminToken,
      body: { name: "真实 TUN 验收节点二", endpoint: node2Endpoint, enabled: true },
    });
    const nodeId = node.data.node.node_id;
    const node2Id = node2.data.node.node_id;
    const group = await apiOk("POST", "/api/server-groups", {
      token: adminToken,
      body: {
        name: "真实 TUN 验收服务器组",
        description: "真实双节点与受管数据面吞吐验收",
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
      name: "真实 TUN 验收等级",
      description: "真实 TUN 速率、额度与双节点验收",
      max_owned_rooms: 5,
      max_room_members: 5,
      allow_all_server_groups: true,
      server_group_ids: [],
      upload_bps: 16 * 1024 * 1024,
      download_bps: 16 * 1024 * 1024,
      quota_bytes: 128 * 1024 * 1024,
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
        display_name: "真实 TUN 双节点验收房间",
        server_group_id: groupId,
      },
    });
    roomId = createdRoom.data.room.network_id;
    assertNoLeak(
      createdRoom.text,
      [nodeEndpoint, node2Endpoint, "peer_urls", "network_secret", "machine_id", ownerToken],
      "创建房间响应",
    );
    const roomKey = `${ownerUserId}:${roomId}`;
    await waitFor(
      "控制面生成受管策略与两条路由",
      () => {
        const policy = queryOne(
          "SELECT quota_bytes FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        );
        const routes = query(
          "SELECT bind_port FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2",
          [ownerUserId, roomId],
        );
        return policy?.quota_bytes === baseTier.quota_bytes && routes.length === 2;
      },
      10_000,
    );
    const routes = query(
      "SELECT bind_port FROM bintier_relay_routes WHERE user_id = ?1 AND network_id = ?2 ORDER BY bind_port",
      [ownerUserId, roomId],
    );
    const gatewayPeers = routes.map((item) => `tcp://127.0.0.1:${item.bind_port}`).sort();
    await waitFor(
      "网关双路由监听就绪",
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

    await waitFor(
      "房主生成受管配置与真实成员记录",
      () => {
        const config = compiledConfig(ownerUserId, ownerMachine);
        const memberRow = queryOne(
          "SELECT id FROM network_members WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
          [ownerUserId, roomId, ownerMachine],
        );
        return gatewayPeers.every((peer) => config.includes(peer)) && Boolean(memberRow);
      },
      25_000,
      400,
    );
    const invite = await apiOk("POST", `/api/client/networks/${roomId}/invites`, {
      token: ownerToken,
      body: { expires_hours: 1, max_uses: 1, requires_approval: false },
    });
    const redeemed = await apiOk("POST", "/api/client/invites/redeem", {
      token: guestToken,
      body: { code: invite.data.code, machine_id: guestMachine },
    });
    assertNoLeak(
      redeemed.text,
      [guestMachine, nodeEndpoint, node2Endpoint, "peer_urls", "network_secret", "machine_id"],
      "受邀设备兑换邀请码响应",
    );
    await waitFor(
      "受邀账号生成共享配置与真实共享记录",
      () => {
        const config = compiledConfig(guestUserId, guestMachine);
        const share = queryOne(
          "SELECT share_id FROM bintier_room_shares \
           WHERE owner_user_id = ?1 AND network_id = ?2 AND friend_user_id = ?3 \
             AND state IN ('pending','active')",
          [ownerUserId, roomId, guestUserId],
        );
        return Boolean(share) && Boolean(config);
      },
      25_000,
      400,
    );
    mark("真实房间绑定双节点服务器组并通过邀请码加入独立受邀设备");

    await stopProcess(ownerCore);
    await stopProcess(guestCore);
    ownerCore = null;
    guestCore = null;

    const ownerMember = queryOne(
      "SELECT id, override_config FROM network_members WHERE user_id = ?1 AND network_id = ?2 AND lower(device_id) = lower(?3)",
      [ownerUserId, roomId, ownerMachine],
    );
    assert.ok(ownerMember, "房主应存在真实成员记录");
    const ownerOverride = ownerMember.override_config ? JSON.parse(ownerMember.override_config) : {};
    Object.assign(ownerOverride, {
      no_tun: true,
      use_smoltcp: true,
      bind_device: false,
      proxy_cidrs: [proxyMapping],
    });
    execute("UPDATE network_members SET override_config = ?1 WHERE id = ?2", [
      JSON.stringify(ownerOverride),
      ownerMember.id,
    ]);
    await apiOk("PUT", `/api/server-groups/${groupId}/nodes`, {
      token: adminToken,
      body: { node_ids: [nodeId, node2Id] },
    });

    await waitFor(
      "官方中心编译代理成员真实配置",
      () => {
        const config = compiledConfig(ownerUserId, ownerMachine);
        return (
          gatewayPeers.every((peer) => config.includes(peer)) &&
          !config.includes(nodeEndpoint) &&
          !config.includes(node2Endpoint) &&
          config.includes(proxyMapping) &&
          config.includes('"no_tun":true') &&
          config.includes('"bind_device":false') &&
          config.includes('"disable_p2p":true') &&
          config.includes('"need_p2p":false')
        );
      },
      20_000,
      400,
    );
    await waitFor(
      "官方中心编译受邀设备的真实 TUN 配置",
      () => {
        const config = compiledConfig(guestUserId, guestMachine);
        return (
          gatewayPeers.every((peer) => config.includes(peer)) &&
          !config.includes(nodeEndpoint) &&
          !config.includes(node2Endpoint) &&
          config.includes('"disable_p2p":true') &&
          !config.includes(proxyMapping) &&
          !config.includes('"no_tun":true')
        );
      },
      20_000,
      400,
    );
    const guestConfigRow = queryOne(
      "SELECT id, network_config FROM user_running_network_configs \
       WHERE user_id = ?1 AND lower(device_id) = lower(?2)",
      [guestUserId, guestMachine],
    );
    assert.ok(guestConfigRow, "受邀设备应存在真实下发配置");
    const guestCompiledConfig = JSON.parse(String(guestConfigRow.network_config));
    guestCompiledConfig.bind_device = false;
    execute("UPDATE user_running_network_configs SET network_config = ?1 WHERE id = ?2", [
      JSON.stringify(guestCompiledConfig),
      guestConfigRow.id,
    ]);
    await waitFor(
      "受邀设备载入本机回环验收所需的连接绑定设置",
      () => compiledConfig(guestUserId, guestMachine).includes('"bind_device":false'),
      10_000,
      200,
    );

    const networkRow = queryOne(
      "SELECT network_name, network_secret FROM networks WHERE user_id = ?1 AND id = ?2",
      [ownerUserId, roomId],
    );
    assert.ok(networkRow?.network_name && networkRow?.network_secret);

    const payload = makePayload(payloadBytes);
    const payloadHash = crypto.createHash("sha256").update(payload).digest("hex");
    server = http.createServer((request, response) => {
      const url = new URL(request.url ?? "/", "http://localhost");
      if (request.method === "GET" && url.pathname === "/download") {
        const requested = Math.min(Number(url.searchParams.get("size") ?? 0), payload.length);
        if (!Number.isFinite(requested) || requested <= 0) {
          response.writeHead(400).end();
          return;
        }
        response.writeHead(200, {
          "content-type": "application/octet-stream",
          "content-length": String(requested),
        });
        response.end(payload.subarray(0, requested));
        return;
      }
      if (request.method === "POST" && url.pathname === "/upload") {
        const hash = crypto.createHash("sha256");
        let received = 0;
        request.on("data", (chunk) => {
          received += chunk.length;
          hash.update(chunk);
        });
        request.once("end", () => {
          const body = JSON.stringify({ received, sha256: hash.digest("hex") });
          response.writeHead(200, {
            "content-type": "application/json",
            "content-length": String(Buffer.byteLength(body)),
          });
          response.end(body);
        });
        request.once("error", () => {});
        return;
      }
      response.writeHead(404).end();
    });
    await new Promise((resolve, reject) => {
      server.once("error", reject);
      server.listen(0, "127.0.0.1", resolve);
    });
    const httpPort = server.address().port;

    baselineAdapters = adapterSnapshot();
    const baselineGuids = new Set(baselineAdapters.map((item) => String(item.InterfaceGuid).toLowerCase()));
    const guestLogStart = logOffsets();
    ownerCore = startProcess("core-owner", coreExe, ownerCoreArgs, ownerCoreDir);
    guestCore = startProcess("core-guest", coreExe, guestArgs, guestCoreDir);

    await waitFor(
      "房主代理内核加载真实配置",
      () => {
        const nodeInfo = coreCliJson(ports.ownerRpc, "node");
        return (
          Array.isArray(nodeInfo?.proxy_cidrs) &&
          nodeInfo.proxy_cidrs.includes(proxyMapping) &&
          String(nodeInfo?.config ?? "").includes("no_tun = true")
        );
      },
      30_000,
      500,
    );
    await waitFor(
      "真实 Wintun 适配器创建",
      () => {
        const current = adapterSnapshot();
        const created = current.find(
          (item) =>
            !baselineGuids.has(String(item.InterfaceGuid).toLowerCase()) &&
            (/^et_\d+$/i.test(String(item.Name ?? "")) ||
              /Wintun|EasyTier/i.test(String(item.InterfaceDescription ?? ""))),
        );
        if (!created) return false;
        createdAdapterGuid = String(created.InterfaceGuid).toLowerCase();
        return logContainsSince("core-guest", guestLogStart, "tun device ready");
      },
      30_000,
      500,
    );

    const ownerPeerId = String(coreCliJson(ports.ownerRpc, "node").peer_id);
    const guestPeerId = String(coreCliJson(ports.guestRpc, "node").peer_id);
    assert.ok(ownerPeerId && guestPeerId && ownerPeerId !== guestPeerId, "双端真实内核应有独立对等标识");
    await waitFor(
      "真实 TUN 受邀设备完成双服务器节点握手",
      () => {
        const guestPeers = peerHostnames(ports.guestRpc);
        const guestPeerIds = peerIds(ports.guestRpc);
        return (
          guestPeers.includes("e2e-tun-server-1") &&
          guestPeers.includes("e2e-tun-server-2") &&
          guestPeerIds.includes(ownerPeerId)
        );
      },
      35_000,
      500,
    );
    await waitFor(
      "两台服务器节点均完成房主与成员真实握手",
      () => {
        const firstPeers = peerIds(ports.serverRpc);
        const secondPeers = peerIds(ports.serverRpc2);
        return (
          firstPeers.includes(ownerPeerId) &&
          firstPeers.includes(guestPeerId) &&
          secondPeers.includes(ownerPeerId) &&
          secondPeers.includes(guestPeerId)
        );
      },
      35_000,
      500,
    );
    await waitFor(
      "系统路由指向真实 TUN 适配器",
      () => {
        const route = findRoute(targetIp);
        const current = adapterSnapshot().find(
          (item) => String(item.InterfaceGuid).toLowerCase() === createdAdapterGuid,
        );
        return Boolean(current && Number(route.InterfaceIndex) === Number(current.InterfaceIndex));
      },
      20_000,
      500,
    );
    const tunAdapter = adapterSnapshot().find(
      (item) => String(item.InterfaceGuid).toLowerCase() === createdAdapterGuid,
    );
    assert.ok(tunAdapter, "真实 TUN 适配器在验证前消失");
    const tunNode = coreCliJson(ports.guestRpc, "node");
    assert.ok(String(tunNode?.ipv4_addr ?? "").includes("/"), "真实 TUN 成员应取得虚拟 IPv4");
    assert.ok(metricValue(await metrics(), "bintier_relay_connections_active") >= 4, "双端应通过受管网关维持真实对等连接");
    mark("真实 Wintun 适配器、系统路由与双节点受管对等握手通过");

    const usageBeforeBaselineDownload = usageBytes(roomKey);
    const baselineDownload = await downloadHttp(httpPort, payloadBytes);
    assert.equal(baselineDownload.ok, true, "真实 TUN 基线下载应成功");
    assert.equal(baselineDownload.sha256, payloadHash, "真实 TUN 下载内容校验失败");
    assert.ok(
      baselineDownload.elapsedMs < 5000,
      `真实 TUN 基线下载耗时异常（${baselineDownload.elapsedMs}ms）`,
    );

    const usageAfterBaselineDownload = usageBytes(roomKey);
    assert.ok(
      usageAfterBaselineDownload - usageBeforeBaselineDownload >= 2 * payloadBytes,
      "真实 TUN 下载必须经过受管网关账本的两条成员链路",
    );

    const baselineUpload = await uploadHttp(httpPort, payload);
    assert.equal(baselineUpload.ok, true, "真实 TUN 基线上传应成功");
    assert.equal(baselineUpload.body.sha256, payloadHash, "真实 TUN 上传内容校验失败");
    assert.ok(
      baselineUpload.elapsedMs < 5000,
      `真实 TUN 基线上传耗时异常（${baselineUpload.elapsedMs}ms）`,
    );
    const usageAfterBaselineUpload = usageBytes(roomKey);
    assert.ok(
      usageAfterBaselineUpload - usageAfterBaselineDownload >= 2 * payloadBytes,
      "真实 TUN 上传必须经过受管网关账本的两条成员链路",
    );
    mark("真实 TUN 经双节点服务器组完成上下行传输并计入受管网关账本");

    const updateTier = async (patch) => {
      await apiOk("PATCH", `/api/user-tiers/${tierId}`, {
        token: adminToken,
        body: { ...baseTier, ...patch },
      });
      await waitFor(
        "受管策略刷新",
        () => {
          const policy = queryOne(
            "SELECT upload_bps, download_bps, quota_bytes FROM bintier_relay_policies WHERE user_id = ?1 AND network_id = ?2",
            [ownerUserId, roomId],
          );
          if (!policy) return false;
          return (
            (policy.upload_bps ?? null) === (patch.upload_bps ?? null) &&
            (policy.download_bps ?? null) === (patch.download_bps ?? null) &&
            (policy.quota_bytes ?? null) === (patch.quota_bytes ?? null)
          );
        },
        10_000,
      );
      await sleep(500);
    };

    await updateTier({
      upload_bps: rateBytesPerSecond,
      download_bps: null,
      quota_bytes: 128 * 1024 * 1024,
      quota_period: "daily",
    });
    const uploadUsageBefore = usageBytes(roomKey);
    const limitedUpload = await uploadHttp(httpPort, payload);
    assert.equal(limitedUpload.ok, true, "限速后的真实 TUN 上传应完整到达");
    assert.equal(limitedUpload.body.sha256, payloadHash, "限速上传内容校验失败");
    const uploadEffectiveRate = payloadBytes / (limitedUpload.elapsedMs / 1000);
    assert.ok(
      limitedUpload.elapsedMs >= 5500,
      "真实 TUN 上传耗时过短，未体现令牌桶限速",
    );
    assert.ok(
      uploadEffectiveRate <= rateBytesPerSecond * 1.35 &&
        uploadEffectiveRate >= rateBytesPerSecond * 0.65,
      "真实 TUN 上传有效速率不在受管令牌桶允许范围内",
    );
    assert.ok(
      usageBytes(roomKey) - uploadUsageBefore >= 2 * payloadBytes,
      "限速上传未计入两条受管成员链路",
    );
    mark("真实 TUN 上传受房间上行令牌桶实际限速且内容完整");

    await updateTier({
      upload_bps: null,
      download_bps: rateBytesPerSecond,
      quota_bytes: 128 * 1024 * 1024,
      quota_period: "daily",
    });
    const downloadUsageBefore = usageBytes(roomKey);
    const limitedDownload = await downloadHttp(httpPort, payloadBytes);
    assert.equal(limitedDownload.ok, true, "限速后的真实 TUN 下载应完整到达");
    assert.equal(limitedDownload.sha256, payloadHash, "限速下载内容校验失败");
    const downloadEffectiveRate = payloadBytes / (limitedDownload.elapsedMs / 1000);
    assert.ok(
      limitedDownload.elapsedMs >= 5500,
      "真实 TUN 下载耗时过短，未体现令牌桶限速",
    );
    assert.ok(
      downloadEffectiveRate <= rateBytesPerSecond * 1.35 &&
        downloadEffectiveRate >= rateBytesPerSecond * 0.65,
      "真实 TUN 下载有效速率不在受管令牌桶允许范围内",
    );
    assert.ok(
      usageBytes(roomKey) - downloadUsageBefore >= 2 * payloadBytes,
      "限速下载未计入两条受管成员链路",
    );
    mark("真实 TUN 下载受房间下行令牌桶实际限速且内容完整");

    await updateTier({
      upload_bps: null,
      download_bps: null,
      quota_bytes: quotaBytes,
      quota_period: "daily",
    });
    execute("DELETE FROM bintier_relay_usage WHERE room_key = ?1", [roomKey]);
    const blockedBefore = metricValue(
      await metrics(),
      "bintier_relay_connections_quota_blocked_total",
    );
    const quotaRequest = await downloadHttp(httpPort, payloadBytes, 15_000);
    assert.equal(quotaRequest.ok, false, "额度耗尽后的真实 TUN 下载不应完整成功");
    assert.ok(quotaRequest.bytes < payloadBytes, "额度耗尽后的请求收到了完整负载");
    await waitFor(
      "额度阻断与账本封顶",
      async () => {
        const blockedAfter = metricValue(
          await metrics(),
          "bintier_relay_connections_quota_blocked_total",
        );
        return blockedAfter > blockedBefore && usageBytes(roomKey) === quotaBytes;
      },
      10_000,
      100,
    );
    assert.equal(usageBytes(roomKey), quotaBytes, "真实 TUN 额度耗尽时网关必须严格封顶");
    await waitFor(
      "网关完成双向实际字节统计",
      async () => {
        const text = await metrics();
        return (
          metricValue(text, "bintier_relay_bytes_uploaded_total") > 0 &&
          metricValue(text, "bintier_relay_bytes_downloaded_total") > 0
        );
      },
      8000,
      100,
    );
    mark("真实 TUN 周期额度耗尽后连接被阻断且账本严格不超发");

    console.log(`SUMMARY ${passes.length} stages passed; artifacts=${path.relative(repoRoot, runDir)}`);
  } finally {
    if (server) {
      await new Promise((resolve) => server.close(() => resolve()));
    }
    await cleanup();
    if (createdAdapterGuid) {
      try {
        const remaining = adapterSnapshot().find(
          (item) => String(item.InterfaceGuid).toLowerCase() === createdAdapterGuid,
        );
        if (remaining) {
          await waitFor(
            "真实 TUN 适配器释放",
            () =>
              !adapterSnapshot().some(
                (item) => String(item.InterfaceGuid).toLowerCase() === createdAdapterGuid,
              ),
            5000,
            200,
          );
        }
      } catch {
        // 清理后的适配器复查失败不覆盖主验收异常。
      }
    }
  }
}

try {
  await main();
} catch (error) {
  console.error(`FAIL ${String(error.message).replaceAll(/\r?\n/g, " ")}; artifacts=${path.relative(repoRoot, runDir)}`);
  process.exitCode = 1;
}
