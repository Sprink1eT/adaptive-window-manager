/* 第五轮舞台公共部分：状态语义与定稿一致（预览 / 执行 / 原位 / 隐私），A、B 只换“笔触”。
 * 语言对象 L 提供：frame(ctx,S,g,r,kind,opts) 画一个窗框；board(...)；origin(...)；hatch(...)；wake(...)；tools(...)；chip(...)。 */
(function () {
  'use strict';
  const { TOKENS: T, STORY, PAINT, ICONS, MOTION, DIRC } = window.WM;
  const { clamp01, ease } = MOTION;
  const M = 40, WH = 1392, SW = 2560;
  const primaryOf = (S) => Object.keys(STORY.SCHEMES[S.scheme].place)[0];
  const toolsSpent = (S) => S.log.filter((x) => x.endsWith(' preview')).length > 1;
  const firstBuild = (S) => S.phase === 'preview' && S.prevScheme === null;

  function make(L) {
    const origin = {};
    function delay(kind, i, S, rh) {
      STORY.WINDOWS.forEach((w) => { origin[w.id] = S.ghost[w.id].value.slice(); });
      if (!rh) return 0;
      if (kind === 'enter') return S.mode === 'full' && !toolsSpent(S) ? rh.board + rh.tools * 0.75 + i * rh.stagger : i * rh.stagger;
      if (kind === 'switch') return i * rh.stagger * 0.4;
      return 0;
    }

    function sheet(ctx, S, g) {
      const a = S.scrim.x; if (a < 0.002) return;
      const [sx, sy, sw, sh] = g.X([0, 0, SW, 1440]);
      ctx.save(); ctx.globalAlpha = a;
      ctx.beginPath(); ctx.rect(sx, sy, sw, sh);
      if (S.phase === 'commit' || S.phase === 'done') {
        const rh = g.rhythm;
        STORY.WINDOWS.forEach((w, i) => {
          const p = rh ? ease.out((S.phaseT - 0.14 - i * rh.stagger * 0.6) / Math.max(0.01, rh.settle)) : 1;
          if (p <= 0) return;
          const r = g.X(STORY.SCHEMES[S.scheme].place[w.id]), cx = r[0] + r[2] / 2, cy = r[1] + r[3] / 2;
          ctx.rect(cx - (r[2] * p) / 2, cy - (r[3] * p) / 2, r[2] * p, r[3] * p);
        });
      }
      ctx.fillStyle = S.pal.sheet; ctx.fill('evenodd');
      ctx.restore();
      if (L.sheetTexture && !S.hc) L.sheetTexture(ctx, S, g, a);
    }

    function boardProgress(S, rh) { return firstBuild(S) && rh ? clamp01(S.phaseT / rh.board) : 1; }

    function label(ctx, S, w, r, primary, solid, alpha) {
      const pal = S.pal, app = STORY.APPS[w.app];
      const small = r[2] < 112 || r[3] < 54;
      ctx.save(); ctx.globalAlpha *= alpha;
      let text = app.name;
      if (!small && !app.privacy && r[2] > 260) text += '　' + w.title;
      ctx.font = PAINT.font(T.type.caption, T.weight.semibold);
      const shown = small ? '' : PAINT.fitText(ctx, text, Math.max(0, r[2] - 70));
      const tw = shown ? ctx.measureText(shown).width : 0;
      const chipW = 22 + (small ? (app.privacy ? 16 : 0) : 20 + tw + (app.privacy ? 18 : 0) + 8);
      L.chip(ctx, S, [r[0] + 3, r[1] + 3, chipW, 18], primary);
      const bx = r[0] + 12, by = r[1] + 12;
      L.balloon(ctx, S, bx, by, w.no, primary);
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
      const rh = g.rhythm, pid = primaryOf(S);
      const solid = S.phase === 'commit' || S.phase === 'done';
      // 执行时“分离 → 汇聚”或“铅笔 → 墨线”的进度
      const ink = solid ? (rh ? ease.out(S.phaseT / Math.max(0.05, rh.settle)) : 1) : 0;
      STORY.WINDOWS.forEach((w, i) => {
        const gs = S.ghost[w.id];
        const r = g.X(gs.value), primary = w.id === pid;
        let alpha = a;
        if (solid) alpha *= 1 - (rh ? ease.out((S.phaseT - 0.14 - i * rh.stagger * 0.6 - rh.settle * 0.6) / Math.max(0.01, rh.settle)) : 1);
        if (alpha < 0.01) return;
        ctx.save(); ctx.globalAlpha = alpha;
        ctx.fillStyle = S.pal.sheet; ctx.fillRect(r[0], r[1], r[2], r[3]);
        if (STORY.APPS[w.app].privacy) L.hatch(ctx, S, [r[0], r[1] + 22, r[2], r[3] - 22]);
        L.frame(ctx, S, g, r, { primary, ink, moving: !gs.resting, speed: gs.speed, draw: drawProgress(S, rh, primary) });
        label(ctx, S, w, r, primary, solid, 1);
        ctx.restore();
      });
    }
    function drawProgress(S, rh, primary) {
      if (!primary || !rh || S.mode !== 'full' || toolsSpent(S) || !firstBuild(S)) return 1;
      return ease.inOut((S.phaseT - (rh.board + rh.tools + 0.25)) / 0.7);
    }

    function wakes(ctx, S, g) {
      if (S.phase !== 'preview' && S.phase !== 'cancel') return;
      STORY.WINDOWS.forEach((w) => {
        const o = origin[w.id], gs = S.ghost[w.id]; if (!o || gs.resting) return;
        const r = gs.value;
        L.wake(ctx, S, g, g.X([o[0] + o[2] / 2, o[1] + o[3] / 2, 0, 0]), g.X([r[0] + r[2] / 2, r[1] + r[3] / 2, 0, 0]), clamp01(gs.speed / 600), w.id === primaryOf(S), w.id === primaryOf(S) || !!w.dup);
      });
    }

    function origins(ctx, S, g) {
      if (S.phase !== 'preview') return;
      STORY.WINDOWS.forEach((w) => L.origin(ctx, S, g.X(w.from), S.scrim.x));
    }

    function status(ctx, S, g) {
      if (S.scrim.x < 0.05 || S.phase === 'desk') return;
      const txt = S.phase === 'preview' ? `预览 ${S.scheme + 1}/3 · 窗口尚未移动` : S.phase === 'cancel' ? '已取消 · 窗口从未移动' : '已执行 · 真实窗口已一次就位';
      ctx.save(); ctx.globalAlpha = S.scrim.x;
      ctx.font = PAINT.font(T.type.caption, T.weight.medium, T.font.mono); ctx.fillStyle = S.phase === 'preview' ? S.pal.ink2 : S.pal.ink;
      ctx.textBaseline = 'bottom'; const [x, y] = g.X([M + 12, WH - M - 12, 0, 0]); ctx.fillText(txt, x, y);
      ctx.restore();
    }

    function render(ctx, S, g) {
      if (S.scrim.x > 0.002) {
        sheet(ctx, S, g);
        const pb = boardProgress(S, g.rhythm);
        const fade = S.phase === 'commit' || S.phase === 'done' ? Math.max(0, 1 - S.phaseT / 0.2) : 1;
        L.board(ctx, S, g, pb, S.scrim.x * fade, { M, SW, WH });
        if (S.phase === 'preview') L.construction(ctx, S, g, STORY.SCHEMES[S.scheme].place[primaryOf(S)], { M, SW, WH });
        origins(ctx, S, g); wakes(ctx, S, g); ghosts(ctx, S, g); status(ctx, S, g);
        const rh = g.rhythm;
        if (rh && S.mode === 'full' && firstBuild(S) && !toolsSpent(S) && !S.hc) L.tools(ctx, S, g, { M, SW, WH, rh, primary: STORY.SCHEMES[S.scheme].place[primaryOf(S)], drawP: drawProgress(S, rh, true), ghost: g.X(S.ghost[primaryOf(S)].value) });
      }
      DIRC.hud(ctx, S, g.view);
    }
    return { render, delay };
  }

  window.WM.R5STAGE = { make, primaryOf, M, SW, WH };
})();
