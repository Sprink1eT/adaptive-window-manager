/* 路线 C「描图纸 + 平行尺流线」（融合，我推荐）：
 *   材料与语义取 A：描图纸（真实窗口在纸下照常可见）、图签、打底 → 加深、隐私剖面线；
 *   动作取 B：每条边是一束从左 / 上飞入、头紧尾散、贴合后汇成一线的烟线，确认后顺流离开；
 *   为什么能融合：绘图机的横尺只做竖向平移、竖尺只做横向平移，划出来的正是“横线飞、竖线飞”。
 *   完整演示里真机出场（绘图头走到主窗口角上），日用只留它划过的线。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY } = window.WM;
  const R6 = window.WM.R6, A = window.WM.ROUTE_A_PARTS, B = window.WM.ROUTE_B_PARTS;
  const { seg, clamp01, lerp, springStep, SCHEMES, WINS, FIT, SCREEN } = R6;

  function plan(scene, rhythm) {
    const R = T.r6[rhythm], full = rhythm === 'full';
    if (scene === 'single') {
      const tl = R6.singleTimeline(rhythm, full ? R.paperIn + 0.4 : 0, R.move);
      tl.inkAt = tl.resizeAt + tl.move + (full ? 0.4 : 0.03); tl.exitAt = tl.inkAt + R.ink + (full ? 0.4 : 0.02); tl.end = tl.exitAt + (R.exit || 0) + 0.5;
      return tl;
    }
    const tl = R6.multiTimeline(rhythm, full ? R.paperIn + R.enter * 0.6 : 0, full ? R.enter * 0.4 : 0);
    tl.inkAt = tl.ev.ok; tl.exitAt = tl.ev.ok + R.ink + (full ? 0.3 : 0.02); tl.end = tl.exitAt + (R.exit || 0) + 0.5;
    return tl;
  }

  /* 一条边的烟线：颜色走铅笔（打底），加深时变墨线 */
  function edgeStreamers(ctx, g, e, horiz, i, life, R, t, primaryEdge, inkK) {
    const total = horiz ? SCREEN.w : SCREEN.work;
    const [tail, head] = B.span(t, e, life, R, total);
    const confK = seg(t, life.in + (R.enter || 0), R.conform || 0.0001, 'conform');
    const outK = life.out !== null && t >= life.out ? seg(t, life.out, R.exit || 0.0001, 'flyOut') : 0;
    const fan = R.enter === 0 ? 0 : Math.max(1 - confK, outK);
    const pal = g.pal, a = R.enter === 0 ? clamp01((t - life.in) / (R.fade || 0.06)) * (t >= life.out ? 0 : 1) : 1;
    if (a <= 0) return;
    ctx.save(); ctx.globalAlpha *= a;
    [-2, -1, 0, 1, 2].forEach((b) => {
      const core = b === 0;
      const color = core ? (primaryEdge ? pal.accentLine : (inkK > 0 ? pal.ink : pal.graphite)) : (Math.abs(b) === 1 ? pal.graphiteSoft : pal.contour);
      B.drawStreamer(ctx, g, e, horiz, tail, head, b * 30 * fan, { color, width: core ? lerp(1.2, 2, inkK) : 0.8 });
    });
    ctx.restore();
  }

  function renderMulti(ctx, g, t, tl) {
    const R = tl.R, ev = tl.ev, full = tl.full;
    if (t < ev.hot) return;
    const lift = seg(t, tl.exitAt, R.exit || 0.0001, 'lift');
    A.paper(ctx, g, (R.paperIn ? seg(t, ev.hot, R.paperIn, 'lift') : 1) * (1 - lift), lift);
    const si = tl.schemeAt(t), changes = [ev.hot, ev.sw1, ev.sw2];
    const inkK = t >= tl.inkAt ? seg(t, tl.inkAt, R.ink || 0.0001, 'ink') : 0;
    ctx.save(); ctx.globalAlpha = 1 - lift;
    [si - 1, si].forEach((k) => {
      if (k < 0) return;
      const E = B.edges(SCHEMES[k].place), out = k < si ? changes[si] : tl.exitAt;
      const pr = SCHEMES[k].place[Object.keys(SCHEMES[k].place)[0]];
      const tIn = changes[k] + (full && k === 0 ? R.paperIn : 0);
      [['H', true], ['V', false]].forEach(([key, horiz]) => E[key].forEach((e, i) => {
        const life = { in: tIn + Math.min(i * R.stagger, R.staggerCap) + (horiz ? 0 : (R.stagger || 0)), out: out + Math.min(i * R.stagger, R.staggerCap) * 0.5 };
        const primaryEdge = horiz ? (e.k === pr[1] || e.k === pr[1] + pr[3]) : (e.k === pr[0] || e.k === pr[0] + pr[2]);
        edgeStreamers(ctx, g, e, horiz, i, life, R, t, primaryEdge, k === si ? inkK : 0);
      }));
    });
    // 窗口身份：编号 + 图标 + 名称；在途时一条淡点线框跟随（真实窗口仍在纸下原位）
    WINS.forEach((w) => {
      const r = R6.track(tl.keys[w.id], t, w.from), primary = w.id === Object.keys(SCHEMES[si].place)[0];
      const moving = tl.keys[w.id].some((q) => t > q.t0 && t < q.t0 + q.dur);
      if (moving) { const [x, y, ww, hh] = g.X(r); ctx.save(); ctx.setLineDash([2, 4]); ctx.strokeStyle = g.pal.graphiteSoft; ctx.lineWidth = 1; ctx.strokeRect(x + 4, y + 4, ww - 8, hh - 8); ctx.restore(); }
      if (STORY.APPS[w.app].privacy) A.hatch(ctx, g, r, moving ? 0.5 : 0.9);
      A.tag(ctx, g, w, [r[0] + 6, r[1] + 6, r[2], r[3]], 1, primary);
    });
    A.titleBlock(ctx, g, seg(t, ev.hot + (R.paperIn || 0), 0.2, 'ink'), si, inkK > 0 ? 'ink' : 'pencil');
    ctx.restore();
    // 完整演示：真机走到方案一主窗口的左上角，尺边就是那两条边；第一次换方案前退场
    if (full) {
      const pr = SCHEMES[0].place[Object.keys(SCHEMES[0].place)[0]];
      const k = springStep(t - ev.hot - R.paperIn, T.arm.omega, T.arm.zeta);
      const back = springStep(t - (ev.sw1 - 0.8), T.arm.omega, T.arm.zeta);
      const H = t < ev.sw1 - 0.8 ? [lerp(A.PARK[0], pr[0], k), lerp(A.PARK[1], pr[1], k)] : [lerp(pr[0], A.PARK[0], back), lerp(pr[1], A.PARK[1], back)];
      A.machine(ctx, g, H, 0, seg(t, ev.hot, 0.4, 'lift') * (1 - seg(t, ev.sw1 - 0.4, 0.4, 'lift')), Math.min(pr[2], 760), Math.min(pr[3], 620));
    }
  }

  function renderSingle(ctx, g, t, tl) {
    const R = tl.R, pal = g.pal, full = tl.full;
    if (t < tl.t0) return;
    const lift = seg(t, tl.exitAt, R.exit || 0.0001, 'lift');
    A.paper(ctx, g, (full ? seg(t, tl.t0, R.paperIn, 'lift') : (R.paperIn ? seg(t, tl.t0, R.paperIn, 'lift') * 0.55 : 0.55)) * (1 - lift), lift);
    const to = FIT.to, inkK = t >= tl.inkAt ? seg(t, tl.inkAt, R.ink || 0.0001, 'ink') : 0;
    ctx.save(); ctx.globalAlpha = 1 - lift;
    const eH = { k: to[1] + to[3], a: to[0], b: to[0] + to[2] }, eV = { k: to[0] + to[2], a: to[1], b: to[1] + to[3] };
    const tIn = tl.t0 + (full ? R.paperIn : 0);
    edgeStreamers(ctx, g, eH, true, 0, { in: tIn, out: tl.exitAt }, R, t, true, inkK);
    edgeStreamers(ctx, g, eV, false, 1, { in: tIn + (R.stagger || 0) * 2, out: tl.exitAt }, R, t, true, inkK);
    const r = R6.track([tl.key], t, FIT.from), [x, y, w, h] = g.X(r);
    ctx.save(); ctx.setLineDash([2, 4]); ctx.strokeStyle = pal.graphiteSoft; ctx.strokeRect(...g.X(FIT.from)); ctx.restore();
    ctx.strokeStyle = inkK > 0 ? pal.ink : pal.graphite; ctx.lineWidth = lerp(1, 2, inkK); ctx.strokeRect(x, y, w, h);
    const dimA = seg(t, tl.resizeAt + tl.move * 0.6, 0.15, 'ink');
    if (dimA > 0) { ctx.save(); ctx.globalAlpha *= dimA; A.dimension(ctx, g, [x, y + h], [x + w, y + h], `${Math.round(r[2])}`, pal.ink2, -30); A.dimension(ctx, g, [x + w, y], [x + w, y + h], `${Math.round(r[3])}`, pal.ink2, -30); ctx.restore(); }
    const wn = STORY.WINDOWS.find((q) => q.id === FIT.id); A.tag(ctx, g, wn, [r[0] + 6, r[1] + 6, r[2], r[3]], 1, true);
    ctx.restore();
    if (full) {
      const corner = [r[0] + r[2], r[1] + r[3]], start = [FIT.from[0] + FIT.from[2], FIT.from[1] + FIT.from[3]];
      const tm = t - tl.t0;
      let H = [lerp(A.PARK[0], start[0], springStep(tm - 0.2, T.arm.omega, T.arm.zeta)), lerp(A.PARK[1], start[1], springStep(tm - 0.2, T.arm.omega, T.arm.zeta))];
      if (t >= tl.resizeAt) H = corner;
      if (t >= tl.exitAt) { const b = springStep(t - tl.exitAt, T.arm.omega, T.arm.zeta); H = [lerp(corner[0], A.PARK[0], b), lerp(corner[1], A.PARK[1], b)]; }
      A.machine(ctx, g, H, Math.PI * seg(tm, 0, 0.5, 'conform'), seg(t, tl.t0, 0.3, 'lift') * (1 - lift), t >= tl.resizeAt ? r[2] : 0, t >= tl.resizeAt ? r[3] : 0);
    }
  }

  window.WM.ROUTE_C = {
    name: 'C 融合',
    plan,
    realRect: (scene, tl, t, id) => window.WM.ROUTE_A.realRect(scene, tl, t, id),
    render(ctx, g, t, scene, tl) { if (scene === 'single') renderSingle(ctx, g, t, tl); else renderMulti(ctx, g, t, tl); },
    phase(scene, tl, t) {
      if (scene === 'single') return t < tl.t0 ? '桌面' : t < tl.resizeAt + tl.move ? '描图纸 · 两束线飞入新边' : t < tl.exitAt ? '加深' : t < tl.end - 0.5 ? '抬纸 · 线顺流离开' : '结束（无残影）';
      const e = tl.ev;
      return t < e.hot ? '桌面' : t < e.sw1 ? '方案一 · 线飞入、汇成打底线' : t < e.sw2 ? '方案二 · 旧线顺流离开（两份墨稿换边）' : t < e.ok ? '方案三' : t < tl.exitAt ? '确认 · 加深' : t < tl.end - 0.5 ? '抬纸 · 线顺流离开' : '结束（无残影）';
    },
  };
})();
