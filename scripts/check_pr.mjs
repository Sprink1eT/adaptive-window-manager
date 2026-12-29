import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { classify, isFixture } from "./early.mjs";

const lockFile = /(?:^|\/)(?:package-lock\.json|Cargo\.lock|uv\.lock)$/;

export function addedPackages(files, read) {
  const added = new Set();
  function packages(path, ref) {
    const text = read(ref, path);
    if (!text) return [];
    if (path.endsWith(".json")) {
      return Object.keys(JSON.parse(text).packages)
        .filter(key => key.includes("node_modules/")).map(key => key.split("node_modules/").at(-1));
    }
    // Cargo 和 uv 生成的锁文件每个包一个独立小节。仅更新版本不会新增名称。
    return text.split(/^\[\[package\]\]\s*$/m).slice(1)
      .map(part => part.match(/^name = "([^"]+)"\s*$/m)?.[1]).filter(Boolean);
  }
  for (const path of files.filter(f => lockFile.test(f))) {
    const before = new Set(packages(path, "HEAD^1"));
    for (const name of packages(path, "HEAD")) if (!before.has(name)) added.add(name);
  }
  return [...added].sort();
}

export function reviewMetadata({ title, body, base, head, draft }, files, additions = []) {
  const errors = [];
  const text = (body ?? "").replace(/<!--[\s\S]*?-->/g, "").replace(/```[\s\S]*?```/g, "");
  const issues = [...text.matchAll(/\b(?:refs|closes|fixes)\s+#([1-9]\d*)\b/gi)].map(m => m[1]);
  if (base.ref !== "main" || !issues.length) errors.push("目标为 main，正文关联 Refs / Closes / Fixes #编号");
  const branch = head.ref.match(/^[^/]+\/([1-9]\d*)-.+$/);
  if (!/^batch\/.+/.test(head.ref) && (!branch || !issues.includes(branch[1]))) {
    errors.push("分支 <类型>/<关联编号>-<模块> 或 batch/<批次名>");
  }
  const risk = text.match(/^[ \t]*风险档[ \t]*[:：][ \t]*(L[012])\b/m)?.[1];
  if (!risk) errors.push("缺风险档 L0/L1/L2");
  const field = name => text.match(new RegExp("^[ \\t]*" + name + "[ \\t]*[:：][ \\t]*(.*)$", "m"))?.[1].trim();
  const required = ["变更及原因", "验证", "未验项", "完成者"];
  if (additions.length) required.push("新增依赖理由");
  if (draft === false) required.push("独立验收");
  for (const name of required) {
    const value = field(name);
    if (!value || /^(?:TBD|TODO|待补|待定|[-?]+)$/i.test(value)) {
      errors.push("缺 " + name + (name === "新增依赖理由" ? " " + additions.join(", ") : ""));
    }
  }
  const receipt = field("独立验收");
  if (draft === false && receipt && !receipt.match(/\b[a-f0-9]{40}\b/g)?.includes(head.sha)) {
    errors.push("独立验收须含当前完整头 SHA");
  }
  const sensitive = [
    /^app\/src-tauri\/capabilities\//i,
    /^app\/src-tauri\/src\/(?:smart_tray_host\/control|runtime\/auto_fit\/prewrite|ipc\/auto_fit_auth)(?:\.rs$|\/)/,
    /^app\/ui\/src\/ipc\/(?:real|group-policy)\.ts$/,
    /^src\/wm\/(?:capture_policy|capture|vlm|winapi|_winapi_[^/]+|window_owner|arrange\/_runner_optional|ui\/stack_(?:preview|transition))\.py$/,
    /^app\/src-tauri\/crates\/wm-win\/src\/(?:window_write|window_restore|window_visibility|window_actions|process_privacy|hotkey|selection|elevation|tray_session\/control|smart_tray\/(?:activation|ui\/(?:groups|manage)))(?:\.rs$|\/)/,
    /^app\/src-tauri\/crates\/wm-(?:core\/src\/elevation|store\/src\/preview_privacy)(?:\.rs$|\/)/,
  ];
  if (risk !== "L2" && files.some(f => sensitive.some(pattern => pattern.test(f)))) {
    errors.push("窗口权限、写入、隐私、焦点和热键边界须为 L2");
  }
  if (files.some(isFixture) || title.includes("契约变更")) {
    if (!title.includes("契约变更") || risk !== "L2") errors.push("契约变更须标 L2，标题含“契约变更”");
    try { classify(files, "contract"); }
    catch (e) { errors.push(e.message); }
  }
  return errors;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { pull_request: pr } = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
  // pull_request 默认检出合并树，第一父提交是事件发生时的目标分支。
  const files = execFileSync("git", ["diff", "--no-renames", "--name-only", "-z", "HEAD^1", "HEAD"],
    { encoding: "utf8" }).split("\0").filter(Boolean);
  const additions = addedPackages(files, (ref, path) => {
    const git = args => execFileSync("git", args, { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
    if (!git(["ls-tree", "-z", ref, "--", ":(literal)" + path])) return "";
    return git(["show", ref + ":" + path]);
  });
  const errors = reviewMetadata(pr, files, additions);
  for (const e of errors) console.error(e);
  if (errors.length) process.exitCode = 1;
}
