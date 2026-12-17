import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { runScheduledBackup } from "./center-db-backup.mjs";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const script = path.join(scriptsDir, "center-db-backup.mjs");

function run(args) {
  return spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
}

function createCenterDb(file) {
  const db = new DatabaseSync(file);
  db.exec(`
    PRAGMA journal_mode = WAL;
    CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT NOT NULL);
    CREATE TABLE devices (machine_id TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
    CREATE TABLE networks (id TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
    CREATE TABLE bintier_client_sessions (id TEXT PRIMARY KEY);
    INSERT INTO users (id, username) VALUES (1, 'alice');
    INSERT INTO devices (machine_id, user_id) VALUES ('machine-a', 1);
    INSERT INTO networks (id, user_id) VALUES ('room-a', 1);
  `);
  return db;
}

function userCount(file) {
  const db = new DatabaseSync(file);
  try {
    return Number(db.prepare("SELECT COUNT(*) AS count FROM users").get().count);
  } finally {
    db.close();
  }
}

test("在线备份包含 WAL 数据，恢复会保留恢复前快照并校验完整性", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bintier-center-backup-"));
  try {
    const dbPath = path.join(dir, "center", "et.db");
    fs.mkdirSync(path.dirname(dbPath), { recursive: true });
    const live = createCenterDb(dbPath);
    const outPath = path.join(dir, "backups", "snap.db");

    const backup = run(["backup", "--db", dbPath, "--out", outPath]);
    assert.equal(backup.status, 0, backup.stderr + backup.stdout);
    assert.match(backup.stdout, /^OK backup /m);
    assert.ok(fs.existsSync(outPath));
    assert.ok(fs.existsSync(`${outPath}.sha256`));
    assert.equal(userCount(outPath), 1);

    const overwrite = run(["backup", "--db", dbPath, "--out", outPath]);
    assert.notEqual(overwrite.status, 0, "已有快照不得被覆盖");
    live.exec("INSERT INTO users (id, username) VALUES (2, 'bob')");
    live.close();
    assert.equal(userCount(dbPath), 2);

    const withoutYes = run(["restore", outPath, "--db", dbPath]);
    assert.notEqual(withoutYes.status, 0, "恢复必须显式传 --yes");
    assert.equal(userCount(dbPath), 2);

    const restore = run(["restore", outPath, "--db", dbPath, "--yes"]);
    assert.equal(restore.status, 0, restore.stderr + restore.stdout);
    assert.equal(userCount(dbPath), 1);
    const preRestore = restore.stdout.match(/pre_restore="([^"]*)"/)?.[1];
    assert.ok(preRestore && fs.existsSync(preRestore), "恢复前必须生成可用的回滚快照");
    assert.equal(userCount(preRestore), 2);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("校验和不一致或快照损坏时拒绝恢复且不改写目标数据库", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bintier-center-backup-bad-"));
  try {
    const dbPath = path.join(dir, "et.db");
    const live = createCenterDb(dbPath);
    live.close();
    const outPath = path.join(dir, "snap.db");
    const backup = run(["backup", "--db", dbPath, "--out", outPath]);
    assert.equal(backup.status, 0, backup.stderr + backup.stdout);

    const mutate = new DatabaseSync(dbPath);
    mutate.exec("INSERT INTO users (id, username) VALUES (2, 'bob')");
    mutate.close();

    const checksumPath = `${outPath}.sha256`;
    const originalChecksum = fs.readFileSync(checksumPath, "utf8");
    fs.writeFileSync(checksumPath, `${"0".repeat(64)}  snap.db\n`, "utf8");
    const badChecksum = run(["restore", outPath, "--db", dbPath, "--yes"]);
    assert.notEqual(badChecksum.status, 0);
    assert.equal(userCount(dbPath), 2);
    fs.writeFileSync(checksumPath, originalChecksum, "utf8");

    fs.rmSync(checksumPath, { force: true });
    const bytes = fs.readFileSync(outPath);
    fs.writeFileSync(outPath, bytes.subarray(0, Math.floor(bytes.length / 2)));
    const corrupted = run(["restore", outPath, "--db", dbPath, "--yes"]);
    assert.notEqual(corrupted.status, 0);
    assert.equal(userCount(dbPath), 2);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("--keep 只轮换默认命名的历史快照并保留最新指定份数", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bintier-center-backup-keep-"));
  try {
    const dbPath = path.join(dir, "et.db");
    const live = createCenterDb(dbPath);
    live.close();
    const names = [
      "center-et-20260101000001.db",
      "center-et-20260101000002.db",
      "center-et-20260101000003.db",
    ];
    for (const name of names) {
      const result = run(["backup", "--db", dbPath, "--out", path.join(dir, name)]);
      assert.equal(result.status, 0, result.stderr + result.stdout);
    }
    fs.writeFileSync(path.join(dir, "notes.txt"), "keep me", "utf8");
    const rotated = run([
      "backup",
      "--db",
      dbPath,
      "--out",
      path.join(dir, "center-et-20260101000004.db"),
      "--keep",
      "2",
    ]);
    assert.equal(rotated.status, 0, rotated.stderr + rotated.stdout);
    assert.match(rotated.stdout, /pruned=2/);
    assert.equal(fs.existsSync(path.join(dir, names[0])), false);
    assert.equal(fs.existsSync(path.join(dir, `${names[0]}.sha256`)), false);
    assert.equal(fs.existsSync(path.join(dir, names[1])), false);
    assert.ok(fs.existsSync(path.join(dir, names[2])));
    assert.ok(fs.existsSync(path.join(dir, "center-et-20260101000004.db")));
    assert.ok(fs.existsSync(path.join(dir, "notes.txt")), "不得删除非快照文件");

    const custom = run([
      "backup",
      "--db",
      dbPath,
      "--out",
      path.join(dir, "manual.db"),
      "--keep",
      "1",
    ]);
    assert.notEqual(custom.status, 0, "--keep 不得作用于非约定命名的快照");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("周期调度在单次失败后继续并在停止信号后退出", async () => {
  const controller = new AbortController();
  const errors = [];
  let runs = 0;
  await runScheduledBackup(
    { everySeconds: 60 },
    {
      signal: controller.signal,
      intervalMs: 1000,
      runBackup: async () => {
        runs += 1;
        if (runs === 1) throw new Error("temporary failure");
        if (runs === 2) controller.abort();
      },
      delay: async () => {},
      output: { log() {} },
      errorOutput: {
        error(message) {
          errors.push(message);
        },
      },
    },
  );
  assert.equal(runs, 2);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /^FAIL scheduled_backup run=1 temporary failure$/);
});

test("周期调度执行真实快照备份并可在当前轮结束后停止", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bintier-center-backup-schedule-"));
  try {
    const dbPath = path.join(dir, "et.db");
    const live = createCenterDb(dbPath);
    live.close();
    const outDir = path.join(dir, "backups");
    const controller = new AbortController();
    const messages = [];
    await runScheduledBackup(
      { db: dbPath, outDir, keep: 1, everySeconds: 60 },
      {
        signal: controller.signal,
        output: {
          log(message) {
            messages.push(message);
            controller.abort();
          },
        },
        errorOutput: {
          error(message) {
            assert.fail(message);
          },
        },
      },
    );
    assert.equal(messages.length, 1);
    assert.match(messages[0], /^OK backup /);
    const snapshots = fs
      .readdirSync(outDir)
      .filter((name) => /^center-et-\d{14}\.db$/.test(name));
    assert.equal(snapshots.length, 1);
    assert.ok(fs.existsSync(path.join(outDir, `${snapshots[0]}.sha256`)));
    assert.equal(userCount(path.join(outDir, snapshots[0])), 1);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("周期调度拒绝固定输出文件与非法间隔", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "bintier-center-backup-args-"));
  try {
    const fixed = run([
      "backup",
      "--every",
      "60",
      "--out",
      path.join(dir, "fixed.db"),
    ]);
    assert.notEqual(fixed.status, 0);
    assert.match(fixed.stderr, /--every 不能与固定文件名 --out 同时使用/);
    for (const value of ["0", "1.5", "604801"]) {
      const invalid = run(["backup", "--every", value]);
      assert.notEqual(invalid.status, 0, value);
      assert.match(invalid.stderr, /--every 必须是 1\.\.604800 的整数秒/);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
