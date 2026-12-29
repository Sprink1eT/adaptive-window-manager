import test from "node:test";
import assert from "node:assert/strict";
import { classify, follow } from "./pr-follow.mjs";

const sha = "a".repeat(40);
const list = (nodes, more = false) => ({ nodes, pageInfo: { hasNextPage: more } });
const checks = ["Windows npm and Cargo checks", "Windows NSIS package check"].map(name => ({
  name, status: "COMPLETED", conclusion: "SUCCESS",
  workflowRunName: { workflowRun: { workflow: { name: "Tauri Windows CI" } } }
}));
function snapshot(nodes = checks, more = false) {
  return { state: "OPEN", isCrossRepository: false, autoMergeRequest: null, mergeQueueEntry: null, isDraft: false, baseRefName: "main", headRefOid: sha,
    mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", reviewDecision: null,
    reviewThreads: list([]), commits: { nodes: [{ commit: { oid: sha,
      statusCheckRollup: { contexts: list(nodes, more) } } }] } };
}
const pending = snapshot([{ ...checks[0], status: "IN_PROGRESS" },checks[1]]);
test("先冲突再线程，不能让绿灯掩盖阻塞", () => {
  const threads = { ...pending, reviewThreads: list([{ isResolved: false }]) };
  assert.match(classify(threads,sha).reason,/未决/);
  assert.match(classify({ ...threads, mergeable: "CONFLICTING" },sha).reason,/冲突/);
  assert.equal(classify(snapshot(),sha).state, "handoff");
});
test("缺项、重复、来源不符、取消、截断不能交接", () => {
  for (const pr of [snapshot([]),snapshot([...checks,checks[1]]),snapshot(checks,true),
    snapshot([{ ...checks[0], workflowRunName: null },checks[1]]),
    snapshot([{ ...checks[0], conclusion: "CANCELLED" },checks[1]])])
    assert.equal(classify(pr,sha).state,"stop");
});
test("草稿、换头、非 main、未批准和未知状态", () => {
  for (const fields of [{ isDraft:true },{ headRefOid:"b".repeat(40) },{ baseRefName:"other" },
    { reviewDecision:"REVIEW_REQUIRED" },{ mergeStateStatus:"UNKNOWN" },{ reviewThreads:list([],true) }])
    assert.equal(classify({ ...snapshot(), ...fields },sha).state,"stop");
});
test("次数、时间和换头均使跟踪停止，进展正常时交接", async () => {
  async function run(queue, rounds, end = 300000) {
    const events = [];
    const code = await follow(() => queue.shift(),sha,rounds,end,r => events.push(r.state),() => 0,async () => {});
    return [code,...events];
  }
  assert.deepEqual(await run([pending,snapshot()],2),[0,"wait","handoff"]);
  assert.deepEqual(await run([pending,snapshot()],1),[1,"wait"]);
  assert.deepEqual(await run([pending,snapshot()],2,90000),[1,"wait"]);
  assert.deepEqual(await run([pending],1,20000),[1]);
  assert.deepEqual(await run([pending,{ ...snapshot(), headRefOid:"b".repeat(40) },snapshot()],3),[1,"wait","stop"]);
});
test("CI 运行中也须确认可合并性和审查状态", () => {
  for (const fields of [{ mergeable:"UNKNOWN" },{ mergeStateStatus:"UNKNOWN" },{ reviewDecision:"REVIEW_REQUIRED" }])
    assert.equal(classify({ ...pending, ...fields },sha).state,"stop");
  assert.equal(classify({ ...pending, mergeStateStatus:"BLOCKED" },sha).state,"wait");
});

test("自动合并、已进队列或快照缺字段时不能交接，绿灯也一样", () => {
  for (const change of [
    { autoMergeRequest: { enabledAt: "2026-12-29" } },
    { mergeQueueEntry: { id: "queued" } },
    { autoMergeRequest: undefined },
    { mergeQueueEntry: undefined },
  ]) {
    for (const pr of [snapshot(), pending]) {
      assert.equal(classify({ ...pr, ...change }, sha).state, "stop");
    }
  }
});

test("代合预警不能被换头、冲突、基线落后或目标变化盖住", () => {
  for (const change of [{ headRefOid: "b".repeat(40) }, { mergeable: "CONFLICTING" },
    { mergeStateStatus: "BEHIND" }, { baseRefName: "other" }]) {
    const pr = { ...snapshot(), ...change, autoMergeRequest: { enabledAt: "2026-12-29" } };
    assert.match(classify(pr, sha).reason, /自动合并/);
  }
});

test("跨仓、无法核实来源或头提交不完整均不交接", () => {
  for (const isCrossRepository of [true, null, undefined]) {
    assert.equal(classify({ ...snapshot(), isCrossRepository }, sha).state, "stop");
  }
  const short = snapshot();
  short.headRefOid = short.commits.nodes[0].commit.oid = "abc";
  assert.equal(classify(short, "abc").state, "stop");
});
