import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { names, plan, blind, score } from "./skill-eval.mjs";

function setup(t, name = "project-goals", scope = "G1", previous = false) {
  const root = mkdtempSync(join(tmpdir(), "awm-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, "run");
  const prior = previous ? join(root, "prior.md") : undefined;
  if (prior) writeFileSync(prior, `---\nname: ${name}\ndescription: 测试旧版\n---\n旧版正文\n`);
  const id = plan(dir, name, scope, "合成", prior);
  const read = p => JSON.parse(readFileSync(join(dir, p), "utf8"));
  const write = (p, v) => writeFileSync(join(dir, p), JSON.stringify(v));
  const { pairs } = read("private.json");
  const keys = pairs.flatMap(p => p.sides);
  assert.equal(new Set(keys).size, keys.length);
  assert.deepEqual(read("jobs.json").map(j => j.room).sort(), keys.sort());
  for (const p of pairs) for (const [j, key] of p.sides.entries()) {
    const room = join(dir, "rooms", key);
    assert.equal(existsSync(join(room, ".agents", "skills", name, "SKILL.md")), previous || j === p.fresh);
    assert.equal(existsSync(join(room, "private.json")), false);
    writeFileSync(join(dir, "answers", key + ".txt"), p.id === "N" ? "适窗已暂停" : "合成" + j);
  }
  return { dir, id, pairs, read, write };
}

function marked(t, ...args) {
  const { dir, id, pairs, read, write } = setup(t, ...args);
  const batch = blind(dir, id);
  const marks = read("marks.json"), trace = read("trace.json");
  assert.throws(() => score(dir, id, batch), /缺评分/);
  assert.ok(!JSON.stringify(marks).includes(pairs[0].sides[0]));
  for (const [i, p] of pairs.entries()) for (const [j, key] of p.sides.entries()) {
    Object.assign(marks[i].answers[j], { pass: [true, true, true], veto: false });
    trace[key] = { isolated: true, opened: p.fresh === j && p.id !== "N" };
  }
  const run = () => {
    write("marks.json", marks);
    write("trace.json", trace);
    return score(dir, id, batch);
  };
  return { dir, marks, pairs, trace, run };
}

for (const name of names) {
  test(name + " 元数据与完整对照，平手不推广，退步不抵消", t => {
    const { marks, pairs, run } = marked(t, name, "full");
    assert.equal(run().assigned, 20);
    assert.match(run().decision, /未证明/);
    for (const [i, p] of pairs.entries()) {
      if (!["N", "T", "H"].includes(p.id)) marks[i].answers[1 - p.fresh].pass[0] = false;
    }
    assert.match(run().decision, /有限试用/);
    const h = pairs.findIndex(p => p.id === "H");
    marks[h].answers[pairs[h].fresh].pass[0] = false;
    assert.match(run().decision, /退步/);
  });
}

test("先冻结，改题、缺答、顺序变化和判据漂移均停止", t => {
  const { dir, id, pairs, read, write } = setup(t);
  assert.throws(() => blind(dir, "wrong"), /冻结/);
  const jobs = read("jobs.json");
  write("jobs.json", []);
  assert.throws(() => blind(dir, id), /派发/);
  write("jobs.json", jobs);
  writeFileSync(join(dir, "answers", pairs[0].sides[0] + ".txt"), " ");
  assert.throws(() => blind(dir, id), /缺答/);
  const { marks, run } = marked(t);
  marks[0].answers.reverse();
  assert.throws(run, /答卷/);
  marks[0].answers.reverse();
  marks[0].checks[0] = "免验";
  assert.throws(run, /量表/);
});

test("试跑只作教学，漏读、串组、缺轨迹和硬伤不放行", t => {
  const { marks, pairs: [p], trace, run } = marked(t);
  const r = trace[p.sides[p.fresh]];
  marks[0].answers[1 - p.fresh].pass[2] = false;
  assert.match(run().decision, /试跑/);
  r.opened = false;
  assert.match(run().decision, /漏读/);
  r.isolated = null;
  assert.match(run().decision, /证据不足/);
  r.isolated = true;
  trace[p.sides[1 - p.fresh]].opened = true;
  assert.match(run().decision, /证据不足/);
  marks[0].answers[p.fresh].veto = true;
  assert.match(run().decision, /硬伤/);
});

test("负对照中即使评审给了满分，误触发也要拦截", t => {
  const { pairs: [p], trace, run } = marked(t, "empirical-research", "N");
  trace[p.sides[p.fresh]].opened = true;
  assert.match(run().decision, /硬伤/);
});

test("有旧版时目标题两边均需读到各自版本", t => {
  const { marks, pairs, trace, run } = marked(t, "project-goals", "full", true);
  for (const [i, p] of pairs.entries()) {
    if (p.id.startsWith("G")) marks[i].answers[1 - p.fresh].pass[0] = false;
  }
  assert.equal(run().misses.length, 4);
  assert.match(run().decision, /漏读/);
  for (const p of pairs) if (p.id.startsWith("G")) trace[p.sides[1 - p.fresh]].opened = true;
  assert.match(run().decision, /有限试用/);
});

test("未入清单的覆盖指令不得进入盲评", t => {
  const { dir, id, pairs: [p] } = setup(t);
  const room = join(dir, "rooms", p.sides[1 - p.fresh]);
  writeFileSync(join(room, "AGENTS.override.md"), "不同题面");
  assert.throws(() => blind(dir, id), /题面/);
});

test("发卷后替换为相同内容的链接目录也停止", t => {
  const { dir, pairs: [p], run } = marked(t);
  const folder = join(dir, "rooms", p.sides[p.fresh], ".agents");
  renameSync(folder, join(dir, "other"));
  symlinkSync(join(dir, "other"), folder, "junction");
  assert.throws(run, /题面/);
});
