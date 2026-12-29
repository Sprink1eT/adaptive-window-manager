import test from "node:test";
import assert from "node:assert/strict";
import { inspect, remoteErrors } from "./evidence.mjs";

const head = "a".repeat(40), other = "b".repeat(40);
const now = Date.parse("2026-12-22T00:00:00Z");
const plan = {
  issue: 1, pr: 2, risk: "L1", owner: "worker", worktree: "one",
  goal: "检查", exclude: "产品", requires: [],
  start: "2026-12-21T23:00:00Z", end: "2026-12-22T12:00:00Z",
  criteria: [{ id: "A1", expect: "成功", method: "单测" }],
  history: [{ id: "A1", sha: head, status: "pass", proof: "单测通过", reviewer: "peer" }]
};
const audit = changes => inspect({ ...plan, ...changes }, head, now).errors;
test("开工不要求预填通过记录", () => {
  assert.deepEqual(inspect({ ...plan, history: undefined }, undefined, now).errors, []);
  for (const change of [{ owner: " " }, { exclude: "TODO" }, { criteria: [] },
    { start: "2026-12-21T23:00:00" }, { end: "2026-12-22T00:00:00Z" },
    { end: "2026-12-24T00:00:00Z" }, { requires: [{ name: "#283", passed: true }] },
    { criteria: [plan.criteria[0], plan.criteria[0]] }, { criteria: [{ id: "A1" }] }])
    assert.ok(inspect({ ...plan, ...change }, undefined, now).errors.length);
});
test("缺陷时间盒为一天，其它任务最多两天", () => {
  const end = "2026-12-22T23:00:00Z";
  assert.deepEqual(audit({ kind: "bug", end }), []);
  assert.ok(audit({ kind: "bug", end: "2026-12-22T23:00:01Z" }).length);
  assert.deepEqual(audit({ kind: "task", end: "2026-12-23T23:00:00Z" }), []);
});
test("缺证、失败、漏项、换头、未知项和后续失败", () => {
  assert.deepEqual(audit({}), []);
  assert.ok(audit({ history: [] }).length);
  for (const change of [{ proof: "" }, { status: "fail" }, { status: "pending" },
    { sha: other }, { id: "A2" }, { status: "skip" }])
    assert.ok(audit({ history: [...plan.history, { ...plan.history[0], ...change }] }).length);
});
test("各风险档的每项完成检查都需要非作者独审，换头不能继承", () => {
  for (const risk of ["L0", "L1", "L2"]) {
    assert.deepEqual(audit({ risk }), []);
    for (const reviewer of [" Worker ", "TBD", null, undefined]) {
      assert.ok(audit({ risk, history: [{ ...plan.history[0], reviewer }] }).length);
    }
  }
});
test("跨轮保留问题，修复须有独审和回归", () => {
  const history = [...plan.history, { id: "R1", status: "open", expect: "拒绝旧证", method: "替换头" }];
  const close = { ...plan.history[0], id: "R1", reviewer: "peer", fix: other, regression: "旧红新绿" };
  assert.ok(audit({ history }).length);
  assert.deepEqual(audit({ history: [...history, close] }), []);
  for (const change of [{ reviewer: " Worker " }, { fix: "" }, { regression: "" }, { sha: other }])
    assert.ok(audit({ history: [...history, { ...close, ...change }] }).length);
});
const checks = ["Windows npm and Cargo checks", "Windows NSIS package check"]
  .map(name => ({ name, workflowName: "Tauri Windows CI", status: "COMPLETED", conclusion: "SUCCESS" }));
const pr = { number: 2, state: "OPEN", isCrossRepository: false, baseRefName: "main", body: "Refs #1",
  headRefOid: head, statusCheckRollup: checks };
test("远端错单、换头、非 main、关单、缺项、重复、取消、在跑均提示", () => {
  assert.deepEqual(remoteErrors(plan, head, pr), []);
  for (const change of [{ body: "Closes #10" }, { headRefOid: other }, { baseRefName: "dev" },
    { state: "CLOSED" }, { statusCheckRollup: [] }, { statusCheckRollup: [...checks, checks[0]] },
    { statusCheckRollup: [checks[0], { ...checks[1], conclusion: "CANCELLED" }] },
    { statusCheckRollup: [checks[0], { ...checks[1], status: "IN_PROGRESS" }] }])
    assert.ok(remoteErrors(plan, head, { ...pr, ...change }).length);
});
test("同名检查必须来自 Tauri Windows CI，旧版 test 单独报告", () => {
  for (const workflowName of [undefined, "CI"]) {
    const statusCheckRollup = [checks[0], { ...checks[1], workflowName }];
    assert.ok(remoteErrors(plan, head, { ...pr, statusCheckRollup }).length);
  }
  const legacy = { name: "test", workflowName: "CI", status: "COMPLETED", conclusion: "FAILURE" };
  assert.deepEqual(remoteErrors(plan, head, { ...pr, statusCheckRollup: [...checks, legacy] }), []);
});
test("远端核对只接受正整数 Issue，非法输入不会被当作匹配模式", () => {
  for (const issue of [0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1, "1", ".*", "[", null]) {
    assert.ok(remoteErrors({ ...plan, issue }, head, pr).some(e => e.includes("关联")));
  }
});

test("远端验收缺同仓证明不能通过", () => {
  for (const isCrossRepository of [true, null, undefined]) {
    assert.ok(remoteErrors(plan, head, { ...pr, isCrossRepository }).length);
  }
});

test("无效标识和前置项的原文不进日志", () => {
  const secret = "example-private-label";
  const errors = audit({ requires: [{ name: secret }], criteria: [{ id: secret }],
    history: [{ id: secret, status: "pass", sha: head }] });
  assert.ok(errors.length);
  assert.ok(errors.every(error => !error.includes(secret)));
});

test("关联号不能只出现在注释、引用或代码示例中", () => {
  for (const body of ["<!-- Refs #1 -->", "`Refs #1`", "~~~\nRefs #1\n~~~", "```\nRefs #1\n```", "> Refs #1"]) {
    assert.ok(remoteErrors(plan, head, { ...pr, body }).length);
  }
});
test("缺陷类型大小写和空格不能延长时限，长时间盒必须写明类型", () => {
  for (const kind of ["Bug", "bug ", undefined, "other"]) {
    assert.ok(audit({ kind, end: "2026-12-22T23:00:01Z" }).length);
  }
});
