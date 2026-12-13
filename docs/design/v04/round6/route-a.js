/* 路线 A「绘图机」：描图纸 + 肘臂式绘图机 + 打底 → 加深 + 尺寸线 + 图签 + （完整演示）晒图。
 * 机构是算出来的，不是摆出来的：底座固定在图板左上，两节平行四边形连杆臂用逆运动学求肘点，绘图头只平移不转动；
 * 绘图头的惯性用欠阻尼弹簧解析解；转量角盘（180°）是独立动作。
 * 内容策略：描图纸半透明，真实窗口在纸下照常可见（不截图）；新布局用铅笔描在纸上，确认后加深、抬纸。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, ICONS, DIRC } = window.WM;
  const R6 = window.WM.R6;
  const { seg, clamp01, lerp, lerpRect, springStep, SCHEMES, WINS, FIT, SCREEN } = R6;
  const BASE = [70, 70], L1 = 1520, L2 = 1520;           // 屏幕坐标（物理像素）。第 2 轮：底座移进图板左上角，两节臂都看得见
  const PARK = [2380, 160];                             // 绘图头停放处（右上角，不挡画面）
  const ARM_W = 18, ARM_GAP = 26;                       // 每节臂两根平行杆的杆宽与间距
  const fiberCache = {};

  function rnd(seed) { let s = seed >>> 0; return () => { s = (s * 1664525 + 1013904223) >>> 0; return s / 4294967296; }; }
  function fibers(ctx, color) {
    if (fiberCache[color]) return fiberCache[color];
    const c = document.createElement('canvas'); c.width = c.height = 160;
    const g = c.getContext('2d'), r = rnd(11);
    g.strokeStyle = color; g.lineWidth = 0.6;
    for (let i = 0; i < 90; i++) { const x = r() * 160, y = r() * 160, a = r() * Math.PI, l = 3 + r() * 9; g.beginPath(); g.moveTo(x, y); g.lineTo(x + Math.cos(a) * l, y + Math.sin(a) * l); g.stroke(); }
    return (fiberCache[color] = ctx.createPattern(c, 'repeat'));
  }

  // ---------- 纸、线、标注 ----------
  function paper(ctx, g, a, lift) {
    if (a <= 0.002) return;
    const [sx, sy, sw, sh] = g.X([0, 0, SCREEN.w, SCREEN.h]);
    ctx.save(); ctx.globalAlpha = a; ctx.translate(0, -lift * 10);
    ctx.fillStyle = g.pal.tracing; ctx.fillRect(sx, sy, sw, sh);
    if (!g.hc) { ctx.fillStyle = fibers(ctx, g.pal.tracingFiber); ctx.fillRect(sx, sy, sw, sh); }
    ctx.restore();
  }
  /* 沿矩形的上边与左边描线（绘图机的两把尺正好是这两条边）；p 0–1 为描画进度 */
  function lineSeg(ctx, A, B, p, color, width, dash) {
    if (p <= 0) return;
    ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = width; ctx.lineCap = 'round'; ctx.setLineDash(dash || []);
    ctx.beginPath(); ctx.moveTo(A[0], A[1]); ctx.lineTo(lerp(A[0], B[0], p), lerp(A[1], B[1], p)); ctx.stroke(); ctx.restore();
  }
  function rectLines(ctx, g, r, p, color, width) {
    const [x, y, w, h] = g.X(r);
    lineSeg(ctx, [x, y], [x + w, y], p, color, width); lineSeg(ctx, [x, y], [x, y + h], p, color, width);
    lineSeg(ctx, [x + w, y], [x + w, y + h], p, color, width); lineSeg(ctx, [x, y + h], [x + w, y + h], p, color, width);
  }
  function dimension(ctx, g, A, B, label, color, off) {
    const pal = g.pal, dx = B[0] - A[0], dy = B[1] - A[1], len = Math.hypot(dx, dy) || 1, nx = -dy / len * off, ny = dx / len * off;
    const a = [A[0] + nx, A[1] + ny], b = [B[0] + nx, B[1] + ny];
    ctx.save(); ctx.strokeStyle = color; ctx.fillStyle = color; ctx.lineWidth = 1;
    ctx.beginPath(); ctx.moveTo(a[0], a[1]); ctx.lineTo(b[0], b[1]); ctx.moveTo(A[0], A[1]); ctx.lineTo(a[0] + nx * 0.3, a[1] + ny * 0.3); ctx.moveTo(B[0], B[1]); ctx.lineTo(b[0] + nx * 0.3, b[1] + ny * 0.3); ctx.stroke();
    [[a, 1], [b, -1]].forEach(([p, s]) => { ctx.beginPath(); ctx.moveTo(p[0], p[1]); ctx.lineTo(p[0] + s * dx / len * 8 - ny / off * 2.6, p[1] + s * dy / len * 8 + nx / off * 2.6); ctx.lineTo(p[0] + s * dx / len * 8 + ny / off * 2.6, p[1] + s * dy / len * 8 - nx / off * 2.6); ctx.closePath(); ctx.fill(); });
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold, T.font.mono);
    const m = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], tw = ctx.measureText(label).width + 10;
    ctx.fillStyle = pal.paper; ctx.fillRect(m[0] - tw / 2, m[1] - 9, tw, 18);
    ctx.fillStyle = color; ctx.textAlign = 'center'; ctx.textBaseline = 'middle'; ctx.fillText(label, m[0], m[1] + 0.5); ctx.textAlign = 'start';
    ctx.restore();
  }
  function hatch(ctx, g, r, a) {
    const [x, y, w, h] = g.X([r[0], r[1] + 40, r[2], r[3] - 40]);
    if (h < 4) return;
    ctx.save(); ctx.globalAlpha *= a; ctx.beginPath(); ctx.rect(x, y, w, h); ctx.clip();
    ctx.strokeStyle = g.pal.graphiteSoft; ctx.lineWidth = 0.9; ctx.beginPath();
    for (let d = -h; d < w; d += 7) { ctx.moveTo(x + d, y + h); ctx.lineTo(x + d + h, y); } ctx.stroke(); ctx.restore();
  }
  function tag(ctx, g, w, r, a, primary) {
    const [x, y] = g.X(r), pal = g.pal, app = STORY.APPS[w.app];
    ctx.save(); ctx.globalAlpha *= a;
    DIRC.balloon(ctx, x + 14, y + 14, w.no, pal, primary, 9);
    ICONS.drawApp(ctx, w.app, x + 28, y + 7, 14, T, g.hc);
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold); ctx.fillStyle = pal.ink; ctx.textBaseline = 'middle';
    const name = app.name + (w.dup ? ' · ' + w.title : '');
    ctx.fillText(name, x + 48, y + 14.5);
    if (app.privacy) ICONS.draw(ctx, 'shield', x + 52 + ctx.measureText(name).width, y + 7, 14, pal.ink2);
    ctx.restore();
  }
  /* 图签：图纸右下角的标题栏，方案名、评分、状态都在这里 */
  function titleBlock(ctx, g, a, si, state) {
    if (a <= 0.01) return;
    const pal = g.pal, [x, y, w, h] = g.X([SCREEN.w - 660, SCREEN.work - 176, 620, 140]);
    ctx.save(); ctx.globalAlpha = a; ctx.strokeStyle = pal.ink; ctx.lineWidth = 1.2; ctx.strokeRect(x, y, w, h);
    ctx.lineWidth = 0.8; ctx.beginPath(); ctx.moveTo(x, y + h * 0.5); ctx.lineTo(x + w, y + h * 0.5); ctx.moveTo(x + w * 0.55, y); ctx.lineTo(x + w * 0.55, y + h); ctx.stroke();
    ctx.fillStyle = pal.ink; ctx.textBaseline = 'middle';
    ctx.font = PAINT.font(T.type.bodyLg, T.weight.semibold); ctx.fillText(SCHEMES[si].name, x + 10, y + h * 0.25);
    ctx.font = PAINT.font(T.type.caption, T.weight.regular, T.font.mono); ctx.fillStyle = pal.ink2;
    ctx.fillText(`方案 ${si + 1}/3 · 评分 ${SCHEMES[si].score.toFixed(2)}`, x + w * 0.55 + 10, y + h * 0.25);
    ctx.fillText('图号 AWM-06 · 比例 1:1 · 5 窗', x + w * 0.55 + 10, y + h * 0.75);
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold); ctx.fillStyle = state === 'ink' ? pal.ink : pal.ink2;
    ctx.fillText(state === 'ink' ? '已执行 · 加深' : '预览 · 打底（窗口未动）', x + 10, y + h * 0.75);
    ctx.restore();
  }

  // ---------- 绘图机 ----------
  /* 逆运动学：给定绘图头位置，求肘点（肘向右上，远离图面中心） */
  function elbow(H) {
    const dx = H[0] - BASE[0], dy = H[1] - BASE[1];
    let d = Math.hypot(dx, dy); d = Math.max(Math.abs(L1 - L2) + 1, Math.min(L1 + L2 - 1, d));
    const a = Math.acos((L1 * L1 + d * d - L2 * L2) / (2 * L1 * d)), th = Math.atan2(dy, dx) - a;
    return [BASE[0] + Math.cos(th) * L1, BASE[1] + Math.sin(th) * L1];
  }
  function bar(ctx, g, P, Q, off) {
    const pal = g.pal, dx = Q[0] - P[0], dy = Q[1] - P[1], len = Math.hypot(dx, dy) || 1, nx = -dy / len, ny = dx / len;
    const s = g.view.s, w = ARM_W * s;
    const p = [P[0] + nx * off * s, P[1] + ny * off * s], q = [Q[0] + nx * off * s, Q[1] + ny * off * s];
    const gr = ctx.createLinearGradient(p[0] - nx * w / 2, p[1] - ny * w / 2, p[0] + nx * w / 2, p[1] + ny * w / 2);
    gr.addColorStop(0, pal.armLo); gr.addColorStop(0.35, pal.armHi); gr.addColorStop(1, pal.armLo);
    ctx.strokeStyle = gr; ctx.lineWidth = w; ctx.lineCap = 'round';
    ctx.beginPath(); ctx.moveTo(p[0], p[1]); ctx.lineTo(q[0], q[1]); ctx.stroke();
  }
  function joint(ctx, g, P, r) {
    const pal = g.pal, s = g.view.s;
    ctx.beginPath(); ctx.arc(P[0], P[1], r * s, 0, Math.PI * 2); ctx.fillStyle = pal.joint; ctx.fill();
    ctx.beginPath(); ctx.arc(P[0], P[1], r * 0.36 * s, 0, Math.PI * 2); ctx.fillStyle = pal.pin; ctx.fill();
  }
  /* 绘图头：量角盘 + 两把互相垂直的尺。phi = 量角盘转角（0：尺向右、向下；π：尺向左、向上） */
  function head(ctx, g, Hs, phi, readW, readH) {
    const pal = g.pal, s = g.view.s, H = g.X([Hs[0], Hs[1], 0, 0]);
    ctx.save(); ctx.translate(H[0], H[1]); ctx.rotate(phi);
    const scale = (len, vertical, read) => {
      const W = 46 * s, Lp = len * s;
      ctx.save(); if (vertical) ctx.rotate(Math.PI / 2);
      const gr = ctx.createLinearGradient(0, 0, 0, W); gr.addColorStop(0, pal.metalHi); gr.addColorStop(0.2, pal.alu); gr.addColorStop(1, pal.aluDark);
      ctx.fillStyle = gr; ctx.beginPath(); ctx.rect(0, vertical ? -W : 0, Lp, W); ctx.fill();
      ctx.strokeStyle = pal.metalEdge; ctx.lineWidth = 0.8; ctx.stroke();
      ctx.strokeStyle = pal.anodize; ctx.lineWidth = 1; ctx.font = PAINT.font(T.type.micro, T.weight.regular, T.font.mono); ctx.fillStyle = pal.anodize; ctx.textBaseline = 'top';
      const edgeY = vertical ? -0.5 : 0.5, dir = vertical ? -1 : 1;
      for (let v = 0; v <= len; v += 20) { const tx = v * s, big = v % 100 === 0; ctx.beginPath(); ctx.moveTo(tx, edgeY); ctx.lineTo(tx, edgeY + dir * (big ? 10 : 5) * s * 1.6); ctx.stroke(); if (v % 200 === 0 && v > 0) ctx.fillText(String(v), tx + 2, vertical ? -W + 4 : W - 16 * s - 4); }
      if (read > 0) { ctx.fillStyle = pal.accent; ctx.fillRect(read * s - 1, vertical ? -W : 0, 2, W); }
      ctx.restore();
    };
    ctx.shadowColor = pal.metalShade; ctx.shadowBlur = 10; ctx.shadowOffsetX = 5; ctx.shadowOffsetY = 7;
    scale(760, false, readW); scale(620, true, readH);
    // 量角盘：在直角内侧，刻度 0–90，锁紧扳手
    const c = [70 * s, 70 * s], R = 62 * s;
    const gd = ctx.createRadialGradient(c[0] - R * 0.3, c[1] - R * 0.3, R * 0.1, c[0], c[1], R);
    gd.addColorStop(0, pal.metalHi); gd.addColorStop(1, pal.metalLo);
    ctx.beginPath(); ctx.arc(c[0], c[1], R, 0, Math.PI * 2); ctx.fillStyle = gd; ctx.fill(); ctx.shadowColor = pal.clear;
    ctx.strokeStyle = pal.anodize; ctx.lineWidth = 1;
    for (let k = 0; k <= 36; k++) { const a = (k / 36) * Math.PI * 2, r1 = R * (k % 9 === 0 ? 0.74 : 0.84); ctx.beginPath(); ctx.moveTo(c[0] + Math.cos(a) * r1, c[1] + Math.sin(a) * r1); ctx.lineTo(c[0] + Math.cos(a) * R * 0.95, c[1] + Math.sin(a) * R * 0.95); ctx.stroke(); }
    ctx.beginPath(); ctx.arc(c[0], c[1], R * 0.32, 0, Math.PI * 2); ctx.fillStyle = pal.joint; ctx.fill();
    ctx.strokeStyle = pal.accent; ctx.lineWidth = 2; ctx.beginPath(); ctx.moveTo(c[0], c[1]); ctx.lineTo(c[0] + R * 0.9, c[1]); ctx.stroke();
    ctx.restore();
    return [H[0] + Math.cos(phi + Math.PI / 4) * 99 * s, H[1] + Math.sin(phi + Math.PI / 4) * 99 * s]; // 量角盘中心（连杆末端接在这里）
  }
  function machine(ctx, g, Hs, phi, a, readW, readH) {
    if (a <= 0.01 || g.hc) return;
    ctx.save(); ctx.globalAlpha = a;
    const Es = elbow(Hs), B = g.X([BASE[0], BASE[1], 0, 0]), E = g.X([Es[0], Es[1], 0, 0]), H = g.X([Hs[0], Hs[1], 0, 0]);
    // 连杆接在量角盘中心（直角内侧），先画影子再画杆
    const disc = [H[0] + Math.cos(phi + Math.PI / 4) * 99 * g.view.s, H[1] + Math.sin(phi + Math.PI / 4) * 99 * g.view.s];
    ctx.save(); ctx.shadowColor = g.pal.metalShade; ctx.shadowBlur = 14; ctx.shadowOffsetX = 8; ctx.shadowOffsetY = 12;
    [[B, E], [E, disc]].forEach(([P, Q]) => { bar(ctx, g, P, Q, -ARM_GAP / 2); bar(ctx, g, P, Q, ARM_GAP / 2); });
    ctx.restore();
    head(ctx, g, Hs, phi, readW, readH);
    joint(ctx, g, B, 40); joint(ctx, g, E, 30); joint(ctx, g, disc, 20);
    ctx.restore();
  }

  // ---------- 时间线 ----------
  const CORNER_T = 0.72; // 完整演示：绘图头到一个角 + 描两条边
  function plan(scene, rhythm) {
    const R = T.r6[rhythm];
    if (scene === 'single') {
      const full = rhythm === 'full';
      const lead = full ? R.paperIn + 0.6 + 1.0 + 0.2 : 0;  // 纸 → 转量角盘 → 走到旧右下角 → 落座
      const tl = R6.singleTimeline(rhythm, lead, full ? 1.0 : R.move);
      tl.inkAt = tl.resizeAt + tl.move + (full ? 0.45 : 0.04);
      tl.exitAt = tl.inkAt + R.ink + (full ? 0.5 : 0.02);
      tl.end = tl.exitAt + (full ? 1.2 : R.exit) + 0.5;
      return tl;
    }
    const full = rhythm === 'full';
    const lead = full ? R.paperIn + CORNER_T * WINS.length : 0;
    const tl = R6.multiTimeline(rhythm, lead, full ? R.draw : 0);
    if (full) WINS.forEach((w, i) => { tl.keys[w.id][0].t0 = tl.ev.hot + R.paperIn + CORNER_T * (i + 1); });
    tl.inkAt = tl.ev.ok; tl.printAt = tl.ev.ok + R.ink + (full ? 0.2 : 0);
    tl.exitAt = tl.printAt + (full ? R.print : 0);
    tl.end = tl.exitAt + R.exit + 0.5;
    return tl;
  }

  // ---------- 渲染 ----------
  function renderMulti(ctx, g, t, tl) {
    const R = tl.R, pal = g.pal, ev = tl.ev, full = tl.full;
    if (t < ev.hot) return;
    const paperA = seg(t, ev.hot, R.paperIn || 0.0001, 'lift') * (1 - seg(t, tl.exitAt, R.exit || 0.0001, 'lift'));
    paper(ctx, g, paperA, seg(t, tl.exitAt, R.exit || 0.0001, 'lift'));
    const si = tl.schemeAt(t), sChange = si === 0 ? ev.hot : si === 1 ? ev.sw1 : ev.sw2;
    const inkK = t >= tl.inkAt ? seg(t, tl.inkAt, R.ink || 0.0001, 'ink') : 0;
    const fadeAll = 1 - seg(t, tl.exitAt, R.exit || 0.0001, 'lift');
    ctx.save(); ctx.globalAlpha = fadeAll;
    // 图框：纸边内一圈打底线
    const [bx, by, bw, bh] = g.X([30, 30, SCREEN.w - 60, SCREEN.work - 60]);
    ctx.strokeStyle = pal.graphiteSoft; ctx.lineWidth = 1; ctx.globalAlpha = fadeAll * paperA; ctx.strokeRect(bx, by, bw, bh); ctx.globalAlpha = fadeAll;
    // 上一方案的线：被“擦掉”（淡出）
    if (si > 0 && t - sChange < 0.25) { ctx.save(); ctx.globalAlpha = fadeAll * (1 - clamp01((t - sChange) / Math.max(0.06, R.draw))); WINS.forEach((w) => rectLines(ctx, g, SCHEMES[si - 1].place[w.id], 1, pal.graphiteSoft, 1)); ctx.restore(); }
    // 打底：本方案每个窗口的上边与左边由尺描出（完整演示首轮由绘图机逐角描），其余边即相邻窗口的边或图框
    WINS.forEach((w, i) => {
      const r = SCHEMES[si].place[w.id];
      let t0 = sChange + tl.stag(i), dur = R.draw || 0.0001;
      if (full && si === 0) { t0 = ev.hot + R.paperIn + CORNER_T * i + 0.4; dur = 0.3; }
      const p = seg(t, t0, dur, 'draw');
      const [x, y, ww, hh] = g.X(r);
      const col = inkK > 0 ? pal.ink : pal.graphiteSoft, wid = lerp(1, 2, inkK);
      lineSeg(ctx, [x, y], [x + ww, y], p, col, wid); lineSeg(ctx, [x, y], [x, y + hh], p, col, wid);
      lineSeg(ctx, [x + ww, y], [x + ww, y + hh], p, col, wid); lineSeg(ctx, [x, y + hh], [x + ww, y + hh], p, col, wid);
    });
    // 幻影：原位 → 新位（只有轮廓与身份，不截图）；真实窗口在纸下仍在原位
    WINS.forEach((w) => {
      const r = R6.track(tl.keys[w.id], t, w.from), primary = w.id === Object.keys(SCHEMES[si].place)[0];
      const moving = tl.keys[w.id].some((k) => t > k.t0 && t < k.t0 + k.dur);
      const [x, y, ww, hh] = g.X(r);
      ctx.save(); ctx.strokeStyle = primary ? pal.accentLine : pal.graphite; ctx.lineWidth = moving ? 1 : 1.4; ctx.setLineDash(inkK > 0 ? [] : [7, 5]);
      ctx.globalAlpha = fadeAll * (inkK > 0 ? 1 - inkK * 0.6 : 1); ctx.strokeRect(x + 4, y + 4, ww - 8, hh - 8); ctx.restore();
      if (STORY.APPS[w.app].privacy) hatch(ctx, g, r, 0.9);
      tag(ctx, g, w, [r[0] + 6, r[1] + 6, r[2], r[3]], 1, primary);
    });
    // 尺寸线：主窗口宽
    const pr = SCHEMES[si].place[Object.keys(SCHEMES[si].place)[0]], [px, py, pw, ph] = g.X(pr);
    const dimA = seg(t, sChange + (full && si === 0 ? R.paperIn + CORNER_T * 5 : R.draw), 0.15, 'ink');
    if (dimA > 0) { ctx.save(); ctx.globalAlpha = fadeAll * dimA; dimension(ctx, g, [px, py + ph], [px + pw, py + ph], `${pr[2]}`, pal.ink2, -26); dimension(ctx, g, [px + pw, py], [px + pw, py + ph], `${pr[3]}`, pal.ink2, -26); ctx.restore(); }
    titleBlock(ctx, g, fadeAll * seg(t, ev.hot + (R.paperIn || 0), 0.2, 'ink'), si, inkK > 0 ? 'ink' : 'pencil');
    ctx.restore();
    // 晒图（只在完整演示）：整张图翻成蓝底白线，再淡出
    if (full && t >= tl.printAt) {
      const k = seg(t, tl.printAt, 0.5, 'ink') * (1 - seg(t, tl.exitAt, R.exit, 'lift'));
      const [sx, sy, sw, sh] = g.X([0, 0, SCREEN.w, SCREEN.h]);
      ctx.save(); ctx.globalAlpha = k; ctx.fillStyle = pal.cyan; ctx.fillRect(sx, sy, sw, sh);
      WINS.forEach((w) => rectLines(ctx, g, SCHEMES[si].place[w.id], 1, pal.cyanLine, 1.6));
      ctx.font = PAINT.font(T.type.title, T.weight.semibold); ctx.fillStyle = pal.cyanLine; ctx.textBaseline = 'bottom';
      ctx.fillText(`${SCHEMES[si].name} · 已执行`, sx + 40, sy + sh - 70); ctx.restore();
    }
    // 绘图机（完整演示首轮）：逐个走到窗口左上角
    if (full) {
      const tm = t - ev.hot - R.paperIn, nI = Math.floor(tm / CORNER_T);
      let H = PARK;
      if (tm > 0 && t < ev.sw1) {
        const i = Math.min(WINS.length - 1, Math.max(0, nI)), prev = i === 0 ? PARK : SCHEMES[0].place[WINS[i - 1].id], cur = SCHEMES[0].place[WINS[i].id];
        const k = springStep(tm - i * CORNER_T, T.arm.omega * 1.6, T.arm.zeta);
        H = nI >= WINS.length ? [lerp(SCHEMES[0].place[WINS[4].id][0], PARK[0], springStep(tm - 5 * CORNER_T, T.arm.omega, T.arm.zeta)), lerp(SCHEMES[0].place[WINS[4].id][1], PARK[1], springStep(tm - 5 * CORNER_T, T.arm.omega, T.arm.zeta))] : [lerp(prev[0], cur[0], k), lerp(prev[1], cur[1], k)];
      }
      const show = seg(t, ev.hot, 0.4, 'lift') * (1 - seg(t, ev.sw1 - 0.6, 0.5, 'lift'));
      const readW = nI >= 0 && nI < 5 ? SCHEMES[0].place[WINS[nI].id][2] : 0;
      machine(ctx, g, H, 0, show, Math.min(readW, 760), 0);
    }
  }

  function renderSingle(ctx, g, t, tl) {
    const R = tl.R, pal = g.pal, full = tl.full;
    if (t < tl.t0) return;
    const fadeOut = 1 - seg(t, tl.exitAt, full ? 1.2 : (R.exit || 0.0001), 'lift');
    if (full) paper(ctx, g, seg(t, tl.t0, R.paperIn, 'lift') * fadeOut, 0);
    const r = R6.track([tl.key], t, FIT.from), [x, y, w, h] = g.X(r);
    const inkK = t >= tl.inkAt ? seg(t, tl.inkAt, R.ink || 0.0001, 'ink') : 0;
    ctx.save(); ctx.globalAlpha = fadeOut * (R.fade !== undefined ? clamp01((t - tl.t0) / Math.max(0.001, R.fade)) : 1);
    // 旧尺寸：一条淡点线；新尺寸：铅笔线，执行后加深
    const [ox, oy, ow, oh] = g.X(FIT.from);
    ctx.save(); ctx.setLineDash([2, 4]); ctx.strokeStyle = pal.graphiteSoft; ctx.lineWidth = 1; ctx.strokeRect(ox, oy, ow, oh); ctx.restore();
    ctx.save(); ctx.strokeStyle = inkK > 0 ? pal.ink : pal.accentLine; ctx.lineWidth = lerp(1.4, 2, inkK); ctx.setLineDash(inkK > 0 ? [] : [7, 5]); ctx.strokeRect(x, y, w, h); ctx.restore();
    // 尺寸线：宽 1500 → 1280，高 1000 → 860
    const dimA = seg(t, tl.resizeAt + tl.move * 0.6, 0.15, 'ink');
    if (dimA > 0) { ctx.save(); ctx.globalAlpha *= dimA; dimension(ctx, g, [x, y + h], [x + w, y + h], `${Math.round(r[2])}  ←  ${FIT.from[2]}`, pal.ink2, -30); dimension(ctx, g, [x + w, y], [x + w, y + h], `${Math.round(r[3])}`, pal.ink2, -30); ctx.restore(); }
    const wn = STORY.WINDOWS.find((q) => q.id === FIT.id); tag(ctx, g, wn, [r[0] + 6, r[1] + 6, r[2], r[3]], 1, true);
    ctx.font = PAINT.font(T.type.caption, T.weight.medium); ctx.fillStyle = pal.ink2; ctx.textBaseline = 'top';
    if (dimA > 0) ctx.fillText(FIT.note, x + 12, y + h + 40);
    ctx.restore();
    // 右下角：日用只出现“直角尺角”（不带连杆）；完整演示是整台绘图机（量角盘先转 180°，尺朝左、朝上贴住下边与右边）
    const corner = [r[0] + r[2], r[1] + r[3]];
    if (full) {
      const tm = t - tl.t0 - R.paperIn;
      const phi = Math.PI * seg(tm, 0, 0.6, 'conform');
      const travel = springStep(tm - 0.6, T.arm.omega, T.arm.zeta);
      const start = [FIT.from[0] + FIT.from[2], FIT.from[1] + FIT.from[3]];
      let H = [lerp(PARK[0], start[0], travel), lerp(PARK[1], start[1], travel)];
      if (t >= tl.resizeAt) H = corner;
      if (t >= tl.exitAt) { const back = springStep(t - tl.exitAt, T.arm.omega, T.arm.zeta); H = [lerp(corner[0], PARK[0], back), lerp(corner[1], PARK[1], back)]; }
      machine(ctx, g, H, phi, fadeOut * seg(t, tl.t0, 0.4, 'lift'), t >= tl.resizeAt ? r[2] : 0, t >= tl.resizeAt ? r[3] : 0);
    } else if (!g.hc && R.move > 0) {
      const a = seg(t, tl.t0, 0.06, 'lift') * fadeOut, C = g.X([corner[0], corner[1], 0, 0]), s = g.view.s;
      ctx.save(); ctx.globalAlpha = a; ctx.translate(C[0], C[1]);
      ctx.shadowColor = pal.metalShade; ctx.shadowBlur = 8; ctx.shadowOffsetX = 3; ctx.shadowOffsetY = 4;
      const gr = ctx.createLinearGradient(0, 0, 0, 30 * s); gr.addColorStop(0, pal.metalHi); gr.addColorStop(1, pal.aluDark);
      ctx.fillStyle = gr; ctx.fillRect(-300 * s, 0, 300 * s, 30 * s); ctx.fillRect(0, -240 * s, 30 * s, 270 * s);
      ctx.shadowColor = pal.clear; ctx.strokeStyle = pal.anodize; ctx.lineWidth = 1;
      for (let v = 0; v <= 300; v += 20) { ctx.beginPath(); ctx.moveTo(-v * s, 0); ctx.lineTo(-v * s, (v % 100 ? 5 : 10) * s); ctx.stroke(); }
      ctx.restore();
    }
  }

  window.WM.ROUTE_A_PARTS = { paper, tag, titleBlock, hatch, dimension, machine, rectLines, lineSeg, PARK, CORNER_T };
  window.WM.ROUTE_A = {
    name: 'A 绘图机',
    plan,
    realRect(scene, tl, t, id) {
      if (scene === 'single') return id === FIT.id ? (t >= tl.t0 ? FIT.to : FIT.from) : null;
      if (t >= tl.ev.ok) return SCHEMES[tl.schemeAt(t)].place[id];
      return null;
    },
    render(ctx, g, t, scene, tl) { if (scene === 'single') renderSingle(ctx, g, t, tl); else renderMulti(ctx, g, t, tl); },
    phase(scene, tl, t) {
      if (scene === 'single') return t < tl.t0 ? '桌面' : t < tl.resizeAt ? '铺纸 · 绘图机就位' : t < tl.inkAt ? '滑动绘图头 · 改尺寸' : t < tl.exitAt ? '加深' : t < tl.end - 0.5 ? '抬纸 · 工具退场' : '结束（无残影）';
      const e = tl.ev;
      return t < e.hot ? '桌面' : t < e.sw1 ? '方案一 · 打底预览' : t < e.sw2 ? '方案二 · 擦掉重描（两份墨稿换边）' : t < e.ok ? '方案三 · 打底预览' : t < tl.printAt ? '确认 · 加深' : t < tl.exitAt ? '晒图' : t < tl.end - 0.5 ? '抬纸' : '结束（无残影）';
    },
  };
})();
