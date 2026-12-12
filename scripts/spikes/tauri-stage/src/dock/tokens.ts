// 把共用令牌 tokens.json（Rust 读入后经 dock_init 传来）翻译成 CSS 变量。颜色、尺寸、时长只在这里落地，
// 组件样式只用 var(--d-…)。夹具只给了深色调色板；浅色值是按 Fluent 浅色近似自补的（已在报告标注）。
export interface Appearance {
  material: "minimal" | "mica" | "glass";
  speed: number;
  idle_opacity: number;
  hover_preview: boolean;
  wheel_switch: boolean;
  theme: "auto" | "light" | "dark";
  reduce_motion: boolean;
  dock_anchor: "screen_edge" | "group";
}

export interface Member {
  id: number;
  label: string;
  protected: boolean;
  icon: string | null;
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Tokens = any;

/** "#AARRGGBB" 或 "#RRGGBB" → rgba()。 */
export function argb(c: string): string {
  const h = c.replace("#", "");
  const [a, r, g, b] = h.length === 8
    ? [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16), parseInt(h.slice(6, 8), 16)]
    : [255, parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
  return `rgba(${r},${g},${b},${(a / 255).toFixed(3)})`;
}

const LIGHT = {
  flyout: "#FCF9F9F9", stroke: "#14000000", hover: "#0A000000", text: "#E4000000", text2: "#9E000000",
  glassTint: "#99F3F3F3",
};

export function resolveDark(a: Appearance): boolean {
  if (a.theme !== "auto") return a.theme === "dark";
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export function reducedMotion(a: Appearance): boolean {
  return a.reduce_motion || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function applyTokens(el: HTMLElement, t: Tokens, a: Appearance): void {
  const dark = resolveDark(a);
  const p = t.color_typography_from_tokens_py.palette_dark;
  const shape = t.color_typography_from_tokens_py.shape;
  const reduce = reducedMotion(a);
  const ms = (v: number) => `${reduce ? 0 : Math.round(v * a.speed)}ms`;
  const exp = t.geometry.expanded_panel;
  const vars: Record<string, string> = {
    "--d-cap-w": `${t.collapsed.width_logical}px`,
    "--d-cap-h": `${t.collapsed.height_logical}px`,
    "--d-panel-w": `${exp.width_logical}px`,
    "--d-pad": `${exp.padding_logical}px`,
    "--d-row-h": `${exp.row_height_logical}px`,
    "--d-radius-cap": `${t.collapsed.width_logical / 2}px`,
    "--d-radius-panel": `${shape.md}px`,
    "--d-radius-row": `${shape.sm}px`,
    "--d-expand-ms": ms(t.expanded.expand_ms),
    "--d-hover-ms": ms(90),
    "--d-stagger-ms": reduce ? "0" : String(t.expanded.icon_stagger_ms * a.speed),
    "--d-stagger-cap-ms": reduce ? "0" : String(t.expanded.icon_stagger_cap_ms * a.speed),
    "--d-idle-opacity": String(a.idle_opacity),
    "--d-idle-ms": `${t.collapsed.idle_ms}ms`,
    "--d-accent": argb(t.color_typography_from_tokens_py.accent_default),
    "--d-critical": argb(p.critical),
    "--d-font": t.color_typography_from_tokens_py.font_families.map((f: string) => `"${f}"`).join(", "),
    "--d-fs-body": `${t.color_typography_from_tokens_py.type.body.size}px`,
    "--d-fs-caption": `${t.color_typography_from_tokens_py.type.caption.size}px`,
    "--d-flyout": argb(dark ? p.flyout : LIGHT.flyout),
    "--d-stroke": argb(dark ? p.control_stroke : LIGHT.stroke),
    "--d-hover": argb(dark ? p.control_hover : LIGHT.hover),
    "--d-text": argb(dark ? p.text : LIGHT.text),
    "--d-text2": argb(dark ? p.text_secondary : LIGHT.text2),
    "--d-glass-tint": argb(dark ? "#4D202020" : LIGHT.glassTint),
  };
  for (const [k, v] of Object.entries(vars)) el.style.setProperty(k, v);
  el.dataset.theme = dark ? "dark" : "light";
  el.dataset.material = a.material;
}

export const SPEED_TIERS: ReadonlyArray<readonly [string, number]> = [["快", 0.6], ["适中", 1], ["华丽", 1.6]];
