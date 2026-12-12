// 舞台层线稿颜色令牌（与 Tokens.qml 的 stage* 同值）。绘制代码只引用这里，不写颜色字面量。
export const stageTokens = {
  grid: "rgba(255,255,255,0.12)",
  ruler: "rgba(255,255,255,0.16)",
  ink: "rgba(255,255,255,0.92)",
  ghost: "rgba(255,255,255,0.09)",
  glyph: "rgba(235,235,235,0.8)",
  glyphFont: "10px Consolas, monospace",
} as const;
