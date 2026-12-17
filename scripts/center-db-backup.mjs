#!/usr/bin/env node
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(scriptDir, "..");
const defaultDb = path.join(repoRoot, ".runtime", "center", "et.db");
const defaultOutDir = path.join(repoRoot, ".runtime", "backups");
const requiredTables = ["users", "devices", "networks"];

function fail(message) {
  throw new Error(message);
}

function stamp() {
  return new Date().toISOString().replace(/[-:.TZ]/g, "");
}

function snapshotStamp() {
  return new Date().toISOString().slice(0, 19).replace(/[-:T]/g, "");
}

function sqlString(value) {
  return `'${value.replaceAll("'", "''")}'`;
}

function displayPath(target) {
  const relative = path.relative(repoRoot, target);
  if (!relative || relative.startsWith("..") || path.isAbsolute(relative)) {
    return target;
  }
  return relative;
}

function parseOptions(args) {
  const options = { positional: [] };
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === "--yes") {
      options.yes = true;
      continue;
    }
    if (
      arg === "--db" ||
      arg === "--out" ||
      arg === "--out-dir" ||
      arg === "--keep" ||
      arg === "--every"
    ) {
      const value = args[index + 1];
      if (!value || value.startsWith("--")) {
        fail(
          arg === "--keep" || arg === "--every"
            ? `参数 ${arg} 缺少数值`
            : `参数 ${arg} 缺少路径值`,
        );
      }
      index += 1;
      if (arg === "--db") options.db = value;
      if (arg === "--out") options.out = value;
      if (arg === "--out-dir") options.outDir = value;
      if (arg === "--keep") {
        const keep = Number(value);
        if (!Number.isInteger(keep) || keep < 1 || keep > 10000) {
          fail("--keep 必须是 1..10000 的整数");
        }
        options.keep = keep;
      }
      if (arg === "--every") {
        const every = Number(value);
        if (!Number.isInteger(every) || every < 1 || every > 604800) {
          fail("--every 必须是 1..604800 的整数秒");
        }
        options.everySeconds = every;
      }
      continue;
    }
    if (arg.startsWith("--")) {
      fail(`未知参数：${arg}`);
    }
    options.positional.push(arg);
  }
  if (options.everySeconds !== undefined && options.out !== undefined) {
    fail("--every 不能与固定文件名 --out 同时使用，请改用 --out-dir");
  }
  return options;
}

async function sha256File(file) {
  const hash = crypto.createHash("sha256");
  for await (const chunk of fs.createReadStream(file)) {
    hash.update(chunk);
  }
  return hash.digest("hex");
}

function integrityOk(db) {
  const rows = db.prepare("PRAGMA integrity_check").all();
  if (rows.length !== 1) return false;
  return Object.values(rows[0])[0] === "ok";
}

function hasRequiredTables(db) {
  const names = new Set(
    db
      .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
      .all()
      .map((row) => row.name),
  );
  return requiredTables.every((name) => names.has(name));
}

async function backup(options, output = console) {
  const dbPath = path.resolve(options.db ?? defaultDb);
  if (!fs.existsSync(dbPath)) {
    fail(`源数据库不存在：${displayPath(dbPath)}`);
  }
  const outPath = options.out
    ? path.resolve(options.out)
    : path.join(path.resolve(options.outDir ?? defaultOutDir), `center-et-${snapshotStamp()}.db`);
  if (options.keep !== undefined && !isSnapshotName(path.basename(outPath))) {
    fail("--keep 仅支持 center-et-<14位UTC时间>.db 命名的快照");
  }
  if (fs.existsSync(outPath)) {
    fail(`目标快照已存在，拒绝覆盖：${displayPath(outPath)}`);
  }
  fs.mkdirSync(path.dirname(outPath), { recursive: true });

  const source = new DatabaseSync(dbPath, { timeout: 10000 });
  try {
    source.exec("PRAGMA busy_timeout = 10000");
    source.exec(`VACUUM INTO ${sqlString(outPath)}`);
  } finally {
    source.close();
  }
  const snapshot = new DatabaseSync(outPath);
  try {
    if (!integrityOk(snapshot)) {
      fs.rmSync(outPath, { force: true });
      fail("备份完整性检查失败");
    }
    if (!hasRequiredTables(snapshot)) {
      fs.rmSync(outPath, { force: true });
      fail("备份缺少预期表（users/devices/networks），可能不是中心数据库");
    }
  } finally {
    snapshot.close();
  }

  const digest = await sha256File(outPath);
  fs.writeFileSync(`${outPath}.sha256`, `${digest}  ${path.basename(outPath)}\n`, "utf8");
  let pruned = 0;
  if (options.keep !== undefined) {
    pruned = pruneSnapshots(path.dirname(outPath), options.keep, outPath);
  }
  output.log(
    `OK backup path="${outPath}" bytes=${fs.statSync(outPath).size} sha256=${digest} pruned=${pruned}`,
  );
}

