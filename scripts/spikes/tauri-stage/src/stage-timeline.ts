// 舞台层时间轴：与 #101 的 stage_common.py / Stage.qml 同一套常量（秒）。纯函数，无 DOM。
export const CELL_PX = 80;
export const ANIM_END_S = 6.0;
export const GRID = { start: 0, spread: 0.6, line: 0.5 };
export const RULER_IN = { start: 0.6, dur: 0.8 };
export const PEN = { start: 1.4, edge: 0.55 };
export const GHOST = { start: 3.6, dur: 0.5 };
export const RULER_OUT = { start: 4.4, dur: 0.8 };
export const FADE = { start: 5.2, dur: 0.8 };
export const EMIT = { start: 1.0, dur: 0.6, life: 4.2 };
export const RULER_THICKNESS_PX = 28;
export const PEN_WIDTH_PX = 2;
export const GLYPHS = "0123456789+-=/\\|_.:*#%@";
export const GLYPH_PX = 16;

export const clamp01 = (x: number) => Math.max(0, Math.min(1, x));
export const progress = (t: number, start: number, dur: number) => clamp01((t - start) / dur);
export const easeOut = (p: number) => 1 - (1 - p) ** 3;
export const easeIn = (p: number) => p ** 3;

export interface Rect { x: number; y: number; w: number; h: number }
export interface PlayPayload { t0: number; particles: number; rect: Rect }
