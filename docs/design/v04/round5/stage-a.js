/* 第五轮 · 语言 A 拟物：纸、铅笔、墨线、铝制丁字尺、阳极氧化三角板、木杆铅笔。
 * 材质全部由渐变与阴影合成（无位图），颜色只读令牌。状态语义：铅笔虚线 = 预览，红铅笔 = 主窗口，墨线 = 已执行。 */
(function () {
  'use strict';
  const { TOKENS: T, MOTION, DIRC } = window.WM;
  const { clamp01, ease, lerp } = MOTION;
  const grainCache = {};

  // 确定性伪随机：截图可复现
  function rand(seed) { let s = seed >>> 0; return () => { s = (s * 1664525 + 1013904223) >>> 0; return s / 4294967296; }; }

  function grain(ctx, color) {
    if (grainCache[color]) return grainCache[color];
    const c = document.createElement('canvas'); c.width = c.height = 96;
    const g = c.getContext('2d'), r = rand(7);
    g.fillStyle = color;
    for (let i = 0; i < 520; i++) g.fillRect(r() * 96, r() * 96, 1, 1);
    return (grainCache[color] = ctx.createPattern(c, 'repeat'));
  }

  /* 铅笔线：主线 + 偏移的淡线，模拟石墨在纸面上的颗粒 */
  function pencil(ctx, draw, color, width, dash) {
    ctx.save();
    ctx.strokeStyle = color; ctx.lineCap = 'round'; ctx.lineJoin = 'round';
    ctx.setLineDash(dash || []);
    ctx.lineWidth = width; ctx.globalAlpha *= 0.9; ctx.beginPath(); draw(0, 0); ctx.stroke();
    ctx.lineWidth = width * 0.55; ctx.globalAlpha *= 0.45; ctx.beginPath(); draw(0.4, 0.3); ctx.stroke();
    ctx.restore();
  }

  const L = {
    sheetTexture(ctx, S, g, a) {
      const [sx, sy, sw, sh] = g.X([0, 0, 2560, 1440]);
      ctx.save(); ctx.globalAlpha = a; ctx.fillStyle = grain(ctx, S.pal.paperGrain); ctx.fillRect(sx, sy, sw, sh); ctx.restore();
    },
    board(ctx, S, g, pb, a, k) {
      if (a < 0.01) return;
      const pal = S.pal, { M, SW, WH } = k;
      ctx.save(); ctx.globalAlpha = a;
      [[0, M, SW, M], [0, WH - M, SW, WH - M], [M, 0, M, WH], [SW - M, 0, SW - M, WH]].forEach(([x1, y1, x2, y2], i) => {
        const p = ease.out(pb * 1.3 - i * 0.1); if (p <= 0) return;
        const A = g.X([x1, y1, 0, 0]), B = g.X([x1 + (x2 - x1) * p, y1 + (y2 - y1) * p, 0, 0]);
        pencil(ctx, (ox, oy) => { ctx.moveTo(A[0] + ox, A[1] + oy); ctx.lineTo(B[0] + ox, B[1] + oy); }, pal.graphiteSoft, 1);
      });
      if (pb > 0.6) {
        ctx.globalAlpha = a * clamp01((pb - 0.6) / 0.4);
        ctx.strokeStyle = pal.graphiteSoft; ctx.lineWidth = 1;
        for (let x = 0; x <= SW; x += 64) { const [tx, ty] = g.X([x, M, 0, 0]); ctx.beginPath(); ctx.moveTo(tx, ty); ctx.lineTo(tx, ty - (x % 320 ? 3 : 7)); ctx.stroke(); }
      }
      ctx.restore();
    },
    construction(ctx, S, g, pr, k) {
      const { SW, WH } = k, x = pr[0] + pr[2];
      if (x >= SW) return;
      const A = g.X([x, 0, 0, 0]), B = g.X([x, WH, 0, 0]);
      ctx.save(); ctx.globalAlpha = S.scrim.x * 0.6;
      pencil(ctx, (ox, oy) => { ctx.moveTo(A[0] + ox, A[1] + oy); ctx.lineTo(B[0] + ox, B[1] + oy); }, S.pal.graphiteSoft, 0.8);
      ctx.restore();
    },
    origin(ctx, S, r, a) {
      ctx.save(); ctx.globalAlpha = a * 0.7;
      pencil(ctx, (ox, oy) => ctx.rect(r[0] + ox, r[1] + oy, r[2], r[3]), S.pal.graphiteSoft, 1, [1.5, 4]);
      ctx.restore();
    },
    hatch(ctx, S, r) {
      if (r[3] < 6) return;
      const rr = rand(Math.round(r[2] * 7 + r[3]));
      ctx.save(); ctx.beginPath(); ctx.rect(r[0], r[1], r[2], r[3]); ctx.clip();
      ctx.strokeStyle = S.pal.graphiteSoft; ctx.lineWidth = 0.9; ctx.globalAlpha *= 0.55;
      ctx.beginPath();
      for (let d = -r[3]; d < r[2]; d += 6 + rr() * 2) { ctx.moveTo(r[0] + d, r[1] + r[3]); ctx.lineTo(r[0] + d + r[3], r[1]); }
      ctx.stroke(); ctx.restore();
    },
    frame(ctx, S, g, r, o) {
      const pal = S.pal, col = o.primary ? pal.accentLine : pal.graphite;
      const rr = [r[0] + 1, r[1] + 1, r[2] - 2, r[3] - 2];
      if (o.draw < 1) { ctx.save(); ctx.strokeStyle = col; ctx.lineWidth = 1.5; DIRC.strokeRect(ctx, rr, o.draw); ctx.restore(); }
      else pencil(ctx, (ox, oy) => ctx.rect(rr[0] + ox, rr[1] + oy, rr[2], rr[3]), col, o.primary ? 1.6 : 1.2, [7, 4]);
      if (o.ink > 0) { ctx.save(); ctx.globalAlpha *= o.ink; ctx.strokeStyle = o.primary ? pal.accentLine : pal.ink; ctx.lineWidth = 2; ctx.strokeRect(rr[0], rr[1], rr[2], rr[3]); ctx.restore(); }
    },
    wake(ctx, S, g, A, B, k, primary) {
      if (!primary) return;
      ctx.save(); ctx.globalAlpha = S.scrim.x * k * 0.8;
      pencil(ctx, (ox, oy) => { ctx.moveTo(A[0] + ox, A[1] + oy); ctx.lineTo(B[0] + ox, B[1] + oy); }, S.pal.accentLine, 1, [2, 3]);
      ctx.restore();
    },
    chip(ctx, S, r, primary) {
      ctx.save();
      if (!S.hc) { ctx.shadowColor = S.pal.metalShade; ctx.shadowBlur = 4; ctx.shadowOffsetY = 1; }
      ctx.beginPath(); ctx.roundRect(r[0], r[1], r[2], r[3], 3); ctx.fillStyle = S.pal.paper; ctx.fill();
      ctx.shadowColor = S.pal.clear; ctx.lineWidth = 1; ctx.strokeStyle = primary ? S.pal.accentLine : S.pal.hairStrong; ctx.stroke();
      ctx.restore();
    },
    balloon(ctx, S, x, y, n, primary) { DIRC.balloon(ctx, x, y, n, S.pal, primary, 8); },
    tools(ctx, S, g, k) {
      const { M, SW, rh, primary } = k, pal = S.pal;
      const t = S.phaseT, tIn = rh.board * 0.5, tOut = rh.board + rh.tools * 0.95;
      const inP = ease.out((t - tIn) / 0.4), outP = ease.in((t - tOut) / 0.45);
      if (t > tIn && t < tOut + 0.5) {
        const ys = DIRC.splits(window.WM.STORY.SCHEMES[S.scheme].place, SW, 1392).ys;
        const yT = ys.length ? ys[Math.floor(ys.length / 2)] : 700;
        const y = lerp(1392 * 0.12, yT, ease.inOut((t - rh.board) / (rh.tools * 0.8)));
        const slide = -1600 * (1 - inP) - 2200 * clamp01(outP);
        const lift = 1 - clamp01(Math.abs(ease.inOut((t - rh.board) / (rh.tools * 0.8)) - 0.5) * 2); // 移动中抬起，阴影变大
        // 铝制丁字尺：尺身拉丝渐变 + 上沿高光 + 刻度 + 尺头两颗螺丝
        const blade = g.X([M + 54 + slide, y, 1760, 46]), head = g.X([M + 10 + slide, y - 130, 44, 260]);
        ctx.save();
        ctx.shadowColor = pal.metalShade; ctx.shadowBlur = 8 + 12 * lift; ctx.shadowOffsetY = 3 + 5 * lift;
        const gb = ctx.createLinearGradient(0, blade[1], 0, blade[1] + blade[3]);
        gb.addColorStop(0, pal.metalHi); gb.addColorStop(0.15, pal.alu); gb.addColorStop(1, pal.aluDark);
        ctx.fillStyle = gb; ctx.beginPath(); ctx.roundRect(blade[0], blade[1], blade[2], blade[3], 2); ctx.fill();
        const gh = ctx.createLinearGradient(head[0], 0, head[0] + head[2], 0);
        gh.addColorStop(0, pal.aluDark); gh.addColorStop(0.5, pal.alu); gh.addColorStop(1, pal.aluDark);
        ctx.fillStyle = gh; ctx.beginPath(); ctx.roundRect(head[0], head[1], head[2], head[3], 3); ctx.fill();
        ctx.shadowColor = pal.clear;
        ctx.strokeStyle = pal.metalHi; ctx.lineWidth = 1; ctx.beginPath(); ctx.moveTo(blade[0], blade[1] + 0.5); ctx.lineTo(blade[0] + blade[2], blade[1] + 0.5); ctx.stroke();
        ctx.strokeStyle = pal.anodize; ctx.lineWidth = 1;
        for (let x = 0; x <= 1760; x += 32) { const [tx] = g.X([M + 54 + slide + x, 0, 0, 0]); ctx.beginPath(); ctx.moveTo(Math.round(tx) + 0.5, blade[1] + 1); ctx.lineTo(Math.round(tx) + 0.5, blade[1] + 1 + (x % 160 ? 3.5 : 7)); ctx.stroke(); }
        [0.3, 0.7].forEach((f) => { const cy = head[1] + head[3] * f, cx = head[0] + head[2] / 2; ctx.beginPath(); ctx.arc(cx, cy, 3, 0, Math.PI * 2); ctx.fillStyle = pal.metalLo; ctx.fill(); ctx.strokeStyle = pal.metalEdge; ctx.stroke(); ctx.beginPath(); ctx.moveTo(cx - 2, cy); ctx.lineTo(cx + 2, cy); ctx.stroke(); });
        // 阳极氧化三角板：深色金属，内镂空，斜边一条高光
        const tx = lerp(SW * 0.3, primary[0] + primary[2], ease.inOut((t - rh.board - rh.tools * 0.35) / (rh.tools * 0.6))) + slide * 0.7;
        const p1 = g.X([tx, y, 0, 0]), p2 = g.X([tx, y - 460, 0, 0]), p3 = g.X([tx - 460, y, 0, 0]);
        const q1 = g.X([tx - 70, y - 70, 0, 0]), q2 = g.X([tx - 70, y - 280, 0, 0]), q3 = g.X([tx - 280, y - 70, 0, 0]);
        const tri = new Path2D(); tri.moveTo(p1[0], p1[1]); tri.lineTo(p2[0], p2[1]); tri.lineTo(p3[0], p3[1]); tri.closePath();
        tri.moveTo(q1[0], q1[1]); tri.lineTo(q3[0], q3[1]); tri.lineTo(q2[0], q2[1]); tri.closePath();
        // 三角板改为拉丝铝：比黑色阳极氧化轻，不压住下面的线稿；外缘一圈暗边、斜边一条高光
        ctx.shadowColor = pal.metalShade; ctx.shadowBlur = 10 + 12 * lift; ctx.shadowOffsetY = 4 + 5 * lift;
        const gt = ctx.createLinearGradient(p3[0], p2[1], p1[0], p1[1]); gt.addColorStop(0, pal.metalHi); gt.addColorStop(0.5, pal.alu); gt.addColorStop(1, pal.aluDark);
        ctx.fillStyle = gt; ctx.fill(tri, 'evenodd'); ctx.shadowColor = pal.clear;
        ctx.strokeStyle = pal.metalEdge; ctx.lineWidth = 1; ctx.stroke(tri);
        ctx.strokeStyle = pal.metalHi; ctx.beginPath(); ctx.moveTo(p2[0] + 1, p2[1] + 2); ctx.lineTo(p3[0] + 2, p3[1] - 1); ctx.stroke();
        ctx.restore();
      }
      // 木杆铅笔：笔尖跟随主窗口描框
      const pD = k.drawP;
      if (pD > 0 && pD < 1) {
        const r = k.ghost, per = 2 * (r[2] + r[3]); let d = per * pD, px, py;
        if (d <= r[2]) { px = r[0] + d; py = r[1]; } else if ((d -= r[2]) <= r[3]) { px = r[0] + r[2]; py = r[1] + d; } else if ((d -= r[3]) <= r[2]) { px = r[0] + r[2] - d; py = r[1] + r[3]; } else { px = r[0]; py = r[1] + r[3] - (d - r[2]); }
        woodPencil(ctx, pal, px, py);
      }
    },
  };

  function woodPencil(ctx, pal, x, y) {
    const Lg = 150, W = 12;
    ctx.save(); ctx.translate(x, y); ctx.rotate(-Math.PI / 3);
    ctx.shadowColor = pal.metalShade; ctx.shadowBlur = 10; ctx.shadowOffsetX = 4; ctx.shadowOffsetY = 6;
    // 漆面笔杆：三条棱面明暗
    const body = ctx.createLinearGradient(0, -W / 2, 0, W / 2);
    body.addColorStop(0, pal.accent); body.addColorStop(0.35, pal.accentLine); body.addColorStop(0.36, pal.accent); body.addColorStop(1, pal.accentLine);
    ctx.fillStyle = body; ctx.fillRect(22, -W / 2, Lg - 40, W);
    ctx.shadowColor = pal.clear;
    // 金属箍与橡皮
    const fer = ctx.createLinearGradient(0, -W / 2, 0, W / 2); fer.addColorStop(0, pal.metalHi); fer.addColorStop(1, pal.metalLo);
    ctx.fillStyle = fer; ctx.fillRect(Lg - 18, -W / 2, 12, W);
    ctx.fillStyle = pal.woodB; ctx.fillRect(Lg - 6, -W / 2 + 1, 8, W - 2);
    // 削出的木头锥与石墨尖
    const wood = ctx.createLinearGradient(0, -W / 2, 0, W / 2); wood.addColorStop(0, pal.woodA); wood.addColorStop(1, pal.woodB);
    ctx.fillStyle = wood; ctx.beginPath(); ctx.moveTo(5, 0); ctx.lineTo(22, -W / 2); ctx.lineTo(22, W / 2); ctx.closePath(); ctx.fill();
    ctx.fillStyle = pal.graphite; ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(7, -2.2); ctx.lineTo(7, 2.2); ctx.closePath(); ctx.fill();
    ctx.restore();
  }

  window.WM.STAGE_A = window.WM.R5STAGE.make(L);
})();
