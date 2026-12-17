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
  `e2e-relay-load-${stamp}-${crypto.randomBytes(3).toString("hex")}`,
);
const gatewayCandidates = [
  process.env.BINTIER_RELAY_GATEWAY_EXE,
  path.join(repoRoot, "server", "relay-gateway", "target-e2e", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target-alt", "debug", "bintier-relay-gateway.exe"),
  path.join(repoRoot, "server", "relay-gateway", "target", "debug", "bintier-relay-gateway.exe"),
].filter(Boolean);
const gatewayExe = gatewayCandidates.find((candidate) => fs.existsSync(candidate));
if (!gatewayExe) {
  throw new Error("缺少受管中继网关二进制，请先构建 server/relay-gateway");
}

const connectionCount = 192;
const payloadPerConnection = 16 * 1024;
const quotaBytes = 512 * 1024;
fs.mkdirSync(runDir, { recursive: true });
const dbPath = path.join(runDir, "et.db");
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

function startGateway(statusPort, statusToken) {
  const stdout = fs.openSync(path.join(runDir, "gateway.out.log"), "a");
  const stderr = fs.openSync(path.join(runDir, "gateway.err.log"), "a");
  const child = spawn(gatewayExe, [], {
    cwd: runDir,
    env: {
      ...process.env,
      BINTIER_RELAY_DB: dbPath,
      BINTIER_RELAY_RECONCILE_MS: "100",
      BINTIER_RELAY_LEADER_LEASE_MS: "1200",
      BINTIER_RELAY_STATUS_LISTEN: `127.0.0.1:${statusPort}`,
      BINTIER_RELAY_STATUS_TOKEN: statusToken,
      BINTIER_RELAY_CONNECT_TIMEOUT_MS: "1000",
      BINTIER_RELAY_FIRST_BYTE_TIMEOUT_MS: "1500",
    },
    stdio: ["ignore", stdout, stderr],
    windowsHide: true,
  });
  fs.closeSync(stdout);
  fs.closeSync(stderr);
  child.once("error", () => {});
  const entry = { name: "gateway", child };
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
    child.kill("SIGKILL");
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

async function waitFor(label, condition, timeoutMs = 8000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const value = await condition();
      if (value) return value;
    } catch {}
    await sleep(intervalMs);
  }
  throw new Error(`${label} 超时`);
}

async function statusGet(port, statusToken, endpoint) {
  const response = await fetch(`http://127.0.0.1:${port}${endpoint}`, {
    headers: { Authorization: `Bearer ${statusToken}` },
    signal: AbortSignal.timeout(2000),
  });
  const text = await response.text();
  let data = null;
  if (endpoint === "/readyz") {
    try {
      data = JSON.parse(text);
    } catch {
      data = null;
    }
  }
  return { status: response.status, data, text };
}

function openDatabase() {
  const db = new DatabaseSync(dbPath, { timeout: 5000 });
  db.exec("PRAGMA busy_timeout = 5000");
  return db;
}

function ensureBaseSchema() {
  const db = openDatabase();
  try {
    db.exec(
      "CREATE TABLE IF NOT EXISTS networks (user_id INTEGER NOT NULL, id TEXT NOT NULL, PRIMARY KEY(user_id, id))",
    );
  } finally {
    db.close();
  }
}

function seedRoom(routePort, upstreamPort) {
  const db = openDatabase();
  try {
    db.prepare("INSERT OR IGNORE INTO networks (user_id, id) VALUES (1, ?1)").run("load-room");
    db.prepare(
      "INSERT INTO bintier_relay_policies \
       (user_id, network_id, version, upload_bps, download_bps, quota_bytes, \
        quota_period, over_quota, updated_at) \
       VALUES (1, ?1, 1, NULL, NULL, ?2, 'daily', 'block', 1)",
    ).run("load-room", quotaBytes);
    db.prepare(
      "INSERT INTO bintier_relay_routes \
       (route_id, user_id, network_id, node_id, bind_host, bind_port, \
        upstream_endpoint, updated_at) \
       VALUES ('load-route', 1, ?1, 'node-load', '127.0.0.1', ?2, ?3, 1)",
    ).run("load-room", routePort, `tcp://127.0.0.1:${upstreamPort}`);
  } finally {
    db.close();
  }
}

