/* 原创图标：24×24 网格，单一线宽 1.6 的几何线描（Canvas 用 Path2D，DOM 用内联 SVG），颜色由调用方用令牌给。
 * 应用图标 = 身份色圆角方块 + 白色线描字形；界面图标只有线描。 */
(function () {
  'use strict';
  const P = {
    // 应用字形
    ink: 'M7 4.5h7l3.5 3.5v11.5H7z M14 4.5V8h3.5 M9.5 15.5c2-3 4.5-5 6-5.5',      // 页面 + 一笔毛笔斜线
    tour: 'M12 4a8 8 0 1 0 0.01 0z M4.5 12h15 M12 4c-2.6 2.4-2.6 13.6 0 16 M12 4c2.6 2.4 2.6 13.6 0 16', // 球面经线
    stack: 'M7 9l3.5 3L7 15 M12.5 15.5h4.5',                                         // 提示符 >_
    whisper: 'M5 6.5h14v9H11l-4 3v-3H5z M12 9.2a1.3 1.3 0 1 1 -0.01 0z M12 10.5v2', // 气泡 + 锁孔
    timer: 'M12 6a7 7 0 1 0 0.01 0z M12 9v4l2.5 1.5 M10 3.5h4',                     // 表盘
    note: 'M6 5h12v9l-5 5H6z M13 19v-5h5',                                           // 折角便签
    // 界面图标
    home: 'M4.5 11L12 4.5l7.5 6.5 M6.5 9.5V19h11V9.5 M10 19v-5h4v5',
    stage: 'M4 5h16v12H4z M4 9h16 M9 9v8 M14 13h6 M8 20h8',
    learn: 'M4 6.5l8-3 8 3-8 3z M7.5 8v5c1.5 1.4 7.5 1.4 9 0V8 M20 6.5V12',
    settings: 'M5 7h9 M18 7h1 M16 5v4 M5 12h3 M12 12h7 M10 10v4 M5 17h9 M18 17h1 M16 15v4',
    shield: 'M12 3.5l7 2.5v5.5c0 4.2-3 7.4-7 9-4-1.6-7-4.8-7-9V6z M9.5 12l2 2 3.5-4',
    play: 'M8 5.5v13l10-6.5z',
    undo: 'M9 7L5 11l4 4 M5 11h9a5 5 0 0 1 0 10h-2',
    check: 'M5 12.5l4.5 4.5L19 7.5',
    close: 'M6 6l12 12 M18 6L6 18',
    keyboard: 'M3.5 7h17v10h-17z M7 10.5h.01 M10.5 10.5h.01 M14 10.5h.01 M17.5 10.5h.01 M8 14h8',
    lens: 'M10.5 5a5.5 5.5 0 1 0 0.01 0z M14.5 14.5L19 19',
    sun: 'M12 8a4 4 0 1 0 0.01 0z M12 2.5v2 M12 19.5v2 M2.5 12h2 M19.5 12h2 M5.3 5.3l1.4 1.4 M17.3 17.3l1.4 1.4 M5.3 18.7l1.4-1.4 M17.3 6.7l1.4-1.4',
    moon: 'M19 14.5A7.5 7.5 0 1 1 9.5 5a6 6 0 0 0 9.5 9.5z',
    arrow: 'M5 12h13 M13 7l5 5-5 5',
  };
  const cache = {};
  function path2d(name) { return cache[name] || (cache[name] = new Path2D(P[name])); }

  /* Canvas：在 (x,y) 画 size 大小的线描；stroke 为令牌颜色。线宽按 24 网格的 1.6 缩放。 */
  function draw(ctx, name, x, y, size, stroke) {
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(size / 24, size / 24);
    ctx.lineWidth = 1.6;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.strokeStyle = stroke;
    ctx.stroke(path2d(name));
    ctx.restore();
  }

  /* Canvas：应用图标 = 身份色圆角方块 + 白色字形。 */
  function drawApp(ctx, appKey, x, y, size, T, hc) {
    const r = size * 0.24;
    ctx.save();
    ctx.beginPath();
    ctx.roundRect(x, y, size, size, r);
    ctx.fillStyle = hc ? T.palettes.hc.canvas : T.app[appKey];
    ctx.fill();
    if (hc) { ctx.lineWidth = 1; ctx.strokeStyle = T.palettes.hc.ink; ctx.stroke(); }
    ctx.restore();
    draw(ctx, appKey, x + size * 0.08, y + size * 0.08, size * 0.84, hc ? T.palettes.hc.ink : T.app.glyph);
  }

  /* DOM：返回内联 SVG 字符串（颜色用 currentColor，由 CSS 变量决定）。 */
  function svg(name, cls) {
    return `<svg class="${cls || 'ico'}" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" ` +
      `stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="${P[name]}"/></svg>`;
  }
  function appSvg(appKey, cls) {
    return `<span class="${cls || 'app-ico'}" data-app="${appKey}">${svg(appKey, 'app-glyph')}</span>`;
  }

  window.WM = window.WM || {};
  window.WM.ICONS = { P, draw, drawApp, svg, appSvg };
})();
