/* 路线 B「流场」：等高线 / 风洞流线质感。
 * 每条“边”是一条流线：从屏幕左（横线）或上（竖线）飞入 → 汇聚贴合到窗口边 → 停留（四条线此刻就是窗口轮廓）→ 顺流从右 / 下飞出。
 * 重要程度用等高线表达：主窗口内部三圈内缩等高线（像地图上的山头），其他窗口一圈。
 * 内容策略：场色压暗桌面，窗口抽象为“地块”（应用图标 + 编号 + 一两条内容类型示意线），不截图；确认后线飞出、场色散去，露出已就位的真实窗口。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, ICONS, DIRC } = window.WM;
  const R6 = window.WM.R6;
  const { seg, clamp01, lerp, SCHEMES, WINS, FIT, SCREEN } = R6;
  const TRAIL = 900, TURN = 420, OFF = 200;   // 第 2 轮：汇聚过渡加长，飞入时的收拢看得出来   // 尾迹长度、汇聚过渡长度、出屏余量（物理像素）

  /* 方案的所有内部边，按共线合并：横边 {y, a, b}，竖边 {x, a, b}（不含屏幕四边） */
  function edges(place) {
    const H = [], V = [];
    const add = (arr, k, a, b) => { const e = arr.find((q) => q.k === k && !(b < q.a - 1 || a > q.b + 1)); if (e) { e.a = Math.min(e.a, a); e.b = Math.max(e.b, b); } else arr.push({ k, a, b }); };
    Object.values(place).forEach(([x, y, w, h]) => {
      [y, y + h].forEach((yy) => { if (yy > 1 && yy < SCREEN.work - 1) add(H, yy, x, x + w); });
      [x, x + w].forEach((xx) => { if (xx > 1 && xx < SCREEN.w - 1) add(V, xx, y, y + h); });
    });
    return { H: H.sort((p, q) => p.k - q.k), V: V.sort((p, q) => p.k - q.k) };
  }
  const smooth = (u) => { u = clamp01(u); return u * u * (3 - 2 * u); };
  /* 流线横向位置 → 偏离量：入口处散开 spreadIn，汇聚到边上为 0，过了边再散开 spreadOut */
  function offsetAt(s, e, spreadIn, spreadOut) {
    if (s < e.a) return spreadIn * (1 - smooth((s - (e.a - TURN)) / TURN));
    if (s > e.b) return spreadOut * smooth((s - e.b) / TURN);
    return 0;
  }
  /* 第 2 轮：流线像风洞里的烟线，头部收紧、尾部散开；fan = 散开程度（飞行中 1，贴合后 0，离开时再散开） */
  function drawStreamer(ctx, g, e, horiz, tail, head, fanPx, style) {
    if (head <= tail) return;
    ctx.save(); ctx.strokeStyle = style.color; ctx.lineWidth = style.width; ctx.lineCap = 'round';
    if (style.dash) { ctx.setLineDash(style.dash); ctx.lineDashOffset = style.dashOffset || 0; }
    ctx.beginPath();
    for (let s = tail, first = true; s <= head + 0.01; s += 10) {
      const ss = Math.min(s, head), back = smooth((head - ss) / TRAIL), o = fanPx * back;
      const P = horiz ? g.X([ss, e.k + o, 0, 0]) : g.X([e.k + o, ss, 0, 0]);
      if (first) { ctx.moveTo(P[0], P[1]); first = false; } else ctx.lineTo(P[0], P[1]);
    }
    ctx.stroke(); ctx.restore();
  }
  function drawFlow(ctx, g, e, horiz, tail, head, spreadIn, spreadOut, style) {
    if (head <= tail) return;
    ctx.save(); ctx.strokeStyle = style.color; ctx.lineWidth = style.width; ctx.lineCap = 'round';
    if (style.dash) { ctx.setLineDash(style.dash); ctx.lineDashOffset = style.dashOffset || 0; }
    ctx.beginPath();
    const step = 10;
    for (let s = tail, first = true; s <= head + 0.01; s += step) {
      const ss = Math.min(s, head), o = offsetAt(ss, e, spreadIn, spreadOut);
      const P = horiz ? g.X([ss, e.k + o, 0, 0]) : g.X([e.k + o, ss, 0, 0]);
      if (first) { ctx.moveTo(P[0], P[1]); first = false; } else ctx.lineTo(P[0], P[1]);
    }
    ctx.stroke(); ctx.restore();
  }
  /* 一条流线在时刻 t 的可见区间 [tail, head]（沿主方向的坐标）。life = {in, conform, out} 三个起点 */
  function span(t, e, life, R, total) {
    const enterK = seg(t, life.in, R.enter || 0.0001, 'flyIn');
    const confK = seg(t, life.in + (R.enter || 0), R.conform || 0.0001, 'conform');
    let head = lerp(-OFF, e.b, enterK), tail = Math.max(-OFF, head - TRAIL);
    tail = lerp(tail, e.a, confK);
    if (life.out !== null && t >= life.out) {
      const k1 = seg(t, life.out, R.exit || 0.0001, 'flyOut'), k2 = seg(t, life.out + (R.exit || 0) * 0.25, R.exit || 0.0001, 'flyOut');
      head = lerp(e.b, total + OFF, k1); tail = lerp(e.a, total + OFF, k2);
    }
    return R.enter === 0 ? (life.out !== null && t >= life.out ? [0, 0] : [e.a, e.b]) : [tail, head];
  }
  const spreadOf = (i, sign) => sign * (60 + (i % 4) * 46);

  function plan(scene, rhythm) {
    const R = T.r6[rhythm], full = rhythm === 'full';
    if (scene === 'single') {
      const tl = R6.singleTimeline(rhythm, full ? R.enter * 0.6 : 0, full ? R.move : R.move);
      tl.exitAt = tl.resizeAt + tl.move + (full ? 0.6 : 0.04);
      tl.end = tl.exitAt + (R.exit || 0) + 0.5;
      return tl;
    }
    const tl = R6.multiTimeline(rhythm, full ? R.enter * 0.6 : 0, full ? R.enter * 0.4 : 0);
    tl.exitAt = tl.ev.ok + (full ? 0.15 : 0.02);
    tl.end = tl.exitAt + (R.exit || 0) + 0.6;
    return tl;
  }

  function field(ctx, g, a) {
    if (a <= 0.002) return;
    const [sx, sy, sw, sh] = g.X([0, 0, SCREEN.w, SCREEN.h]);
    ctx.save(); ctx.globalAlpha = a; ctx.fillStyle = g.pal.sheet; ctx.fillRect(sx, sy, sw, sh); ctx.restore();
  }
  /* 等高线：窗口内缩的圆角环，沿周长“流入”画出；primary 三圈，其余一圈 */
  function contours(ctx, g, r, n, p, a) {
    if (p <= 0 || a <= 0.01) return;
    const pal = g.pal;
    ctx.save(); ctx.globalAlpha *= a; ctx.strokeStyle = n > 1 ? pal.flowB : pal.contour; ctx.lineWidth = 1;
    for (let i = 0; i < n; i++) {
      const d = 18 + i * 16, rr = g.X([r[0] + d, r[1] + d + 30, r[2] - 2 * d, r[3] - 2 * d - 30]);
      if (rr[2] < 10 || rr[3] < 10) continue;
      DIRC.strokeRect(ctx, rr, clamp01(p * 1.2 - i * 0.1));
    }
    ctx.restore();
  }
  function chip(ctx, g, w, r, primary, a) {
    const [x, y, ww, hh] = g.X(r), pal = g.pal, app = STORY.APPS[w.app];
    ctx.save(); ctx.globalAlpha *= a;
    DIRC.balloon(ctx, x + 14, y + 14, w.no, pal, primary, 9);
    ICONS.drawApp(ctx, w.app, x + 28, y + 7, 14, T, g.hc);
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold); ctx.fillStyle = pal.ink; ctx.textBaseline = 'middle';
    const name = app.name + (w.dup ? ' · ' + w.title : '');
    ctx.fillText(PAINT.fitText(ctx, name, Math.max(10, ww - 70)), x + 48, y + 14.5);
    if (app.privacy) { // 隐私窗：斜向流线剖面，从第一帧就没有内容
      ctx.beginPath(); ctx.rect(x + 2, y + 30, ww - 4, hh - 32); ctx.clip();
      ctx.strokeStyle = pal.flowC; ctx.lineWidth = 1; ctx.beginPath();
      for (let d = -hh; d < ww; d += 8) { ctx.moveTo(x + d, y + hh); ctx.lineTo(x + d + hh, y); } ctx.stroke();
    } else if (hh > 70 && ww > 90) { // 内容类型示意：两条短线（文档 / 终端）或一条折线（图表）
      ctx.strokeStyle = pal.flowC; ctx.lineWidth = 2; ctx.lineCap = 'round'; ctx.beginPath();
      if (app.kind === 'browser') { const n = 6; for (let i = 0; i <= n; i++) { const px = x + 16 + (ww - 32) * i / n, py = y + hh - 22 - (w.chart[i * 2] / 90) * Math.min(80, hh - 60); i ? ctx.lineTo(px, py) : ctx.moveTo(px, py); } }
      else { ctx.moveTo(x + 16, y + 44); ctx.lineTo(x + 16 + (ww - 32) * 0.6, y + 44); ctx.moveTo(x + 16, y + 56); ctx.lineTo(x + 16 + (ww - 32) * 0.4, y + 56); }
      ctx.stroke();
    }
    ctx.restore();
  }

  /* 背景等高线：整屏横向细线，在窗口横边附近被“吸”过去，形成疏密（像地形图的陡坡）。随场一起从左流入、向右流出。 */
  function isolines(ctx, g, place, a, headK, tailK) {
    if (a <= 0.01 || g.hc) return; // 高对比：装饰性的背景等高线全部去掉，只留结构线
    const ys = []; Object.values(place).forEach(([, y, , h]) => { ys.push(y, y + h); });
    ctx.save(); ctx.globalAlpha = a; ctx.strokeStyle = g.pal.flowC; ctx.lineWidth = 0.8;
    const x0 = lerp(-OFF, SCREEN.w + OFF, tailK), x1 = lerp(-OFF, SCREEN.w + OFF, headK);
    for (let y0 = 24; y0 < SCREEN.work; y0 += 44) {
      let pull = 0; ys.forEach((ye) => { const d = ye - y0; if (Math.abs(d) < 90) pull += d * 0.55 * (1 - Math.abs(d) / 90); });
      ctx.beginPath(); let first = true;
      for (let x = Math.max(-OFF, x0); x <= Math.min(SCREEN.w + OFF, x1); x += 24) {
        const wob = Math.sin(x / 260 + y0 / 90) * 6;
        const P = g.X([x, y0 + pull + wob, 0, 0]);
        if (first) { ctx.moveTo(P[0], P[1]); first = false; } else ctx.lineTo(P[0], P[1]);
      }
      ctx.stroke();
    }
    ctx.restore();
  }

  function renderMulti(ctx, g, t, tl) {
    const R = tl.R, pal = g.pal, ev = tl.ev;
    if (t < ev.hot) return;
    const exitK = seg(t, tl.exitAt, R.exit || 0.0001, 'flyOut');
    field(ctx, g, (R.enter === 0 ? 1 : seg(t, ev.hot, Math.max(0.06, (R.enter || 0) * 0.5), 'lift')) * (1 - exitK) * 0.94);
    const si = tl.schemeAt(t);
    const changes = [ev.hot, ev.sw1, ev.sw2];
    const enterW = R.enter === 0 ? 0.0001 : R.enter * 1.4;
    isolines(ctx, g, SCHEMES[si].place, 0.9 * (1 - exitK), R.enter === 0 ? 1 : seg(t, ev.hot, enterW, 'flyIn'), R.enter === 0 ? (t >= tl.exitAt ? 1 : 0) : seg(t, tl.exitAt, R.exit || 0.0001, 'flyOut'));
    // 当前方案与上一方案的流线（上一方案顺流飞出，本方案从左 / 上飞入）
    [si - 1, si].forEach((k) => {
      if (k < 0) return;
      const E = edges(SCHEMES[k].place), tIn = changes[k], out = k < si ? changes[si] : tl.exitAt;
      const prim = SCHEMES[k].place[Object.keys(SCHEMES[k].place)[0]];
      [['H', true], ['V', false]].forEach(([key, horiz]) => E[key].forEach((e, i) => {
        const life = { in: tIn + Math.min(i * R.stagger, R.staggerCap) + (horiz ? 0 : (R.stagger || 0)), out: out + Math.min(i * R.stagger, R.staggerCap) * 0.5 };
        const total = horiz ? SCREEN.w : SCREEN.work;
        const [tail, head] = span(t, e, life, R, total);
        const touchesPrimary = horiz ? (e.k === prim[1] || e.k === prim[1] + prim[3]) : (e.k === prim[0] || e.k === prim[0] + prim[2]);
        const flowing = (t > life.in && t < life.in + (R.enter || 0) + (R.conform || 0)) || t > life.out;
        const a = R.enter === 0 ? clamp01((t - life.in) / (R.fade || 0.06)) * (t >= life.out ? 0 : 1) : 1;
        if (a <= 0) return;
        ctx.save(); ctx.globalAlpha = a;
        // 一条边 = 三根流线组成的束：飞入时彼此分开，贴合时汇成一条（汇聚 = 定位）
        // 散开程度：飞入时 1 → 贴合完成 0 → 离开时随加速再散开
        const confK = seg(t, life.in + (R.enter || 0), R.conform || 0.0001, 'conform');
        const outK = t >= life.out ? seg(t, life.out, R.exit || 0.0001, 'flyOut') : 0;
        const fan = R.enter === 0 ? 0 : Math.max(1 - confK, outK);
        [-2, -1, 0, 1, 2].forEach((b) => {
          drawStreamer(ctx, g, e, horiz, tail, head, b * 34 * fan, {
            color: b === 0 ? (touchesPrimary ? pal.accentLine : pal.flowA) : (Math.abs(b) === 1 ? pal.flowB : pal.flowC),
            width: b === 0 ? (touchesPrimary ? 1.6 : 1.2) : 0.9,
            dash: flowing && R.enter > 0 && b === 0 ? [18, 6] : null, dashOffset: -t * 260 });
        });
        ctx.restore();
      }));
    });
    // 窗口“地块”：从原位走到新位；主窗口内部三圈等高线
    WINS.forEach((w) => {
      const r = R6.track(tl.keys[w.id], t, w.from), primary = w.id === Object.keys(SCHEMES[si].place)[0];
      const settled = !tl.keys[w.id].some((k) => t > k.t0 && t < k.t0 + k.dur);
      const [x, y, ww, hh] = g.X(r);
      ctx.save(); ctx.globalAlpha = 1 - exitK;
      if (!settled) { ctx.strokeStyle = pal.flowC; ctx.lineWidth = 1; ctx.strokeRect(x + 3, y + 3, ww - 6, hh - 6); }
      // 同应用两窗在移动中拉出一束收拢的尾流，交换位置时一眼对上编号
      if (w.dup && !settled && tl.full) {
        const k = tl.keys[w.id].find((q) => t > q.t0 && t < q.t0 + q.dur);
        if (k) { const A = g.X([k.from[0] + k.from[2] / 2, k.from[1] + k.from[3] / 2, 0, 0]), B = g.X([r[0] + r[2] / 2, r[1] + r[3] / 2, 0, 0]);
          ctx.strokeStyle = primary ? pal.accentLine : pal.flowB; ctx.lineWidth = 1; ctx.setLineDash([12, 6]); ctx.lineDashOffset = -t * 300;
          [-8, 0, 8].forEach((o) => { ctx.beginPath(); ctx.moveTo(A[0], A[1] + o); ctx.quadraticCurveTo((A[0] + B[0]) / 2, (A[1] + B[1]) / 2 + o * 0.5, B[0], B[1]); ctx.stroke(); }); ctx.setLineDash([]); }
      }
      chip(ctx, g, w, r, primary, 1);
      if (settled) contours(ctx, g, r, primary ? 3 : 1, seg(t, changes[si] + (R.enter || 0), Math.max(0.06, R.conform || 0), 'conform'), 1);
      ctx.restore();
    });
    // 状态字（左下）：预览 / 已执行
    ctx.save(); ctx.globalAlpha = 1 - exitK; ctx.font = PAINT.font(T.type.caption, T.weight.medium, T.font.mono); ctx.fillStyle = pal.ink2; ctx.textBaseline = 'bottom';
    const [lx, ly] = g.X([60, SCREEN.work - 40, 0, 0]);
    ctx.fillText(t < ev.ok ? `预览 ${si + 1}/3 · ${SCHEMES[si].name} · 窗口尚未移动` : '已执行 · 线顺流离开', lx, ly); ctx.restore();
  }

  function renderSingle(ctx, g, t, tl) {
    const R = tl.R, pal = g.pal;
    if (t < tl.t0) return;
    const r = R6.track([tl.key], t, FIT.from), to = FIT.to;
    // 两条流线：新的下边（横，从左飞入）与新的右边（竖，从上飞入），贴合后顺流飞出
    const eH = { k: to[1] + to[3], a: to[0], b: to[0] + to[2] }, eV = { k: to[0] + to[2], a: to[1], b: to[1] + to[3] };
    [[eH, true, SCREEN.w], [eV, false, SCREEN.work]].forEach(([e, horiz, total], i) => {
      const life = { in: tl.t0 + i * (R.stagger || 0) * 2, out: tl.exitAt + i * (R.stagger || 0) };
      const [tail, head] = span(t, e, life, R, total);
      const a = R.enter === 0 ? clamp01((t - tl.t0) / (R.fade || 0.06)) * (t >= tl.exitAt ? 0 : 1) : 1;
      ctx.save(); ctx.globalAlpha = a;
      const confK = seg(t, life.in + (R.enter || 0), R.conform || 0.0001, 'conform'), outK = t >= life.out ? seg(t, life.out, R.exit || 0.0001, 'flyOut') : 0;
      const fan = R.enter === 0 ? 0 : Math.max(1 - confK, outK);
      [-2, -1, 0, 1, 2].forEach((b) => drawStreamer(ctx, g, e, horiz, tail, head, b * 30 * fan, { color: b === 0 ? pal.accentLine : (Math.abs(b) === 1 ? pal.flowB : pal.flowC), width: b === 0 ? 1.6 : 0.9 }));
      ctx.restore();
    });
    const exitK = seg(t, tl.exitAt, R.exit || 0.0001, 'flyOut');
    const [x, y, w, h] = g.X(r);
    ctx.save(); ctx.globalAlpha = 1 - exitK; ctx.strokeStyle = pal.flowB; ctx.lineWidth = 1; ctx.strokeRect(x, y, w, h);
    contours(ctx, g, to, 2, seg(t, tl.resizeAt + tl.move * 0.5, Math.max(0.06, R.conform || 0), 'conform'), 1);
    const wn = STORY.WINDOWS.find((q) => q.id === FIT.id); chip(ctx, g, wn, [r[0], r[1], r[2], r[3]], true, 1);
    ctx.font = PAINT.font(T.type.caption, T.weight.semibold, T.font.mono); ctx.fillStyle = pal.accentLine; ctx.textBaseline = 'top';
    ctx.fillText(`${Math.round(r[2])} × ${Math.round(r[3])}`, x + w + 10, y + h + 8);
    ctx.font = PAINT.font(T.type.caption, T.weight.regular); ctx.fillStyle = pal.ink2; ctx.fillText(FIT.note, x + w + 10, y + h + 26);
    ctx.restore();
  }

  window.WM.ROUTE_B_PARTS = { edges, span, drawStreamer, smooth };
  window.WM.ROUTE_B = {
    name: 'B 流场',
    plan,
    realRect(scene, tl, t, id) {
      if (scene === 'single') return id === FIT.id ? (t >= tl.t0 ? FIT.to : FIT.from) : null;
      if (t >= tl.ev.ok) return SCHEMES[tl.schemeAt(t)].place[id];
      return null;
    },
    render(ctx, g, t, scene, tl) { if (scene === 'single') renderSingle(ctx, g, t, tl); else renderMulti(ctx, g, t, tl); },
    phase(scene, tl, t) {
      if (scene === 'single') return t < tl.t0 ? '桌面' : t < tl.resizeAt + tl.move ? '流线飞入 · 贴合新边' : t < tl.exitAt ? '停留' : t < tl.end - 0.5 ? '顺流飞出' : '结束（无残影）';
      const e = tl.ev;
      return t < e.hot ? '桌面' : t < e.sw1 ? '方案一 · 流线贴合' : t < e.sw2 ? '方案二 · 旧线顺流离开、新线飞入（两份墨稿换边）' : t < e.ok ? '方案三' : t < tl.end - 0.6 ? '确认 · 线顺流离开' : '结束（无残影）';
    },
  };
})();
