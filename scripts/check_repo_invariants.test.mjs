import test from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { checkFileLineLimits, checkMarkdownLinks, checkWmCoreZeroDeps } from "./check_repo_invariants.mjs";

test("示例和集成测试都接受 600 行，拒绝 601 行", t => {
  const root = mkdtempSync(join(tmpdir(), "awm-limits-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const dir of ["examples", "tests"]) {
    const folder = join(root, "app/src-tauri", dir, "nested");
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "ok.rs"), "//\r\n".repeat(600));
    writeFileSync(join(folder, "extra.rs"), "//\n".repeat(601));
  }
  const errors = [];
  checkFileLineLimits(errors, root);
  assert.equal(errors.length, 2);
  assert.ok(errors.every(e => e.includes("extra.rs")));
});

test("wm-core 禁止运行与构建依赖，含目标、子表、点键和内联表", () => {
  for (const manifest of [
    '[dependencies]\nserde = "1"',
    '[build-dependencies]\ncc = "1"',
    '[build-dependencies.cc]\nversion = "1"',
    '[target."cfg(windows)".dependencies.serde]\nversion = "1"',
    "[target.'cfg(windows)'.build-dependencies]\ncc.workspace = true",
    '[target.x86_64-pc-windows-msvc."build-dependencies".cc]\nversion = "1"',
    '[target."cfg(windows)"]\nbuild-dependencies = { cc = "1" }',
    'target."cfg(windows)".dependencies.serde = "1"',
    'build-dependencies = { cc = "1" }',
    '[target]\n"cfg(windows)" = { build-dependencies = { cc = "1" } }',
  ]) {
    const errors = [];
    checkWmCoreZeroDeps(manifest, errors);
    assert.ok(errors.length, manifest);
  }
  const errors = [];
  checkWmCoreZeroDeps([
    'dependencies = {}', '[build-dependencies]', '# cc = "1"',
    '[dev-dependencies]', 'serde_json = "1"',
    '[target]', '"cfg(unix)" = { build-dependencies = {} }',
    '[target."cfg(windows)".dev-dependencies.cc]', 'version = "1"',
  ].join("\n"), errors);
  assert.deepEqual(errors, []);
});

test("扫描所有跟踪的 Markdown，区分路径、标题、源文件行号与示例代码", () => {
  const files = new Map([
    ["docs/目录 页.md", "## 5. 里程碑\n## 5. 里程碑\n<a name=\"标记\"></a>"],
    ["src/a.rs", "first\nsecond\n"],
    ["other/note.MD", [
      "# My Loop", "[本页](#my-loop) [目录](../docs/) [URL](https://example.org/#anchor)",
      "", "另一种标题", "====", "[下划线标题](#另一种标题)",
      '[编码](../docs/目录%20页.md#5-里程碑-1 "标题") [命名](<../docs/目录 页.md#标记>)',
      "[有效](../src/a.rs#L1-L2) [引用][ref]", "[ref]: ../docs/目录%20页.md#5-里程碑",
      "~~~text", "[方案](选中)", "# 示例", "~~~", "`[示例](缺失)`", "<!-- [草稿](缺失) -->",
      "[错路径](lost.md) [错本页](#示例) [错标题](../docs/目录%20页.md#不存在)",
      "[错行号](../src/a.rs#L3)",
    ].join("\n")],
  ]);
  const errors = [];
  checkMarkdownLinks(new Set(files.keys()), rel => files.get(rel), errors);
  assert.equal(errors.length, 4, errors.join("\n"));
  for (const target of ["lost.md", "#示例", "#不存在", "#L3"])
    assert.ok(errors.some(e => e.includes("other/note.MD") && e.includes(target)), target);
});
test("示例内的注释和行内反引号都不能吞掉后续链接", () => {
  const text = [
    "~~~html", "<!--", "[示例](example.md)", "~~~",
    "[第一项](first.md)", "<!-- [草稿](draft.md) -->",
    "```行内代码```", "[第二项](second.md)",
    "<!--", "```", "[注释](ignored.md)", "--> [第三项](third.md)",
    "`<!--` [第四项](fourth.md) <!-- 注释 -->",
  ].join("\n");
  const errors = [];
  checkMarkdownLinks(new Set(["README.md"]), () => text, errors);
  assert.equal(errors.length, 4, errors.join("\n"));
  for (const path of ["first.md", "second.md", "third.md", "fourth.md"])
    assert.ok(errors.some(error => error.includes(path)), path);
});

test("前端样式同样接受 600 行，拒绝 601 行", t => {
  const root = mkdtempSync(join(tmpdir(), "awm-css-limits-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const folder = join(root, "app/ui/src/nested");
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "ok.css"), "a {}\r\n".repeat(600));
  writeFileSync(join(folder, "extra.css"), "b {}\n".repeat(601));
  const errors = [];
  checkFileLineLimits(errors, root);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /extra\.css/);
});
