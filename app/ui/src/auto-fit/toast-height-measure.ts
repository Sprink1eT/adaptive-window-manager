// #244 卡片栈自然高度的测量（逻辑像素，向上取整）。
// 只量卡片本身：各卡边框盒高度之和加卡间距。不量 .toast-stack 自身，
// 因为它在提示窗里有 min-height: 100vh 并贴底对齐，量它只会得到视口高度，宿主永远缩不回去。
// 用计算样式的 height 而不是 getBoundingClientRect：前者是布局尺寸，不受入场/退场的位移和缩放影响；
// 阴影不参与布局，也不会被算进去。退场中的卡片仍在 DOM 里，照常计入。

function px(value: string): number {
  const number = Number.parseFloat(value);
  return Number.isFinite(number) ? number : Number.NaN;
}

function borderBoxHeight(style: CSSStyleDeclaration): number {
  const height = px(style.height);
  if (style.boxSizing === "border-box") {
    return height;
  }
  const extras = [style.paddingTop, style.paddingBottom, style.borderTopWidth, style.borderBottomWidth].map(px);
  return extras.reduce((sum, item) => sum + (Number.isFinite(item) ? item : 0), height);
}

/** 卡片栈的内容高度；没有卡片或样式还没算出（例如测试环境）时返回 null，不报告。 */
export function measureToastStack(stack: HTMLElement): number | null {
  const view = stack.ownerDocument.defaultView;
  const cards = Array.from(stack.children);
  if (view === null || cards.length === 0) {
    return null;
  }
  let total = 0;
  for (const card of cards) {
    const height = borderBoxHeight(view.getComputedStyle(card));
    if (!Number.isFinite(height) || height <= 0) {
      return null;
    }
    total += height;
  }
  const gap = px(view.getComputedStyle(stack).rowGap);
  if (Number.isFinite(gap) && gap > 0) {
    total += gap * (cards.length - 1);
  }
  // 浮点误差不应多出 1 px（68.0000001 仍是 68）。
  return Math.ceil(total - 1e-3);
}
