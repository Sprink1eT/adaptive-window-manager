import test from "node:test";
import assert from "node:assert/strict";
import { classify, checkTap, checkFiles, childEnv } from "./early.mjs";

const doc = "docs/tasks/77-ipc-contract.md";
const fixture = "app/ui/src/ipc/fixtures/x.json";
const mixed = [doc, fixture, "app/ui/src/TrayStatus.tsx"];

test("契约与接线分开，正常登记状态仅提示复核", () => {
  assert.match(classify([doc, fixture], "contract").join(), /风险档/);
  assert.throws(() => classify(mixed, "contract"), /拆分/);
  assert.throws(() => classify([fixture], "contract"), /文档/);
  assert.throws(() => classify([doc, "app/ui/src/ipc/fixtures/test.ts"], "contract"), /拆分/);
  assert.match(classify(mixed, "work").join(), /接线状态/);
  assert.match(classify([".agents/skills/project-goals/SKILL.md"], "work").join(), /盲评/);
  assert.throws(() => classify([], "work"));
  assert.throws(() => classify([doc], "test"));
});

test("两种执行循环的测试缺一不可", () => {
  const files = ["evidence", "check_repo_invariants", "native-loop", "offline-loop", "pr-follow", "early", "skill-eval", "check_pr", "check_offline"]
    .map(name => name + ".test.mjs");
  assert.doesNotThrow(() => checkFiles(files));
  for (const name of files) assert.throws(() => checkFiles(files.filter(f => f !== name)), /缺少测试/);
});

test("外部过滤器和分片不影响预检子进程", () => {
  assert.deepEqual(childEnv({ NODE_OPTIONS: "--test-shard=2/7", Node_Options: "--test-name-pattern=none",
    NODE_TEST_CONTEXT: "child-v8", AWM_TEST_TMPDIR: "/tmp" }), { AWM_TEST_TMPDIR: "/tmp" });
});

test("文件级空套件不能冒充有效用例", () => {
  assert.throws(() => checkTap("    1..0\n# tests 1\n# pass 1\n# fail 0\n# skipped 0\n# cancelled 0\n# todo 0\n"));
});

test("零工作、跳过、摘要残缺或重复均停止", () => {
  const ok = "# tests 1\n# pass 1\n# fail 0\n# skipped 0\n# cancelled 0\n# todo 0\n";
  assert.equal(checkTap(ok.replaceAll("\n", "\r\n")), 1);
  for (const bad of ["", ok + ok, ok.replaceAll("1", "0"), ok.replace("skipped 0", "skipped 1"),
    ok.replace("pass 1", "pass 0"), ok.replace("todo 0", "todo")]) {
    assert.throws(() => checkTap(bad));
  }
});
