/* 第五轮 · 语言 B 流线：一切由细线构成，状态 = 线的分离与汇聚。
 *   预览：窗框是两条分开的平行线（未定）；执行：两线汇成一条实线（已定）；原位：单条点线；隐私：斜向流线剖面。
 *   运动中：从原位拉出一束会收拢的尾流（风洞流线），到位即散。工具也是轮廓线束，铅笔 = 流线汇聚成笔尖。
 * 流动（虚线位移）只在运动中出现，用 S.t 驱动，截帧可复现。 */
(function () {
  'use strict';
  const { MOTION, DIRC, STORY } = window.WM;
  const { clamp01, ease, lerp } = MOTION;
  const FLOW = 90; // 流动速度：每秒虚线位移（CSS px）

  function bundle(ctx, draw, colors, gap) {
    colors.forEach((c, i) => { const off = (i - (colors.length - 1) / 2) * gap; ctx.strokeStyle = c; ctx.beginPath(); draw(off); ctx.stroke(); });
  }

  const L = {
    board(ctx, S, g, pb, a, k) {
      if (a < 0.01) return;
      const pal = S.pal, { M, SW, WH } = k;
      ctx.save(); ctx.globalAlpha = a; ctx.lineWidth = 1;
      const flowing = pb < 1;
      if (flowing) { ctx.setLineDash([14, 6]); ctx.lineDashOffset = -S.t * FLOW; }
      [[0, M, SW, M, 0], [0, WH - M, SW, WH - M, 0], [M, 0, M, WH, 1], [SW - M, 0, SW - M, WH, 1]].forEach(([x1, y1, x2, y2, v], i) => {
        const p = ease.out(pb * 1.3 - i * 0.1); if (p <= 0) return;
        const A = g.X([x1, y1, 0, 0]), B = g.X([x1 + (x2 - x1) * p, y1 + (y2 - y1) * p, 0, 0]);
        bundle(ctx, (o) => { ctx.moveTo(A[0] + (v ? o : 0), A[1] + (v ? 0 : o)); ctx.lineTo(B[0] + (v ? o : 0), B[1] + (v ? 0 : o)); }, [pal.flowC, pal.flowC], 3);
      });
      ctx.restore();
    },
    construction(ctx, S, g, pr, k) {
      const x = pr[0] + pr[2]; if (x >= k.SW) return;
      const A = g.X([x, 0, 0, 0]), B = g.X([x, k.WH, 0, 0]);
      ctx.save(); ctx.globalAlpha = S.scrim.x; ctx.lineWidth = 1;
      bundle(ctx, (o) => { ctx.moveTo(A[0] + o, A[1]); ctx.lineTo(B[0] + o, B[1]); }, [S.pal.flowC, S.pal.flowC], 4);
      ctx.restore();
    },
    origin(ctx, S, r, a) {
      ctx.save(); ctx.globalAlpha = a * 0.8; ctx.strokeStyle = S.pal.flowB; ctx.lineWidth = 1; ctx.setLineDash([1.5, 3.5]);
      ctx.strokeRect(Math.round(r[0]) + 0.5, Math.round(r[1]) + 0.5, Math.round(r[2]), Math.round(r[3])); ctx.restore();
    },
    hatch(ctx, S, r) {
      if (r[3] < 6) return;
      ctx.save(); ctx.beginPath(); ctx.rect(r[0], r[1], r[2], r[3]); ctx.clip();
      ctx.strokeStyle = S.pal.flowC; ctx.lineWidth = 1;
      ctx.beginPath(); for (let d = -r[3]; d < r[2]; d += 6) { ctx.moveTo(r[0] + d, r[1] + r[3]); ctx.lineTo(r[0] + d + r[3], r[1]); } ctx.stroke();
      ctx.restore();
    },
    frame(ctx, S, g, r, o) {
      const pal = S.pal;
      const gap = 2.2 * (1 - o.ink);               // 执行进度 → 两线汇成一线
      const outer = o.primary ? pal.accentLine : pal.flowA, inner = o.primary ? pal.accentLine : pal.flowB;
      ctx.save();
      // 静止时是两条实线（未定）；只有移动中才变成流动的虚线
      if (o.ink <= 0 && o.moving) { ctx.setLineDash([9, 4]); ctx.lineDashOffset = -S.t * FLOW; }
      [[-gap, outer], [gap, inner]].forEach(([d, c], i) => {
        if (o.ink >= 1 && i === 1) return;
        const rr = [r[0] + 1.5 - d, r[1] + 1.5 - d, r[2] - 3 + 2 * d, r[3] - 3 + 2 * d];
        ctx.strokeStyle = c; ctx.lineWidth = o.ink >= 1 ? 2 : 1;
        if (o.draw < 1) DIRC.strokeRect(ctx, rr, o.draw); else { ctx.beginPath(); ctx.roundRect(rr[0], rr[1], rr[2], rr[3], 3); ctx.stroke(); }
      });
      ctx.restore();
    },
    wake(ctx, S, g, A, B, k, primary, important) {
      if (!important) return; // 只给主窗口和同应用两窗，10 窗时不串线
      const pal = S.pal;
      const dx = B[0] - A[0], dy = B[1] - A[1], len = Math.hypot(dx, dy) || 1, nx = -dy / len, ny = dx / len;
      ctx.save(); ctx.globalAlpha = S.scrim.x * k; ctx.lineWidth = 1; ctx.setLineDash([12, 6]); ctx.lineDashOffset = -S.t * FLOW * 2;
      // 尾部散开、头部收拢：三条曲线在窗口中心汇聚
      [-1, 0, 1].forEach((s) => {
        const spread = 9 * s;
        ctx.strokeStyle = primary ? pal.accentLine : pal.flowB;
        ctx.beginPath(); ctx.moveTo(A[0] + nx * spread, A[1] + ny * spread);
        ctx.quadraticCurveTo(A[0] + dx * 0.55 + nx * spread * 0.8, A[1] + dy * 0.55 + ny * spread * 0.8, B[0], B[1]); ctx.stroke();
      });
      ctx.restore();
    },
    chip(ctx, S, r, primary) {
      ctx.save(); ctx.beginPath(); ctx.roundRect(r[0], r[1], r[2], r[3], r[3] / 2); ctx.fillStyle = S.pal.paper; ctx.fill();
      ctx.lineWidth = 1; ctx.strokeStyle = primary ? S.pal.accentLine : S.pal.flowB; ctx.stroke(); ctx.restore();
    },
    balloon(ctx, S, x, y, n, primary) {
      DIRC.balloon(ctx, x, y, n, S.pal, primary, 7);
      ctx.save(); ctx.lineWidth = 1; ctx.strokeStyle = primary ? S.pal.accentLine : S.pal.flowC; ctx.beginPath(); ctx.arc(x, y, 9.5, 0, Math.PI * 2); ctx.stroke(); ctx.restore();
    },
    tools(ctx, S, g, k) {
      const { M, SW, rh, primary } = k, pal = S.pal;
      const t = S.phaseT, tIn = rh.board * 0.5, tOut = rh.board + rh.tools * 0.95;
      const inP = ease.out((t - tIn) / 0.4), outP = ease.in((t - tOut) / 0.45);
      ctx.save(); ctx.lineWidth = 1; ctx.lineDashOffset = -S.t * FLOW;
      if (t > tIn && t < tOut + 0.5) {
        ctx.globalAlpha = 1 - clamp01(outP);
        const ys = DIRC.splits(STORY.SCHEMES[S.scheme].place, SW, 1392).ys;
        const yT = ys.length ? ys[Math.floor(ys.length / 2)] : 700;
        const y = lerp(1392 * 0.12, yT, ease.inOut((t - rh.board) / (rh.tools * 0.8)));
        const slide = -1600 * (1 - inP) - 2200 * clamp01(outP);
        // 丁字尺：尺身与尺头都由三层轮廓线构成
        const blade = g.X([M + 54 + slide, y, 1760, 46]), head = g.X([M + 10 + slide, y - 130, 44, 260]);
        [0, 3, 6].forEach((o, i) => {
          ctx.setLineDash(i === 0 ? [16, 5] : []); // 只有外层轮廓在流动
          ctx.strokeStyle = [pal.flowA, pal.flowB, pal.flowC][i];
          ctx.strokeRect(blade[0] + o, blade[1] + o, blade[2] - 2 * o, blade[3] - 2 * o);
          ctx.strokeRect(head[0] + o, head[1] + o, head[2] - 2 * o, head[3] - 2 * o);
        });
        ctx.setLineDash([]); ctx.strokeStyle = pal.flowA;
        for (let x = 0; x <= 1760; x += 32) { const [tx] = g.X([M + 54 + slide + x, 0, 0, 0]); ctx.beginPath(); ctx.moveTo(Math.round(tx) + 0.5, blade[1]); ctx.lineTo(Math.round(tx) + 0.5, blade[1] + (x % 160 ? 3.5 : 7)); ctx.stroke(); }
        // 三角板：三层嵌套轮廓，同样只有外层流动
        const tx = lerp(SW * 0.3, primary[0] + primary[2], ease.inOut((t - rh.board - rh.tools * 0.35) / (rh.tools * 0.6))) + slide * 0.7;
        [0, 26, 52].forEach((o, i) => {
          const s = 460 - o * 2.6, p1 = g.X([tx - o * 0.4, y - o * 0.4, 0, 0]), p2 = g.X([tx - o * 0.4, y - o * 0.4 - s, 0, 0]), p3 = g.X([tx - o * 0.4 - s, y - o * 0.4, 0, 0]);
          ctx.setLineDash(i === 0 ? [16, 5] : []);
          ctx.strokeStyle = [pal.flowA, pal.flowB, pal.flowC][i];
          ctx.beginPath(); ctx.moveTo(p1[0], p1[1]); ctx.lineTo(p2[0], p2[1]); ctx.lineTo(p3[0], p3[1]); ctx.closePath(); ctx.stroke();
        });
      }
      ctx.restore();
      // 铅笔：五条流线汇聚成笔尖，笔尖跟随主窗口描框
      const pD = k.drawP;
      if (pD > 0 && pD < 1) {
        const r = k.ghost, per = 2 * (r[2] + r[3]); let d = per * pD, px, py;
        if (d <= r[2]) { px = r[0] + d; py = r[1]; } else if ((d -= r[2]) <= r[3]) { px = r[0] + r[2]; py = r[1] + d; } else if ((d -= r[3]) <= r[2]) { px = r[0] + r[2] - d; py = r[1] + r[3]; } else { px = r[0]; py = r[1] + r[3] - (d - r[2]); }
        ctx.save(); ctx.translate(px, py); ctx.rotate(-Math.PI / 3); ctx.lineWidth = 1;
        ctx.setLineDash([10, 4]); ctx.lineDashOffset = S.t * FLOW;
        [-6, -3, 0, 3, 6].forEach((o, i) => {
          ctx.strokeStyle = i === 2 ? pal.accentLine : (Math.abs(o) > 3 ? pal.flowC : pal.flowB);
          ctx.beginPath(); ctx.moveTo(150, o); ctx.lineTo(26, o); ctx.quadraticCurveTo(12, o * 0.4, 0, 0); ctx.stroke();
        });
        ctx.restore();
      }
    },
  };

  window.WM.STAGE_B = window.WM.R5STAGE.make(L);
})();
