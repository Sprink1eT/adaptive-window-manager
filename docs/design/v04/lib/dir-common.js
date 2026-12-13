/* 方向共用的绘图零件：方案分割线、逐段画框、序号气泡、提示胶囊。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, MOTION } = window.WM;

  /* 方案里所有窗口边界的 x / y（去掉屏幕边），即这套排布的“基准线”。 */
  function splits(place, W, H) {
    const xs = new Set(), ys = new Set();
    Object.values(place).forEach(([x, y, w, h]) => { [x, x + w].forEach((v) => v > 0 && v < W && xs.add(v)); [y, y + h].forEach((v) => v > 0 && v < H && ys.add(v)); });
    return { xs: [...xs].sort((a, b) => a - b), ys: [...ys].sort((a, b) => a - b) };
  }

  /* 按进度 p（0–1）描出矩形周长，从左上角顺时针，像笔在画。返回笔尖位置。 */
  function strokeRect(ctx, r, p) {
    const [x, y, w, h] = r, per = 2 * (w + h), len = per * MOTION.clamp01(p);
    ctx.beginPath();
    ctx.setLineDash([len, per + 1]);
    ctx.rect(x, y, w, h);
    ctx.stroke();
    ctx.setLineDash([]);
    let d = len;
    if (d <= w) return [x + d, y]; d -= w;
    if (d <= h) return [x + w, y + d]; d -= h;
    if (d <= w) return [x + w - d, y + h]; d -= w;
    return [x, y + h - d];
  }

  /* 工程图的零件序号气泡：圆圈 + 编号。 */
  function balloon(ctx, cx, cy, n, pal, accent, r) {
    r = r || 9;
    ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.fillStyle = pal.paper; ctx.fill();
    ctx.lineWidth = accent ? 1.5 : 1; ctx.strokeStyle = accent ? pal.accentLine : pal.ink; ctx.stroke();
    ctx.font = PAINT.font(T.type.micro, T.weight.semibold, T.font.mono);
    ctx.fillStyle = accent ? pal.accentLine : pal.ink; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
    ctx.fillText(String(n), cx, cy + 0.5); ctx.textAlign = 'start';
  }

  /* 顶部居中的提示胶囊（热键、方案名、结果）。 */
  function hud(ctx, S, view) {
    if (!S.hud) return;
    const a = Math.min(1, S.hudT / 0.12) * (S.hudT > 1.3 ? Math.max(0, 1 - (S.hudT - 1.3) / 0.3) : 1);
    ctx.save(); ctx.globalAlpha = a;
    ctx.font = PAINT.font(T.type.caption, T.weight.medium);
    const w = ctx.measureText(S.hud).width + 28, h = 28, x = view.ox + (2560 * view.s - w) / 2, y = view.oy + 18;
    ctx.beginPath(); ctx.roundRect(x, y, w, h, h / 2);
    ctx.fillStyle = S.pal.ink; ctx.fill();
    ctx.fillStyle = S.pal.paper; ctx.textBaseline = 'middle'; ctx.fillText(S.hud, x + 14, y + h / 2 + 0.5);
    ctx.restore();
  }

  /* 按面积从大到小画，小窗永远在上面，运动中不会被大窗盖住。 */
  function bySizeDesc(S) {
    return STORY.WINDOWS.slice().sort((a, b) => {
      const ra = S.ghost[a.id].value, rb = S.ghost[b.id].value;
      return rb[2] * rb[3] - ra[2] * ra[3];
    });
  }

  window.WM.DIRC = { splits, strokeRect, balloon, hud, bySizeDesc };
})();
