/* 方向小样启动：主题、节奏、剧本播放、键盘。地址参数：
 *   #theme=light|dark|hc  #mode=full|daily|reduced  #t=秒（冻结在该时刻，截关键帧用） */
(function () {
  'use strict';
  const { TOKENS, MOTION, createStage, DIRECTION } = window.WM;
  const q = MOTION.hashParams();
  const sysDark = matchMedia('(prefers-color-scheme: dark)').matches;
  const sysHc = matchMedia('(forced-colors: active)').matches;
  let theme = q.theme || (sysHc ? 'hc' : sysDark ? 'dark' : 'light');
  let mode = q.mode || (matchMedia('(prefers-reduced-motion: reduce)').matches ? 'reduced' : 'full');

  const canvas = document.getElementById('stage');
  const stage = createStage(canvas, DIRECTION, { mode });
  function applyTheme() { const pal = window.WM.applyTokens(theme); stage.setTheme(pal, theme === 'hc'); syncButtons(); }

  function syncButtons() {
    document.querySelectorAll('[data-mode]').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.mode === mode)));
    document.querySelectorAll('[data-theme]').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.theme === theme)));
  }
  document.querySelectorAll('[data-mode]').forEach((b) => b.addEventListener('click', () => { mode = b.dataset.mode; stage.setMode(mode); stage.restart(); syncButtons(); }));
  document.querySelectorAll('[data-theme]').forEach((b) => b.addEventListener('click', () => { theme = b.dataset.theme; applyTheme(); stage.frame(); }));
  const replay = document.getElementById('replay');
  if (replay) replay.addEventListener('click', () => stage.restart());

  // 键盘：A 或 Ctrl+Alt+A = 热键；Tab = 下一方案；1–3 选方案；Esc 取消；Enter 确认
  window.addEventListener('keydown', (e) => {
    if (e.target.closest && e.target.closest('button')) { if (e.key === 'Enter' || e.key === ' ') return; }
    const a = stage.actions;
    if (e.key === 'a' || e.key === 'A') { stage.pause(); a.hotkey(); resume(); }
    else if (e.key === 'Tab' && stage.S.phase === 'preview') { e.preventDefault(); stage.pause(); a.next(); resume(); }
    else if (['1', '2', '3'].includes(e.key)) { stage.pause(); a.pick(Number(e.key) - 1); resume(); }
    else if (e.key === 'Escape') { stage.pause(); a.esc(); resume(); }
    else if (e.key === 'Enter') { stage.pause(); a.enter(); resume(); }
  });
  // 手动操作后进入“自由模式”：不再跑剧本，只推进物理
  function resume() { stage.S.manual = true; stage.play(); }

  applyTheme();
  stage.setMode(mode);
  if (q.t !== undefined) { stage.seek(Number(q.t)); stage.frame(); document.documentElement.dataset.frozen = q.t; }
  else stage.play();
})();
