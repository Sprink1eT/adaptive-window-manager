import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, realpathSync, existsSync } from "node:fs";
import { dirname, join, relative, isAbsolute } from "node:path";
import { randomUUID, createHash } from "node:crypto";
import { pathToFileURL } from "node:url";
import { assess } from "./offline-loop.mjs";

const text = s => typeof s === "string" && !!s.trim();
const hash = s => createHash("sha256").update(s).digest("hex");
const requireOk = (ok, why) => { if (!ok) throw Error(why); };
function local(path) {
  requireOk(text(path) && isAbsolute(path) && !/^[\\/]{2}/.test(path), "须用本地绝对路径");
  const real = realpathSync(path);
  requireOk(!/^[\\/]{2}/.test(real), "禁止共享路径");
  return real;
}
function baseline(task, folder, stopped) {
  const cwd = local(task.tree);
  const outside = relative(cwd, folder);
  requireOk(isAbsolute(outside) || /^\.\.([\\/]|$)/.test(outside), "批次目录须在仓外");
  if (stopped) return cwd;
  const git = (...args) => execFileSync("git", ["--no-optional-locks", "-c", "core.fsmonitor=false",
    ...args], { cwd, encoding: "utf8", timeout: 5000, stdio: ["ignore","pipe","ignore"] }).trim();
  requireOk(!git("rev-parse", "--show-prefix") && git("rev-parse", "HEAD") === task.head &&
    !git("status", "--porcelain", "--untracked-files=normal", "--ignore-submodules=all"), "工作树或提交变化");
  return process.platform === "win32" ? cwd.toLowerCase() : cwd;
}

// 总管持有批次目录。只在派工前和收到回执后读写，本地脚本不解释模型输出。
export function step(state, input, now) {
  const { plan } = state;
  const current = plan.history.at(-1);
  const running = current?.result === "running";
  const end = (action, reason, held = []) => {
    state.closed = true;
    return { action, reason, interrupt: current?.result === "running" ? current.actor : null,
      used: plan.history.length, remaining: plan.limit - plan.history.length,
      history: plan.history, held, tasks: plan.tasks.map(t => {
        const calls = plan.history.filter(e => e.issue === t.issue);
        const last = calls.at(-1);
        const done = last?.result === "pass" && (t.risk === "L0" || last.phase === "review");
        const status = done ? "done" : held.includes(t.issue) ? "held" : last?.result === "pass" ? "review-pending" : last?.result ?? "unstarted";
        const why = status === "held" && !calls.length ? "依赖挂起或单项时间不足" : last?.proof ?? reason;
        return { issue: t.issue, head: t.head, scope: t.scope, status, attempts: calls.length, why };
      }) };
  };
  requireOk(!state.closed, "已封存");
  if (input.op === "stop" || now < state.at || now >= Date.parse(plan.end) - plan.reserveMinutes * 60000)
    return end("stop", "收到停止、时钟异常或进入收尾");
  if (running && now - state.at > 90000) return end("stop", "巡检中断，停止在途者");
  state.at = now;
  if (running) {
    if (now >= current.until) return end("stop", "已到单次时限，立即停止并核实在途者");
    if (input.op === "pulse") return { action: "wait", issue: current.issue,
      actor: current.actor, until: current.until, waitMs: Math.min(15000, current.until - now),
      elapsed: now - current.started };
    if (input.op !== "result" || input.ticket !== current.ticket || input.actor !== current.actor ||
        input.model !== current.model || !["pass","fail","hold"].includes(input.result) || !text(input.proof))
      return end("stop", "回执不匹配或缺证");
    if (input.proof.length > 1500) return end("stop", "证据摘要过长");
    Object.assign(current, { result: input.result, proof: input.proof, finished: now });
  } else if (input.op !== "init" || plan.history.length) return end("stop", "无匹配的在途项");

  const next = assess(plan, now);
  if (next.action !== "candidate") return end(next.action, next.reason, next.held);
  const task = plan.tasks.find(t => t.issue === next.issue);
  const until = Math.min(Date.parse(plan.end) - plan.reserveMinutes * 60000,
    Date.parse(task.deadline), now + task.minutes * 60000);
  const entry = { issue: task.issue, phase: next.phase, actor: next.actor, model: next.model,
    result: "running", ticket: randomUUID(), started: now, until };
  plan.history.push(entry);
  return { action: "dispatch", ...entry, scope: task.scope, head: task.head, held: next.held,
    remaining: plan.limit - plan.history.length };
}

