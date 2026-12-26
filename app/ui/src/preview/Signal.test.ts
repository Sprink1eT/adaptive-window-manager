import { expect, it } from "vitest";
import { seat } from "./FeedbackDemo";
import { signalWidth } from "./Signal";

const frame = { x: 176, y: 91, width: 482, height: 347 };
const desk = { width: 833, height: 529 };

it("常规反馈和确认操作以整个窗口中轴为锚点，文字长短不改中心", () => {
  const widths = [24, signalWidth("ok", "这样就好"), signalWidth("offer", "每行多一张"),
    signalWidth("auto", "已加宽"), signalWidth("compare", "")];
  for (const width of widths) {
    expect(seat(frame, desk, "top", 3, width, width === 186))
      .toEqual({ left: 417, top: 87, below: false });
  }
});

it("先找能居中的一边，实在放不下才偏移，不能遮挡常驻便签", () => {
  const narrow = { ...frame, x: 45, y: 62, width: 205, height: 230 };
  const area = { width: 295, height: 354 };
  expect(seat(narrow, area, "top", 3, 112, false)).toEqual({ left: 147.5, top: 296, below: true });
  expect(seat(narrow, area, "bottom", 3, 112, false)?.below).toBe(false);
  expect(seat({ ...narrow, y: 0 }, area, "right", 3, 112, false)?.below).toBe(true);
  expect(seat(narrow, { ...area, height: 300 }, "top", 3, 112, false)?.left).toBe(217);
  expect(seat(narrow, { ...area, height: 300 }, "top", 3, 186, true)).toBeNull();
  expect(seat(frame, desk, "small", 3, 84, false)).toBeNull();
});

it("建议试摆沿用预先留好的下沿，变宽途中不让确认按钮突然换边", () => {
  const area = { width: 494, height: 502 };
  const initial = { x: 75, y: 78, width: 345, height: 347 };
  const below = seat(initial, area, "top", 3, 186, true)?.below;
  expect(below).toBe(true);
  for (const width of [345, 396, 442, 454]) {
    const win = { ...initial, x: (area.width - width) / 2, width };
    expect(seat(win, area, "top", 3, width === 345 ? 112 : 186, width !== 345, below))
      .toEqual({ left: 247, top: 429, below: true });
  }
});
