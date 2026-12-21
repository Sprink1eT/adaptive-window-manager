import { test } from "node:test";
import assert from "node:assert/strict";
import { assess } from "./offline-loop.mjs";

const task = { issue: 1, tree: "a", risk: "L1", scope: "合成测试", offline: true, owner: "dev",
  model: "m", reviewer: "peer", reviewModel: "r", minutes: 5, after: [], deadline: "2026-01-01T11:00:00Z" };
const plan = { start: "2026-01-01T10:00:00Z", end: task.deadline, reserveMinutes: 10,
  tasks: [task], history: [], signal: "continue", limit: 4 };
const run = (history, extra = {}) => assess({ ...plan, history, ...extra }, Date.parse("2026-01-01T10:10:00Z"));
const work = { issue: 1, actor: "dev", model: "m", phase: "work", result: "pass", proof: "单测通过" };
const review = { ...work, actor: "peer", model: "r", phase: "review" };
const fail = { ...work, result: "fail", proof: "回归未过" };
const other = { ...task, issue: 2, tree: "b", risk: "L0" };

test("开发、复审退回、返修和再审各耗一次", () => {
  const reject = { ...review, result: "fail", proof: "遗漏反例" };
  assert.equal(run([]).phase, "work");
  assert.equal(run([work]).phase, "review");
  assert.equal(run([work,reject]).phase, "work");
  assert.equal(run([work,reject,work]).remaining, 1);
  assert.equal(run([work,reject,work,review]).action, "complete");
  assert.equal(run([work], { limit: 1 }).action, "stop");
});
test("两次未过或缺证挂起依赖，允许独立任务", () => {
  const tasks = [task, { ...other, after: [1] }, { ...other, tree: "c", issue: 3 }];
  for (const history of [[fail,fail], [{ ...work, result: "hold" }]]) {
    const result = run(history, { tasks });
    assert.deepEqual(result.held, [1,2]);
    assert.equal(result.issue, 3);
  }
});
test("提前返回、撤销、超时、收尾预留和不明状态均停止", () => {
  for (const extra of [{ signal: "returned" }, { signal: "cancel" }, { signal: null },
    { reserveMinutes: 46 }, { reserveMinutes: 51 }, { end: "2026-02-30T10:00:00Z" },
    { tasks: [{ ...task, deadline: "2026-01-01T10:12:00Z" }] }])
    assert.equal(run([], extra).action, "stop");
});
test("拒绝越界、双写、无独审、错误模型和过早启动", () => {
  for (const change of [{ offline: false }, { reviewer: "DEV" }, { risk: "L2" }, { after: [2] }])
    assert.equal(run([], { tasks: [{ ...task, ...change }] }).action, "stop");
  assert.equal(run([], { tasks: [task, { ...other, tree: "A" }] }).action, "stop");
  for (const e of [review, { ...work, issue: 99 }, { ...work, model: "x" }, { ...work, proof: "" }])
    assert.equal(run([e]).action, "stop");
  assert.equal(run([{ ...work, issue: 2 }], { tasks: [task, { ...other, after: [1] }] }).action, "stop");
});
test("在途并行全部计入，未收齐不重派", () => {
  const a = { ...work, result: "running" }, b = { ...a, issue: 2 };
  assert.match(run([a,b], { tasks: [task,other] }).reason, /在途/);
  assert.match(run([a,b], { tasks: [task,other], limit: 1 }).reason, /次数/);
  assert.equal(run([work,{ ...work, issue: 2 }], { tasks: [task,other] }).remaining, 2);
});
test("L1 开工需为独审预留次数和时间，复审优先", () => {
  assert.equal(run([], { limit: 1 }).action, "stop");
  assert.equal(run([], { reserveMinutes: 42 }).action, "stop");
  const tasks = [{ ...task, deadline: "2026-01-01T10:18:00Z" }, other];
  assert.deepEqual(run([], { tasks }).held, [1]);
  assert.equal(run([], { tasks }).issue, 2);
  assert.equal(run([work], { tasks: [other,task] }).phase, "review");
});
test("在途项到期或时间无效必须安全停", () => {
  for (const deadline of ["2026-01-01T10:10:00Z","bad"])
    assert.match(run([{ ...work, result:"running" }], { tasks:[{ ...task, deadline }] }).reason, /安全停止/);
});