function json(file) {
  const raw = readFileSync(file, "utf8").replace(/^\uFEFF/, "");
  requireOk(raw.length <= 262144, "输入过大");
  return JSON.parse(raw);
}
function save(file, value) {
  writeFileSync(file, JSON.stringify(value, null, 2), { flag: "wx" });
}

function checkTrees(tasks, root, stopped = false) {
  requireOk(tasks.every(t => typeof t.head === "string" && /^[a-f0-9]{40}$/.test(t.head)), "提交不完整");
  const roots = tasks.map(t => baseline(t, root, stopped));
  requireOk(new Set(roots).size === roots.length, "工作树重复");
}

export function run(folder, op) {
  const root = local(folder);
  const dir = join(root, "journal");
  // 首次落盘前也要拒绝任务树以外的其他仓库，例如总管自己的工作树。
  for (let p = root; ; p = dirname(p)) {
    requireOk(!existsSync(join(p, ".git")), "记录目录不能放进仓库");
    if (dirname(p) === p) break;
  }
  const stopped = op === "stop" || existsSync(join(root, "STOP"));
  let initial;
  if (op === "init") {
    // 先核验再独占创建记录。无效计划应当可以就地修正，已有记录仍不得抢锁。
    requireOk(!existsSync(dir), "批次已存在");
    const plan = json(join(root, "plan.json"));
    const { tasks, otherActive, occupancyProof, history } = plan;
    requireOk(Array.isArray(history) && history.length === 0, "须以空历史启动");
    requireOk(Array.isArray(tasks) && tasks.length && Array.isArray(otherActive) && text(occupancyProof)
      && otherActive.every(id => Number.isSafeInteger(id) && id > 0)
      && tasks.length + otherActive.length <= 3
      && new Set([...otherActive, ...tasks.map(t => t.issue)]).size === tasks.length + otherActive.length,
    "并行名额未核实或 Issue 重复");
    const next = assess(plan);
    requireOk(next.action === "candidate", next.reason);
    checkTrees(tasks, root, stopped);
    initial = { plan, at: Date.now(), fingerprint: hash(JSON.stringify(plan)) };
    mkdirSync(dir);
  }
  requireOk(realpathSync(dir) === dir, "记录目录不能重定向");
  // 并发或崩溃留下的 busy 不自动删除。只有取得新序号的调用才可返回派工。
  const seq = n => join(dir, n + ".json");
  let n = 0;
  while (existsSync(seq(n))) n++;
  if ((op === "init") !== (n === 0)) throw Error("批次未启动或已存在");
  const state = n ? json(seq(n-1)).state : initial;
  requireOk(!state.closed, "批次已封存");
  save(join(dir, n + ".busy"), { op });
  const { plan } = state;
  let input = { op };
  let error;
  try {
    requireOk(hash(JSON.stringify(json(join(root, "plan.json")))) === state.fingerprint, "授权清单已变");
    requireOk(Array.isArray(plan.tasks) && plan.tasks.length <= 3, "任务数异常");
    if (!stopped && !existsSync(join(root, "STOP"))) {
      if (n) checkTrees(plan.tasks, root);
      if (op === "result") input = { ...json(join(root, "result.json")), op };
    }
  } catch (e) {
    error = e.code || "清单、基线或回执异常";
    input = { op: "stop" };
  }
  if (stopped || existsSync(join(root, "STOP"))) input = { op: "stop" };
  const output = step(state, input, Date.now());
  if (error) output.reason = error;
  save(seq(n), { state, output });
  if (state.closed) save(join(root, "handoff.json"), output);
  return output;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const result = run(process.argv[3], process.argv[2]);
    console.log(JSON.stringify(result));
    if (result.action === "stop") process.exitCode = 1;
  } catch {
    console.error("停止派工并核实在途者，保留清单和记录，不自动恢复");
    process.exitCode = 2;
  }
}
