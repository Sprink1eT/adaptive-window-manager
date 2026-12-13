/* 第六轮播放器：路线 × 场景 × 节奏 × 主题；时间轴可拖、可慢放；地址参数可冻结到某一时刻（截连续帧接触表用）。
 * #route=a|b|c  #scene=single|multi  #rhythm=daily|reduced|full  #theme=light|dark|hc  #t=秒  #slow=1 */
(function () {
  'use strict';
  const { MOTION, R6 } = window.WM;
  const q = MOTION.hashParams();
  const $ = (s) => document.querySelector(s);
  const ROUTES = { a: window.WM.ROUTE_A, b: window.WM.ROUTE_B, c: window.WM.ROUTE_C };
  const state = { route: q.route || 'a', scene: q.scene || 'multi', rhythm: q.rhythm || 'daily', theme: q.theme || 'light', t: Number(q.t || 0), playing: q.t === undefined, speed: q.slow ? 0.25 : 1 };
  if (!ROUTES.c) { const b = document.querySelector('#cRoute [data-v="c"]'); if (b) b.remove(); if (state.route === 'c') state.route = 'a'; }
  let pal, tl, route;

  const canvas = $('#stage'), ctx = canvas.getContext('2d');
  let view = { s: 1, ox: 0, oy: 0, cw: 0, ch: 0, dpr: 1 };
  function layout() {
    document.documentElement.style.setProperty('--bar-h', $('#bar').offsetHeight + 'px');
    const dpr = window.devicePixelRatio || 1, cw = canvas.clientWidth, ch = canvas.clientHeight;
    canvas.width = Math.round(cw * dpr); canvas.height = Math.round(ch * dpr);
    const s = Math.min(cw / R6.SCREEN.w, ch / R6.SCREEN.h);
    view = { s, ox: (cw - R6.SCREEN.w * s) / 2, oy: (ch - R6.SCREEN.h * s) / 2, cw, ch, dpr };
  }
  const X = (r) => [view.ox + r[0] * view.s, view.oy + r[1] * view.s, r[2] * view.s, r[3] * view.s];

  function rebuild() {
    pal = window.WM.applyTokens(state.theme);
    route = ROUTES[state.route];
    tl = route.plan(state.scene, state.rhythm);
    $('#scrub').max = String(Math.round(tl.end * 1000));
    document.querySelectorAll('.cs').forEach((g) => {
      const key = { cRoute: 'route', cScene: 'scene', cRhythm: 'rhythm', cTheme: 'theme' }[g.id];
      g.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(state[key] === b.dataset.v)));
    });
    $('#bSlow').classList.toggle('on', state.speed < 1);
  }

  function frame() {
    ctx.setTransform(view.dpr, 0, 0, view.dpr, 0, 0);
    ctx.fillStyle = pal.canvas; ctx.fillRect(0, 0, view.cw, view.ch);
    const ids = state.scene === 'single' ? ['w1', 'w3', 'w4'] : R6.WINS.map((w) => w.id);
    const real = {};
    ids.forEach((id) => { const r = route.realRect(state.scene, tl, state.t, id); if (r) real[id] = r; else if (state.scene === 'single' && id === R6.FIT.id) real[id] = R6.FIT.from; });
    R6.paintDesktop(ctx, X, pal, state.theme === 'hc', real, state.scene);
    const [sx, sy, sw, sh] = X([0, 0, R6.SCREEN.w, R6.SCREEN.h]);
    ctx.save(); ctx.beginPath(); ctx.rect(sx, sy, sw, sh); ctx.clip();
    route.render(ctx, { X, view, pal, hc: state.theme === 'hc' }, state.t, state.scene, tl);
    ctx.restore();
    $('#tLabel').textContent = `${state.t.toFixed(2)} / ${tl.end.toFixed(2)} s`;
    $('#phase').textContent = route.phase(state.scene, tl, state.t);
    $('#scrub').value = String(Math.round(state.t * 1000));
  }

  let last = performance.now(), raf = 0;
  function loop(now) {
    const dt = Math.min(0.05, (now - last) / 1000); last = now;
    if (state.playing) { state.t += dt * state.speed; if (state.t >= tl.end) { state.t = tl.end; state.playing = false; $('#bPlay').textContent = '▶ 播放'; } }
    frame();
    raf = state.playing ? requestAnimationFrame(loop) : 0; // 停止即停帧：结束后不占资源
  }
  function play() { if (state.t >= tl.end) state.t = 0; state.playing = true; $('#bPlay').textContent = '❚❚ 暂停'; last = performance.now(); if (!raf) raf = requestAnimationFrame(loop); }
  function pause() { state.playing = false; $('#bPlay').textContent = '▶ 播放'; }

  document.querySelectorAll('.cs').forEach((g) => g.addEventListener('click', (e) => {
    const b = e.target.closest('button'); if (!b) return;
    const key = { cRoute: 'route', cScene: 'scene', cRhythm: 'rhythm', cTheme: 'theme' }[g.id];
    state[key] = b.dataset.v; rebuild();
    if (key !== 'theme') { state.t = 0; play(); } else frame();
  }));
  $('#bPlay').addEventListener('click', () => (state.playing ? pause() : play()));
  $('#bReplay').addEventListener('click', () => { state.t = 0; play(); });
  $('#bSlow').addEventListener('click', () => { state.speed = state.speed < 1 ? 1 : 0.25; rebuild(); });
  $('#scrub').addEventListener('input', (e) => { pause(); state.t = Number(e.target.value) / 1000; frame(); });
  window.addEventListener('keydown', (e) => { if (e.key === ' ' && e.target === document.body) { e.preventDefault(); state.playing ? pause() : play(); } });
  window.addEventListener('resize', () => { layout(); frame(); });

  rebuild(); layout();
  if (state.playing) play(); else frame();
  window.WM.R6P = { state, frame, get tl() { return tl; }, rebuild };
})();
