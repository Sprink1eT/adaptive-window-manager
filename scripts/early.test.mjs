import test from "node:test";
import assert from "node:assert/strict";
import { classify, checkTap } from "./early.mjs";

const doc = "docs/tasks/77-ipc-contract.md";
const fixture = "app/ui/src/ipc/fixtures/x.json";
const mixed = [doc, fixture, "app/ui/src/TrayStatus.tsx"];

test("契约与接线分开，正常登记状态仅提示复核", () => {
  assert.match(classify([doc, fixture], "contract").join(), /风险档/);
  assert.throws(() => classify(mixed, "contract"), /拆分/);
  assert.throws(() => classify([fixture], "contract"), /文档/);
  assert.match(classify(mixed, "work").join(), /接线状态/);
  assert.match(classify([".agents/skills/project-goals/SKILL.md"], "work").join(), /盲评/);
  assert.throws(() => classify([], "work"));
  assert.throws(() => classify([doc], "test"));
});

test("零工作、跳过、摘要残缺或重复均停止", () => {
  const ok = "# tests 1\n# pass 1\n# fail 0\n# skipped 0\n# cancelled 0\n# todo 0\n";
  assert.equal(checkTap(ok.replaceAll("\n", "\r\n")), 1);
  for (const bad of ["", ok + ok, ok.replaceAll("1", "0"), ok.replace("skipped 0", "skipped 1"),
    ok.replace("pass 1", "pass 0"), ok.replace("todo 0", "todo")]) {
    assert.throws(() => checkTap(bad));
  }
});
