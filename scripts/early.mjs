// 仓库根运行。只核对当前工作树，不访问桌面和远端。
import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const contract = "docs/tasks/77-ipc-contract.md";
const fixture = "app/ui/src/ipc/fixtures/";

export const isFixture = path => path.startsWith(fixture) && path.endsWith(".json");

export function classify(files, mode) {
  if (!["contract", "work"].includes(mode)) throw Error("须声明 contract 或 work");
  if (!files.length) throw Error("没有差异");
  const notes = [];
  const inScope = p => p === contract || isFixture(p);
  if (mode === "contract") {
    if (files.some(p => !inScope(p))) throw Error("契约单混入其他文件，先拆分");
    if (!files.includes(contract)) throw Error("缺契约文档变更");
    if (!files.some(isFixture)) notes.push("无样例变化，核实是否需要同步");
  } else if (files.some(inScope)) {
    // #562 接线也会更新登记状态，不能凭路径推断有跨端语义变化。
    notes.push("核对已合入契约。仅登记接线状态可继续，新增或改变字段语义须先拆契约单");
  }
  if (files.some(p => /^(\.agents\/skills\/|AGENTS\.md$)/.test(p)))
    notes.push("行为指令有变化，核对盲评范围");
  if (files.some(p => /smart_tray|window_comfort|wm-win|\/ipc\//.test(p)))
    notes.push("核对风险档与真机范围，不用离线结果代替交互证据");
  return notes;
}

export function checkTap(report) {
  function count(key) {
    const rows = [...report.matchAll(new RegExp("^# " + key + " (\\d+)\\r?$", "gm"))];
    if (rows.length !== 1) throw Error("测试摘要缺失或重复：" + key);
    return Number(rows[0][1]);
  }
  const n = count("tests");
  if (!n || /^\s*1\.\.0(?:\s|$)/m.test(report) || count("pass") !== n ||
      ["fail", "skipped", "cancelled", "todo"].some(k => count(k)))
    throw Error("脚本测试为空、跳过或未全过");
  return n;
}

export function checkFiles(tests) {
  for (const file of ["evidence", "check_repo_invariants", "native-loop", "offline-loop", "pr-follow", "early", "skill-eval", "check_pr", "check_offline"]) {
    if (!tests.includes(file + ".test.mjs")) throw Error("缺少测试 " + file);
  }
}

// 不从调用者继承测试分片、用例过滤器或嵌套测试环境。Windows 环境键不区分大小写。
export function childEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) => !/^(NODE_OPTIONS|NODE_TEST_CONTEXT)$/i.test(key)));
}

const run = (bin, ...args) => execFileSync(bin, args, {
  env: childEnv(process.env),
  encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
});
const git = (...args) => run("git", ...args);
const paths = (...args) => git(...args).split("\0").filter(Boolean);
const diff = (...args) => paths("diff", "--no-renames", "--name-only", "-z", ...args, "--");

export function runScriptChecks() {
  const tests = readdirSync("scripts").filter(p => p.endsWith(".test.mjs"));
  checkFiles(tests);
  console.log(run(process.execPath, "scripts/check_repo_invariants.mjs").trim());
  const report = run(process.execPath, "--test", "--test-reporter=tap", ...tests.map(f => "scripts/" + f));
  return checkTap(report);
}

function main([base, mode, ...extra]) {
  if (!/^[a-f0-9]{40}$/.test(base) || !mode || extra.length || git("rev-parse", "--show-prefix").trim())
    throw Error("在仓库根运行 node scripts/early.mjs 基线完整SHA contract|work");
  const head = git("rev-parse", "HEAD").trim();
  git("merge-base", "--is-ancestor", base, head);
  if (paths("ls-files", "--unmerged", "-z").length) throw Error("存在未决冲突");
  // 防止未暂存的反向修改掩盖已暂存或已提交的越界内容。
  const layers = [[base, "HEAD"], ["--cached"], []];
  const files = [...new Set([...layers.flatMap(a => diff(...a)),
    ...paths("ls-files", "--others", "--exclude-standard", "-z")])];
  console.log({ base, head, mode, paths: files.length, notes: classify(files, mode) });
  for (const args of layers) git("diff", "--check", ...args);
  const n = runScriptChecks();
  if (git("rev-parse", "HEAD").trim() !== head) throw Error("检查中 HEAD 变化，结果作废");
  console.log("本地预检通过，脚本测试 " + n + " 项。未核产品、远端、独审或发布。");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { main(process.argv.slice(2)); }
  catch (e) { console.error(e.stdout?.slice(-2400) ?? "", e.message); process.exitCode = 1; }
}
