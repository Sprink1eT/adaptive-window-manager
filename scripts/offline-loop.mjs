import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const valid = value => typeof value === "string" && !!value.trim();
const count = n => Number.isSafeInteger(n) && n > 0;
function time(s) {
  if (!valid(s) || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(Z|[+-]\d\d:\d\d)$/.test(s)) return NaN;
  const date = new Date(s.slice(0, 19) + "Z");
  return Number.isFinite(+date) && date.toISOString().startsWith(s.slice(0, 19)) ? Date.parse(s) : NaN;
}
function requireFact(ok, reason) {
  if (!ok) throw Error(reason);
}

// 只算下一步，清单中的文字永不作为命令执行。
export function assess(plan, now = Date.now()) {
  try {
    const { tasks, history, limit, reserveMinutes, signal } = plan;
    requireFact(signal === "continue", "停止信号或未确认继续");
    const end = time(plan.end) - reserveMinutes * 60000;
    requireFact(count(reserveMinutes) && time(plan.start) <= now && now < end, "时间盒无效或已到收尾");
    requireFact(Array.isArray(history) && count(limit) && history.length <= limit, "无有效剩余次数");
    requireFact(Array.isArray(tasks) && tasks.length && tasks.length <= 3, "试点限一至三个任务");
    const byId = new Map(), trees = new Set();
    for (const t of tasks) {
      requireFact(count(t.issue) && !byId.has(t.issue) && valid(t.tree)
        && !trees.has(t.tree.trim().toLowerCase()), "重复或无效 Issue / 工作树");
      requireFact(["L0","L1"].includes(t.risk) && valid(t.scope) && valid(t.owner)
        && valid(t.model) && count(t.minutes) && t.offline === true, "未确认离线低风险范围或预算");
      if (t.risk === "L1") requireFact(valid(t.reviewer) && valid(t.reviewModel)
        && t.reviewer.trim().toLowerCase() !== t.owner.trim().toLowerCase(), "缺独审人或模型");
      requireFact(Array.isArray(t.after) && t.after.every(id => byId.has(id)), "依赖必须在前");
      trees.add(t.tree.trim().toLowerCase());
      byId.set(t.issue, { t, state: "work", failures: 0 });
    }
    for (const e of history) {
      const row = byId.get(e.issue);
      requireFact(row && ["work","review"].includes(row.state) && e.phase === row.state
        && row.t.after.every(id => byId.get(id).state === "done"), "清单外、重复、阶段或依赖错误");
      const review = e.phase === "review";
      requireFact(e.actor === (review ? row.t.reviewer : row.t.owner)
        && e.model === (review ? row.t.reviewModel : row.t.model), "执行者或模型越界");
      requireFact(["running","pass","fail","hold"].includes(e.result), "未知结果");
      requireFact(e.result === "running" || valid(e.proof), "缺少结果依据");
      if (e.result === "running") row.state = "running";
      if (e.result === "hold") row.state = "hold";
      if (e.result === "fail") row.state = ++row.failures >= 2 ? "hold" : "work";
      if (e.result === "pass") row.state = !review && row.t.risk === "L1" ? "review" : "done";
    }
    const rows = [...byId.values()];
    // 试点只建议串行启动。已有并行也要完整计次，先收齐结果。
    requireFact(!rows.some(r => r.state === "running" && !(now < time(r.t.deadline))),
      "在途任务已到期或截止时间无效，立即通知安全停止");
    requireFact(!rows.some(r => r.state === "running"), "存在在途工作，等待回报后重核");
    for (const r of rows) {
      if (r.state === "done") continue;
      r.calls = r.state === "work" && r.t.risk === "L1" ? 2 : 1;
      if (r.t.after.some(id => byId.get(id).state === "hold") || now + r.calls * r.t.minutes * 60000 >= time(r.t.deadline)
        || !Number.isFinite(time(r.t.deadline))) r.state = "hold";
    }
    const held = rows.filter(r => r.state === "hold").map(r => r.t.issue);
    const next = rows.sort((a,b) => Number(b.state === "review") - Number(a.state === "review")).find(r => ["work","review"].includes(r.state)
      && r.t.after.every(id => byId.get(id).state === "done")
      && history.length + r.calls <= limit
      && now + r.calls * r.t.minutes * 60000 < Math.min(end, time(r.t.deadline)));
    const remaining = limit - history.length;
    if (!next) return { action: rows.every(r => r.state === "done") ? "complete" : "stop",
      reason: "收尾，已完成或无可启动项", remaining, held };
    const { t, state } = next;
    return { action: "candidate", issue: t.issue, phase: state, remaining, held,
      actor: state === "review" ? t.reviewer : t.owner, model: state === "review" ? t.reviewModel : t.model };
  } catch (error) {
    return { action: "stop", reason: error.message };
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const result = assess(JSON.parse(readFileSync(process.argv[2], "utf8").replace(/^\uFEFF/, "")));
    console.log(JSON.stringify(result));
    if (result.action === "stop") process.exitCode = 1;
  } catch {
    console.error("清单读取失败，停止");
    process.exitCode = 2;
  }
}
