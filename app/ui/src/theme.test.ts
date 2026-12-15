// 令牌与主题（#171，ADR 0010 第 3 节）：组件与样式表不写颜色字面量，颜色只来自 tokens.ts；
// 浅色、深色与跟随系统三种都能切换。
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

import { tokens } from "../tokens";
import { installTheme, setThemeMode, themeCss } from "./theme";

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

  it("生成的 CSS 覆盖浅色、深色、跟随系统与系统强调色", () => {
    const css = themeCss();
    expect(css).toContain(":root {");
    expect(css).toContain(':root[data-theme="dark"]');
    expect(css).toContain(':root[data-theme="light"]');
    expect(css).toContain("prefers-color-scheme: dark");
    expect(css).toContain("AccentColor");
    expect(css).toContain(`--color-text: ${tokens.colors.light.text};`);
    expect(css).toContain(`--color-text: ${tokens.colors.dark.text};`);
  });

  it("切换主题只改根节点属性", () => {
    installTheme(document);
    setThemeMode("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    setThemeMode("system");
    expect(document.documentElement.dataset.theme).toBeUndefined();
  });
});
