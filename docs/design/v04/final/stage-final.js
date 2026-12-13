/* 定稿舞台「线稿制图台」：A 的图纸语言 + C 的对应线 + B 的玻璃（只给量具）。
 * 语法（每种线只表达一件事）：
 *   发丝线 = 图纸边界与刻度；细实线 = 至多 3 条构造线；点线 = 原位（Esc 会回到这里）；
 *   1.5px 虚线 = 方案预览（真窗没动）；2px 实线 = 已执行（真窗已就位）；剖面线 = 内容受保护。
 * 身份：会话内固定的圆圈编号 + 应用图标 + 名称，换方案和取消都不重排；小窗在上；主窗口是全场唯一的强调色。
 * 工具：玻璃丁字尺、三角板与线描铅笔只在“完整演示”的第一次构造里登场一次；日用只留边缘刻线。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, ICONS, MOTION, DIRC } = window.WM;
  const { clamp01, ease } = MOTION;
  const M = 40, WH = 1392, SW = 2560;
  const off = document.createElement('canvas');
  const origin = {};

  function delay(kind, i, S, rh) {
    STORY.WINDOWS.forEach((w) => { const r = S.ghost[w.id].value; origin[w.id] = r.slice(); });
    if (!rh) return 0;
    if (kind === 'enter') return S.mode === 'full' ? rh.board + rh.tools * 0.75 + i * rh.stagger : i * rh.stagger; // 日用：立刻出发，线与窗同时出现
    if (kind === 'switch') return i * rh.stagger * 0.4;
    return 0;
  }

  const primaryOf = (S) => Object.keys(STORY.SCHEMES[S.scheme].place)[0];
  const lead = (S, rh) => (rh ? (S.mode === 'full' ? rh.board + rh.tools * 0.75 : rh.board) : 0);
  // 首次构造的进度（只在 preview 且尚未换过方案时 < 1）
  // 工具只在一次演示的第一次构造里登场：按状态日志数预览次数，第二次起（取消后重开）不再出现；回放与截帧结果一致
  const toolsSpent = (S) => S.log.filter((x) => x.endsWith(' preview')).length > 1;
  const firstBuild = (S) => S.phase === 'preview' && S.prevScheme === null;

  function sheet(ctx, S, g) {
    const a = S.scrim.x; if (a < 0.002) return;
    const [sx, sy, sw, sh] = g.X([0, 0, SW, 1440]);
    ctx.save(); ctx.globalAlpha = a;
    ctx.beginPath(); ctx.rect(sx, sy, sw, sh);
    if (S.phase === 'commit' || S.phase === 'done') {
      // 显影：真窗已就位，图纸按落点逐块退开（从各自中心向外），露出真实窗口
      const rh = g.rhythm;
      STORY.WINDOWS.forEach((w, i) => {
        const hold = rh ? 0.14 : 0;
        const p = rh ? ease.out((S.phaseT - hold - i * rh.stagger * 0.6) / Math.max(0.01, rh.settle)) : 1;
        if (p <= 0) return;
        const r = g.X(STORY.SCHEMES[S.scheme].place[w.id]), cx = r[0] + r[2] / 2, cy = r[1] + r[3] / 2;
        ctx.rect(cx - (r[2] * p) / 2, cy - (r[3] * p) / 2, r[2] * p, r[3] * p);
      });
    }
    ctx.fillStyle = S.pal.sheet; ctx.fill('evenodd');
    ctx.restore();
  }

  function board(ctx, S, g) {
    const pal = S.pal, rh = g.rhythm, a = S.scrim.x * (S.phase === 'commit' || S.phase === 'done' ? Math.max(0, 1 - S.phaseT / 0.2) : 1);
    if (a < 0.01) return;
    const pb = firstBuild(S) && rh ? clamp01(S.phaseT / rh.board) : 1;
    ctx.save(); ctx.globalAlpha = a; ctx.strokeStyle = pal.ink4; ctx.lineWidth = 1;
    // 四条长线跑出图框，像图板上用丁字尺拉出的边界；起笔有先后
    const L = [[0, M, SW, M], [0, WH - M, SW, WH - M], [M, 0, M, WH], [SW - M, 0, SW - M, WH]];
    L.forEach(([x1, y1, x2, y2], i) => {
      const p = ease.out(pb * 1.3 - i * 0.1);
      if (p <= 0) return;
      const A = g.X([x1, y1, 0, 0]), B = g.X([x1 + (x2 - x1) * p, y1 + (y2 - y1) * p, 0, 0]);
      ctx.beginPath(); ctx.moveTo(Math.round(A[0]) + 0.5, Math.round(A[1]) + 0.5); ctx.lineTo(Math.round(B[0]) + 0.5, Math.round(B[1]) + 0.5); ctx.stroke();
    });
    const pm = clamp01((pb - 0.55) / 0.45);
    if (pm > 0) {
      ctx.globalAlpha = a * pm; ctx.strokeStyle = pal.ink3;
      [[M, M], [SW - M, M], [M, WH - M], [SW - M, WH - M]].forEach(([x, y]) => {
        const [cx, cy] = g.X([x, y, 0, 0]);
        ctx.beginPath(); ctx.arc(cx, cy, 4, 0, Math.PI * 2); ctx.moveTo(cx - 9, cy); ctx.lineTo(cx + 9, cy); ctx.moveTo(cx, cy - 9); ctx.lineTo(cx, cy + 9); ctx.stroke();
      });
      ctx.strokeStyle = pal.ink4; ctx.font = PAINT.font(T.type.micro, T.weight.regular, T.font.mono); ctx.fillStyle = pal.ink3; ctx.textBaseline = 'bottom';
      for (let x = 0; x <= SW; x += 64) {
        const [tx, ty] = g.X([x, M, 0, 0]), big = x % 320 === 0;
        ctx.beginPath(); ctx.moveTo(Math.round(tx) + 0.5, ty); ctx.lineTo(Math.round(tx) + 0.5, ty - (big ? 6 : 3)); ctx.stroke();
        if (x % 640 === 0 && x > 0 && x < SW) ctx.fillText(String(x), tx + 3, ty - 3);
      }
    }
    ctx.restore();
  }

  /* 构造线：只取主窗口的边和最长的一条横向分割，最多 3 条，沿屏宽 / 屏高拉通，端头在图框外标尺寸。 */
  function construction(ctx, S, g) {
    if (S.phase !== 'preview' && S.phase !== 'cancel') return;
    const pal = S.pal, rh = g.rhythm, place = STORY.SCHEMES[S.scheme].place, pr = place[primaryOf(S)];
    const lines = [];
    if (pr[0] + pr[2] < SW) lines.push(['x', pr[0] + pr[2]]);
    if (pr[0] > 0) lines.push(['x', pr[0]]);
    const ys = DIRC.splits(place, SW, WH).ys.map((y) => [y, Object.values(place).reduce((s, r) => s + ((r[1] === y || r[1] + r[3] === y) ? r[2] : 0), 0)]).sort((a, b) => b[1] - a[1]);
    if (ys.length) lines.push(['y', ys[0][0]]);
    const t0 = firstBuild(S) && rh ? rh.board * 0.8 : 0, dur = rh ? (S.mode === 'full' ? rh.plan : rh.plan * 0.6) : 0;
    const a = S.scrim.x * (S.phase === 'cancel' ? Math.max(0, 1 - S.phaseT / 0.12) : 1);
    ctx.save(); ctx.globalAlpha = a; ctx.strokeStyle = pal.ink3; ctx.lineWidth = 1;
    lines.slice(0, 3).forEach(([ax, v], i) => {
      const p = dur ? ease.inOut((S.schemeT - t0 - i * 0.08) / dur) : 1;
      if (p <= 0) return;
      ctx.beginPath();
      if (ax === 'x') { const [x, y1] = g.X([v, 0, 0, 0]), [, y2] = g.X([v, WH * p, 0, 0]); ctx.moveTo(Math.round(x) + 0.5, y1); ctx.lineTo(Math.round(x) + 0.5, y2); }
      else { const [x1, y] = g.X([0, v, 0, 0]), [x2] = g.X([SW * p, v, 0, 0]); ctx.moveTo(x1, Math.round(y) + 0.5); ctx.lineTo(x2, Math.round(y) + 0.5); }
      ctx.stroke();
      if (p > 0.9 && ax === 'x') {
        const [tx, ty] = g.X([v, WH - M, 0, 0]);
        ctx.font = PAINT.font(T.type.micro, T.weight.semibold, T.font.mono); ctx.fillStyle = pal.ink; ctx.textBaseline = 'top';
        ctx.fillText(String(v), tx + 4, ty + 4);
      }
    });
    ctx.restore();
  }

  function origins(ctx, S, g) {
    if (S.phase !== 'preview') return;
    const pal = S.pal, rh = g.rhythm, a = S.scrim.x * (rh ? clamp01(S.phaseT / 0.1) : 1);
    ctx.save(); ctx.globalAlpha = a * 0.9; ctx.strokeStyle = pal.ink3; ctx.lineWidth = 1; ctx.setLineDash([1.5, 3.5]);
    STORY.WINDOWS.forEach((w) => { const r = g.X(w.from); ctx.strokeRect(Math.round(r[0]) + 0.5, Math.round(r[1]) + 0.5, Math.round(r[2]), Math.round(r[3])); });
    ctx.restore();
  }

  /* 按应用类型的结构骨架：固定线宽、固定间距，只裁切不缩放，绝不画真实内容。 */
  function skeleton(ctx, w, r, pal, alpha) {
    const app = STORY.APPS[w.app];
    const [x, y, ww, hh] = r, top = y + 22;
    if (hh < 40 || ww < 60) return;
    ctx.save(); ctx.globalAlpha *= alpha;
    ctx.beginPath(); ctx.rect(x + 1, top, ww - 2, hh - 23); ctx.clip();
    ctx.strokeStyle = pal.ink4; ctx.lineWidth = 1;
    if (app.privacy) { PAINT.hatch(ctx, x, top, ww, hh - 22, pal.ink4, 7); ctx.restore(); return; }
    if (app.kind === 'doc') {
      ctx.lineWidth = 3; ctx.lineCap = 'round';
      const rows = [0.42, 0.86, 0.8, 0.62, 0.84, 0.5];
      rows.forEach((f, i) => { const ly = top + 12 + i * 12 + (i > 0 ? 6 : 0); ctx.beginPath(); ctx.moveTo(x + 10, ly); ctx.lineTo(x + 10 + Math.min(ww - 20, (ww - 20) * f), ly); ctx.stroke(); });
    } else if (app.kind === 'browser') {
      ctx.beginPath(); ctx.roundRect(x + 10, top + 6, ww - 20, 10, 5); ctx.stroke();
      const d = w.chart, cx = x + 12, cy = top + 26, cw = ww - 24, ch = hh - 58;
      if (ch > 12) { ctx.beginPath(); d.forEach((v, i) => { const px = cx + (cw * i) / (d.length - 1), py = cy + ch - (ch * v) / 90; i ? ctx.lineTo(px, py) : ctx.moveTo(px, py); }); ctx.lineWidth = 1.25; ctx.stroke(); }
    } else if (app.kind === 'terminal') {
      ctx.lineWidth = 2.5; ctx.lineCap = 'round';
      [0.3, 0.55, 0.4, 0.62, 0.48].forEach((f, i) => { const ly = top + 12 + i * 10; ctx.beginPath(); ctx.moveTo(x + 18, ly); ctx.lineTo(x + 18 + (ww - 36) * f, ly); ctx.stroke(); });
      ctx.lineWidth = 1.25; ctx.beginPath(); ctx.moveTo(x + 9, top + 8); ctx.lineTo(x + 13, top + 12); ctx.lineTo(x + 9, top + 16); ctx.stroke();
    } else if (app.kind === 'mini') {
      const c = [x + ww / 2, top + (hh - 22) / 2], rr = Math.min(16, (hh - 30) / 2);
      if (rr > 4) { ctx.beginPath(); ctx.arc(c[0], c[1], rr, 0, Math.PI * 2); ctx.moveTo(c[0], c[1]); ctx.lineTo(c[0], c[1] - rr * 0.6); ctx.stroke(); }
    } else if (app.kind === 'note') {
      ctx.lineWidth = 3; ctx.lineCap = 'round';
      [0.5, 0.7].forEach((f, i) => { const ly = top + 12 + i * 12; ctx.beginPath(); ctx.moveTo(x + 10, ly); ctx.lineTo(x + 10 + (ww - 20) * f, ly); ctx.stroke(); });
    }
    ctx.restore();
  }

  /* 身份标签：编号气泡 + 图标 + 名称（宽度够才加文档名；隐私窗只有名称 + 盾牌）。底是图纸色，压在线上也读得清。 */
  function label(ctx, S, w, r, primary, solid, alpha) {
    const pal = S.pal, app = STORY.APPS[w.app];
    ctx.save(); ctx.globalAlpha *= alpha;
    const small = r[2] < 112 || r[3] < 54;
    const bx = r[0] + 12, by = r[1] + 12;
    let text = app.name;
    if (!small && !app.privacy && r[2] > 260) text += '　' + w.title;
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold);
    const maxW = Math.max(0, r[2] - 64);
    const shown = small ? '' : PAINT.fitText(ctx, text, maxW);
    const tw = shown ? ctx.measureText(shown).width : 0;
    const chipW = 22 + (small ? 0 : 20 + tw + (app.privacy ? 18 : 0) + 8);
    ctx.beginPath(); ctx.roundRect(r[0] + 3, r[1] + 3, chipW, 18, 9);
    ctx.fillStyle = pal.paper; ctx.fill();
    DIRC.balloon(ctx, bx, by, w.no, pal, primary, 8);
    if (!small) {
      ICONS.drawApp(ctx, w.app, bx + 12, by - 7, 14, T, S.hc);
      ctx.fillStyle = pal.ink; ctx.textBaseline = 'middle'; ctx.fillText(shown, bx + 31, by + 0.5);
      if (app.privacy) ICONS.draw(ctx, 'shield', bx + 33 + tw, by - 7, 14, pal.ink2);
    } else if (app.privacy) ICONS.draw(ctx, 'shield', bx + 10, by - 7, 14, pal.ink2);
    if (solid) ICONS.draw(ctx, 'check', r[0] + r[2] - 22, r[1] + 5, 14, primary ? pal.accentLine : pal.ink);
    ctx.restore();
  }

  function ghosts(ctx, S, g) {
    const a = S.scrim.x; if (a < 0.01) return;
    const pal = S.pal, rh = g.rhythm, pid = primaryOf(S);
    const solid = S.phase === 'commit' || S.phase === 'done';
    // 绘制顺序固定（会话编号），不按大小动态换层，避免途中闪层；隐私窗与小窗编号靠后，天然在上
    STORY.WINDOWS.forEach((w, i) => {
      const r = g.X(S.ghost[w.id].value), primary = w.id === pid;
      let alpha = a;
      if (solid) alpha *= 1 - (rh ? ease.out((S.phaseT - 0.14 - i * rh.stagger * 0.6 - rh.settle * 0.6) / Math.max(0.01, rh.settle)) : 1);
      if (alpha < 0.01) return;
      ctx.save(); ctx.globalAlpha = alpha;
      // 图纸色衬底，挡住其下的构造线与其他窗口的线，保证每个轮廓独立可读
      ctx.fillStyle = pal.sheet; ctx.fillRect(r[0], r[1], r[2], r[3]);
      skeleton(ctx, w, r, pal, 1);
      ctx.lineWidth = solid ? 2 : 1.5; ctx.strokeStyle = primary ? pal.accentLine : pal.ink;
      if (!solid) ctx.setLineDash([6, 4]);
      const inset = solid ? 1 : 0.75;
      // 首次构造中，主窗口的框由铅笔描出；其他窗口虚线直接出现
      const pDraw = primaryDrawProgress(S, rh);
      if (primary && firstBuild(S) && S.mode === 'full' && pDraw < 1) { ctx.setLineDash([]); ctx.lineWidth = 1.5; DIRC.strokeRect(ctx, [r[0] + 1, r[1] + 1, r[2] - 2, r[3] - 2], pDraw); }
      else { ctx.beginPath(); ctx.roundRect(r[0] + inset, r[1] + inset, r[2] - 2 * inset, r[3] - 2 * inset, 3); ctx.stroke(); }
      ctx.setLineDash([]);
      label(ctx, S, w, r, primary, solid, 1);
      ctx.restore();
    });
  }
  function primaryDrawProgress(S, rh) {
    if (!rh || S.mode !== 'full' || toolsSpent(S)) return 1;
    return ease.inOut((S.phaseT - (rh.board + rh.tools + 0.25)) / 0.7);
  }

  /* 对应线：只给主窗口和同应用的两个窗口（最容易串线的一对），在途显示，到位淡出。 */
  function paths(ctx, S, g) {
    if (S.phase !== 'preview' && S.phase !== 'cancel') return;
    const pal = S.pal, pid = primaryOf(S);
    ctx.save();
    STORY.WINDOWS.forEach((w) => {
      if (!(w.id === pid || w.dup)) return;
      const o = origin[w.id]; if (!o) return;
      const gs = S.ghost[w.id]; if (gs.resting) return;
      const r = gs.value, oc = g.X([o[0] + o[2] / 2, o[1] + o[3] / 2, 0, 0]), c = g.X([r[0] + r[2] / 2, r[1] + r[3] / 2, 0, 0]);
      ctx.globalAlpha = S.scrim.x * clamp01(gs.speed / 600);
      ctx.strokeStyle = w.id === pid ? pal.accentLine : pal.ink2; ctx.lineWidth = 1; ctx.setLineDash([]);
      ctx.beginPath(); ctx.moveTo(oc[0], oc[1]); ctx.lineTo(c[0], c[1]); ctx.stroke();
      ctx.beginPath(); ctx.arc(oc[0], oc[1], 2.5, 0, Math.PI * 2); ctx.fillStyle = ctx.strokeStyle; ctx.fill();
    });
    ctx.restore();
  }

  /* 玻璃量具：在离屏画布上已有整张图纸，量具内部按放大率重新取样 → 真折射本页线条；外加边缘高光与色散。 */
  function glassPiece(ctx, S, g, path, cx, cy, mag, y0, y1) {
    const v = g.view, pal = S.pal, dpr = v.dpr;
    ctx.save();
    ctx.shadowColor = pal.glassShade; ctx.shadowBlur = 18; ctx.shadowOffsetY = 8;
    ctx.fillStyle = pal.glassTint; ctx.fill(path); ctx.shadowColor = pal.clear;
    ctx.clip(path);
    ctx.translate(cx, cy); ctx.scale(mag, mag); ctx.translate(-cx, -cy);
    ctx.drawImage(off, 0, 0, off.width, off.height, 0, 0, v.cw, v.ch);
    ctx.restore();
    // 体积感：顶部一条亮带（光从上方来）、底部一条暗边，与按钮、开关的玻璃同一套光照
    ctx.save(); ctx.clip(path);
    const hi = ctx.createLinearGradient(0, y0, 0, y1);
    hi.addColorStop(0, pal.glassRim); hi.addColorStop(0.18, pal.clear); hi.addColorStop(0.82, pal.clear); hi.addColorStop(1, pal.glassShade);
    ctx.globalAlpha = 0.55; ctx.fillStyle = hi; ctx.fill(path);
    ctx.restore();
    ctx.save();
    ctx.lineWidth = 3; ctx.strokeStyle = pal.glassFringeA; ctx.translate(0.8, 0); ctx.stroke(path);
    ctx.strokeStyle = pal.glassFringeB; ctx.translate(-1.6, 0); ctx.stroke(path);
    ctx.restore();
    ctx.save(); ctx.lineWidth = 1.2; ctx.strokeStyle = pal.glassRim; ctx.stroke(path); ctx.restore();
    void dpr;
  }

  function tools(ctx, S, g) {
    const rh = g.rhythm;
    if (!rh || S.mode !== 'full' || !firstBuild(S) || S.hc || toolsSpent(S)) return;
    const t = S.phaseT, tIn = rh.board * 0.5, tOut = rh.board + rh.tools * 0.95;
    if (t < tIn || t > tOut + 0.5) return;
    const place = STORY.SCHEMES[S.scheme].place, pr = place[primaryOf(S)];
    const ys = DIRC.splits(place, SW, WH).ys;
    const yTarget = ys.length ? ys[Math.floor(ys.length / 2)] : WH / 2;
    const inP = ease.out((t - tIn) / 0.4), outP = ease.in((t - tOut) / 0.45);
    const k = ease.inOut((t - rh.board) / (rh.tools * 0.8));
    const y = MOTION.lerp(WH * 0.12, yTarget, k);
    const slide = -1600 * (1 - inP) - 2200 * clamp01(outP);
    // 丁字尺：尺头靠在左图框线外，尺身工作边（上沿）对准当前横向基准
    const head = g.X([M + 10 + slide, y - 130, 44, 260]), blade = g.X([M + 54 + slide, y, 1760, 48]);
    const pT = new Path2D(); pT.roundRect(head[0], head[1], head[2], head[3], 4); pT.roundRect(blade[0], blade[1], blade[2], blade[3], 3);
    ctx.save(); ctx.globalAlpha = 1 - clamp01(outP);
    glassPiece(ctx, S, g, pT, blade[0] + blade[2] / 2, blade[1] + blade[3] / 2, T.glass.magnify, blade[1], blade[1] + blade[3]);
    // 尺身刻度：画在玻璃上，与图纸顶边的刻度同节距
    ctx.strokeStyle = S.pal.ink2; ctx.lineWidth = 1;
    for (let x = 0; x <= 1760; x += 32) { const [tx, ty] = g.X([M + 54 + slide + x, y, 0, 0]); ctx.beginPath(); ctx.moveTo(Math.round(tx) + 0.5, ty + 1); ctx.lineTo(Math.round(tx) + 0.5, ty + 1 + (x % 160 === 0 ? 7 : 3.5)); ctx.stroke(); }
    // 三角板：贴着尺身上沿滑到主窗口的右边，竖边就是那条构造线
    const tx = MOTION.lerp(SW * 0.3, pr[0] + pr[2], ease.inOut((t - rh.board - rh.tools * 0.35) / (rh.tools * 0.6))) + slide * 0.7;
    const p1 = g.X([tx, y, 0, 0]), p2 = g.X([tx, y - 460, 0, 0]), p3 = g.X([tx - 460, y, 0, 0]);
    const tri = new Path2D(); tri.moveTo(p1[0], p1[1]); tri.lineTo(p2[0], p2[1]); tri.lineTo(p3[0], p3[1]); tri.closePath();
    const q1 = g.X([tx - 70, y - 70, 0, 0]), q2 = g.X([tx - 70, y - 280, 0, 0]), q3 = g.X([tx - 280, y - 70, 0, 0]);
    tri.moveTo(q1[0], q1[1]); tri.lineTo(q2[0], q2[1]); tri.lineTo(q3[0], q3[1]); tri.closePath();
    glassPiece(ctx, S, g, tri, (p1[0] + p3[0]) / 2, (p1[1] + p2[1]) / 2, T.glass.magnify, p2[1], p1[1]);
    ctx.restore();
    // 铅笔：线描，笔尖跟随主窗口框的描画位置
    const pD = primaryDrawProgress(S, rh);
    if (pD > 0 && pD < 1) {
      const r = g.X(S.ghost[primaryOf(S)].value);
      const per = 2 * (r[2] + r[3]); let d = per * pD, px, py;
      if (d <= r[2]) { px = r[0] + d; py = r[1]; } else if ((d -= r[2]) <= r[3]) { px = r[0] + r[2]; py = r[1] + d; } else if ((d -= r[3]) <= r[2]) { px = r[0] + r[2] - d; py = r[1] + r[3]; } else { px = r[0]; py = r[1] + r[3] - (d - r[2]); }
      pencil(ctx, S.pal, px, py);
    }
  }

  function pencil(ctx, pal, x, y) {
    const L = 132, W = 10;
    ctx.save(); ctx.translate(x, y); ctx.rotate(-Math.PI / 3);
    ctx.lineWidth = 1.1; ctx.strokeStyle = pal.ink; ctx.fillStyle = pal.paper;
    ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(15, -W / 2); ctx.lineTo(L, -W / 2); ctx.lineTo(L, W / 2); ctx.lineTo(15, W / 2); ctx.closePath(); ctx.fill(); ctx.stroke();
    ctx.beginPath(); ctx.moveTo(15, -W / 2); ctx.lineTo(15, W / 2); ctx.moveTo(L - 16, -W / 2); ctx.lineTo(L - 16, W / 2); ctx.moveTo(20, 0); ctx.lineTo(L - 16, 0); ctx.stroke();
    ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(5, -1.6); ctx.lineTo(5, 1.6); ctx.closePath(); ctx.fillStyle = pal.accentLine; ctx.fill();
    ctx.restore();
  }

  /* 状态字：屏幕左下，等宽，说明现在是预览还是已执行（不只靠线型）。 */
  function status(ctx, S, g) {
    if (S.scrim.x < 0.05 || S.phase === 'desk') return;
    const pal = S.pal, v = g.view;
    const txt = S.phase === 'preview' ? `预览 ${S.scheme + 1}/3 · 窗口尚未移动` : S.phase === 'cancel' ? '已取消 · 窗口从未移动' : '已执行 · 真实窗口已一次就位';
    ctx.save(); ctx.globalAlpha = S.scrim.x;
    ctx.font = PAINT.font(T.type.caption, T.weight.medium, T.font.mono); ctx.fillStyle = S.phase === 'preview' ? pal.ink2 : pal.ink;
    ctx.textBaseline = 'bottom'; const [x, y] = g.X([M + 12, WH - M - 12, 0, 0]); ctx.fillText(txt, x, y);
    ctx.restore();
  }

  function render(ctx, S, g) {
    const v = g.view;
    if (S.scrim.x > 0.002) {
      if (off.width !== ctx.canvas.width || off.height !== ctx.canvas.height) { off.width = ctx.canvas.width; off.height = ctx.canvas.height; }
      const o = off.getContext('2d');
      o.setTransform(v.dpr, 0, 0, v.dpr, 0, 0); o.clearRect(0, 0, v.cw, v.ch);
      o.drawImage(ctx.canvas, 0, 0, ctx.canvas.width, ctx.canvas.height, 0, 0, v.cw, v.ch); // 桌面层（模拟）
      sheet(o, S, g); board(o, S, g); construction(o, S, g); origins(o, S, g); paths(o, S, g); ghosts(o, S, g); status(o, S, g);
      ctx.drawImage(off, 0, 0, off.width, off.height, 0, 0, v.cw, v.ch);
      tools(ctx, S, g);
    }
    if (!g.noHud) DIRC.hud(ctx, S, v);
  }

  window.WM.FINAL_STAGE = { name: '线稿制图台', render, delay };
})();
