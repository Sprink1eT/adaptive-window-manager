/* 第五轮样片：A 拟物 / B 流线 一键切换，同一个故事。液态玻璃只在设置页（GLASS.*），其余页面用 LC.*（制图台控件）。
 * 地址参数：#lang=a|b  #rhythm=daily|reduced|full  #theme=light|dark|hc  #material=…  #accent=zhu|sys  #radius=soft|fluent
 *   #name=…  #splash=0|800|1300  #page=home|stage|learn|settings  #t=秒（舞台冻结）  #scroll=px  #story=1（自动播放故事） */
(function () {
  'use strict';
  const { TOKENS: T, STORY, MOTION, ICONS, GLASS, LC, createStage } = window.WM;
  const q = MOTION.hashParams();
  const html = document.documentElement;
  const $ = (s) => document.querySelector(s);
  const mqDark = matchMedia('(prefers-color-scheme: dark)');
  const state = {
    lang: q.lang || 'b', rhythm: q.rhythm || (matchMedia('(prefers-reduced-motion: reduce)').matches ? 'reduced' : 'daily'),
    theme: q.theme || (matchMedia('(forced-colors: active)').matches ? 'hc' : (mqDark.matches ? 'dark' : 'light')),
    material: q.material || 'mica', accent: q.accent || 'zhu', radius: q.radius || 'soft', name: q.name || '适窗',
    splash: q.splash !== undefined ? Number(q.splash) : 800, page: q.page || 'home', speed: 1,
  };
  let pal = null, stage = null;

  // ---------- 外观：语言、节奏、主题、材质、强调色、圆角、名称 ----------
  function resolvedTheme() {
    if (state.theme === 'hc') return 'hc';
    if (state.material === 'solidLight') return 'light';
    if (state.material === 'solidDark') return 'dark';
    return state.theme;
  }
  function applyLook() {
    const th = resolvedTheme();
    pal = window.WM.applyTokens(th, { accent: state.accent, radius: state.radius });
    Object.entries(T.rhythm[state.rhythm]).forEach(([k, v]) => html.style.setProperty(`--rh-${k}`, v + 'ms'));
    html.style.setProperty('--wm-m-splash', state.splash + 'ms');
    Object.assign(html.dataset, { lang: state.lang, rhythm: state.rhythm, material: state.material, theme: th, hc: th === 'hc' ? '1' : '0', rm: state.rhythm === 'reduced' ? '1' : '0', transp: 'on', optics: html.dataset.optics || 'full' });
    $('#appName').textContent = state.name; $('#splashName').textContent = state.name;
    $('#langBadge').textContent = state.lang === 'a' ? '语言 A · 拟物（铅笔线稿）' : '语言 B · 流线（双线 = 未定，单线 = 已定）';
    if (stage) { stage.setTheme(pal, th === 'hc'); stage.setMode(state.rhythm); stage.frame(); }
    document.querySelectorAll('.cs').forEach((g) => {
      const key = { cLang: 'lang', cRhythm: 'rhythm', cTheme: 'theme', cMat: 'material', cAccent: 'accent', cRadius: 'radius', cName: 'name', cSplash: 'splash' }[g.id];
      g.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(String(state[key]) === b.dataset.v)));
    });
    drawMini();
  }
  document.querySelectorAll('.cs').forEach((g) => g.addEventListener('click', (e) => {
    const b = e.target.closest('button'); if (!b) return;
    const key = { cLang: 'lang', cRhythm: 'rhythm', cTheme: 'theme', cMat: 'material', cAccent: 'accent', cRadius: 'radius', cName: 'name', cSplash: 'splash' }[g.id];
    state[key] = key === 'splash' ? Number(b.dataset.v) : b.dataset.v;
    applyLook();
    if (key === 'splash' && state.splash) runSplash(true);
  }));

  // ---------- 首页线稿（两种笔触由 CSS 决定） ----------
  const mini = $('#mini');
  function drawMini(k) {
    const place = k === undefined || k < 0 ? null : STORY.SCHEMES[k].place;
    let s = '<rect class="m-screen" x="0" y="0" width="2560" height="1440"/>';
    STORY.WINDOWS.forEach((w) => {
      const r = place ? place[w.id] : w.from, pr = w.id === 'w1';
      s += `<g class="m-win${pr ? ' pr' : ''}"><rect class="m-frame2" x="${r[0] + 22}" y="${r[1] + 22}" width="${Math.max(0, r[2] - 44)}" height="${Math.max(0, r[3] - 44)}" rx="8"/>`;
      s += `<rect class="m-frame" x="${r[0] + 8}" y="${r[1] + 8}" width="${Math.max(0, r[2] - 16)}" height="${Math.max(0, r[3] - 16)}" rx="10"/>`;
      if (STORY.APPS[w.app].privacy) s += `<rect class="m-hatch" x="${r[0] + 8}" y="${r[1] + 70}" width="${Math.max(0, r[2] - 16)}" height="${Math.max(0, r[3] - 78)}"/>`;
      s += `<circle class="m-ball" cx="${r[0] + 64}" cy="${r[1] + 64}" r="38"/><text class="m-num" x="${r[0] + 64}" y="${r[1] + 80}" text-anchor="middle">${w.no}</text></g>`;
    });
    mini.innerHTML = `<defs><pattern id="hatch" width="40" height="40" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line class="m-hl" x1="0" y1="0" x2="0" y2="40"/></pattern></defs>${s}`;
  }

  // ---------- 舞台：一个运行器，按当前语言委托给 A 或 B ----------
  const cur = () => (state.lang === 'a' ? window.WM.STAGE_A : window.WM.STAGE_B);
  let lastPhase = '', lastScheme = -1, planSel = null;
  const IDLE = { desk: ['没有在预览', '按 A（产品里是 Ctrl + Alt + A）开始'], cancel: ['已取消', '窗口从未移动'], commit: ['已执行', '真实窗口已一次就位'], done: ['已执行', '7 个窗口就位 · Ctrl + Alt + Z 可撤销'] };
  function syncCard(S) {
    const live = S.phase === 'preview';
    $('#plancard').dataset.live = live ? '1' : '0';
    $('#planApply').disabled = !live; $('#planCancel').disabled = !live;
    if (!live) { const [h, d] = IDLE[S.phase] || IDLE.desk; $('#planMeta').innerHTML = `<b>${h}</b>${d}`; return; }
    const sc = STORY.SCHEMES[S.scheme];
    $('#planMeta').innerHTML = `<b>${sc.name}</b>方案 ${S.scheme + 1}/3 · 评分 ${sc.score.toFixed(2)} · 窗口尚未移动`;
    planSel.select(S.scheme, true);
  }
  const direction = {
    name: 'r5', delay: (...a) => cur().delay(...a),
    render(ctx, S, g) { cur().render(ctx, S, g); if (S.phase !== lastPhase || S.scheme !== lastScheme) { lastPhase = S.phase; lastScheme = S.scheme; syncCard(S); } },
  };

  // ---------- 导航与页面 ----------
  const PAGES = [
    { value: 'home', html: `${ICONS.svg('home')}<span>首页</span>` }, { value: 'stage', html: `${ICONS.svg('stage')}<span>排布舞台</span>` },
    { value: 'learn', html: `${ICONS.svg('learn')}<span>教学</span>` }, { value: 'settings', html: `${ICONS.svg('settings')}<span>设置</span>` },
  ];
  let nav;
  function go(page) {
    state.page = page;
    document.querySelectorAll('.page').forEach((p) => p.classList.toggle('on', p.id === 'p-' + page));
    if (page === 'stage') { stage.layout(); stage.frame(); } else stage.pause();
    document.querySelectorAll('.step').forEach((s) => s.classList.toggle('on', page === 'learn'));
  }
  function resume() { stage.S.manual = true; stage.play(); }

  // ---------- 设置页：液态玻璃（沿用上一轮的 GLASS 组件） ----------
  const glass = {};
  function glassRow(parent, title, desc) {
    const row = document.createElement('div'); row.className = 'row';
    row.innerHTML = `<span class="tx"><b>${title}</b>${desc ? `<span>${desc}</span>` : ''}</span><span class="slot"><span class="ctl"></span></span>`;
    parent.appendChild(row); return row.querySelector('.ctl'); // 控件挂在内层，外层只负责右对齐
  }
  function buildSettings() {
    const MATS = [['solidLight', '纯白', '纯色 · 失焦也不变', '<i class="sw-white"></i>'], ['solidDark', '纯黑', '纯色 · 深色固定', '<i class="sw-black"></i>'],
      ['mica', 'Mica', '默认 · 只取壁纸色调', '<i class="sw-wall"></i><i class="sw-mica"></i>'], ['micaAlt', 'Mica Alt', '壁纸色调更重', '<i class="sw-wall"></i><i class="sw-micaAlt"></i>'],
      ['acrylic', 'Acrylic', '透出背后窗口 · 开销高', '<i class="sw-wall"></i><i class="sw-acry-win"></i><i class="sw-acry"></i>']];
    const mats = $('#mats');
    mats.innerHTML = MATS.map(([v, n, d, sw]) => `<button type="button" class="mat-card g" role="radio" aria-checked="${v === state.material}" tabindex="${v === state.material ? 0 : -1}" data-v="${v}"><span class="sw">${sw}</span><b>${n}</b><span>${d}</span></button>`).join('');
    const cards = [...mats.querySelectorAll('.mat-card')];
    const pick = (i, f) => { cards.forEach((c, k) => { c.setAttribute('aria-checked', String(k === i)); c.tabIndex = k === i ? 0 : -1; }); state.material = MATS[i][0]; applyLook(); if (f) cards[i].focus(); };
    cards.forEach((c, i) => c.addEventListener('click', () => pick(i)));
    mats.addEventListener('keydown', (e) => { const i = cards.findIndex((c) => c.getAttribute('aria-checked') === 'true'); if (e.key === 'ArrowRight') { e.preventDefault(); pick((i + 1) % 5, true); } if (e.key === 'ArrowLeft') { e.preventDefault(); pick((i + 4) % 5, true); } });
    glass.theme = GLASS.GSeg(glassRow($('#appearanceRows'), '主题', '纯白、纯黑背景会固定为浅色、深色'), { label: '主题', items: [{ value: 'light', html: '浅色' }, { value: 'dark', html: '深色' }, { value: 'hc', html: '高对比' }], value: ['light', 'dark', 'hc'].indexOf(state.theme), onChange: (v) => { state.theme = v; applyLook(); } });
    glass.optics = GLASS.GSeg(glassRow($('#appearanceRows'), '控件光学', '只影响本页的玻璃控件'), { label: '控件光学', items: [{ value: 'flat', html: '平面' }, { value: 'lite', html: '轻玻璃' }, { value: 'full', html: '完整折射' }], value: 2, onChange: (v) => { html.dataset.optics = v; } });
    const sw1 = document.createElement('button'); sw1.type = 'button'; sw1.setAttribute('aria-checked', 'false'); sw1.setAttribute('aria-label', '排布后显示结果提示');
    glassRow($('#stageRows'), '排布后显示结果提示', '右下角提示几个窗口就位，8 秒后自动消失').appendChild(sw1);
    glass.notify = GLASS.GSwitch(sw1, () => {});
    glass.speed = GLASS.GSlider(glassRow($('#stageRows'), '舞台速度', '只影响舞台，界面不受影响'), { min: 0.6, max: 1.6, step: 0.1, value: 1, label: '舞台速度', hideLabel: true, ticks: [0.6, 1, 1.6], fmt: (v) => v.toFixed(1) + '×', onChange: (v) => { state.speed = v; stage.S.speed = v; } });
    const sw2 = document.createElement('button'); sw2.type = 'button'; sw2.setAttribute('aria-checked', 'true'); sw2.setAttribute('aria-label', '保护隐私应用');
    glassRow($('#privRows'), '保护隐私应用', '私语：任何预览只显示图标、名称与盾牌，从不截图').appendChild(sw2);
    GLASS.GSwitch(sw2, () => {});
  }

  // ---------- 开屏 ----------
  function runSplash(force) {
    const el = $('#splash');
    if (!state.splash || state.rhythm === 'reduced' || (q.splash === '0' && !force)) { el.hidden = true; return; }
    el.hidden = false; el.classList.remove('out'); void el.offsetWidth;
    let done = false;
    const end = () => { if (done) return; done = true; el.classList.add('out'); setTimeout(() => { el.hidden = true; }, T.motion.slow); window.removeEventListener('keydown', end, true); };
    window.addEventListener('keydown', end, true); el.addEventListener('pointerdown', end, { once: true });
    setTimeout(end, state.splash);
  }

  // ---------- 故事自动播放：首页 → 热键 → 换两次方案 → 确认 → 设置调开关与滑块 ----------
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  let storyRun = 0;
  async function playStory() {
    const id = ++storyRun, k = state.rhythm === 'full' ? 2.2 : state.rhythm === 'reduced' ? 0.6 : 1;
    const say = (s) => { if (id === storyRun) $('#storyStep').textContent = s; };
    const alive = () => id === storyRun;
    nav.select('home'); go('home'); stage.restart(); stage.pause(); stage.S.manual = true;
    say('1/6 打开首页'); await wait(1400 * k); if (!alive()) return;
    say('2/6 按 Ctrl + Alt + A 进入排布舞台'); $('#btnArrange').classList.add('press'); await wait(160); $('#btnArrange').classList.remove('press');
    nav.select('stage'); go('stage'); stage.actions.hotkey(); stage.play(); await wait((state.rhythm === 'full' ? 4200 : 1300)); if (!alive()) return;
    say('3/6 切换方案（第一次）'); stage.actions.next(); resume(); await wait(1300 * k); if (!alive()) return;
    say('4/6 切换方案（第二次）'); stage.actions.next(); resume(); await wait(1300 * k); if (!alive()) return;
    say('5/6 确认落位'); $('#planApply').classList.add('press'); await wait(120); $('#planApply').classList.remove('press'); stage.actions.enter(); resume(); await wait(1600 * k); if (!alive()) return;
    say('6/6 打开设置，调开关与滑块（液态玻璃）'); nav.select('settings'); go('settings'); $('#main').scrollTop = 420; await wait(800 * k); if (!alive()) return;
    glass.notify.set(true); await wait(700 * k);
    for (let v = 1.0; v <= 1.41; v += 0.1) { if (!alive()) return; glass.speed.set(Number(v.toFixed(1))); await wait(140 * k); }
    say('故事结束 · 可切换语言后再播一次');
  }

  // ---------- 启动 ----------
  function boot() {
    applyLook();
    nav = LC.nav($('#nav'), { label: '主导航', items: PAGES, value: PAGES.findIndex((p) => p.value === state.page), onChange: (v) => go(v) });
    LC.button($('#btnFit')); LC.button($('#btnArrange'), { primary: true });
    LC.button($('#btnHotkey')); LC.button($('#planCancel')); LC.button($('#planApply'), { primary: true }); LC.button($('#btnDemo'), { primary: true });
    ['#btnHotkey', '#planCancel', '#planApply'].forEach((s) => $(s).classList.add('sm'));
    LC.toggle($('#tgDim'), () => {});
    LC.fader($('#learnFader'), { min: 0.6, max: 1.6, step: 0.1, value: 1, label: '演示速度', fmt: (v) => v.toFixed(1) + '×', onChange: (v) => { stage.S.speed = v; } });
    stage = createStage($('#stage'), direction, { mode: state.rhythm });
    stage.setTheme(pal, resolvedTheme() === 'hc'); stage.setMode(state.rhythm);
    planSel = LC.selector($('#planSel'), { label: '方案', items: STORY.SCHEMES.map((s) => ({ label: s.name })), value: 0, onChange: (i) => { stage.actions.pick(i); resume(); } });
    buildSettings();
    GLASS.specular(document.body);
    $('#btnArrange').addEventListener('click', () => { nav.select('stage'); go('stage'); stage.S.manual = true; stage.actions.hotkey(); stage.play(); });
    $('#btnHotkey').addEventListener('click', () => { stage.actions.hotkey(); resume(); });
    $('#planApply').addEventListener('click', () => { stage.actions.enter(); resume(); });
    $('#planCancel').addEventListener('click', () => { stage.actions.esc(); resume(); });
    $('#btnDemo').addEventListener('click', () => { state.rhythm = 'full'; applyLook(); nav.select('stage'); go('stage'); stage.restart(); });
    $('#btnFit').addEventListener('click', () => { const t = $('#toast'); t.innerHTML = '<span>已适配 栈台 · build → 1280 × 860，比原来小 23%</span>'; t.hidden = false; setTimeout(() => { t.hidden = true; }, T.motion.toast); });
    $('#playStory').addEventListener('click', playStory);
    window.addEventListener('keydown', (e) => {
      if (state.page !== 'stage') return;
      const onCtl = e.target.closest && e.target.closest('button, input');
      const a = stage.actions, ph = stage.S.phase;
      if ((e.key === 'a' || e.key === 'A') && !e.ctrlKey) { a.hotkey(); resume(); }
      else if (e.key === 'Tab' && ph === 'preview' && !onCtl) { e.preventDefault(); a.next(); resume(); }
      else if (['1', '2', '3'].includes(e.key) && ph === 'preview') { a.pick(Number(e.key) - 1); resume(); }
      else if (e.key === 'Escape' && ph === 'preview') { a.esc(); resume(); }
      else if (e.key === 'Enter' && ph === 'preview' && !onCtl) { a.enter(); resume(); }
    });
    go(state.page);
    requestAnimationFrame(() => syncCard(stage.S));
    if (q.t !== undefined) { nav.select('stage'); go('stage'); stage.seek(Number(q.t)); stage.frame(); syncCard(stage.S); }
    if (q.scroll) setTimeout(() => { $('#main').scrollTop = Number(q.scroll); }, 300);
    if (q.press) setTimeout(() => document.querySelectorAll(q.press).forEach((el) => el.classList.add('press')), 400);
    runSplash();
    if (q.story) setTimeout(playStory, 300);
  }
  // 对照条高度会随换行变化：量出来写成 --cmp-h，窗口据此定位
  const fitBar = () => html.style.setProperty('--cmp-h', $('.cmp').offsetHeight + 'px');
  new ResizeObserver(fitBar).observe($('.cmp')); fitBar();
  boot();
  window.WM.R5 = { state, stage, glass, go, applyLook, get planSel() { return planSel; } };
})();