function delayWithSignal(ms, signal) {
  if (signal?.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    signal?.addEventListener("abort", done, { once: true });
  });
}

async function runScheduledBackup(options, runtime = {}) {
  const {
    signal,
    intervalMs = options.everySeconds * 1000,
    runBackup = backup,
    delay = delayWithSignal,
    output = console,
    errorOutput = console,
  } = runtime;
  if (!Number.isFinite(intervalMs) || intervalMs <= 0) {
    throw new Error("调度间隔必须大于 0");
  }
  let runNumber = 0;
  while (!signal?.aborted) {
    runNumber += 1;
    try {
      await runBackup(options, output);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      errorOutput.error(`FAIL scheduled_backup run=${runNumber} ${message}`);
    }
    if (signal?.aborted) break;
    await delay(intervalMs, signal);
  }
}

function isSnapshotName(name) {
  return /^center-et-\d{14}\.db$/.test(name);
}

function pruneSnapshots(outDir, keep, currentPath) {
  const current = path.resolve(currentPath);
  const candidates = fs
    .readdirSync(outDir)
    .filter((name) => isSnapshotName(name))
    .map((name) => path.join(outDir, name))
    .sort((left, right) => path.basename(right).localeCompare(path.basename(left)));
  let removed = 0;
  for (const candidate of candidates.slice(keep)) {
    if (path.resolve(candidate) === current) continue;
    fs.rmSync(candidate, { force: true });
    fs.rmSync(`${candidate}.sha256`, { force: true });
    removed += 1;
  }
  return removed;
}

function moveSidecars(fromBase, toBase) {
  const moved = [];
  for (const suffix of ["", "-wal", "-shm"]) {
    const from = `${fromBase}${suffix}`;
    if (!fs.existsSync(from)) continue;
    const to = `${toBase}${suffix}`;
    fs.renameSync(from, to);
    moved.push({ from, to });
  }
  return moved;
}

