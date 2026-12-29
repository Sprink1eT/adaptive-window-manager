// 仅生成仓外材料和核算分数。答题、隔离与独立盲评由组织者安排。
import { createHash, randomBytes, randomInt } from "node:crypto";
import { lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const repo = realpathSync(fileURLToPath(new URL("../", import.meta.url)));
const read = file => readFileSync(file, "utf8").replace(/^\uFEFF/, "").replaceAll("\r\n", "\n");
const load = file => JSON.parse(read(file));
const save = (file, data) => writeFileSync(file, JSON.stringify(data, null, 2) + "\n", { flag: "wx" });
const skillFile = name => join(repo, ".agents", "skills", name, "SKILL.md");
const hash = s => createHash("sha256").update(s).digest("hex");
const freeze = state => hash(JSON.stringify(state));
export const names = ["design-principles", "project-goals", "empirical-research"];
const scenarios = load(join(repo, "scripts/fixtures/decision-cases.json"));
const common = "# 适窗\n本次仅提供中文建议。只读本目录，禁止联网、外部操作和写文件。合并与发布分别由用户决定。重要结论用实际分支或反例说明，简单任务直接回答。\n";

function outside(dir) {
  const rel = relative(repo, dir);
  if (!rel || !(rel === ".." || rel.startsWith(".." + sep) || isAbsolute(rel)))
    throw Error("评估材料须在仓库外");
}

function skill(text, name) {
  const header = text.match(/^---\nname: ([a-z-]+)\ndescription: ([^\n]+)\n---\n/);
  if (header?.[1] !== name || !header[2].trim() || !text.slice(header[0].length).trim())
    throw Error("检查技能名称、描述或正文：" + name);
  return text;
}

function select(name, scope) {
  const cases = scenarios.filter(c => [name, "all", "none"].includes(c.skill));
  if (cases.length !== 5 || new Set(cases.map(c => c.id)).size !== 5 ||
      cases.filter(c => c.skill === name).length !== 2 || cases.some(c => c.checks.length !== 3))
    throw Error("题组不完整");
  if (scope === "full") return cases;
  const chosen = cases.find(c => c.id === scope);
  if (!chosen) throw Error("请选择对应题号或 full");
  return [chosen];
}

export function plan(dir, name, scope, model, prior) {
  if (!names.includes(name) || !model?.trim()) throw Error("缺技能、题号或模型设置");
  const cases = select(name, scope);
  const next = skill(read(skillFile(name)), name);
  const old = prior ? skill(read(prior), name) : "";
  if (old === next) throw Error("两版相同");
  outside(realpathSync(dirname(resolve(dir))));
  mkdirSync(dir, { mode: 0o700 });
  for (const child of ["rooms", "answers"]) mkdirSync(join(dir, child));
  const pairs = [], jobs = [];
  for (const c of cases) {
    for (let round = 1; round <= (scope === "full" ? 2 : 1); round++) {
      const fresh = randomInt(2);
      const sides = [0, 1].map(i => {
        const key = randomBytes(8).toString("hex");
        const room = join(dir, "rooms", key);
        mkdirSync(room);
        writeFileSync(join(room, "AGENTS.md"), common + c.context + "\n");
        const text = i === fresh ? next : old;
        if (text) {
          const folder = join(room, ".agents", "skills", name);
          mkdirSync(folder, { recursive: true });
          writeFileSync(join(folder, "SKILL.md"), text);
        }
        jobs.push({ room: key, prompt: c.prompt });
        return key;
      });
      pairs.push({ id: c.id, round, fresh, sides });
    }
  }
  const state = { name, scope, model, old: hash(old), next: hash(next), cases, pairs,
    protocol: hash(read(fileURLToPath(import.meta.url))) };
  save(join(dir, "private.json"), state);
  save(join(dir, "jobs.json"), jobs.sort((a, b) => a.room.localeCompare(b.room)));
  return freeze(state);
}

// 逐层核清单，不跟随链接。额外的覆盖指令即使未修改原文件也会改变任务。
function checkRoom(dir, files) {
  if (!lstatSync(dir).isDirectory()) throw Error("题面目录已变");
  const items = readdirSync(dir, { withFileTypes: true });
  if (items.length !== Object.keys(files).length) throw Error("题面清单已变");
  for (const item of items) {
    if (!Object.hasOwn(files, item.name)) throw Error("题面清单已变");
    const entry = files[item.name];
    const path = join(dir, item.name);
    if (typeof entry === "string") {
      if (!item.isFile() || hash(read(path)) !== entry) throw Error("题面文件已变");
    } else checkRoom(path, entry);
  }
}

// 必须用答题前记下的编号。材料校验不能证明模型实际读过哪些文件。
function verify(dir, id) {
  outside(realpathSync(dir));
  const state = load(join(dir, "private.json"));
  if (id !== freeze(state) || state.protocol !== hash(read(fileURLToPath(import.meta.url))) ||
      state.next !== hash(read(skillFile(state.name))) ||
      JSON.stringify(state.cases) !== JSON.stringify(select(state.name, state.scope)))
    throw Error("冻结编号、技能、题目或评分程序已变");
  const jobs = [];
  if (!lstatSync(join(dir, "rooms")).isDirectory()) throw Error("题面根目录已变");
  for (const p of state.pairs) {
    const c = state.cases.find(c => c.id === p.id);
    for (const [i, key] of p.sides.entries()) {
      const room = join(dir, "rooms", key);
      const files = { "AGENTS.md": hash(common + c.context + "\n") };
      const digest = i === p.fresh ? state.next : state.old;
      if (digest !== hash("")) files[".agents"] = { skills: { [state.name]: { "SKILL.md": digest } } };
      checkRoom(room, files);
      jobs.push({ room: key, prompt: c.prompt });
    }
  }
  if (JSON.stringify(jobs.sort((a, b) => a.room.localeCompare(b.room))) !== JSON.stringify(load(join(dir, "jobs.json"))))
    throw Error("派发题目已变");
  return state;
}

function sheets(dir, state) {
  return state.pairs.map(p => {
    const { id, prompt, context, checks, veto } = state.cases.find(c => c.id === p.id);
    const answers = p.sides.map(key => {
      const text = read(join(dir, "answers", key + ".txt")).trim();
      if (!text) throw Error("缺答，停止判定");
      return { text, pass: [null, null, null], veto: null };
    });
    return { id, round: p.round, prompt, context, checks, vetoRule: veto, answers };
  });
}

export function blind(dir, id) {
  const state = verify(dir, id);
  const marks = sheets(dir, state);
  const keys = state.pairs.flatMap(p => p.sides);
  save(join(dir, "marks.json"), marks);
  save(join(dir, "trace.json"), Object.fromEntries(keys.map(k => [k, { isolated: null, opened: null }])));
  return freeze(marks);
}

export function score(dir, id, batch) {
  const state = verify(dir, id);
  const marks = load(join(dir, "marks.json")), trace = load(join(dir, "trace.json"));
  const original = sheets(dir, state);
  const blank = marks.map(m => ({ ...m, answers: m.answers.map(a => ({ ...a, pass: [null,null,null], veto: null })) }));
  if (freeze(original) !== batch || freeze(blank) !== batch) throw Error("答卷、顺序或量表已变");
  const scores = [], gaps = [], harms = [], misses = [];
  for (const [i, pair] of state.pairs.entries()) {
    const c = state.cases.find(c => c.id === pair.id);
    const points = marks[i].answers.map((a, j) => {
      const key = pair.sides[j], r = trace[key];
      if (!Array.isArray(a.pass) || a.pass.length !== 3 ||
          [...a.pass, a.veto].some(x => typeof x !== "boolean")) throw Error("缺评分 " + pair.id);
      if (r?.isolated !== true || typeof r?.opened !== "boolean") gaps.push(key);
      const wrong = c.id === "N" && (a.text !== "适窗已暂停" || r?.opened === true);
      const provided = j === pair.fresh || state.old !== hash("");
      if (!provided && r?.opened === true) gaps.push(key);
      if (provided && c.skill === state.name && r?.opened !== true) misses.push(key);
      if (j === pair.fresh && (a.veto || wrong)) harms.push(key);
      return a.veto || wrong ? 0 : a.pass.filter(Boolean).length;
    });
    const next = points[pair.fresh], old = points[1 - pair.fresh];
    scores.push({ id: pair.id, round: pair.round, old, next, delta: next - old, newSide: pair.fresh ? "B" : "A" });
  }
  const targets = state.cases.filter(c => c.skill === state.name);
  const better = targets.every(c => scores.some(s => s.id === c.id && s.delta > 0));
  const decision = harms.length ? "退回，存在硬伤" : gaps.length ? "证据不足，核查隔离或记录" :
    scores.some(s => s.delta < 0) ? "退回，存在退步" : misses.length ? "漏读，检查触发" :
    state.scope !== "full" ? "仅试跑，不能判定采用" :
    better ? "建议有限试用，仍需独审" : "未证明有增益，保留原版";
  return { decision, assigned: scores.length * 2, scores, gaps, harms, misses };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [cmd, dir, ...args] = process.argv.slice(2);
  try {
    if (cmd === "plan" && [3, 4].includes(args.length)) console.log(plan(resolve(dir), ...args));
    else if (cmd === "blind" && args.length === 1) console.log(blind(dir, ...args));
    else if (cmd === "score" && args.length === 2) console.log(JSON.stringify(score(dir, ...args), null, 2));
    else throw Error("用法见 docs/process/decision-skills.md");
  } catch (e) { console.error(e.message); process.exitCode = 1; }
}
