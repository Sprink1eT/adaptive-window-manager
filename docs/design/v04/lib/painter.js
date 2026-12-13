/* 舞台画师：在 Canvas 上画“模拟桌面”和“窗口”。
 * 关键约定：文字永远按固定字号画、只裁切不缩放，所以窗口在运动中变大变小时字不会被拉伸；
 * 运动中可以把内容换成骨架条（contentAlpha→0），落定后再交叉淡入真实内容。隐私窗没有内容分支。 */
(function () {
  'use strict';
  const { TOKENS: T, ICONS, STORY } = window.WM;
  const CIRCLED = ['', '①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨'];

  function font(size, weight, family) { return `${weight || T.weight.regular} ${size}px ${family || T.font.ui}`; }

  function fitText(ctx, text, max) {
    if (ctx.measureText(text).width <= max) return text;
    let s = text;
    while (s.length > 1 && ctx.measureText(s + '…').width > max) s = s.slice(0, -1);
    return s + '…';
  }

  function wrap(ctx, text, max) {
    const lines = [];
    let cur = '';
    for (const ch of text) {
      if (ctx.measureText(cur + ch).width > max && cur) { lines.push(cur); cur = ch; } else cur += ch;
    }
    if (cur) lines.push(cur);
    return lines;
  }

  /* 模拟壁纸：几块大色域 + 柔和过渡，全部自绘（不是任何真实桌面）。 */
  function paintWallpaper(ctx, w, h, pal, seed) {
    const g = ctx.createLinearGradient(0, 0, w, h);
    g.addColorStop(0, pal.wallA); g.addColorStop(0.45, pal.wallC); g.addColorStop(1, pal.wallB);
    ctx.fillStyle = g; ctx.fillRect(0, 0, w, h);
    const blobs = [[0.78, 0.22, 0.42, pal.wallD], [0.18, 0.78, 0.38, pal.wallB], [0.55, 0.62, 0.3, pal.wallA]];
    blobs.forEach(([bx, by, br, c], i) => {
      const rg = ctx.createRadialGradient(bx * w, by * h, 0, bx * w, by * h, br * Math.max(w, h) * (1 + 0.05 * (seed || 0) * i));
      rg.addColorStop(0, c); rg.addColorStop(1, pal.clear);
      ctx.fillStyle = rg; ctx.fillRect(0, 0, w, h);
    });
  }

  function titleBar(ctx, win, x, y, w, pal, hc, barH) {
    const app = STORY.APPS[win.app];
    ctx.fillStyle = pal.winTitle;
    ctx.fillRect(x, y, w, barH);
    const icon = Math.round(barH * 0.62);
    ICONS.drawApp(ctx, win.app, x + 6, y + (barH - icon) / 2, icon, T, hc);
    const small = w < 150;
    ctx.font = font(T.type.micro, T.weight.semibold);
    ctx.fillStyle = pal.winText;
    ctx.textBaseline = 'middle';
    let label = app.name + (win.dup ? CIRCLED[win.dup] : '');
    if (!small && win.app !== 'whisper') label += '  ' + win.title;
    if (small) label = app.name;
    ctx.fillText(fitText(ctx, label, Math.max(8, w - icon - 18)), x + icon + 11, y + barH / 2 + 0.5);
  }

  function hatch(ctx, x, y, w, h, color, gap) {
    ctx.save();
    ctx.beginPath(); ctx.rect(x, y, w, h); ctx.clip();
    ctx.strokeStyle = color; ctx.lineWidth = 1;
    ctx.beginPath();
    for (let d = -h; d < w; d += gap) { ctx.moveTo(x + d, y + h); ctx.lineTo(x + d + h, y); }
    ctx.stroke();
    ctx.restore();
  }

  /* 内容区：kind 决定画法；skeleton=true 时只画固定粗细的骨架条。 */
  function body(ctx, win, x, y, w, h, pal, skeleton) {
    const app = STORY.APPS[win.app];
    const pad = 10;
    const bar = (bx, by, bw) => { ctx.fillStyle = pal.winSkel; ctx.beginPath(); ctx.roundRect(bx, by, Math.max(0, bw), 5, 2.5); ctx.fill(); };
    if (app.privacy) return; // 隐私窗不走内容分支
    if (app.kind === 'terminal') {
      ctx.fillStyle = pal.termBg; ctx.fillRect(x, y, w, h);
      ctx.font = font(T.type.micro, T.weight.regular, T.font.mono);
      win.term.forEach((line, i) => {
        const ly = y + pad + i * 15;
        if (ly > y + h - 8) return;
        if (skeleton) { ctx.fillStyle = pal.termDim; ctx.fillRect(x + pad, ly + 4, Math.min(w - 2 * pad, line.length * 5.5), 4); return; }
        ctx.fillStyle = i === 0 || i === win.term.length - 1 ? pal.termText : pal.termDim;
        ctx.textBaseline = 'top';
        ctx.fillText(fitText(ctx, line, w - 2 * pad), x + pad, ly);
      });
      return;
    }
    ctx.fillStyle = pal.winFrame; ctx.fillRect(x, y, w, h);
    if (app.kind === 'doc') {
      let ly = y + pad + 2;
      ctx.textBaseline = 'top';
      ctx.font = font(T.type.caption, T.weight.semibold);
      if (skeleton) bar(x + pad, ly + 3, Math.min(w * 0.5, 160)); else { ctx.fillStyle = pal.winText; ctx.fillText(fitText(ctx, win.doc.h, w - 2 * pad), x + pad, ly); }
      ly += 24;
      ctx.font = font(T.type.micro);
      for (const para of win.doc.p) {
        const lines = wrap(ctx, para, w - 2 * pad);
        for (const ln of lines) {
          if (ly > y + h - 14) return;
          if (skeleton) bar(x + pad, ly + 4, ctx.measureText(ln).width); else { ctx.fillStyle = pal.winMute; ctx.fillText(ln, x + pad, ly); }
          ly += 17;
        }
        ly += 6;
      }
      return;
    }
    if (app.kind === 'browser') {
      ctx.fillStyle = pal.control || pal.winSkel;
      ctx.beginPath(); ctx.roundRect(x + pad, y + 8, Math.max(0, w - 2 * pad), 16, 8); ctx.fillStyle = pal.winSkel; ctx.fill();
      if (!skeleton) { ctx.font = font(T.type.micro, T.weight.regular, T.font.mono); ctx.fillStyle = pal.winMute; ctx.textBaseline = 'middle'; ctx.fillText(fitText(ctx, win.url, w - 4 * pad), x + pad + 8, y + 16.5); }
      const cx = x + pad, cy = y + 34, cw = w - 2 * pad, ch = h - 46;
      if (ch < 20 || cw < 30) return;
      ctx.strokeStyle = pal.winSkel; ctx.lineWidth = 1;
      ctx.beginPath();
      for (let i = 0; i <= 3; i++) { const gy = cy + (ch * i) / 3; ctx.moveTo(cx, gy + 0.5); ctx.lineTo(cx + cw, gy + 0.5); }
      ctx.stroke();
      const d = win.chart, max = 90;
      ctx.beginPath();
      d.forEach((v, i) => { const px = cx + (cw * i) / (d.length - 1), py = cy + ch - (ch * v) / max; i ? ctx.lineTo(px, py) : ctx.moveTo(px, py); });
      ctx.strokeStyle = skeleton ? pal.winSkel : pal.chartA; ctx.lineWidth = skeleton ? 3 : 1.6; ctx.stroke();
      if (!skeleton) { ctx.font = font(T.type.caption, T.weight.semibold); ctx.fillStyle = pal.winText; ctx.textBaseline = 'top'; ctx.fillText('8.4 万', cx + 2, cy + 4); }
      return;
    }
    if (app.kind === 'mini') {
      ctx.textBaseline = 'middle'; ctx.textAlign = 'center';
      if (skeleton) bar(x + w / 2 - 24, y + h / 2 - 2, 48);
      else { ctx.font = font(Math.min(T.type.headline, h * 0.42), T.weight.medium, T.font.mono); ctx.fillStyle = pal.winText; ctx.fillText(win.title, x + w / 2, y + h / 2); }
      ctx.textAlign = 'start';
      return;
    }
    if (app.kind === 'note') {
      ctx.textBaseline = 'top';
      if (skeleton) { bar(x + pad, y + pad + 4, 44); bar(x + pad, y + pad + 22, 60); }
      else { ctx.font = font(T.type.caption); ctx.fillStyle = pal.winText; ctx.fillText(fitText(ctx, '· 买牛奶', w - 2 * pad), x + pad, y + pad); ctx.fillStyle = pal.winMute; ctx.fillText(fitText(ctx, '· 取快递 18:00', w - 2 * pad), x + pad, y + pad + 18); }
    }
  }

  /* 画一个窗口。r = [x,y,w,h]（Canvas 像素）。
   * o.contentAlpha：1 = 真实内容，0 = 骨架；o.alpha：整体透明度；o.outlineOnly：只画轮廓（预览幻影）。 */
  function paintWindow(ctx, win, r, o) {
    const pal = o.pal, hc = !!o.hc;
    const [x, y, w, h] = r;
    if (w < 6 || h < 6) return;
    const app = STORY.APPS[win.app];
    const barH = Math.max(14, Math.min(20, h * 0.16));
    const rad = T.radius.window * (o.scale || 0.5);
    ctx.save();
    ctx.globalAlpha = o.alpha === undefined ? 1 : o.alpha;
    if (o.shadow && !hc) { ctx.shadowColor = pal.shadow; ctx.shadowBlur = o.shadow; ctx.shadowOffsetY = o.shadow * 0.3; }
    ctx.beginPath(); ctx.roundRect(x, y, w, h, rad);
    if (o.outlineOnly) {
      ctx.shadowColor = pal.clear;
      ctx.setLineDash(o.dash || []);
      ctx.lineWidth = o.lineWidth || 1; ctx.strokeStyle = o.stroke || pal.ink3; ctx.stroke();
      ctx.restore();
      return;
    }
    ctx.fillStyle = app.privacy ? pal.privateFill : pal.winFrame;
    ctx.fill();
    ctx.shadowColor = pal.clear;
    ctx.clip();
    const ca = o.contentAlpha === undefined ? 1 : o.contentAlpha;
    if (app.privacy) {
      // 剖面线 = 工程图里“被剖切、看不到内部”的约定；这里表示内容不可见，从第一帧就是这样
      hatch(ctx, x, y + barH, w, h - barH, pal.privateHatch, 7);
      const s = Math.min(26, h * 0.3);
      if (h > 50) {
        ICONS.draw(ctx, 'shield', x + w / 2 - s / 2, y + barH + (h - barH) / 2 - s / 2 - (h > 90 ? 8 : 0), s, pal.ink2);
        if (h > 90 && w > 120) { ctx.font = font(T.type.micro, T.weight.medium); ctx.fillStyle = pal.ink2; ctx.textAlign = 'center'; ctx.textBaseline = 'top'; ctx.fillText('内容受保护', x + w / 2, y + barH + (h - barH) / 2 + s / 2 - 2); ctx.textAlign = 'start'; }
      }
    } else {
      if (ca < 1) body(ctx, win, x, y + barH, w, h - barH, pal, true);
      if (ca > 0) { ctx.globalAlpha *= ca; body(ctx, win, x, y + barH, w, h - barH, pal, false); ctx.globalAlpha /= ca || 1; }
    }
    titleBar(ctx, win, x, y, w, pal, hc, barH);
    ctx.restore();
    // 外框描边：hairline；强调时用强调色 1.5px
    ctx.save();
    ctx.globalAlpha = o.alpha === undefined ? 1 : o.alpha;
    ctx.beginPath(); ctx.roundRect(x + 0.5, y + 0.5, w - 1, h - 1, rad);
    ctx.lineWidth = o.emphasis ? 1.5 : 1;
    ctx.strokeStyle = o.emphasis ? pal.accentLine : pal.hairStrong;
    ctx.stroke();
    ctx.restore();
  }

  window.WM = window.WM || {};
  window.WM.PAINT = { paintWallpaper, paintWindow, hatch, font, fitText, CIRCLED };
})();
