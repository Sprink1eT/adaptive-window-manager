import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { childEnv, runScriptChecks } from "./early.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export function offlineChecks(version, run, platform = process.platform) {
  if (version !== "24.15.0") throw new Error("需要 Node.js 24.15.0");
  run(".", process.execPath, ["scripts/check_offline.mjs", "--scripts"]);
  for (const script of ["lint", "test", "build"]) run("app", "npm", ["run", script]);

  // 平台层的部分测试操作桌面，不能把 --workspace 当作本机离线检查。
  const crates = ["--locked", "--offline", "-p", "wm-core", "-p", "wm-store"];
  run("app/src-tauri", "cargo", ["fmt", "--all", "--", "--check"]);
  run("app/src-tauri", "cargo", ["clippy", ...crates, "--all-targets", "--", "-D", "warnings"]);
  run("app/src-tauri", "cargo", ["test", ...crates, "--no-fail-fast"]);
  // Linux 构建不会链接 Win32 适配器，只运行编译进库的可移植测试。
  if (platform === "linux") {
    run("app/src-tauri", "cargo", ["test", "--locked", "--offline", "-p", "wm-win", "--lib"]);
  }
  run(".", "git", ["diff", "--check", "HEAD"]);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv[2] === "--scripts") {
    process.chdir(root);
    console.log("脚本检查通过", runScriptChecks());
  } else offlineChecks(process.versions.node, (dir, command, args) => {
    console.log(dir, command, ...args);
    execFileSync(command, args, {
      cwd: resolve(root, dir), stdio: "inherit",
      env: { ...childEnv(process.env), npm_config_offline: "true", CARGO_NET_OFFLINE: "true" },
      shell: process.platform === "win32" && command === "npm",
    });
  });
}
