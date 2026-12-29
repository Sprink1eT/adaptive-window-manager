// 仓库结构与规则不变量门禁。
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

export function checkFileLineLimits(errors, root = REPO_ROOT) {
  const roots = [
    { dir: path.join(root, "app/ui/src"), exts: [".ts", ".tsx", ".css"] },
    { dir: path.join(root, "app/src-tauri/src"), exts: [".rs"] },
    { dir: path.join(root, "app/src-tauri/crates"), exts: [".rs"] },
    { dir: path.join(root, "app/src-tauri/examples"), exts: [".rs"] },
    { dir: path.join(root, "app/src-tauri/tests"), exts: [".rs"] },
  ];

  for (const { dir, exts } of roots) {
    for (const file of walkFiles(dir, exts)) {
      const rel = toPosix(path.relative(root, file));
      const content = fs.readFileSync(file, "utf8").replace(/\r?\n$/, "");
      const lines = content.length === 0 ? 0 : content.split(/\r?\n/).length;
      const limit = LEGACY_LINE_RATCHET.get(rel) ?? MAX_SOURCE_LINES;
      if (lines > limit) {
        errors.push(`[line-limit] ${rel}: ${lines} 行超过上限 ${limit} 行`);
      }
    }
  }
}

export function checkWmCoreZeroDeps(content, errors) {
  // 合并 Cargo 的表名与点键，空表及 dev-dependencies 不引入运行或构建依赖。
  const dependency = /^(?:build[-_])?dependencies(?:\.|\s*=(?!\s*\{\s*\}\s*(?:[,}]|$)))/;
  const target = /^target\.(?:'[^']+'|"(?:\\.|[^"\\])+"|[\w-]+)\./;
  let table = "";
  for (const raw of content.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, "").trim().replace(/\s*\.\s*/g, ".")
      .replace(/["'](target|(?:build[-_])?dependencies)["']/g, "$1");
    if (!line) continue;
    const header = line.match(/^\[\s*(.*?)\s*\]$/);
    if (header) table = header[1];
    const key = header ? table : table ? table + "." + line : line;
    // [target] 下也可把整个目标声明写成内联表。
    const inline = /^target(?:\.|\s*=)/.test(key)
      && [...key.matchAll(/[,{]/g)].some(m => dependency.test(key.slice(m.index + 1).trimStart()));
    if (dependency.test(key.replace(target, "")) || inline) {
      errors.push(`[wm-core-pure] wm-core 不得引入运行或构建依赖：${raw.trim()}`);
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

function trackedFiles() {
  const stdout = execFileSync("git", ["ls-files", "-z"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  return new Set(stdout.split("\0").filter(Boolean));
}

// 现有图标、设计稿与历史样片不为其它截图开放整个 docs 目录。
const imageAssets = [
  /^app\/src-tauri\/icons\/icon\.png$/,
  /^docs\/design\/app-icon\/(?:preview-(?:sizes|tray-zoom)|explore\/(?:1-concepts|2-colors|3-plate|4-dots))\.png$/,
  /^docs\/design\/v04\/round6\/ui\/frames\/m[235]-c\.png$/,
  /^docs\/archive\/v0\.2-capability-b\/review\/38-preview\/arrange-preview-(?:1280x800|640x480)-(?:light|dark)\.png$/,
];

export function checkForbiddenTrackedFiles(files, errors) {
  for (const rel of files) {
    const base = path.posix.basename(rel);
    if (FORBIDDEN_TRACKED_EXT.test(base) || FORBIDDEN_BASENAME.test(base)
      || /(?:^|\/)(?:screenshots\/|survey\/.*\.(?:csv|jsonl?|tsv|xlsx?|txt|parquet)$)/i.test(rel)
      || (/\.(?:png|jpe?g|bmp|webp|gif|tiff?|heic|avif)$/i.test(base) && !imageAssets.some(re => re.test(rel)))) {
      errors.push(`[forbidden-artifact] 禁止跟踪敏感或构建产物文件：${rel}`);
    }
  }
}

export function checkWebviewPermissions(files, read, errors) {
  const prefix = "app/src-tauri/capabilities/";
  const expected = new Map([["default", "main"], ["auto-fit-toast", "auto-fit-toast"]]);
  for (const rel of files) {
    // Tauri 会把目标平台配置合入主配置，单独检查主文件无法看见权限覆盖。
    const platform = /^app\/src-tauri\/tauri(?:\.(?:windows|linux|macos|android|ios))?\.(?:conf\.json5?|toml)$/i;
    if (platform.test(rel) && rel !== "app/src-tauri/tauri.conf.json") {
      errors.push("[capability] 未核准的平台配置 " + rel);
    }
    if (!rel.toLowerCase().startsWith(prefix) || !/\.(?:json5?|toml)$/i.test(rel)) continue;
    const id = path.posix.basename(rel, ".json");
    if (!expected.has(id) || rel !== prefix + id + ".json") {
      errors.push("[capability] 未核准的权限文件 " + rel);
      continue;
    }
    const cap = JSON.parse(read(rel));
    if (cap.identifier !== id || cap.windows?.length !== 1 || cap.windows[0] !== expected.get(id)
      || cap.remote !== undefined || cap.webviews !== undefined || cap.local === false
      || !Array.isArray(cap.permissions) || cap.permissions.length !== 2
      || !["core:event:allow-listen", "core:event:allow-unlisten"].every(p => cap.permissions.includes(p))) {
      errors.push("[capability] 窗口和事件权限不符 " + rel);
    }
    expected.delete(id);
  }
  for (const id of expected.keys()) errors.push("[capability] 缺少 " + id);
  const { security } = JSON.parse(read("app/src-tauri/tauri.conf.json")).app;
  const csp = "default-src 'self'";
  if (security?.csp !== csp
    || (security.devCsp !== undefined && security.devCsp !== csp)
    || (security.capabilities !== undefined
      && (!Array.isArray(security.capabilities) || security.capabilities.length !== 0))
    || security.dangerousDisableAssetCspModification || security.assetProtocol?.enable
    || ["asset-protocol", "dev-csp", "dangerous-disable-asset-csp-modification"]
      .some(key => Object.hasOwn(security, key))) {
    errors.push("[capability] 请核对本地内容策略与内联权限");
  }
}

function checkCoreDocs(files, errors) {
  const required = [
    "AGENTS.md",
    "docs/README.md",
    "docs/process/workflow.md",
    "docs/process/ai-roles.md",
    "docs/process/model-tiers.md",
    "docs/process/safety-guardrails.md",
    "docs/process/windows-desktop-acceptance.md",
  ];
  for (const rel of required) {
    if (!files.has(rel)) errors.push("[doc-links] 缺少核心文档：" + rel);
  }
}

function markdown(text) {
  const anchors = new Set();
  const links = [];
  let fence, previous;
  let inComment = false;
  for (const raw of text.split(/\r?\n/)) {
    let line = raw.replace(/^ {0,3}(?:> ?)+/, "");
    const last = previous;
    previous = "";
    if (fence) {
      if (fence.test(line)) fence = null;
      continue;
    }
    const open = line.match(/^ {0,3}(`{3,}|~{3,})/);
    if (!inComment && open && !(open[1][0] === "`" && line.slice(open[0].length).includes("`"))) {
      fence = new RegExp("^ {0,3}" + open[1][0] + "{" + open[1].length + ",}\\s*$");
      continue;
    }
    if (!inComment && /^(?: {4}|\t)/.test(line)) continue;

    // 示例里的 <!-- 是字面量，只有正文中的注释才可能延续到下一行。
    let rest = line;
    line = "";
    while (rest) {
      if (inComment) {
        const end = rest.indexOf("-->");
        if (end < 0) break;
        rest = rest.slice(end + 3);
        inComment = false;
      }
      const start = rest.replace(/(`+).*?\1/g, code => " ".repeat(code.length)).indexOf("<!--");
      if (start < 0) {
        line += rest;
        break;
      }
      line += rest.slice(0, start);
      rest = rest.slice(start + 4);
      inComment = true;
    }

    // GitHub 的标题锚点保留中英文，忽略标点，重名时依次加 -1、-2。
    const heading = line.match(/^ {0,3}#{1,6}\s+(.+)/)?.[1]
      ?? (/^ {0,3}(?:=+|-+)\s*$/.test(line) ? last : "");
    previous = line.trim();
    if (heading) {
      const base = heading.replace(/\s+#+\s*$/, "").trim().toLowerCase()
        .replace(/\[([^\]]*)\]\([^)]+\)/g, "$1").replace(/<[^>]+>/g, "")
        .replace(/[^\p{L}\p{M}\p{N} _-]/gu, "").replace(/ /g, "-");
      let slug = base;
      for (let i = 1; anchors.has(slug); i++) slug = base + "-" + i;
      anchors.add(slug);
    }
    const prose = line.replace(/(`+).*?\1/g, "");
    for (const a of prose.matchAll(/<a\s+[^>]*?\b(?:name|id)=["']([^"']+)["']/gi)) anchors.add(a[1]);
    const ref = prose.match(/^ {0,3}\[[^\]]+\]:\s*(?:<([^>]+)>|(\S+))/);
    if (ref) links.push(ref[1] ?? ref[2]);
    const link = /(?<!\\)\[[^\]]*\]\(\s*(?:<([^>]+)>|((?:\\.|[^\s()\\]|\([^()]*\))+))(?:\s+["'][^"']*["'])?\s*\)/g;
    for (const m of prose.matchAll(link)) links.push(m[1] ?? m[2]);
  }
  return { anchors, links };
}

export function checkMarkdownLinks(files, read, errors) {
  const docs = new Map();
  const dirs = new Set(["."]);
  for (const file of files) {
    // 用 Git 路径核对大小写，目录链接也须有受版本控制的内容。
    for (let dir = path.posix.dirname(file); !dirs.has(dir); dir = path.posix.dirname(dir)) dirs.add(dir);
    if (/\.(?:md|markdown)$/i.test(file)) docs.set(file, markdown(read(file)));
  }
  for (const [rel, doc] of docs) {
    for (const url of doc.links) {
      if (/^(?:[a-z][\w+.-]*:|\/\/)/i.test(url)) continue;
      const [raw, fragment = ""] = url.split("#", 2);
      let dest, anchor;
      try {
        dest = decodeURIComponent(raw.split("?")[0].replace(/\\([()])/g, "$1"));
        anchor = decodeURIComponent(fragment);
      } catch {
        errors.push("[doc-links] " + rel + " 链接编码无效：" + url);
        continue;
      }
      const base = dest.startsWith("/") ? "." : path.posix.dirname(rel);
      const file = dest ? path.posix.join(base, dest).replace(/\/$/, "") : rel;
      if (dirs.has(file)) continue;
      const lines = anchor.match(/^L(\d+)(?:-L(\d+))?$/);
      if (!files.has(file)) {
        errors.push("[doc-links] " + rel + " 包含失效路径：" + url);
      } else if (lines && (!docs.has(file) || raw.includes("?plain=1"))) {
        const text = read(file);
        const count = text ? text.replace(/\r?\n$/, "").split(/\r?\n/).length : 0;
        const start = Number(lines[1]), end = Number(lines[2] ?? lines[1]);
        if (start < 1 || start > end || end > count) errors.push("[doc-links] " + rel + " 行号越界：" + url);
      } else if (anchor && docs.has(file) && !docs.get(file).anchors.has(anchor)) {
        errors.push("[doc-links] " + rel + " 包含失效锚点：" + url);
      }
    }
  }
}

export function runAllChecks() {
  const errors = [];
  checkFileLineLimits(errors);
  const cargoPath = path.join(REPO_ROOT, "app/src-tauri/crates/wm-core/Cargo.toml");
  checkWmCoreZeroDeps(fs.readFileSync(cargoPath, "utf8"), errors);
  checkVersionSync(errors);
  const files = trackedFiles();
  checkForbiddenTrackedFiles(files, errors);
  for (const file of files) if (!fs.existsSync(path.join(REPO_ROOT, file))) files.delete(file);
  checkCoreDocs(files, errors);
  checkWebviewPermissions(files, rel => fs.readFileSync(path.join(REPO_ROOT, rel), "utf8"), errors);
  checkMarkdownLinks(files, rel => fs.readFileSync(path.join(REPO_ROOT, rel), "utf8"), errors);
  return errors;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = runAllChecks();
  if (errors.length > 0) {
    console.error(`仓库不变量检查失败（${errors.length} 项）：`);
    for (const err of errors) console.error(`  - ${err}`);
    process.exit(1);
  }
  console.log("仓库不变量检查全部通过（行数上限、wm-core 零依赖、版本一致、产物隔离、窗口权限、文档链接）。");
}
