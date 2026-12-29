import assert from "node:assert/strict";
import test from "node:test";
import { addedPackages, reviewMetadata } from "./check_pr.mjs";

const pr = {
  title: "契约变更 · 编组",
  body: "Refs #564\n风险档：L2\n变更及原因：同一服务只开关一次\n验证：样例对拍\n未验项：桌面\n完成者：用户",
  base: { ref: "main" }, head: { ref: "feat/564-groups" },
};
const contract = "docs/tasks/77-ipc-contract.md";
const fixture = "app/ui/src/ipc/fixtures/example.json";

test("契约与接线分开，风险、标题、改名和混入代码均校验", () => {
  assert.deepEqual(reviewMetadata(pr, [contract, fixture]), []);
  assert.ok(reviewMetadata(pr, [contract, fixture, "app/main.rs"]).length);
  assert.ok(reviewMetadata({ ...pr, body: pr.body.replace("L2", "L1") }, [contract, fixture]).length);
  assert.ok(reviewMetadata({ ...pr, title: "接线" }, [contract, fixture]).length);
  assert.deepEqual(reviewMetadata({ ...pr, title: "接线", head: { ref: "batch/tray" } }, ["app/main.rs"]), []);
});

test("注释、空字段和其它工单不能冒充交付证据", () => {
  for (const body of [
    pr.body.replace("Refs #564", "<!-- Refs #564 -->"),
    pr.body.replace("#564", "#456"),
    pr.body.replace("样例对拍", " "),
    pr.body.replace("用户", ""),
    pr.body.replace("L2", "L20"),
  ]) assert.ok(reviewMetadata({ ...pr, body }, [contract, fixture]).length);
});

test("平台权限和窗口操作必须按最高风险处理", () => {
  const trial = { ...pr, title: "键盘操作" };
  for (const path of [
    "capabilities/default.json", "Capabilities/window.json", "crates/wm-win/src/hotkey.rs",
    "crates/wm-win/src/window_write/apply.rs", "crates/wm-win/src/window_visibility.rs",
    "crates/wm-win/src/window_restore/native.rs", "crates/wm-win/src/window_actions.rs",
    "crates/wm-win/src/smart_tray/activation.rs", "crates/wm-win/src/process_privacy/policy.rs",
    "crates/wm-core/src/elevation.rs", "crates/wm-store/src/preview_privacy.rs",
  ]) {
    const files = ["app/src-tauri/" + path];
    assert.deepEqual(reviewMetadata(trial, files), []);
    for (const risk of ["L0", "L1"]) {
      assert.ok(reviewMetadata({ ...trial, body: trial.body.replace("L2", risk) }, files).length, path);
    }
  }
  const low = { ...trial, body: trial.body.replace("L2", "L1") };
  assert.deepEqual(reviewMetadata(low, ["app/src-tauri/crates/wm-core/src/frame_geometry.rs"]), []);
});

test("非草稿验收须绑定当前头，链接不能替代提交", () => {
  const sha = "d".repeat(40);
  const trial = { ...pr, draft: false, head: { ...pr.head, sha } };
  const audit = value => reviewMetadata({ ...trial, body: pr.body + "\n独立验收：" + value }, [contract, fixture]);
  for (const value of ["", "待补", "a".repeat(40), sha.slice(1), "https://example.org/pr/1", "https://example.org/pr/1 " + "a".repeat(40)]) assert.ok(audit(value).length);
  for (const value of ["通过 peer " + sha + " https://example.org/pr/1", "通过 peer " + sha]) assert.deepEqual(audit(value), []);
  assert.deepEqual(reviewMetadata({ ...trial, draft: true }, [contract, fixture]), []);
});

test("仅新增包名要求理由，锁文件升级、移除和 npm 嵌套去重", () => {
  const json = names => JSON.stringify({ packages: Object.fromEntries(names.map(name => [name, {}])) });
  const old = '[[package]]\nname = "util"\nversion = "1"\n';
  const locks = {
    "app/package-lock.json": [json(["", "node_modules/z"]), json(["node_modules/a/node_modules/z", "node_modules/@a/b"])],
    "app/Cargo.lock": [old, old.replace("1", "2")],
    "uv.lock": ["", old],
    "old/uv.lock": [old, ""],
  };
  const additions = addedPackages([...Object.keys(locks), "README.md"], (ref, path) => locks[path][Number(ref === "HEAD")]);
  assert.deepEqual(additions, ["@a/b", "util"]);
  const trial = { ...pr, title: "升级" };
  assert.ok(reviewMetadata(trial, Object.keys(locks), additions).length);
  assert.deepEqual(reviewMetadata({ ...trial, body: pr.body + "\n新增依赖理由：解析旧数据" }, Object.keys(locks), additions), []);
});

