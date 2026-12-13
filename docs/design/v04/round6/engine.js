/* 第六轮舞台引擎：所有画面都是时间 t 的纯函数（可拖动时间轴、可逐帧截图、可做连续帧接触表）。
 * 只负责：曲线求值、弹簧解析解、故事数据、模拟桌面、播放控制。两条路线各自实现 timeline() 与 render()。
 * 颜色、字号、曲线、时长全部来自 lib/tokens.js。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, MOTION } = window.WM;
  const SCREEN = { w: 2560, h: 1440, work: 1392 };

  /* 三次贝塞尔缓动：给定控制点返回 f(p)，p∈[0,1]。牛顿迭代 + 二分兜底。 */
  function bezier([x1, y1, x2, y2]) {
    const cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx;
    const cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by;
    const sx = (t) => ((ax * t + bx) * t + cx) * t, sy = (t) => ((ay * t + by) * t + cy) * t, dx = (t) => (3 * ax * t + 2 * bx) * t + cx;
    return (p) => {
      if (p <= 0) return 0; if (p >= 1) return 1;
      let t = p;
      for (let i = 0; i < 6; i++) { const e = sx(t) - p, d = dx(t); if (Math.abs(e) < 1e-5) break; if (Math.abs(d) < 1e-6) break; t -= e / d; }
      if (t < 0 || t > 1 || Math.abs(sx(t) - p) > 1e-3) { let lo = 0, hi = 1; for (let i = 0; i < 24; i++) { t = (lo + hi) / 2; if (sx(t) < p) lo = t; else hi = t; } }
      return sy(t);
    };
  }
  const C = {}; Object.keys(T.curves).forEach((k) => { C[k] = bezier(T.curves[k]); });
  const clamp01 = (x) => Math.max(0, Math.min(1, x));
  const seg = (t, t0, dur, curve) => (dur <= 0 ? (t >= t0 ? 1 : 0) : C[curve || 'conform'](clamp01((t - t0) / dur)));
  const lerp = (a, b, k) => a + (b - a) * k;
  const lerpRect = (a, b, k) => a.map((v, i) => lerp(v, b[i], k));

  /* 欠阻尼弹簧的阶跃响应（解析解，纯函数）：从 0 走到 1，带一点过冲。用于绘图机绘图头的惯性。 */
  function springStep(t, omega, zeta) {
    if (t <= 0) return 0;
    const wd = omega * Math.sqrt(1 - zeta * zeta);
    return 1 - Math.exp(-zeta * omega * t) * (Math.cos(wd * t) + (zeta * omega / wd) * Math.sin(wd * t));
  }

  // ---------- 故事数据（假数据，前后端解耦：结构即未来 IPC 契约里的窗口与方案） ----------
  const WINS = STORY.WINDOWS.filter((w) => ['w1', 'w2', 'w3', 'w4', 'w5'].includes(w.id));
  const SCHEMES = [
    { name: '写作优先', score: 0.92, place: { w1: [0, 0, 1280, 1392], w2: [1280, 0, 640, 696], w3: [1920, 0, 640, 696], w4: [1280, 696, 640, 696], w5: [1920, 696, 640, 696] } },
    // 方案二故意让两个“墨稿”换边：检验同类窗口交换后编号能否一眼对上
    { name: '双稿对照', score: 0.88, place: { w2: [0, 0, 960, 1392], w1: [960, 0, 960, 1392], w3: [1920, 0, 640, 560], w4: [1920, 560, 640, 480], w5: [1920, 1040, 640, 352] } },
    { name: '浏览为主', score: 0.81, place: { w3: [0, 0, 1536, 1392], w1: [1536, 0, 1024, 696], w2: [1536, 696, 512, 696], w4: [2048, 696, 512, 400], w5: [2048, 1096, 512, 296] } },
  ];
  const FIT = { id: 'w4', from: [420, 250, 1500, 1000], to: [420, 250, 1280, 860], note: '120 列刚好装下' };

  /* 关键帧列表 → 某时刻的矩形 */
  function track(keys, t, base) {
    let r = base;
    for (const k of keys) { if (t < k.t0) break; r = lerpRect(k.from, k.to, seg(t, k.t0, k.dur, k.curve)); }
    return r;
  }

  // ---------- 模拟桌面（自绘，非真实桌面） ----------
  function paintDesktop(ctx, X, pal, hc, realRects, scene) {
    const [sx, sy, sw, sh] = X([0, 0, SCREEN.w, SCREEN.h]);
    ctx.save(); ctx.beginPath(); ctx.rect(sx, sy, sw, sh); ctx.clip();
    if (hc) { ctx.fillStyle = pal.canvas; ctx.fillRect(sx, sy, sw, sh); } else { ctx.translate(sx, sy); PAINT.paintWallpaper(ctx, sw, sh, pal, 1); ctx.translate(-sx, -sy); }
    const list = scene === 'single' ? STORY.WINDOWS.filter((w) => ['w1', 'w3', 'w4'].includes(w.id)) : WINS;
    const order = scene === 'single' ? ['w3', 'w1', 'w4'] : ['w4', 'w3', 'w2', 'w5', 'w1'];
    order.forEach((id) => { const w = list.find((x) => x.id === id); if (w) PAINT.paintWindow(ctx, w, X(realRects[id] || w.from), { pal, hc, shadow: 10, scale: sw / SCREEN.w * 2 }); });
    const [tx, ty, tw, th] = X([0, SCREEN.work, SCREEN.w, SCREEN.h - SCREEN.work]);
    ctx.fillStyle = pal.panel; ctx.fillRect(tx, ty, tw, th); ctx.fillStyle = pal.hair; ctx.fillRect(tx, ty, tw, 1);
    ctx.restore();
  }

  /* 多窗口剧本：热键 → 方案一 → 换方案 → 再换 → 确认。lead = 路线在首次构造里窗口出发前的铺垫时长（完整演示里绘图机 / 流线先出场）。 */
  function multiTimeline(rhythm, lead, switchLead) {
    const R = T.r6[rhythm], full = rhythm === 'full';
    const hold = full ? 1.5 : rhythm === 'reduced' ? 1.0 : 1.2;
    const stag = (i) => Math.min(i * R.stagger, R.staggerCap);
    const settle = (t0, l) => t0 + l + R.move + R.staggerCap;
    const hot = full ? 0.5 : 0.3;
    const s1 = settle(hot, lead), sw1 = s1 + hold, sw2 = settle(sw1, switchLead) + hold, ok = settle(sw2, switchLead) + hold;
    const ev = { hot, sw1, sw2, ok };
    const keys = {};
    WINS.forEach((w, i) => {
      keys[w.id] = [
        { t0: hot + lead + stag(i), dur: R.move, from: w.from, to: SCHEMES[0].place[w.id], curve: 'flyIn' },
        { t0: sw1 + switchLead + stag(i), dur: R.move, from: SCHEMES[0].place[w.id], to: SCHEMES[1].place[w.id], curve: 'flyIn' },
        { t0: sw2 + switchLead + stag(i), dur: R.move, from: SCHEMES[1].place[w.id], to: SCHEMES[2].place[w.id], curve: 'flyIn' },
      ];
    });
    const schemeAt = (t) => (t >= sw2 ? 2 : t >= sw1 ? 1 : 0);
    return { R, ev, keys, schemeAt, stag, full };
  }

  /* 单窗口剧本：开始 → （路线铺垫）→ 尺寸变化 → 收尾。真实窗口在开始时一次到位，舞台只画追上去的幻影。 */
  function singleTimeline(rhythm, lead, slide) {
    const R = T.r6[rhythm], full = rhythm === 'full';
    const t0 = full ? 0.5 : 0.3;
    const move = slide !== undefined ? slide : R.move;
    return { R, t0, full, resizeAt: t0 + lead, move, key: { t0: t0 + lead, dur: move, from: FIT.from, to: FIT.to, curve: full ? 'conform' : 'flyIn' } };
  }

  window.WM.R6 = { SCREEN, bezier, C, seg, clamp01, lerp, lerpRect, springStep, WINS, SCHEMES, FIT, track, paintDesktop, multiTimeline, singleTimeline };
})();