function usageBytes() {
  const db = openDatabase();
  try {
    const row = db
      .prepare("SELECT COALESCE(SUM(used_bytes), 0) AS used FROM bintier_relay_usage")
      .get();
    return Number(row.used);
  } finally {
    db.close();
  }
}

async function startSinkUpstream() {
  let receivedBytes = 0;
  const server = net.createServer((socket) => {
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      receivedBytes += chunk.length;
    });
    socket.on("end", () => socket.end());
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  return { server, port: server.address().port, received: () => receivedBytes };
}

function sendAndClose(port, payload) {
  return new Promise((resolve) => {
    const socket = net.connect({ host: "127.0.0.1", port });
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.destroy();
      resolve();
    };
    const timer = setTimeout(finish, 6000);
    socket.once("connect", () => socket.end(payload));
    socket.once("error", finish);
    socket.once("close", finish);
  });
}

function metricValue(text, name) {
  const prefix = `${name} `;
  const line = text.split(/\r?\n/).find((item) => item.startsWith(prefix));
  return line ? Number(line.slice(prefix.length).trim()) : 0;
}

async function main() {
  const statusToken = `status_${crypto.randomBytes(24).toString("hex")}`;
  const statusPort = await reservePort();
  let routePort = await reservePort();
  while (routePort === statusPort) {
    routePort = await reservePort();
  }
  const upstream = await startSinkUpstream();
  const passes = [];
  const mark = (name) => {
    passes.push(name);
    console.log(`PASS ${name}`);
  };

  try {
    ensureBaseSchema();
    startGateway(statusPort, statusToken);
    await waitFor(
      "高并发验收网关健康检查",
      async () => (await statusGet(statusPort, statusToken, "/healthz")).status === 200,
      5000,
    );
    seedRoom(routePort, upstream.port);
    await waitFor("高并发验收网关监听就绪", async () => {
      const response = await statusGet(statusPort, statusToken, "/readyz");
      return (
        response.status === 200 &&
        response.data?.leader === true &&
        response.data?.ready === true &&
        response.data?.desired_routes === 1 &&
        response.data?.active_listeners === 1
      );
    });

    const payload = Buffer.alloc(payloadPerConnection, 0x41);
    await Promise.all(
      Array.from({ length: connectionCount }, () => sendAndClose(routePort, payload)),
    );
    await waitFor(
      "并发额度账本收敛",
      () => usageBytes() === quotaBytes && upstream.received() === quotaBytes,
      8000,
      100,
    );
    assert.equal(usageBytes(), quotaBytes);
    assert.equal(upstream.received(), quotaBytes);

    const ready = await statusGet(statusPort, statusToken, "/readyz");
    assert.equal(ready.status, 200);
    assert.equal(ready.data?.ready, true);
    assert.equal(ready.data?.active_listeners, 1);
    mark("真实网关在并发连接下保持存活与就绪");

    await waitFor(
      "并发连接全部释放",
      async () =>
        metricValue(
          (await statusGet(statusPort, statusToken, "/metrics")).text,
          "bintier_relay_connections_active",
        ) === 0,
      5000,
    );
    const metrics = (await statusGet(statusPort, statusToken, "/metrics")).text;
    assert.ok(
      metricValue(metrics, "bintier_relay_connections_accepted_total") >=
        connectionCount,
      "并发连接应全部进入受管中继",
    );
    assert.ok(
      metricValue(metrics, "bintier_relay_connections_quota_blocked_total") >= 1,
      "并发超额连接应触发额度阻断计数",
    );
    mark("并发连接共享周期额度且账本与上游实收均严格等于上限");

    console.log(`SUMMARY ${passes.length} stages passed; artifacts=${path.relative(repoRoot, runDir)}`);
  } finally {
    await cleanup();
    await new Promise((resolve) => upstream.server.close(() => resolve()));
  }
}

try {
  await main();
} catch (error) {
  console.error(`FAIL ${error.message}; artifacts=${path.relative(repoRoot, runDir)}`);
  process.exitCode = 1;
}
