import { previewPalette } from "../../tokens";
import type { Frame, Size } from "./comfort";

export type Side = "top" | "bottom" | "left" | "right";
export type Placement = Side | "auto";
export type Dock = Side | "small" | "max";

const thickness = 24, pad = 3, gap = 2, dots = 16, block = thickness - 2 * pad;
const lineWidth = 48, lineHeight = 4;
const round = [8, 8, 8, 8];
const corners = {
  top: [8, 8, 0, 0], bottom: [0, 0, 8, 8],
  left: [8, 0, 0, 8], right: [0, 8, 8, 0],
};
export const clamp = (n: number, low: number, high: number) => Math.max(low, Math.min(n, high));
const vertical = (side: Dock) => side === "left" || side === "right";
const length = (edge: number, count: number) =>
  Math.round(clamp(edge / 4, 2 * pad + dots + count * gap + (count + 1) * block, 260));

function available(side: Side, win: Frame, desk: Size, count: number) {
  if (vertical(side)) {
    const room = side === "left" ? win.x : desk.width - win.x - win.width;
    return room >= thickness && length(win.height, count) <= win.height;
  }
  return (side === "top" ? win.y : desk.height - win.y - win.height) >= thickness;
}

function intersects(a: Frame, b: Frame) {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

// 只看几何，成员切换和滚轮预选都不会改变贴边方向。与本窗重叠的散窗不视为邻居。
export function chooseDock(win: Frame, desk: Size, count: number, placement: Placement, loose?: Frame): Dock {
  const occupied = (box: Frame) => loose && !intersects(win, loose) && intersects(box, loose);
  if (win.width < 140 || win.height < 100) {
    const line = { x: Math.round(win.x + win.width / 2) - lineWidth / 2,
      y: win.y - lineHeight, width: lineWidth, height: lineHeight };
    return win.y >= thickness && !occupied(line) ? "small" : "max";
  }
  const fits = (side: Side) => available(side, win, desk, count) && !occupied(layout(side, win, count, 0, true).plate);
  if (placement !== "auto" && fits(placement)) return placement;
  // 下沿只在手动选择时启用。
  return (["top", "left", "right"] as const).find(fits) ?? "max";
}

function piece(x: number, y: number, width: number, height: number,
  radius = [4, 4, 4, 4], opacity = 1, angle = 0) {
  return { x, y, width, height, radius, opacity, angle };
}
export type Piece = ReturnType<typeof piece>;
export interface Strip {
  plate: Piece;
  blocks: Piece[];
  more: Piece;
  label: Piece;
}

// 长度都按 CSS 像素取整。剩下的零头给当前块，不靠缩放整个标签来适配窗口。
function portions(total: number, count: number, current: number) {
  const unit = Math.floor(total / (count + 1));
  return Array.from({ length: count }, (_, i) => i === current ? total - unit * (count - 1) : unit);
}

export function layout(dock: Dock, win: Frame, count: number, current: number, open: boolean): Strip {
  const cx = Math.round(win.x + win.width / 2);
  const y = dock === "max" ? win.y : win.y - thickness;
  if ((dock === "max" || dock === "small") && !open) {
    const top = dock === "max" ? win.y : win.y - lineHeight;
    const left = cx - lineWidth / 2;
    const radius = dock === "max" ? [0, 0, 2, 2] : [2, 2, 0, 0];
    let x = left;
    const blocks = portions(lineWidth - (count - 1) * gap, count, current).map(width => {
      const rect = piece(x, top, width, lineHeight, radius);
      x += width + gap;
      return rect;
    });
    return {
      blocks,
      plate: piece(left - pad, top - 1, lineWidth + 2 * pad, lineHeight + 2, undefined, 0),
      label: piece(cx - 10, top, 20, 13, undefined, 0),
      more: piece(left + lineWidth - dots, top, dots, lineHeight, undefined, 0),
    };
  }

  const side = dock === "small" ? "top" : dock === "max" ? "bottom" : dock;
  const spine = vertical(side);
  const size = length(dock === "small" ? 0 : spine ? win.height : win.width, count);
  const x = dock === "small" || dock === "max" ? Math.round(cx - size / 2)
    : side === "left" ? win.x - thickness : side === "right" ? win.x + win.width : win.x + 8;
  const top = spine ? win.y : dock === "bottom" ? win.y + win.height : y;
  const plate = piece(x, top, spine ? thickness : size, spine ? size : thickness, corners[side]);
  let offset = pad;
  function next(span: number) {
    const rect = spine ? piece(x + pad, top + offset, block, span) : piece(x + offset, top + pad, span, block);
    offset += span + gap;
    return rect;
  }
  const blocks = portions(size - 2 * pad - dots - count * gap, count, current).map(next);
  const selected = blocks[current];
  const label = piece(Math.round(selected.x + selected.width / 2 - 10),
    Math.round(selected.y + selected.height / 2 - 6.5), 20, 13, undefined, 1, spine ? -90 : 0);
  return { plate, blocks, label, more: { ...next(dots), angle: spine ? 90 : 0 } };
}

function interpolate(a: Strip, b: Strip, t: number, rounding = t): Strip {
  const mix = (x: number, y: number) => x + (y - x) * t;
  const blend = (p: Piece, q: Piece) => piece(
    mix(p.x, q.x), mix(p.y, q.y), mix(p.width, q.width), mix(p.height, q.height),
    p.radius.map((r, i) => r + (q.radius[i] - r) * rounding), mix(p.opacity, q.opacity), mix(p.angle, q.angle),
  );
  return {
    plate: blend(a.plate, b.plate), blocks: a.blocks.map((rect, i) => blend(rect, b.blocks[i])),
    label: blend(a.label, b.label), more: blend(a.more, b.more),
  };
}

export function shift(strip: Strip, dx: number, dy: number): Strip {
  const move = (rect: Piece) => ({ ...rect, x: rect.x + dx, y: rect.y + dy });
  return {
    plate: move(strip.plate), blocks: strip.blocks.map(move),
    more: move(strip.more), label: move(strip.label),
  };
}

function detach(strip: Strip, dock: Dock, interrupted = false): Strip {
  const dx = dock === "left" ? -4 : dock === "right" ? 4 : 0;
  const dy = vertical(dock) ? 0 : dock === "bottom" || dock === "max" ? 4 : -4;
  const loose = shift(strip, interrupted ? 0 : dx, interrupted ? 0 : dy);
  if (loose.plate.opacity) loose.plate.radius = round;
  else loose.blocks.forEach(b => { b.radius = [2, 2, 2, 2]; });
  loose.more.opacity = loose.label.opacity = 0;
  return loose;
}

// 绕角时所有色块叠到同一方块上。手选对边时经过两个角，不扫过窗口正文。
function route(from: Dock, to: Dock, win: Frame, desk: Size, end: Strip): Strip[] {
  function corner(right: boolean, bottom: boolean) {
    const x = clamp(right ? win.x + win.width + 4 : win.x - thickness - 4, 0, desk.width - thickness);
    const y = clamp(bottom ? win.y + win.height + 4 : win.y - thickness - 4, 0, desk.height - thickness);
    return { ...end, plate: piece(x, y, thickness, thickness, round),
      blocks: end.blocks.map(() => piece(x + pad, y + pad, block, block)) };
  }
  if (from === "max" || to === "max" || from === "small" || to === "small") return [];
  if (vertical(from) === vertical(to)) return [from, to].map(side => corner(side === "right", side === "bottom"));
  return [corner(from === "right" || to === "right", from === "bottom" || to === "bottom")];
}

export type Motion = { from: Dock; to: Dock; start: Strip; interrupted: boolean };
const ease = (t: number) => t < .5 ? 2 * t * t : 1 - 2 * (1 - t) ** 2;

// 传入的是上次实际绘制的几何，中途改方向也从那一帧继续。数字的逐位滚动独立计时。
export function atTime(motion: Motion, end: Strip, elapsed: number, win: Frame, desk: Size): Strip {
  const { from, to, start, interrupted } = motion;
  if (from === to) {
    if (elapsed >= 180) return end;
    const t = elapsed / 180;
    return interpolate(start, end, ease(t), clamp(4 * t - (end.plate.opacity ? 0 : 3), 0, 1));
  }
  if (elapsed >= 340) return end;
  const lifted = detach(start, from, interrupted);
  if (elapsed < 80) return interpolate(start, lifted, elapsed / 80, Math.min(1, elapsed / 20));
  const landing = detach(end, to);
  if (elapsed < 260) {
    const poses = [lifted, ...route(from, to, win, desk, landing), landing];
    const progress = ease((elapsed - 80) / 180) * (poses.length - 1);
    const i = Math.min(Math.floor(progress), poses.length - 2);
    return interpolate(poses[i], poses[i + 1], progress - i);
  }
  return interpolate(landing, end, (elapsed - 260) / 80, Math.max(0, (elapsed - 320) / 20));
}

function luminance(hex: string) {
  function channel(i: number) {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4;
  }
  return .2126 * channel(1) + .7152 * channel(3) + .0722 * channel(5);
}

export function inkFor(hex: string) {
  const base = luminance(hex);
  const ratio = (n: number) => (Math.max(n, base) + .05) / (Math.min(n, base) + .05);
  const { stripLight, stripDark } = previewPalette;
  return ratio(luminance(stripLight)) >= ratio(luminance(stripDark)) ? stripLight : stripDark;
}