test("连接授权和截图入口不能降为普通界面变更", () => {
  const trial = { ...pr, title: "操作权限" };
  for (const file of [
    "app/src-tauri/crates/wm-win/src/tray_session/control.rs",
    "app/src-tauri/crates/wm-win/src/tray_session/control/groups.rs",
    "app/src-tauri/src/smart_tray_host/control.rs",
    "app/src-tauri/src/runtime/auto_fit/prewrite.rs",
    "app/src-tauri/src/ipc/auto_fit_auth.rs",
    "app/src-tauri/crates/wm-win/src/smart_tray/ui/groups.rs",
    "app/ui/src/ipc/real.ts", "src/wm/vlm.py", "src/wm/arrange/_runner_optional.py",
    "src/wm/ui/stack_preview.py", "src/wm/window_owner.py", "src/wm/capture_policy.py",
  ]) {
    assert.ok(reviewMetadata({ ...trial, body: trial.body.replace("L2","L1") },[file]).length, file);
    assert.deepEqual(reviewMetadata(trial,[file]), []);
  }
});

test("本地预检和 PR 使用相同的契约范围，接线登记允许单独维护", () => {
  assert.ok(reviewMetadata(pr, [fixture]).length);
  assert.deepEqual(reviewMetadata(pr, [contract]), []);
  assert.deepEqual(reviewMetadata({ ...pr, title: "接线登记" }, [contract, "app/main.rs"]), []);
  assert.ok(reviewMetadata(pr, [contract, "app/ui/src/ipc/fixtures/test.ts"]).length);
});

test("已合入的 #562 接线仅登记顶层状态，新增、删除或混改字段仍需单独契约", () => {
  const files = [contract, fixture, "app/main.rs"];
  const meta = { ...pr, title: "接线" };
  const before = { status: "contract_defined_not_registered", caller: "main", request: {} };
  const after = { ...before, status: "registered_in_smart_tray_host" };
  const run = (a, b, input = meta) => reviewMetadata(input, files, [],
    ref => JSON.stringify(ref === "HEAD" ? b : a));
  assert.deepEqual(run(before, after), []);
  for (const [a, b] of [[undefined, after], [before, undefined], [after, before],
    [before, { ...after, request: { newField: 1 } }], [before, { ...after, caller: "other" }],
    [before, { ...after, status: "other" }]]) assert.ok(run(a, b).length);
  assert.ok(run(before, after, { ...meta, body: meta.body.replace("L2", "L1") }).length);
  assert.ok(run(before, after, pr).length);
});

test("原生热键、前台切换、写窗与恢复入口要求 L2", () => {
  const low = { ...pr, title: "交互", body: pr.body.replace("L2", "L1") };
  for (const path of ["crates/wm-win/src/smart_tray/keys.rs", "crates/wm-win/src/smart_tray/tray.rs",
    "crates/wm-win/src/window_overlay.rs", "src/runtime/win32_backend.rs", "src/runtime/hotkey_apply.rs",
    "crates/wm-core/src/window_write.rs", "crates/wm-core/src/hotkey.rs", "tauri.conf.json"]) {
    assert.ok(reviewMetadata(low, ["app/src-tauri/" + path]).length, path);
  }
});

test("非草稿验收不能用裸 SHA、自审或未通过代替，允许引用独审评论", () => {
  const sha = "d".repeat(40);
  const trial = { ...pr, draft: false, head: { ...pr.head, sha } };
  const audit = value => reviewMetadata({ ...trial, body: pr.body + "\n独立验收：" + value }, [contract, fixture]);
  for (const value of [sha, "自审未通过 " + sha, "待独审 " + sha, "通过 用户 " + sha,
    "通过 peer " + sha + " " + "a".repeat(40)]) assert.ok(audit(value).length, value);
  assert.ok(reviewMetadata({ ...trial, body: pr.body + " GPT-6\n独立验收：通过 用户 " + sha }, [contract, fixture]).length);
  assert.deepEqual(audit("通过 peer " + sha + " https://github.com/org/repo/pull/1#issuecomment-2"), []);
});

test("合成补测使用实际风险，不能让正文示例代替关联", () => {
  const low = { ...pr, title: "补测", body: pr.body.replace("L2", "L0") };
  const files = ["window_restore/tests.rs", "window_write/tests/readback.rs"]
    .map(file => "app/src-tauri/crates/wm-win/src/" + file);
  assert.deepEqual(reviewMetadata(low, files), []);
  assert.ok(reviewMetadata(low, [...files, "app/src-tauri/crates/wm-win/src/window_restore/native.rs"]).length);
  for (const code of ["~~~\nRefs #564\n~~~", "`Refs #564`", "> Refs #564"]) {
    assert.ok(reviewMetadata({ ...pr, body: pr.body.replace("Refs #564", code) }, [contract, fixture]).length);
  }
});
