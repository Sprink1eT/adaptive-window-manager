// 令牌与主题（#171，ADR 0010 第 3 节）：组件与样式表不写颜色字面量，颜色只来自 tokens.ts；
// 浅色、深色与跟随系统三种都能切换。
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

import { tokens } from "../tokens";
import { setThemeMode, themeCss } from "./theme";

const SRC = __dirname;
const COLOR_LITERAL = /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/;

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      return name === "fixtures" ? [] : sourceFiles(path);
    }
    const isSource = /\.(ts|tsx|css)$/.test(name) && !/\.test\.tsx?$/.test(name);
    return isSource ? [path] : [];
  });
}

function relativeLuminance(hex: string): number {
  const clean = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((offset) => {
    const channel = Number.parseInt(clean.slice(offset, offset + 2), 16) / 255;
    return channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(fg: string, bg: string): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

describe("令牌与主题", () => {
  it("ui/src 下的产品源码没有颜色字面量", () => {
    // 注释里的 Issue 编号（如 #171）不是颜色，先去掉注释再查。
    const code = (path: string) =>
      readFileSync(path, "utf8")
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/(^|[^:])\/\/.*$/gm, "$1");
    const offenders = sourceFiles(SRC).filter((path) => COLOR_LITERAL.test(code(path)));
    expect(offenders.map((path) => relative(SRC, path))).toEqual([]);
  });

  it("浅色与深色各自给齐同一组颜色", () => {
    expect(Object.keys(tokens.colors.dark).sort()).toEqual(Object.keys(tokens.colors.light).sort());
  });

  it("生成的 CSS 覆盖浅色、深色、跟随系统、行高与交互态令牌", () => {
    const css = themeCss(tokens);
    expect(css).toContain(":root {");
    expect(css).toContain(':root[data-theme="dark"]');
    expect(css).toContain(':root[data-theme="light"]');
    expect(css).toContain("prefers-color-scheme: dark");
    expect(css).toContain("AccentColor");
    expect(css).toContain(`--line-height-body: ${tokens.lineHeights.body};`);
    expect(css).toContain(`--color-text: ${tokens.colors.light.text};`);
    expect(css).toContain(`--color-text: ${tokens.colors.dark.text};`);
    expect(css).toContain(`--color-backdrop: ${tokens.colors.light.backdrop};`);
    expect(css).toContain(`--color-backdrop: ${tokens.colors.dark.backdrop};`);
    expect(css).toContain(`--color-caution: ${tokens.colors.light.caution};`);
    expect(css).toContain(`--color-caution: ${tokens.colors.dark.caution};`);
    expect(css).toContain(`--color-primary-hover: ${tokens.colors.light.primaryHover};`);
    expect(css).toContain(`--color-secondary-hover: ${tokens.colors.dark.secondaryHover};`);
  });

  it("浅色与深色的正文、语义色与按钮悬停态对比度均达到 WCAG AA（≥ 4.5）", () => {
    for (const palette of [tokens.colors.light, tokens.colors.dark]) {
      const pairs: ReadonlyArray<[string, string]> = [
        [palette.text, palette.background],
        [palette.text, palette.surface],
        [palette.text, palette.surface2],
        [palette.text, palette.dangerSurface],
        [palette.text, palette.cautionSurface],
        [palette.text, palette.secondaryHover],
        [palette.text, palette.secondaryPressed],
        [palette.textSecondary, palette.surface],
        [palette.success, palette.surface],
        [palette.success, palette.successSurface],
        [palette.caution, palette.surface],
        [palette.caution, palette.cautionSurface],
        [palette.danger, palette.surface],
        [palette.danger, palette.dangerSurface],
        [palette.primaryText, palette.primaryBackground],
        [palette.primaryText, palette.primaryHover],
        [palette.primaryText, palette.primaryPressed],
      ];
      for (const [fg, bg] of pairs) {
        expect(contrastRatio(fg, bg)).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("主样式表覆盖系统高对比与减少动画，不用滤镜提亮按钮", () => {
    const css = readFileSync(join(SRC, "styles.css"), "utf8");
    expect(css).toContain("@media (forced-colors: active)");
    expect(css).toContain("@media (prefers-reduced-motion: reduce)");
    // 与状态属性选择器同等优先级，避免关闭动画后仍脉动、高对比仍出现主题光晕。
    const reduced = css.split("@media (prefers-reduced-motion: reduce)")[1].split("\n}")[0];
    expect(reduced).toMatch(/\.status-dot\[data-status\]\s*\{\s*animation: none/);
    expect(reduced).toContain(".button:active:not(:disabled)");
    const forced = css.split("@media (forced-colors: active)")[1];
    expect(forced).toMatch(/\.status-dot\[data-status\]\s*\{[^}]*box-shadow: none/);
    expect(forced).toMatch(/\.button--primary:not\(:disabled\)[^{]*\{[^}]*forced-color-adjust: none;[^}]*background: Highlight;[^}]*color: HighlightText;/);
    expect(css).not.toContain("filter: brightness");
  });

  it("切换主题只改根节点属性", () => {
    setThemeMode("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    setThemeMode("system");
    expect(document.documentElement.dataset.theme).toBeUndefined();
  });
});
