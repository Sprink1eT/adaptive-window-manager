import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bindDiagnosticCard } from "./auto-fit/diagnostic-card-witness";
import { armHostedPair } from "./hosted-stack";
import control from "./hosted-client-105.json";

type Mark = readonly [string, string, number, number];
type Client = readonly [number, number, number];
type Result = { armed?: boolean; complete?: boolean; separated?: boolean; buttonHit?: boolean };
const old: Mark = ["hosted-test", "old", 1, 1];
const current: Mark = ["hosted-test", "current", 2, 1];
// 客户区是旧托管回执的原生测量。单独绑定页面几何，不从页面反推。
const physical: Client = [control.client[0], control.client[1], control.client[2]];
const witness = (globalThis as unknown as {
  __awmToastStackCheck: Parameters<typeof armHostedPair>[0] & {

    measure(token: number, old: Mark, current: Mark): Result;
  };
}).__awmToastStackCheck;
let cards: HTMLElement[];
let boxes: number[][];
let viewport: { width: number; height: number; offsetLeft: number; offsetTop: number; scale: number };

beforeEach(() => {
  viewport = { width: control.viewport[0], height: control.viewport[1], offsetLeft: 0, offsetTop: 0, scale: 1 };
  boxes = control.cards.map((card) => [...card]);
  vi.stubGlobal("visualViewport", viewport);
  vi.stubGlobal("devicePixelRatio", 1.5);
  const stack = document.createElement("div");
  stack.className = "toast-stack";
  cards = ["superseded", "shown"].map((phase, slot) => {
    const card = document.createElement("section");
    card.className = "toast-card";
    card.dataset.phase = phase;
    card.style.opacity = "1";
    card.getAnimations = () => [];
    card.getBoundingClientRect = () => {
      const [left, top, right, bottom] = boxes[slot];
      return new DOMRect(left, top, right - left, bottom - top);
    };
    stack.append(card);
    bindDiagnosticCard(card, slot === 0 ? old : current);
    return card;
  });
  const button = document.createElement("button");
  button.className = "button--primary";
  button.style.opacity = "1";
  button.getBoundingClientRect = () => new DOMRect(243, 49, 60, 18);
  cards[1].append(button);
  document.body.append(stack);
  document.elementFromPoint = (x, y) =>
    y <= 28.7 ? cards[0] : y < 32.6 ? null : x >= 243 && y >= 49 ? button : cards[1];
});

afterEach(() => {
  document.body.replaceChildren();
  Reflect.deleteProperty(document, "elementFromPoint");
  vi.unstubAllGlobals();
});

describe("v6 托管 arm 接线与最终 #267 见证", () => {
  it("旧四参调用在布局与按钮均合格时仍拒绝", () => {
    expect(witness.measure(11, old, current)).toMatchObject({ complete: true, separated: true, buttonHit: true });
    expect(Reflect.apply(witness.arm, null, [12, old, current, 1000])).toMatchObject({ armed: false });
  });

  it("实际托管适配器传递 105 原生测量客户区，正控可布防", () => {
    const arm = vi.spyOn(witness, "arm");
    try {
      expect(armHostedPair(witness, 13, old, current, physical)).toMatchObject({ armed: true, buttonHit: true });
      expect(arm).toHaveBeenCalledWith(13, old, current, 1000, [480, 105, 1.5]);
    } finally {
      arm.mockRestore();
    }
  });

  it.each([0, 1])("第 %i 张卡越过原生客户区，DOM 可见且按钮命中仍拒绝", (slot) => {
    if (slot === 0) {
      viewport.width = 320.5;
      boxes[0][2] = 320.25;
    } else {
      viewport.height = 70.5;
      boxes[1][3] = 70.25;
    }
    expect(witness.measure(14, old, current)).toMatchObject({ complete: true, separated: true, buttonHit: true });
    expect(armHostedPair(witness, 15, old, current, physical)).toMatchObject({ armed: false });
  });
});
