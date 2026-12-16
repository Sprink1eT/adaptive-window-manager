// @vitest-environment node
// 发布版 CSP 只允许同源样式。只断言 themeCss() 的返回值，抓不住令牌未写入产物的回归。
import { resolve } from "node:path";
import { build } from "vite";
import { expect, it } from "vitest";

import { tokens } from "../tokens";

it("撤销提示的主题令牌随入口的同源样式表交付", async () => {
  const result = await build({
    configFile: resolve(__dirname, "../../vite.config.js"),
    logLevel: "silent",
    build: { write: false, cssMinify: false },
  });
  if ("close" in result) throw new Error("此检查只接受单次构建");
  const files = [result].flat().flatMap((bundle) => bundle.output);
  const page = files.find((file) => file.type === "asset" && file.fileName === "index.html");
  if (page?.type !== "asset") throw new Error("缺少入口 HTML");
  const css = files
    .filter((file) => file.fileName.endsWith(".css") && String(page.source).includes(file.fileName))
    .map((file) => file.type === "asset" ? String(file.source) : "")
    .join("\n");
  expect(css).toContain(".toast-card");
  for (const colors of [tokens.colors.light, tokens.colors.dark]) {
    expect(css).toContain(`--color-surface: ${colors.surface};`);
    expect(css).toContain(`--color-primary-background: ${colors.primaryBackground};`);
  }
}, 15000);
