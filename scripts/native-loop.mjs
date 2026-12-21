import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, realpathSync, existsSync } from "node:fs";
import { join, relative, isAbsolute } from "node:path";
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
function baseline(task, folder) {
  const cwd = local(task.tree);
  const outside = relative(cwd, folder);
  requireOk(isAbsolute(outside) || /^\.\.([\\/]|$)/.test(outside), "批次目录须在仓外");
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
  const end = (action, reason) => {
    state.closed = true;
    return { action, reason, interrupt: current?.result === "running" ? current.actor : null,
      used: plan.history.length, remaining: plan.limit - plan.history.length,
      history: plan.history, tasks: plan.tasks.map(t => ({ issue: t.issue, head: t.head, scope: t.scope })) };
  };
  requireOk(!state.closed, "已封存");
  if (input.op === "stop" || now < state.at || now >= Date.parse(plan.end) - plan.reserveMinutes * 60000)
    return end("stop", "收到停止、时钟异常或进入收尾");
  if (running && now - state.at > 90000) return end("stop", "巡检中断，停止在途者");
  state.at = now;
  if (running) {
    if (now >= current.until) return end("stop", "已到单次时限，立即停止并核实在途者");
    if (input.op === "pulse") return { action: "wait", issue: current.issue,
      actor: current.actor, until: current.until, elapsed: now - current.started };
    if (input.op !== "result" || input.ticket !== current.ticket || input.actor !== current.actor ||
        input.model !== current.model || !["pass","fail","hold"].includes(input.result) || !text(input.proof))
      return end("stop", "回执不匹配或缺证");
    if (input.proof.length > 1500) return end("stop", "证据摘要过长");
    Object.assign(current, { result: input.result, proof: input.proof, finished: now });
  } else if (input.op !== "init" || plan.history.length) return end("stop", "无匹配的在途项");

  const next = assess(plan, now);
  if (next.action !== "candidate") return end(next.action, next.reason);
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

export function run(folder, op) {
  const root = local(folder);
  const dir = join(root, "journal");
  if (op === "init") mkdirSync(dir);
  requireOk(realpathSync(dir) === dir, "记录目录不能重定向");
  // 并发或崩溃留下的 busy 不自动删除。只有取得新序号的调用才可返回派工。
  const seq = n => join(dir, n + ".json");
  let n = 0;
  while (existsSync(seq(n))) n++;
  if ((op === "init") !== (n === 0)) throw Error("批次未启动或已存在");
  const state = n ? json(seq(n-1)).state : { plan: json(join(root, "plan.json")), at: Date.now() };
  requireOk(!state.closed, "批次已封存");
  save(join(dir, n + ".busy"), { op });
  const { plan } = state;
  const original = n ? null : hash(JSON.stringify(plan));
  if (!n) {
    requireOk(Array.isArray(plan.history) && plan.history.length === 0, "须以空历史启动");
    state.fingerprint = original;
  }
  let input = { op };
  let error;
  try {
    requireOk(hash(JSON.stringify(json(join(root, "plan.json")))) === state.fingerprint, "授权清单已变");
    requireOk(Array.isArray(plan.tasks) && plan.tasks.length <= 3, "任务数异常");
    if (op !== "stop" && !existsSync(join(root, "STOP"))) {
      requireOk(plan.tasks.every(t => typeof t.head === "string" && /^[a-f0-9]{40}$/.test(t.head)), "提交不完整");
      const roots = plan.tasks.map(t => baseline(t, root));
      requireOk(new Set(roots).size === roots.length, "工作树重复");
      if (op === "result") input = { ...json(join(root, "result.json")), op };
    }
  } catch (e) {
    error = e.code || "清单、基线或回执异常";
    input = { op: "stop" };
  }
  if (existsSync(join(root, "STOP"))) input = { op: "stop" };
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
