import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

import { linkedIssues } from "./check_pr.mjs";

const required = ["Windows npm and Cargo checks", "Windows NSIS package check"];
const filled = v => typeof v === "string" && !!v.trim() && !/^(待定|待补|TODO|TBD|[-?]+)$/i.test(v.trim());
const positive = n => Number.isSafeInteger(n) && n > 0;
const sha = v => typeof v === "string" && /^[a-f0-9]{40}$/.test(v);
function time(value) {
  if (!filled(value) || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(Z|[+-]\d\d:\d\d)$/.test(value)) return NaN;
  const date = new Date(value.slice(0, 19) + "Z");
  if (!Number.isFinite(+date) || date.toISOString().slice(0, 19) !== value.slice(0, 19)) return NaN;
  return Date.parse(value);
}

export function inspect(plan, head, now = Date.now()) {
  const errors = [], rows = [];
  const check = (ok, message) => { if (!ok) errors.push(message); };
  check(positive(plan.issue), "缺 Issue 编号");
  for (const key of ["owner", "worktree", "goal", "exclude"])
    check(filled(plan[key]), "缺 " + key);
  check(["L0", "L1", "L2"].includes(plan.risk), "风险档不明");
  const start = time(plan.start), end = time(plan.end);
  const days = ["task", "decision", "spike", "feature"].includes(plan.kind) ? 2 : 1;
  check(start <= now && now < end && end - start <= days * 86400000,
    `时间盒无效、未开始、已过期或超过 ${days} 天`);
  check(Array.isArray(plan.requires), "须列前置条件，无则 []");
  for (const dep of plan.requires ?? [])
    check(filled(dep.name) && dep.passed === true && filled(dep.proof), "前置未证实");

  const items = new Map();
  function add(item, prefix) {
    const id = item.id;
    if (typeof id !== "string" || !new RegExp("^" + prefix + "[1-9][0-9]*$").test(id)
        || items.has(id)) {
      errors.push("编号无效或重复");
      return;
    }
    check(filled(item.expect) && filled(item.method), id + " 缺预期或验证方法");
    items.set(id, item);
  }
  check(Array.isArray(plan.criteria) && plan.criteria.length, "缺完成检查");
  for (const item of plan.criteria ?? []) add(item, "A");
  if (head === undefined) return { errors, rows };

  check(sha(head), "需要完整提交 SHA");
  check(Array.isArray(plan.history), "缺验收历史");
  const last = new Map();
  // 发现与复核按时间追加，避免下一轮只看本轮新问题。
  for (const event of plan.history ?? []) {
    if (event.status === "open") {
      add(event, "R");
    } else {
      check(items.has(event.id) && ["pass", "fail", "pending"].includes(event.status)
        && sha(event.sha), "无效验收记录");
    }
    last.set(event.id, event);
  }
  for (const [id, item] of items) {
    const e = last.get(id);
    let state = "未验";
    if (e?.status === "open") state = "待返修";
    else if (e && e.sha !== head) state = "提交已变，待复核";
    else if (e?.status === "fail") state = "失败";
    else if (e?.status === "pass") {
      state = !filled(e.proof) ? "缺证据" : "有通过记录";
      if (!filled(e.reviewer) || !filled(plan.owner)
          || e.reviewer.trim().toLowerCase() === plan.owner.trim().toLowerCase()) state = "缺非作者独审";
      else if (id.startsWith("R") && (!sha(e.fix) || !filled(e.regression))) state = "缺修复提交或回归证据";
    }
    rows.push([id, item.expect, state]);
    check(state === "有通过记录", id + " " + state);
  }
  return { errors, rows };
}

export function remoteErrors(plan, head, pr) {
  const errors = [];
  if (!positive(plan.issue) || !positive(plan.pr) || pr.number !== plan.pr || pr.state !== "OPEN" || pr.isCrossRepository !== false
      || pr.baseRefName !== "main"
      || !linkedIssues(pr.body).includes(String(plan.issue)))
    errors.push("PR 编号、状态、基线或 Issue 关联不符");
  if (!sha(head) || pr.headRefOid !== head) errors.push("远端提交不符");
  const checks = pr.statusCheckRollup ?? [];
  for (const name of required) {
    const matches = checks.filter(c => c?.name === name);
    if (matches.length !== 1 || matches[0].workflowName !== "Tauri Windows CI"
        || matches[0].status !== "COMPLETED" || matches[0].conclusion !== "SUCCESS")
      errors.push(name + " 缺失、重复、来源不符或未成功");
  }
  return errors;
}

function main([mode, file, head, ...extra]) {
  if (extra.length || !file || !(mode === "start" ? head === undefined : ["audit", "live"].includes(mode) && sha(head)))
    throw Error("用法 start 文件 | audit 文件 SHA | live 文件 SHA");
  const plan = JSON.parse(readFileSync(file, "utf8").replace(/^\uFEFF/, ""));
  const { errors, rows } = inspect(plan, head);
  console.log(positive(plan.issue) ? "#" + plan.issue : "?", mode, head ?? "");
  if (rows.length) console.table(rows.map(([编号, , 状态]) => ({ 编号, 状态 })));
  if (mode === "live") {
    if (!positive(plan.pr)) throw Error("缺 PR 编号");
    const data = execFileSync("gh", ["pr", "view", String(plan.pr), "--repo",
      "Sprink1eT/adaptive-window-manager", "--json", "number,state,isCrossRepository,baseRefName,body,headRefOid,statusCheckRollup"],
      { encoding: "utf8", timeout: 30000, stdio: ["ignore", "pipe", "ignore"] });
    errors.push(...remoteErrors(plan, head, JSON.parse(data)));
  }
  for (const e of errors) console.error("! " + e);
  console.log(mode === "live" ? "含远端快照，仅核两项必需 CI" : "离线，未核远端",
    errors.length ? "有缺口" : "所查字段齐全", "不代表放行");
  if (errors.length) process.exitCode = 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { main(process.argv.slice(2)); }
  catch { console.error("检查未完成，请核对命令、输入文件和远端连接"); process.exitCode = 2; }
}
