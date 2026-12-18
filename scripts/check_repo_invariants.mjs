// 仓库结构与规则不变量门禁（替代 AGENTS.md 中的可机械化口头约定）。
// 零外部依赖，在本地与 Tauri Windows CI（Node 24）均可直接运行。

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MAX_SOURCE_LINES = 600;

// 既有历史超标文件的棘轮基线：只许缩减，不许继续膨胀；任何新文件一律不得超过 600 行。
const LEGACY_LINE_RATCHET = new Map([
  ["app/ui/src/auto-fit/toast-controller.ts", 1117],
  ["app/ui/src/auto-fit/offline-210-toast-timer.test.ts", 749],
  ["app/src-tauri/src/ipc/types.rs", 687],
  ["app/src-tauri/src/runtime/tests/auto_fit.rs", 652],
  ["app/src-tauri/src/runtime/tests/auto_fit_toast_service.rs", 604],
  ["app/src-tauri/src/runtime/tests/demo.rs", 612],
  ["app/src-tauri/crates/wm-win/src/window_observation/tests_cycle.rs", 889],
]);

const FORBIDDEN_TRACKED_EXT = /\.(env|db|sqlite|sqlite3|exe|pem|key)$/i;
const FORBIDDEN_BASENAME = /^\.env(\..+)?$/i;

function toPosix(relPath) {
  return relPath.split(path.sep).join("/");
}

function walkFiles(dir, extensions, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, extensions, out);
    } else if (extensions.some((ext) => entry.name.endsWith(ext))) {
      out.push(full);
    }
  }
  return out;
}

function checkFileLineLimits(errors) {
  const roots = [
    { dir: path.join(REPO_ROOT, "app/ui/src"), exts: [".ts", ".tsx"] },
    { dir: path.join(REPO_ROOT, "app/src-tauri/src"), exts: [".rs"] },
    { dir: path.join(REPO_ROOT, "app/src-tauri/crates"), exts: [".rs"] },
  ];

  for (const { dir, exts } of roots) {
    for (const file of walkFiles(dir, exts)) {
      const rel = toPosix(path.relative(REPO_ROOT, file));
      const content = fs.readFileSync(file, "utf8").replace(/\r?\n$/, "");
      const lines = content.length === 0 ? 0 : content.split(/\r?\n/).length;
      const limit = LEGACY_LINE_RATCHET.get(rel) ?? MAX_SOURCE_LINES;
      if (lines > limit) {
        errors.push(`[line-limit] ${rel}: ${lines} 行超过上限 ${limit} 行`);
      }
    }
  }
}

function checkWmCoreZeroDeps(errors) {
  const cargoPath = path.join(REPO_ROOT, "app/src-tauri/crates/wm-core/Cargo.toml");
  const content = fs.readFileSync(cargoPath, "utf8");
  const lines = content.split(/\r?\n/);
  let inDeps = false;
  for (const raw of lines) {
    const line = raw.replace(/#.*$/, "").trim();
    if (!line) continue;
    if (line.startsWith("[")) {
      // 拦截 [dependencies.foo] 与 [target.<cfg>.dependencies.foo] 形式的依赖子表。
      if (
        /^\[dependencies\.[^\]]+\]$/.test(line) ||
        /^\[target\..*\.dependencies\.[^\]]+\]$/.test(line)
      ) {
        errors.push(`[wm-core-pure] wm-core 不得引入运行期依赖子表：${line}`);
        inDeps = false;
        continue;
      }
      inDeps = line === "[dependencies]" || /^\[target\..*\.dependencies\]$/.test(line);
      continue;
    }
    if (inDeps) {
      errors.push(`[wm-core-pure] wm-core 不得引入运行期依赖：${line}`);
    }
  }
}

function checkVersionSync(errors) {
  const pkg = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, "app/package.json"), "utf8"),
  );
  const tauriConf = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, "app/src-tauri/tauri.conf.json"), "utf8"),
  );
  const cargoToml = fs.readFileSync(
    path.join(REPO_ROOT, "app/src-tauri/Cargo.toml"),
    "utf8",
  );
  const wsBlock = cargoToml.match(/\[workspace\.package\]([\s\S]*?)(\n\[|$)/);
  const cargoVer = wsBlock?.[1].match(/^\s*version\s*=\s*"([^"]+)"/m)?.[1];

  if (!cargoVer) {
    errors.push("[version-sync] 无法解析 app/src-tauri/Cargo.toml 的 workspace.package.version");
    return;
  }
  if (pkg.version !== cargoVer || tauriConf.version !== cargoVer) {
    errors.push(
      `[version-sync] 版本号不一致：package.json=${pkg.version}, Cargo.toml=${cargoVer}, tauri.conf.json=${tauriConf.version}`,
    );
  }
}

function checkForbiddenTrackedFiles(errors) {
  const stdout = execFileSync("git", ["-c", "core.quotePath=false", "ls-files"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  for (const rel of stdout.split(/\r?\n/).filter(Boolean)) {
    const base = path.basename(rel);
    if (FORBIDDEN_TRACKED_EXT.test(base) || FORBIDDEN_BASENAME.test(base)) {
      errors.push(`[forbidden-artifact] 禁止跟踪敏感或构建产物文件：${rel}`);
    }
  }
}

function checkCoreMarkdownLinks(errors) {
  const files = [
    "AGENTS.md",
    "docs/README.md",
    "docs/process/workflow.md",
    "docs/process/ai-roles.md",
    "docs/process/model-tiers.md",
    "docs/process/safety-guardrails.md",
    "docs/process/windows-desktop-acceptance.md",
  ];
  const linkRe = /\[[^\]]*\]\(([^)]+)\)/g;

  for (const rel of files) {
    const abs = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(abs)) {
      errors.push(`[doc-links] 缺少核心文档：${rel}`);
      continue;
    }
    const text = fs.readFileSync(abs, "utf8");
    for (const match of text.matchAll(linkRe)) {
      const target = match[1].trim();
      if (/^(https?:|mailto:|#)/i.test(target)) continue;
      const targetPath = target.split("#")[0];
      if (!targetPath) continue;
      const resolved = path.resolve(path.dirname(abs), targetPath);
      if (!fs.existsSync(resolved)) {
        errors.push(`[doc-links] ${rel} 包含失效链接：${target}`);
      }
    }
  }
}

export function runAllChecks() {
  const errors = [];
  checkFileLineLimits(errors);
  checkWmCoreZeroDeps(errors);
  checkVersionSync(errors);
  checkForbiddenTrackedFiles(errors);
  checkCoreMarkdownLinks(errors);
  return errors;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = runAllChecks();
  if (errors.length > 0) {
    console.error(`仓库不变量检查失败（${errors.length} 项）：`);
    for (const err of errors) console.error(`  - ${err}`);
    process.exit(1);
  }
  console.log("仓库不变量检查全部通过（行数上限、wm-core 零依赖、版本一致、产物隔离、文档链接）。");
}
