// 舞台层绘制：给定时间 t 把一帧画到 Canvas2D。无状态（粒子数组除外，由调用方持有）。
import {
  CELL_PX, EMIT, FADE, GHOST, GLYPHS, GLYPH_PX, GRID, PEN, PEN_WIDTH_PX, RULER_IN, RULER_OUT,
  RULER_THICKNESS_PX, easeIn, easeOut, progress, type Rect,
} from "./stage-timeline";
import { stageTokens as tk } from "./tokens-stage";

export interface Particle { x: number; y: number; vx: number; vy: number; born: number; phase: number; period: number }

/** 字符图集：把 23 个字符一次画进离屏画布，之后每个粒子只做 drawImage（4000 次 drawText 会慢得多）。 */
export function makeAtlas(): HTMLCanvasElement {
  const atlas = document.createElement("canvas");
  atlas.width = GLYPH_PX * GLYPHS.length;
  atlas.height = GLYPH_PX;
  const c = atlas.getContext("2d")!;
  c.font = tk.glyphFont;
  c.fillStyle = tk.glyph;
  c.textAlign = "center";
  c.textBaseline = "middle";
  [...GLYPHS].forEach((ch, i) => c.fillText(ch, i * GLYPH_PX + GLYPH_PX / 2, GLYPH_PX / 2));
  return atlas;
}

export function makeParticles(n: number, w: number, h: number): Particle[] {
  return Array.from({ length: n }, () => {
    const angle = Math.random() * Math.PI * 2;
    const speed = 5 + Math.random() * 55; // 与 Qt 版 magnitude 30±25 同量级
    return {
      x: Math.random() * w, y: Math.random() * h,
      vx: Math.cos(angle) * speed, vy: Math.sin(angle) * speed,
      born: EMIT.start + Math.random() * EMIT.dur,
      phase: Math.random() * GLYPHS.length, period: 0.18 + Math.random() * 0.12,
    };
  });
}

function drawGrid(c: CanvasRenderingContext2D, w: number, h: number, t: number) {
  c.fillStyle = tk.grid;
  const cols = Math.ceil(w / CELL_PX) + 1;
  const rows = Math.ceil(h / CELL_PX) + 1;
  for (let i = 0; i < cols; i++) {
    c.fillRect(i * CELL_PX, 0, 1, h * easeOut(progress(t, i * GRID.spread / (cols - 1), GRID.line)));
  }
  for (let i = 0; i < rows; i++) {
    c.fillRect(0, i * CELL_PX, w * easeOut(progress(t, i * GRID.spread / (rows - 1), GRID.line)), 1);
  }
}

function drawRuler(c: CanvasRenderingContext2D, w: number, r: Rect, t: number) {
  const inP = easeOut(progress(t, RULER_IN.start, RULER_IN.dur));
  const outP = easeIn(progress(t, RULER_OUT.start, RULER_OUT.dur));
  const y = -40 + (r.y - RULER_THICKNESS_PX + 40) * inP - (r.y + 40) * outP;
  c.fillStyle = tk.ruler;
  c.fillRect(0, y, w, RULER_THICKNESS_PX);
}

/** 铅笔：上 → 右 → 下 → 左逐边描出，每条边带 ±0.12° 的抖动（绕起点旋转）。 */
function drawPen(c: CanvasRenderingContext2D, r: Rect, t: number) {
  const edges: [number, number, number, number, number, number][] = [
    [r.x, r.y, r.w, 0, 0, 37], [r.x + r.w, r.y, 0, r.h, 0, 41],
    [r.x + r.w, r.y + r.h, -r.w, 0, 0, 43], [r.x, r.y + r.h, 0, -r.h, 0, 47],
  ];
  c.fillStyle = tk.ink;
  edges.forEach(([x, y, dx, dy, , freq], i) => {
    const p = progress(t, PEN.start + i * PEN.edge, PEN.edge);
    c.save();
    c.translate(x, y);
    c.rotate((Math.sin(t * freq) * 0.12 * Math.PI) / 180);
    const len = (dx || dy) * p;
    if (dx) c.fillRect(Math.min(0, len), -PEN_WIDTH_PX / 2, Math.abs(len), PEN_WIDTH_PX);
    else c.fillRect(-PEN_WIDTH_PX / 2, Math.min(0, len), PEN_WIDTH_PX, Math.abs(len));
    c.restore();
  });
}

function drawGhost(c: CanvasRenderingContext2D, r: Rect, t: number) {
  const p = progress(t, GHOST.start, GHOST.dur);
  c.globalAlpha *= p;
  c.fillStyle = tk.ghost;
  c.fillRect(r.x, r.y - 30 * (1 - easeOut(p)), r.w, r.h);
}

function drawParticles(c: CanvasRenderingContext2D, atlas: HTMLCanvasElement, ps: Particle[], t: number) {
  const baseAlpha = c.globalAlpha;
  for (const p of ps) {
    const age = t - p.born;
    if (age < 0 || age > EMIT.life) continue;
    const a = Math.min(1, age / 0.3) * Math.min(1, (EMIT.life - age) / 0.6); // 淡入 + 渐隐
    const g = Math.floor(age / p.period + p.phase) % GLYPHS.length;
    c.globalAlpha = baseAlpha * a;
    c.drawImage(atlas, g * GLYPH_PX, 0, GLYPH_PX, GLYPH_PX, p.x + p.vx * age, p.y + p.vy * age, GLYPH_PX, GLYPH_PX);
  }
  c.globalAlpha = baseAlpha;
}

export function drawFrame(
  c: CanvasRenderingContext2D, w: number, h: number, r: Rect, t: number,
  atlas: HTMLCanvasElement, ps: Particle[],
) {
  c.clearRect(0, 0, w, h);
  c.globalAlpha = 1 - progress(t, FADE.start, FADE.dur);
  drawGrid(c, w, h, t);
  drawRuler(c, w, r, t);
  drawPen(c, r, t);
  drawGhost(c, r, t);
  if (ps.length) drawParticles(c, atlas, ps, t);
  c.globalAlpha = 1;
}
