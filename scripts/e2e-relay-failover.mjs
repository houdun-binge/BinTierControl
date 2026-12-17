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
  `e2e-relay-failover-${stamp}-${crypto.randomBytes(3).toString("hex")}`,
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

function startGateway(name, statusPort, statusToken) {
  const stdout = fs.openSync(path.join(runDir, `${name}.out.log`), "a");
  const stderr = fs.openSync(path.join(runDir, `${name}.err.log`), "a");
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
  try {
    data = JSON.parse(text);
  } catch {
    data = null;
  }
  return { status: response.status, data };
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
    db.prepare("INSERT OR IGNORE INTO networks (user_id, id) VALUES (1, ?1)").run(
      "failover-room",
    );
    db.prepare(
      "INSERT INTO bintier_relay_policies \
       (user_id, network_id, version, upload_bps, download_bps, quota_bytes, \
        quota_period, over_quota, updated_at) \
       VALUES (1, ?1, 1, NULL, NULL, NULL, NULL, 'block', 1)",
    ).run("failover-room");
    db.prepare(
      "INSERT INTO bintier_relay_routes \
       (route_id, user_id, network_id, node_id, bind_host, bind_port, \
        upstream_endpoint, updated_at) \
       VALUES ('failover-route', 1, ?1, 'node-failover', '127.0.0.1', ?2, ?3, 1)",
    ).run("failover-room", routePort, `tcp://127.0.0.1:${upstreamPort}`);
  } finally {
    db.close();
  }
}

async function startEchoUpstream() {
  const server = net.createServer((socket) => {
    socket.on("error", () => {});
    socket.pipe(socket);
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  return { server, port: server.address().port };
}

function echoRoundTrip(port, payload) {
  return new Promise((resolve, reject) => {
    const socket = net.connect({ host: "127.0.0.1", port });
    const chunks = [];
    let received = 0;
    let settled = false;
    const finish = (error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.destroy();
      if (error) {
        reject(error);
      } else {
        resolve(Buffer.concat(chunks));
      }
    };
    const timer = setTimeout(() => finish(new Error("受管中继转发探测超时")), 4000);
    socket.once("connect", () => socket.write(payload));
    socket.on("data", (chunk) => {
      chunks.push(chunk);
      received += chunk.length;
      if (received >= payload.length) finish();
    });
    socket.once("error", () => finish(new Error("受管中继转发探测失败")));
  });
}

async function main() {
  const statusToken = `status_${crypto.randomBytes(24).toString("hex")}`;
  const leaderStatusPort = await reservePort();
  const standbyStatusPort = await reservePort();
  let routePort = await reservePort();
  while (routePort === leaderStatusPort || routePort === standbyStatusPort) {
    routePort = await reservePort();
  }
  const echo = await startEchoUpstream();
  const passes = [];
  const mark = (name) => {
    passes.push(name);
    console.log(`PASS ${name}`);
  };

  try {
    ensureBaseSchema();
    const leader = startGateway("gateway-leader", leaderStatusPort, statusToken);
    await waitFor(
      "主网关健康检查",
      async () => (await statusGet(leaderStatusPort, statusToken, "/healthz")).status === 200,
      5000,
    );
    seedRoom(routePort, echo.port);
    await waitFor("主网关获取租约并开始监听", async () => {
      const response = await statusGet(leaderStatusPort, statusToken, "/readyz");
      return (
        response.status === 200 &&
        response.data?.leader === true &&
        response.data?.ready === true &&
        response.data?.desired_routes === 1 &&
        response.data?.active_listeners === 1
      );
    });
    const payloadBefore = Buffer.from("leader-forwarding-check", "utf8");
    assert.deepEqual(await echoRoundTrip(routePort, payloadBefore), payloadBefore);
    mark("真实主网关获取领导租约并转发流量");

    const standby = startGateway("gateway-standby", standbyStatusPort, statusToken);
    await waitFor(
      "备用网关健康检查",
      async () => (await statusGet(standbyStatusPort, statusToken, "/healthz")).status === 200,
      5000,
    );
    await sleep(500);
    const standbyReady = await statusGet(standbyStatusPort, statusToken, "/readyz");
    assert.equal(standbyReady.status, 503);
    assert.equal(standbyReady.data?.leader, false);
    assert.equal(standbyReady.data?.ready, false);
    assert.equal(standbyReady.data?.active_listeners, 0);
    mark("真实备用网关保持未就绪且不并行监听");

    const killedAt = Date.now();
    await stopProcess(leader);
    await waitFor(
      "备用网关在主网关异常终止后接管",
      async () => {
        const response = await statusGet(standbyStatusPort, statusToken, "/readyz");
        return (
          response.status === 200 &&
          response.data?.leader === true &&
          response.data?.ready === true &&
          response.data?.desired_routes === 1 &&
          response.data?.active_listeners === 1
        );
      },
      8000,
      100,
    );
    assert.ok(
      Date.now() - killedAt >= 500,
      "备用网关必须等待原领导租约到期后才能接管，不能立即抢占",
    );
    const payloadAfter = Buffer.from("standby-failover-check", "utf8");
    assert.deepEqual(await echoRoundTrip(routePort, payloadAfter), payloadAfter);
    mark("领导进程强制终止后备用网关在租约到期后接管并恢复转发");

    console.log(`SUMMARY ${passes.length} stages passed; artifacts=${path.relative(repoRoot, runDir)}`);
  } finally {
    await cleanup();
    await new Promise((resolve) => echo.server.close(() => resolve()));
  }
}

try {
  await main();
} catch (error) {
  console.error(`FAIL ${error.message}; artifacts=${path.relative(repoRoot, runDir)}`);
  process.exitCode = 1;
}
