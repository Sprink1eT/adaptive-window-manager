/* 舞台运行器（三个方向共用）：状态机 + 剧本 + 可打断弹簧 + 确定性回放。
 * 产品约定（各方向一致）：
 *   预览：真实窗口不动，只在叠加层上画计划；
 *   确认：真实窗口立即落到目标（不为动画推迟），叠加层的“幻影”从旧位飞到新位与真窗对位，随后叠加层退场；
 *   取消：幻影回到原位，叠加层退场，真实窗口从未动过；
 *   热键连按：预览中再按 = 下一个方案；执行中忽略。
 * 叠加层永远不含窗口内容：幻影只有轮廓、应用图标、编号和按应用类型画的骨架。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, MOTION, PAINT } = window.WM;
  const { RectSpring, Spring } = MOTION;
  const SCREEN = { w: 2560, h: 1440, task: 48 };
  const ORDER = ['w4', 'w3', 'w2', 'w5', 'w1', 'w6', 'w7']; // 桌面上的叠放顺序（后者在上）

  // 默认剧本：同一个使用故事，约 12 秒
  const SCRIPT_FULL = [
    { at: 0.8, act: 'hotkey' }, { at: 4.6, act: 'next' }, { at: 7.2, act: 'esc' },
    { at: 8.6, act: 'hotkey' }, { at: 10.4, act: 'enter' },
  ];
  const SCRIPT_DAILY = [
    { at: 0.5, act: 'hotkey' }, { at: 1.6, act: 'next' }, { at: 2.5, act: 'esc' },
    { at: 3.2, act: 'hotkey' }, { at: 3.6, act: 'next' }, { at: 3.9, act: 'next' }, { at: 4.6, act: 'enter' },
  ];

  function createStage(canvas, direction, opts) {
    const S = {
      t: 0, phase: 'desk', phaseT: 0, scheme: 0, mode: opts.mode || 'full', pal: null, hc: false,
      real: {}, ghost: {}, scrim: new Spring(0, T.spring.gentle), log: [], hud: null, hudT: 0, revealT: 0,
      prevScheme: null, schemeT: 0,
    };
    const rhythm = () => (S.mode === 'reduced' ? null : T.stage[S.mode === 'daily' ? 'daily' : 'full']);
    const springCfg = () => (S.mode === 'daily' ? T.spring.snappy : T.spring.spatial);

    function reset() {
      S.t = 0; S.phase = 'desk'; S.phaseT = 0; S.scheme = 0; S.log = []; S.hud = null; S.prevScheme = null;
      S.scrim.snap(0); Object.keys(pending).forEach((k) => delete pending[k]);
      STORY.WINDOWS.forEach((w) => { S.real[w.id] = w.from.slice(); S.ghost[w.id] = new RectSpring(w.from, springCfg()); });
    }

    function setPhase(p) { S.phase = p; S.phaseT = 0; S.log.push(`${S.t.toFixed(2)}s ${p}`); }
    function targets(k) { return STORY.SCHEMES[k].place; }
    // 方向可以给每个窗口一个“放行延迟”（制图方向先画线再动窗；对应线方向先画路径再走）
    const pending = {};
    function aimGhosts(rects, kind) {
      STORY.WINDOWS.forEach((w, i) => {
        const r = rects[w.id] || w.from;
        if (S.mode === 'reduced') { S.ghost[w.id].snap(r); delete pending[w.id]; return; }
        const d = direction.delay ? direction.delay(kind, i, S, rhythm()) : 0;
        if (d <= 0) { S.ghost[w.id].to(r, springCfg()); delete pending[w.id]; } else pending[w.id] = { r, at: S.t + d };
      });
    }
    function releasePending() {
      Object.keys(pending).forEach((id) => { if (S.t >= pending[id].at) { S.ghost[id].to(pending[id].r, springCfg()); delete pending[id]; } });
    }
    function hud(text) { S.hud = text; S.hudT = 0; }

    // 动作 = 用户输入；剧本和键盘都走这里，保证“连按、打断、反向”在两种来源下表现一致
    const actions = {
      hotkey() {
        if (S.phase === 'desk' || S.phase === 'cancel') {
          setPhase('preview'); S.scheme = 0; S.schemeT = 0; S.prevScheme = null;
          S.scrim.to(1, S.mode === 'daily' ? T.spring.snappy : T.spring.gentle);
          if (S.mode === 'reduced') S.scrim.snap(1);
          aimGhosts(targets(0), 'enter'); hud(STORY.HOTKEY);
        } else if (S.phase === 'preview') actions.next();
      },
      next() { if (S.phase === 'preview') actions.pick((S.scheme + 1) % STORY.SCHEMES.length); },
      pick(k) {
        if (S.phase !== 'preview' || k === S.scheme) return;
        S.prevScheme = S.scheme; S.scheme = k; S.schemeT = 0; aimGhosts(targets(k), 'switch'); hud(`方案 ${k + 1} · ${STORY.SCHEMES[k].name}`);
      },
      esc() {
        if (S.phase !== 'preview') return;
        setPhase('cancel'); aimGhosts({}, 'cancel'); hud('Esc · 已回到原位');
      },
      enter() {
        if (S.phase !== 'preview') return;
        setPhase('commit');
        // 真实窗口立即落位（后端 DeferWindowPos 一次提交）；叠加层的幻影随后飞过去对位
        const tg = targets(S.scheme);
        STORY.WINDOWS.forEach((w) => { S.real[w.id] = (tg[w.id] || w.from).slice(); });
        hud('Enter · 已排布 7 个窗口');
      },
    };

    function step(dt) {
      S.t += dt; S.phaseT += dt; S.schemeT += dt; S.hudT += dt;
      releasePending();
      STORY.WINDOWS.forEach((w) => S.ghost[w.id].step(dt));
      S.scrim.step(dt);
      if (S.phase === 'cancel') {
        const back = !Object.keys(pending).length && STORY.WINDOWS.every((w) => S.ghost[w.id].resting);
        if (back || S.mode === 'reduced') { S.scrim.to(0, T.spring.gentle); if (S.mode === 'reduced') S.scrim.snap(0); if (S.scrim.x < 0.02) setPhase('desk'); }
      }
      if (S.phase === 'commit') {
        const r = rhythm();
        const hold = r ? r.move + r.settle : 0.05;
        const landed = !Object.keys(pending).length && STORY.WINDOWS.every((w) => S.ghost[w.id].resting);
        if (S.phaseT > hold && landed) { S.scrim.to(0, T.spring.gentle); if (S.mode === 'reduced') S.scrim.snap(0); if (S.scrim.x < 0.02) setPhase('done'); }
      }
      if (S.hud && S.hudT > 1.6) S.hud = null;
    }

    let script = S.mode === 'daily' ? SCRIPT_DAILY : SCRIPT_FULL;
    let cursor = 0;
    function runScript(dt) {
      while (cursor < script.length && script[cursor].at <= S.t + dt) { actions[script[cursor].act](); cursor++; }
    }

    /* 确定性回放到某时刻（截关键帧用）：从 0 起按固定步长重放剧本。 */
    function seek(t) {
      reset(); cursor = 0;
      const h = 1 / 120;
      while (S.t < t - 1e-9) { const d = Math.min(h, t - S.t); runScript(d); step(d); }
    }

    // ---- 绘制 ----
    const ctx = canvas.getContext('2d');
    let view = { s: 1, ox: 0, oy: 0, cw: 0, ch: 0 };
    function layout() {
      const dpr = window.devicePixelRatio || 1;
      const cw = canvas.clientWidth, ch = canvas.clientHeight;
      canvas.width = Math.round(cw * dpr); canvas.height = Math.round(ch * dpr);
      const s = Math.min(cw / SCREEN.w, ch / SCREEN.h);
      view = { s, ox: (cw - SCREEN.w * s) / 2, oy: (ch - SCREEN.h * s) / 2, cw, ch, dpr };
    }
    const X = (r) => [view.ox + r[0] * view.s, view.oy + r[1] * view.s, r[2] * view.s, r[3] * view.s];

    function drawDesktop() {
      const [sx, sy, sw, sh] = X([0, 0, SCREEN.w, SCREEN.h]);
      ctx.save();
      ctx.beginPath(); ctx.rect(sx, sy, sw, sh); ctx.clip();
      if (S.hc) { ctx.fillStyle = S.pal.canvas; ctx.fillRect(sx, sy, sw, sh); }
      else { ctx.translate(sx, sy); PAINT.paintWallpaper(ctx, sw, sh, S.pal, 1); ctx.translate(-sx, -sy); }
      ORDER.forEach((id) => {
        const w = STORY.WINDOWS.find((x) => x.id === id);
        PAINT.paintWindow(ctx, w, X(S.real[id]), { pal: S.pal, hc: S.hc, shadow: 14 * view.s * 2, scale: view.s * 2 });
      });
      // 任务栏（模拟）
      const [tx, ty, tw, th] = X([0, SCREEN.h - SCREEN.task, SCREEN.w, SCREEN.task]);
      ctx.fillStyle = S.pal.panel; ctx.fillRect(tx, ty, tw, th);
      ctx.fillStyle = S.pal.hair; ctx.fillRect(tx, ty, tw, 1);
      ctx.restore();
    }

    function frame() {
      ctx.setTransform(view.dpr, 0, 0, view.dpr, 0, 0);
      ctx.clearRect(0, 0, view.cw, view.ch);
      drawDesktop();
      const [sx, sy, sw, sh] = X([0, 0, SCREEN.w, SCREEN.h]);
      ctx.save(); ctx.beginPath(); ctx.rect(sx, sy, sw, sh); ctx.clip();
      direction.render(ctx, S, { X, view, SCREEN, rhythm: rhythm(), T });
      ctx.restore();
    }

    // ---- 播放 ----
    let raf = 0, last = 0, playing = false;
    function loop(now) {
      const dt = Math.min(0.05, (now - last) / 1000) * (S.speed === undefined ? 1 : S.speed); last = now; // 速度 0 = 冻结（自检用），不能当成 1
      if (playing) { if (!S.manual) runScript(dt); step(dt); }
      frame();
      // 静止就停帧：剧本放完（或手动模式）且没有任何弹簧在动
      const scriptDone = S.manual || cursor >= script.length;
      const still = (S.phase === 'desk' || S.phase === 'done' || S.phase === 'preview') && S.scrim.resting && STORY.WINDOWS.every((w) => S.ghost[w.id].resting) && !S.hud;
      if (!playing || (scriptDone && still && S.phase !== 'preview') || (S.manual && still && S.phaseT > 3)) { raf = 0; playing = false; return; }
      raf = requestAnimationFrame(loop);
    }
    function play() { playing = true; last = performance.now(); cancelAnimationFrame(raf); raf = requestAnimationFrame(loop); }
    function pause() { playing = false; }

    function setTheme(pal, hc) { S.pal = pal; S.hc = hc; }
    function setMode(m) { S.mode = m; script = m === 'daily' ? SCRIPT_DAILY : SCRIPT_FULL; }

    window.addEventListener('resize', () => { layout(); frame(); });
    layout(); reset();
    return { S, actions, play, pause, seek, frame, layout, setTheme, setMode, restart() { S.manual = false; reset(); cursor = 0; play(); }, advance(sec) { const h = 1 / 120; let left = sec; while (left > 1e-9) { const d = Math.min(h, left); step(d); left -= d; } frame(); }, get playing() { return playing; } };
  }

  window.WM = window.WM || {};
  window.WM.createStage = createStage;
  window.WM.STAGE_SCREEN = SCREEN;
})();
