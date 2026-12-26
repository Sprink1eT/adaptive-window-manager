// 可选的离线集成检查。独立运行，不让日常 npm test 和正式构建依赖 Wasm 工具链。
import assert from "node:assert/strict";
import { test } from "node:test";
import { loadComfort } from "../ui/src/preview/comfort.ts";
import { simulator } from "../ui/src/preview/model.ts";
import { buildComfort } from "./preview-comfort.mjs";

const binary = await buildComfort();
const evaluate = await loadComfort(binary);

test("无宿主导入，三个初始窗口分别演示改大小、仅移动、保持", async () => {
  const module = await WebAssembly.compile(Buffer.from(binary, "base64"));
  assert.deepEqual(WebAssembly.Module.imports(module), []);
  const { windows } = simulator(evaluate).initial;
  assert.deepEqual(Object.values(windows).map(w => w.proposal.kind), ["resize", "move", "keep"]);
});

test("主线竖屏相邻像素输入分别计算，未授权时重开不执行新建议", () => {
  const { initial, simulate } = simulator(evaluate);
  const area = { width: 970, height: 1860, scale: 125 };
  const screen = simulate(initial, { type: "display", area });
  const small = simulate(screen, { type: "form", form: "下方横窗" });
  const frame = { x: 62, y: 1115, width: 713, height: 399 };
  assert.deepEqual(small.windows.album.opening, frame);
  assert.equal(evaluate({ ...area, scale: 100 }, frame).kind, "move");
  assert.equal(simulate(small, { type: "reopen" }).result, "changed");
  const resized = simulate(small, { type: "fit" });
  assert.deepEqual(resized.windows.album.applied, {
    kind: "resize", frame: { x: 175, y: 169, width: 620, height: 1413 },
  });
  const taller = simulate(resized, { type: "edit", frame: { ...frame, height: 400 } });
  const kept = simulate(taller, { type: "fit" });
  assert.equal(kept.result, "keep");
  assert.equal(kept.windows.album.applied, null);
});

test("文件页说明布局后只补缺口。布局变更不能沿用同宽高认可，空间不足不回退", () => {
  const { initial, simulate } = simulator(evaluate);
  const files = simulate(initial, { type: "switch", id: "files" });
  const layout = (scene, wide) => simulate(scene, { type: "layout", layout: { wide, supplied: true } });
  const original = files.windows.files.opening;
  assert.equal(files.windows.files.proposal.kind, "keep");
  const normal = layout(files, false);
  assert.equal(normal.windows.files.proposal.kind, "keep");
  assert.equal(simulate(normal, { type: "reopen" }).result, "changed");
  const wide = layout(normal, true);
  const resized = simulate(wide, { type: "fit" });
  assert.deepEqual(resized.windows.files.applied.frame, { ...original, width: 1060 });
  assert.equal(simulate(resized, { type: "fit" }).result, "keep");
  assert.equal(simulate(resized, { type: "undo" }).windows.files.applied, null);
  const small = simulate(wide, { type: "form", form: "小窗" });
  assert.equal(small.windows.files.proposal.frame.width, 1124);
  assert.equal(small.windows.files.proposal.frame.height, 592);
  const approved = simulate(wide, { type: "approve", id: "files" });
  assert.equal(simulate(approved, { type: "reopen" }).result, "auto");
  const rescale = scale => simulate(approved, { type: "display", area: { ...files.area, scale } });
  assert.equal(rescale(125).windows.files.proposal.frame.width, 1325);
  const cramped = rescale(175);
  assert.equal(cramped.windows.files.proposal, null);
  for (const type of ["fit", "reopen"]) assert.equal(simulate(cramped, { type }).result, "unknown");
});

test("不完整或矛盾的展示范围，不能退回仅凭外框给建议", () => {
  const { area, windows } = simulator(evaluate).initial;
  const required = { width: 900, height: 450 };
  const to = { width: 1100, height: 600 };
  assert.equal(evaluate(area, windows.files.opening, { required, to }), null);
  for (const width of [0, 899, 1101, Number.NaN, 2 ** 32 + 950]) {
    assert.equal(evaluate(area, windows.files.opening, { required, from: { width, height: 500 }, to }), null);
  }
});
