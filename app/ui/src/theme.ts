// 主题：把 tokens.ts 生成为 CSS 变量注入页面（#171）。样式表只引用变量。
// 三种模式都真的切换：跟随系统（默认，不写 data-theme，按 prefers-color-scheme）、
// 浅色（data-theme="light"）、深色（data-theme="dark"）。
// 减少动画：跟随系统 prefers-reduced-motion，也可用 data-motion="reduce" 强制（演示与验收用）。
import { tokens, type ShellColors } from "../tokens";

export type ThemeMode = "system" | "light" | "dark";

const STYLE_ID = "awm-design-tokens";

function kebab(name: string): string {
  return name.replace(/[A-Z0-9]+/g, (part) => `-${part.toLowerCase()}`);
}

function shellVariables(colors: ShellColors): string {
  return Object.entries(colors)
    .map(([name, value]) => `--color-${kebab(name)}: ${value};`)
    .join(" ");
}

function group(prefix: string, values: Record<string, string | number>, unit = ""): string {
  return Object.entries(values)
    .map(([name, value]) => `--${prefix}-${kebab(name)}: ${value}${typeof value === "number" ? unit : ""};`)
    .join(" ");
}

/** 由令牌生成整张变量表（纯函数，便于测试）。 */
export function themeCss(): string {
  const shared = [
    `--color-readout-background: ${tokens.colors.readout.background};`,
    `--color-readout-text: ${tokens.colors.readout.text};`,
    `--color-neutral-app: ${tokens.colors.neutralApp};`,
    `--color-accent: var(--color-text);`,
    group("font-family", tokens.fontFamilies),
    group("font-size", tokens.fontSizes),
    group("font-weight", tokens.fontWeights),
    group("space", tokens.spacing),
    group("radius", tokens.radii),
    group("border", tokens.borders),
    group("size", tokens.sizes),
    group("motion", tokens.motion, "ms"),
  ].join(" ");
  const lightVars = shellVariables(tokens.colors.light);
  const darkVars = shellVariables(tokens.colors.dark);
  return [
    `:root { ${shared} color-scheme: light dark; ${lightVars} }`,
    `@supports (color: ${tokens.colors.accent}) { :root { --color-accent: ${tokens.colors.accent}; } }`,
    `:root[data-theme="light"] { color-scheme: light; ${lightVars} }`,
    `:root[data-theme="dark"] { color-scheme: dark; ${darkVars} }`,
    `@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { ${darkVars} } }`,
  ].join("\n");
}

/** 注入（或更新）令牌变量表。 */
export function installTheme(doc: Document = document): void {
  let style = doc.getElementById(STYLE_ID);
  if (style === null) {
    style = doc.createElement("style");
    style.id = STYLE_ID;
    doc.head.appendChild(style);
  }
  style.textContent = themeCss();
}

export function setThemeMode(mode: ThemeMode, doc: Document = document): void {
  if (mode === "system") {
    delete doc.documentElement.dataset.theme;
  } else {
    doc.documentElement.dataset.theme = mode;
  }
}

/** 强制减少动画（验收用）；false 时回到跟随系统。 */
export function setForceReducedMotion(force: boolean, doc: Document = document): void {
  if (force) {
    doc.documentElement.dataset.motion = "reduce";
  } else {
    delete doc.documentElement.dataset.motion;
  }
}

/** 当前是否减少动画：系统设置或强制标记任一为真。 */
export function prefersReducedMotion(doc: Document = document): boolean {
  if (doc.documentElement.dataset.motion === "reduce") {
    return true;
  }
  const view = doc.defaultView;
  return typeof view?.matchMedia === "function" && view.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