async function restore(options) {
  const snapshotArg = options.positional[0];
  if (!snapshotArg) {
    fail("用法：node scripts/center-db-backup.mjs restore <快照文件> [--db <目标数据库>] --yes");
  }
  if (!options.yes) {
    fail("恢复会覆盖目标数据库；请先停止 easytier-web、control-api、relay-gateway，确认后加 --yes");
  }
  const snapshotPath = path.resolve(snapshotArg);
  const dbPath = path.resolve(options.db ?? defaultDb);
  if (!fs.existsSync(snapshotPath)) {
    fail(`快照文件不存在：${displayPath(snapshotPath)}`);
  }
  if (snapshotPath === dbPath) {
    fail("快照与目标数据库不能是同一路径");
  }

  const digest = await sha256File(snapshotPath);
  const checksumPath = `${snapshotPath}.sha256`;
  if (fs.existsSync(checksumPath)) {
    const expected = fs.readFileSync(checksumPath, "utf8").trim().split(/\s+/)[0];
    if (expected !== digest) {
      fail("快照 SHA-256 与校验文件不一致，拒绝恢复");
    }
  } else {
    console.warn("WARN 未找到快照 .sha256 校验文件，仅执行 SQLite 完整性检查");
  }

  const snapshot = new DatabaseSync(snapshotPath);
  try {
    if (!integrityOk(snapshot)) {
      fail("快照完整性检查失败，拒绝恢复");
    }
    if (!hasRequiredTables(snapshot)) {
      fail("快照缺少预期表（users/devices/networks），拒绝恢复");
    }
  } finally {
    snapshot.close();
  }

  fs.mkdirSync(path.dirname(dbPath), { recursive: true });
  let preRestore = null;
  if (fs.existsSync(dbPath)) {
    preRestore = `${dbPath}.pre-restore-${stamp()}.bak`;
    try {
      const current = new DatabaseSync(dbPath, { timeout: 10000 });
      try {
        current.exec("PRAGMA busy_timeout = 10000");
        current.exec(`VACUUM INTO ${sqlString(preRestore)}`);
      } finally {
        current.close();
      }
    } catch {
      fs.rmSync(preRestore, { force: true });
      const raw = `${preRestore}.raw`;
      fs.copyFileSync(dbPath, raw);
      for (const suffix of ["-wal", "-shm"]) {
        if (fs.existsSync(`${dbPath}${suffix}`)) {
          fs.copyFileSync(`${dbPath}${suffix}`, `${raw}${suffix}`);
        }
      }
      console.warn(`WARN 当前数据库无法在线快照，已原样复制为 ${displayPath(raw)}`);
      preRestore = raw;
    }
  }

  const token = `${stamp()}-${crypto.randomBytes(3).toString("hex")}`;
  const tempPath = `${dbPath}.restore-${token}.tmp`;
  const oldBase = `${dbPath}.replacing-${token}`;
  fs.copyFileSync(snapshotPath, tempPath);
  let moved = [];
  try {
    if (fs.existsSync(dbPath)) {
      moved = moveSidecars(dbPath, oldBase);
    }
    fs.renameSync(tempPath, dbPath);
  } catch (error) {
    for (const { from, to } of moved.reverse()) {
      try {
        fs.renameSync(to, from);
      } catch {
        // 回滚失败时保留原文件供人工恢复。
      }
    }
    try {
      fs.rmSync(tempPath, { force: true });
    } catch {
      // 忽略临时文件清理失败。
    }
    fail(`替换数据库失败（请确认所有使用该数据库的进程已停止）：${error.message}`);
  }
  for (const { to } of moved) {
    try {
      fs.rmSync(to, { force: true });
    } catch {
      // 旧文件清理失败不影响恢复结果。
    }
  }

  const restored = new DatabaseSync(dbPath);
  try {
    if (!integrityOk(restored)) {
      if (preRestore) {
        console.error(`WARN 恢复后完整性检查失败；恢复前备份：${displayPath(preRestore)}`);
      }
      fail("恢复后目标数据库完整性检查失败");
    }
  } finally {
    restored.close();
  }
  console.log(
    `OK restore target="${dbPath}" source="${snapshotPath}" pre_restore="${preRestore ?? ""}" sha256=${digest}`,
  );
}

async function main() {
  const [command, ...rest] = process.argv.slice(2);
  if (command === "backup") {
    const options = parseOptions(rest);
    if (options.everySeconds !== undefined) {
      const controller = new AbortController();
      const stop = () => controller.abort();
      process.once("SIGINT", stop);
      process.once("SIGTERM", stop);
      try {
        await runScheduledBackup(options, { signal: controller.signal });
      } finally {
        process.off("SIGINT", stop);
        process.off("SIGTERM", stop);
      }
    } else {
      await backup(options);
    }
  } else if (command === "restore") {
    await restore(parseOptions(rest));
  } else {
    console.error(
      "用法：node scripts/center-db-backup.mjs backup [--db <数据库>] [--out <快照>] [--out-dir <目录>] [--keep <份数>] [--every <秒>]",
    );
    console.error(
      "      （backup 可用 --keep 只轮换约定命名快照；--every 启动循环调度，不能与 --out 同用）",
    );
    console.error(
      "      node scripts/center-db-backup.mjs restore <快照文件> [--db <目标数据库>] --yes",
    );
    process.exitCode = 2;
  }
}

function isDirectInvocation() {
  if (!process.argv[1]) return false;
  const modulePath = path.resolve(fileURLToPath(import.meta.url));
  const invokedPath = path.resolve(process.argv[1]);
  return process.platform === "win32"
    ? modulePath.toLowerCase() === invokedPath.toLowerCase()
    : modulePath === invokedPath;
}

export { runScheduledBackup };

if (isDirectInvocation()) {
  try {
    await main();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    console.error(`FAIL ${message}`);
    process.exitCode = 1;
  }
}
