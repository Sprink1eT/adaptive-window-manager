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
