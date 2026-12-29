import assert from "node:assert/strict";
import test from "node:test";
import { offlineChecks } from "./check_offline.mjs";

test("工具链不符或任一检查失败立即停止", () => {
  let calls = 0;
  assert.throws(() => offlineChecks("24.14.0", () => calls++), /24.15.0/);
  assert.equal(calls, 0);
  assert.throws(() => offlineChecks("24.15.0", () => { calls++; throw Error("failed"); }), /failed/);
  assert.equal(calls, 1);
});

test("本机只执行离线测试，不运行 Windows 平台或安装命令", () => {
  const steps = [];
  offlineChecks("24.15.0", (dir, command, args) => steps.push({ dir, command, args }), "win32");
  assert.deepEqual(steps[0], { dir: ".", command: process.execPath, args: ["scripts/check_offline.mjs", "--scripts"] });
  const cargo = steps.filter(s => s.command === "cargo" && s.args[0] !== "fmt");
  assert.deepEqual(cargo.map(s => s.args[0]), ["clippy", "test"]);
  for (const { args } of cargo) {
    assert.deepEqual(args.slice(1, 7), ["--locked", "--offline", "-p", "wm-core", "-p", "wm-store"]);
    assert.equal(args.includes("--workspace"), false);
    assert.equal(args.includes("wm-win"), false);
  }
  assert.deepEqual(steps.filter(s => s.command === "npm").map(s => s.args.join(" ")),
    ["run lint", "run test", "run build"]);
});

test("仅 Linux 可追加不含 Win32 实现的平台库测试", () => {
  for (const platform of ["linux", "win32", "darwin"]) {
    const extra = [];
    offlineChecks("24.15.0", (_, command, args) => {
      if (command === "cargo" && args.includes("wm-win")) extra.push(args);
    }, platform);
    assert.deepEqual(extra, platform === "linux"
      ? [["test", "--locked", "--offline", "-p", "wm-win", "--lib"]] : []);
  }
});
