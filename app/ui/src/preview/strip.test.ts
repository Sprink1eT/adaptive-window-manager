import { expect, it } from "vitest";
import { previewPalette } from "../../tokens";
import { atTime, chooseDock, inkFor, layout } from "./strip";

const desk = { width: 833, height: 529 };
const win = { x: 145, y: 74, width: 544, height: 381 };

it("三窗上沿便签贴顶偏右 8，留白 3、缝宽 2，当前块拿两份及取整余量", () => {
  const strip = layout("top", win, 3, 0, false);
  expect(strip.plate).toMatchObject({ x: 153, y: 50, width: 136, height: 24, radius: [8, 8, 0, 0] });
  expect(strip.blocks.map(b => [b.x, b.y, b.width, b.height])).toEqual([
    [156, 53, 54, 18], [212, 53, 27, 18], [241, 53, 27, 18],
  ]);
  expect(strip.more).toMatchObject({ x: 270, y: 53, width: 16, height: 18 });
  expect(layout("top", { ...win, width: 550 }, 3, 1, false).blocks.map(b => b.width)).toEqual([27, 56, 27]);
  expect(layout("bottom", win, 2, 0, false).plate).toMatchObject({ y: 455, radius: [0, 0, 8, 8] });
});

it("自动依次试上、左、右；叠在窗口内的散窗不占位，下沿只由手动指定", () => {
  const high = { ...win, y: 0 };
  const neighbor = { x: 160, y: 50, width: 200, height: 24 };
  expect(chooseDock(win, desk, 2, "auto", neighbor)).toBe("left");
  expect(chooseDock(win, desk, 2, "auto", { ...neighbor, height: 25 })).toBe("top");
  expect(chooseDock(win, desk, 3, "bottom")).toBe("bottom");
  expect(chooseDock(high, desk, 3, "auto")).toBe("left");
  expect(chooseDock({ ...high, x: 23 }, desk, 3, "auto")).toBe("right");
  expect(chooseDock({ ...high, x: 0, width: desk.width }, desk, 3, "auto")).toBe("max");
  expect(layout("left", high, 3, 1, false).label.angle).toBe(-90);
});

it("小窗和最大化用居中的 48 × 4 细线，前者在外侧，后者在内侧", () => {
  const small = { ...win, width: 126, height: 92 };
  expect(chooseDock(small, desk, 3, "left")).toBe("small");
  const strip = layout("small", small, 3, 0, false);
  expect(strip.blocks[0]).toMatchObject({ x: 184, y: 70, height: 4 });
  expect(strip.blocks[2].x + strip.blocks[2].width).toBe(232);
  expect(strip.plate.opacity + strip.label.opacity + strip.more.opacity).toBe(0);
  expect(layout("small", small, 3, 0, true).plate).toMatchObject({ x: 158, y: 50, width: 100 });
  const full = { ...desk, x: 0, y: 0 };
  expect(layout("max", full, 3, 0, false).blocks[0].y).toBe(0);
  expect(layout("max", full, 3, 0, true).plate.radius).toEqual([0, 0, 8, 8]);
});

it("先圆角并脱离 4px，再收成角外方块，贴合最后 20ms 才恢复直角，中途转向不跳帧", () => {
  const start = layout("top", win, 3, 1, false);
  const end = layout("left", win, 3, 1, false);
  const sample = (elapsed: number) => atTime({ from: "top", to: "left", start, interrupted: false }, end, elapsed, win, desk);
  expect(sample(20).plate).toMatchObject({ y: 49, radius: [8, 8, 8, 8] });
  expect(sample(80).plate.y).toBe(46);
  expect(sample(170).plate).toMatchObject({ x: 117, y: 46, width: 24, height: 24 });
  expect(sample(170).more.opacity).toBe(0);
  expect(sample(260).plate.x).toBe(117);
  expect(sample(320).plate.radius).toEqual([8, 8, 8, 8]);
  expect(sample(340)).toBe(end);
  const turn = { from: "left", to: "top", start: sample(121), interrupted: true } as const;
  expect(atTime(turn, start, 0, win, desk)).toEqual(turn.start);
  expect(atTime(turn, start, 340, win, desk)).toBe(start);
});

it("按相对亮度在两种字色之间取对比度高者", () => {
  const { stripLight: light, stripDark: dark } = previewPalette;
  expect(["#000000", "#FFFFFF", "#808080", "#FFD400", "#1E3A8A", "#F7C6D4"].map(inkFor))
    .toEqual([light, dark, dark, dark, light, dark]);
});
