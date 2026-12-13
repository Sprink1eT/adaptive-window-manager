/* 定稿样片：开屏 → 首页；导航、首页线稿、排布舞台、教学、设置。
 * 地址参数（截图复现）：#page=home|stage|learn|settings  #theme=system|light|dark  #material=mica|micaAlt|acrylic|solidLight|solidDark
 *   #transp=off  #hc=1  #rm=1  #inactive=1  #splash=0（不放开屏）  #t=秒（舞台冻结在该时刻）  #mode=full|daily|reduced */
(function () {
  'use strict';
  const { TOKENS: T, STORY, MOTION, ICONS, GLASS, createStage, FINAL_STAGE } = window.WM;
  const q = MOTION.hashParams();
  const html = document.documentElement;
  const $ = (s) => document.querySelector(s);
  const mq = { dark: matchMedia('(prefers-color-scheme: dark)'), rm: matchMedia('(prefers-reduced-motion: reduce)'), hc: matchMedia('(forced-colors: active)') };

  const state = {
    theme: q.theme || 'system', material: q.material || 'mica', transp: q.transp !== 'off', hc: q.hc === '1' || mq.hc.matches,
    rm: q.rm === '1' || mq.rm.matches, inactive: q.inactive === '1', optics: q.optics || 'full', page: q.page || 'home', stageMode: q.mode || 'daily', speed: 1,
  };

  // ---------- 主题与材质：纯白强制浅色、纯黑强制深色；高对比覆盖一切 ----------
  let pal = null;
  function resolvedTheme() {
    if (state.hc) return 'hc';
    if (state.material === 'solidLight') return 'light';
    if (state.material === 'solidDark') return 'dark';
    if (state.theme === 'system') return mq.dark.matches ? 'dark' : 'light';
    return state.theme;
  }
  function applyLook() {
    const th = resolvedTheme();
    pal = window.WM.applyTokens(th);
    html.dataset.material = state.material; html.dataset.theme = th;
    html.dataset.transp = state.transp ? 'on' : 'off'; html.dataset.hc = state.hc ? '1' : '0';
    html.dataset.rm = state.rm ? '1' : '0'; html.dataset.inactive = state.inactive ? '1' : '0'; html.dataset.optics = state.optics;
    if (stage) { stage.setTheme(pal, state.hc); stage.frame(); }
    drawMini();
  }

  // ---------- 导航 ----------
  const PAGES = [
    { value: 'home', html: `${ICONS.svg('home')}<span>首页</span>` },
    { value: 'stage', html: `${ICONS.svg('stage')}<span>排布舞台</span>` },
    { value: 'learn', html: `${ICONS.svg('learn')}<span>教学</span>` },
    { value: 'settings', html: `${ICONS.svg('settings')}<span>设置</span>` },
  ];
  let nav;
  function go(page) {
    state.page = page;
    document.querySelectorAll('.page').forEach((p) => p.classList.toggle('on', p.id === 'p-' + page));
    if (page === 'stage') { stage.layout(); stage.frame(); } else stage.pause();
    if (page === 'learn') requestAnimationFrame(() => document.querySelectorAll('.step').forEach((s) => s.classList.add('on')));
    else document.querySelectorAll('.step').forEach((s) => s.classList.remove('on'));
  }

  // ---------- 首页线稿：同一套线型语法，原位为实线，方案为虚线 ----------
  const mini = $('#mini');
  const miniRects = {};
  let miniScheme = -1;
  function drawMini() {
    if (!pal) return;
    const place = miniScheme < 0 ? null : STORY.SCHEMES[miniScheme].place;
    const primary = place ? Object.keys(place)[0] : null;
    let s = `<rect class="m-screen" x="0" y="0" width="2560" height="1440"/>`;
    STORY.WINDOWS.forEach((w) => {
      const r = miniRects[w.id] ? miniRects[w.id].value : w.from;
      const pr = w.id === primary;
      const app = STORY.APPS[w.app];
      const cls = `m-win${pr ? ' pr' : ''}${place ? ' plan' : ''}`;
      s += `<g class="${cls}"><rect class="m-frame" x="${r[0] + 8}" y="${r[1] + 8}" width="${Math.max(0, r[2] - 16)}" height="${Math.max(0, r[3] - 16)}" rx="10"/>`;
      if (app.privacy) s += `<rect class="m-hatch" x="${r[0] + 8}" y="${r[1] + 70}" width="${Math.max(0, r[2] - 16)}" height="${Math.max(0, r[3] - 78)}"/>`;
      s += `<circle class="m-ball" cx="${r[0] + 64}" cy="${r[1] + 64}" r="38"/><text class="m-num" x="${r[0] + 64}" y="${r[1] + 80}" text-anchor="middle">${w.no}</text></g>`;
    });
    mini.innerHTML = `<defs><pattern id="hatch" width="40" height="40" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line class="m-hl" x1="0" y1="0" x2="0" y2="40"/></pattern></defs>${s}`;
  }
  STORY.WINDOWS.forEach((w) => { miniRects[w.id] = new MOTION.RectSpring(w.from, T.spring.spatial); });
  let miniRaf = 0, miniLast = 0;
  function miniTick(now) {
    const dt = Math.min(0.05, (now - miniLast) / 1000); miniLast = now;
    STORY.WINDOWS.forEach((w) => miniRects[w.id].step(dt));
    drawMini();
    miniRaf = STORY.WINDOWS.every((w) => miniRects[w.id].resting) ? 0 : requestAnimationFrame(miniTick);
  }
  function miniTo(k) {
    miniScheme = k;
    STORY.WINDOWS.forEach((w) => { const r = k < 0 ? w.from : STORY.SCHEMES[k].place[w.id]; if (state.rm) miniRects[w.id].snap(r); else miniRects[w.id].to(r); });
    if (state.rm) drawMini(); else if (!miniRaf) { miniLast = performance.now(); miniRaf = requestAnimationFrame(miniTick); }
  }

  // ---------- 排布舞台 ----------
  const canvas = $('#stage');
  let stage = null, lastPhase = '', lastScheme = -1;
  const card = $('#plancard'), meta = $('#planMeta');
  const thumb = (k) => {
    const pl = STORY.SCHEMES[k].place, prim = Object.keys(pl)[0];
    const rs = Object.entries(pl).map(([id, r]) => `<rect class="t-r${id === prim ? ' pr' : ''}" x="${r[0] + 30}" y="${r[1] + 30}" width="${r[2] - 60}" height="${r[3] - 60}" rx="24"/>`).join('');
    return `<svg class="thumb" viewBox="0 0 2560 1440" aria-hidden="true">${rs}</svg>`;
  };
  const wrapped = {
    name: FINAL_STAGE.name, delay: FINAL_STAGE.delay,
    render(ctx, S, g) {
      FINAL_STAGE.render(ctx, S, Object.assign({}, g, { noHud: false }));
      if (S.phase !== lastPhase || S.scheme !== lastScheme) { lastPhase = S.phase; lastScheme = S.scheme; syncCard(S); }
    },
  };
  let planSeg;
  // 方案卡常驻：预览时可选可确认；其余时候禁用，只说明当前状态（不让人误以为窗口已动或未动）
  const IDLE = { desk: ['没有在预览', '按 A（产品里是 Ctrl + Alt + A）开始'], cancel: ['已取消', '窗口从未移动'], commit: ['已执行', '真实窗口已一次就位'], done: ['已执行', '7 个窗口就位 · Ctrl + Alt + Z 可撤销'] };
  function syncCard(S) {
    const live = S.phase === 'preview';
    card.dataset.live = live ? '1' : '0';
    $('#planApply').disabled = !live; $('#planCancel').disabled = !live;
    card.querySelectorAll('#planSeg button').forEach((b) => { b.disabled = !live; });
    if (!live) { const [h, d] = IDLE[S.phase] || IDLE.desk; meta.innerHTML = `<b>${h}</b>${d}`; return; }
    const sc = STORY.SCHEMES[S.scheme];
    meta.innerHTML = `<b>${sc.name}</b>方案 ${S.scheme + 1}/3 · 评分 ${sc.score.toFixed(2)} · 窗口尚未移动`;
    planSeg.select('s' + S.scheme, true);
  }

  // ---------- 开屏：不阻塞托盘与热键，任意输入立即跳过 ----------
  function splash() {
    const el = $('#splash');
    if (q.splash === '0' || state.rm) { el.classList.add('out'); el.hidden = true; return; }
    // 刻度条：镜片沿刻度走一遍，放大的是刻度本身
    const sc = $('#spScale');
    const tk = Array.from({ length: 41 }, (_, i) => `<i class="${i % 10 === 0 ? 'big' : i % 5 === 0 ? 'mid' : ''}"></i>`).join('');
    sc.innerHTML = `<div class="sp-ticks">${tk}</div><div class="sp-lens"><div class="sp-ticks sp-clone">${tk}</div><i class="rim"></i></div>`;
    let done = false;
    const end = () => { if (done) return; done = true; el.classList.add('out'); setTimeout(() => { el.hidden = true; }, T.motion.slow); window.removeEventListener('keydown', end, true); el.removeEventListener('pointerdown', end); };
    window.addEventListener('keydown', end, true); el.addEventListener('pointerdown', end);
    setTimeout(end, T.motion.splash);
  }

  // ---------- 提示条（适配结果）：倒计时后自动保留 ----------
  function toast(text) {
    const t = $('#toast');
    t.innerHTML = `<span>${text}</span><button type="button" class="btn" id="toastUndo">撤销</button><i class="cd"></i>`;
    t.hidden = false; t.classList.remove('go'); void t.offsetWidth; t.classList.add('go');
    clearTimeout(t._t); t._t = setTimeout(() => { t.hidden = true; }, T.motion.toast);
    $('#toastUndo').addEventListener('click', () => { t.innerHTML = '<span>已撤销，窗口回到原来的位置和大小</span>'; clearTimeout(t._t); t._t = setTimeout(() => { t.hidden = true; }, T.motion.notice); });
  }

  // ---------- 设置项行 ----------
  function switchRow(parent, title, desc, on, cb, disabled) {
    const row = document.createElement('div'); row.className = 'row';
    const id = 'r' + Math.random().toString(36).slice(2, 7);
    row.innerHTML = `<span class="tx"><b id="${id}">${title}</b>${desc ? `<span>${desc}</span>` : ''}</span><button type="button" aria-labelledby="${id}" aria-checked="${on}" ${disabled ? 'disabled' : ''}></button>`;
    parent.appendChild(row);
    return GLASS.GSwitch(row.querySelector('button'), cb);
  }
  function segRow(parent, title, desc, items, value, cb) {
    const row = document.createElement('div'); row.className = 'row';
    row.innerHTML = `<span class="tx"><b>${title}</b>${desc ? `<span>${desc}</span>` : ''}</span><span></span>`;
    parent.appendChild(row);
    return GLASS.GSeg(row.lastElementChild, { label: title, items, value, onChange: cb });
  }
  function sliderRow(parent, title, desc, opt) {
    const row = document.createElement('div'); row.className = 'row';
    row.innerHTML = `<span class="tx"><b>${title}</b>${desc ? `<span>${desc}</span>` : ''}</span><div class="slot"></div>`;
    parent.appendChild(row);
    return GLASS.GSlider(row.querySelector('.slot'), opt);
  }

  const MATS = [
    { v: 'solidLight', name: '纯白', d: '纯色 · 失焦也不变', sw: '<i class="sw-white"></i>' },
    { v: 'solidDark', name: '纯黑', d: '纯色 · 深色固定', sw: '<i class="sw-black"></i>' },
    { v: 'mica', name: 'Mica', d: '默认 · 只取壁纸色调', sw: '<i class="sw-wall"></i><i class="sw-mica"></i>' },
    { v: 'micaAlt', name: 'Mica Alt', d: '壁纸色调更重', sw: '<i class="sw-wall"></i><i class="sw-micaAlt"></i>' },
    { v: 'acrylic', name: 'Acrylic', d: '透出背后窗口 · 开销高', sw: '<i class="sw-wall"></i><i class="sw-acry-win"></i><i class="sw-acry"></i>' },
  ];

  function buildSettings() {
    const mats = $('#mats');
    mats.innerHTML = MATS.map((m) => `<button type="button" class="mat-card" role="radio" aria-checked="${m.v === state.material}" tabindex="${m.v === state.material ? 0 : -1}" data-v="${m.v}"><span class="sw">${m.sw}</span><b>${m.name}</b><span>${m.d}</span></button>`).join('');
    const cards = [...mats.querySelectorAll('.mat-card')];
    const pick = (i, focus) => { cards.forEach((c, k) => { c.setAttribute('aria-checked', String(k === i)); c.tabIndex = k === i ? 0 : -1; }); state.material = MATS[i].v; applyLook(); if (focus) cards[i].focus(); };
    cards.forEach((c, i) => c.addEventListener('click', () => pick(i)));
    mats.addEventListener('keydown', (e) => {
      const i = cards.findIndex((c) => c.getAttribute('aria-checked') === 'true');
      if (e.key === 'ArrowRight' || e.key === 'ArrowDown') { e.preventDefault(); pick((i + 1) % cards.length, true); }
      if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') { e.preventDefault(); pick((i - 1 + cards.length) % cards.length, true); }
    });
    const ap = $('#appearanceRows');
    segRow(ap, '主题', '纯白、纯黑背景会固定为浅色、深色', [{ value: 'system', html: '跟随系统' }, { value: 'light', html: '浅色' }, { value: 'dark', html: '深色' }], ['system', 'light', 'dark'].indexOf(state.theme), (v) => { state.theme = v; applyLook(); });
    segRow(ap, '控件光学', '开关、滑块、选择器的玻璃。平面最省；完整折射在拖动时放大刻度', [{ value: 'flat', html: '平面' }, { value: 'lite', html: '轻玻璃' }, { value: 'full', html: '完整折射' }], ['flat', 'lite', 'full'].indexOf(state.optics), (v) => { state.optics = v; applyLook(); });
    switchRow(ap, '模拟窗口不在前台', '只影响 Acrylic：系统会把它改成纯色', state.inactive, (on) => { state.inactive = on; applyLook(); });
    const st = $('#stageRows');
    segRow(st, '排布动画', '完整制图只在教学里播放一次；日常建议快速', [{ value: 'off', html: '关闭' }, { value: 'daily', html: '快速' }, { value: 'full', html: '完整制图' }], 1, (v) => { if (v !== 'off') setStageMode(v); });
    sliderRow(st, '舞台速度', '只影响舞台，界面不受影响', { min: 0.6, max: 1.6, step: 0.1, value: 1, label: '舞台速度', hideLabel: true, ticks: [0.6, 1, 1.6], fmt: (v) => v.toFixed(1) + '×', onChange: (v) => { state.speed = v; stage.S.speed = v; } });
    sliderRow(st, '桌面压暗', '舞台出现时盖住桌面的程度', { min: 60, max: 100, step: 5, value: 90, label: '桌面压暗', hideLabel: true, ticks: [60, 80, 100], fmt: (v) => v + '%', onChange: () => {} });
    const sy = $('#sysRows');
    switchRow(sy, '减少动态效果', '所有动画直接到终点，舞台只显示结果', state.rm, (on) => { state.rm = on; applyLook(); });
    switchRow(sy, '透明效果', '关闭后所有背景退成纯色，玻璃不再透光', state.transp, (on) => { state.transp = on; applyLook(); });
    switchRow(sy, '高对比', '交给系统颜色，材质与玻璃全部关闭', state.hc, (on) => { state.hc = on; applyLook(); });
    const pv = $('#privRows');
    switchRow(pv, '保护隐私应用', '私语：任何预览只显示图标、名称与盾牌，从不截图', true, () => {});
    switchRow(pv, '开机启动', '', true, () => {});
    switchRow(pv, '启动时播放开屏', '约 1 秒，可随时按键跳过；托盘与热键不等它', true, () => {});
    switchRow(pv, '上传诊断信息', '本版不提供，所有处理都在本机', false, () => {}, true);
  }

  function setStageMode(m) {
    state.stageMode = m; stage.setMode(m);
    if (modeSeg) modeSeg.select(m, true);
  }
  let modeSeg;

  // ---------- 启动 ----------
  function boot() {
    applyLook();
    nav = GLASS.GSeg($('#nav'), { vertical: true, label: '主导航', items: PAGES, value: PAGES.findIndex((p) => p.value === state.page), onChange: (v) => go(v) });
    GLASS.GSeg($('#homeSeg'), { label: '方案预览', items: [{ value: -1, html: '现在' }, { value: 0, html: '方案一' }, { value: 1, html: '方案二' }, { value: 2, html: '方案三' }], value: 0, onChange: (v) => miniTo(v) });
    stage = createStage(canvas, wrapped, { mode: state.stageMode });
    stage.setTheme(pal, state.hc); stage.S.speed = state.speed;
    requestAnimationFrame(() => syncCard(stage.S));
    planSeg = GLASS.GSeg($('#planSeg'), { label: '方案', items: STORY.SCHEMES.map((s, k) => ({ value: 's' + k, html: thumb(k) })), value: 0, onChange: (v, i) => { stage.actions.pick(i); resume(); } });
    modeSeg = GLASS.GSeg($('#modeSeg'), { label: '节奏', items: [{ value: 'full', html: '完整演示' }, { value: 'daily', html: '日用快速' }, { value: 'reduced', html: '减少动态' }], value: ['full', 'daily', 'reduced'].indexOf(state.stageMode), onChange: (v) => { setStageMode(v); stage.restart(); } });
    GLASS.GSlider($('#learnSpeed'), { min: 0.6, max: 1.6, step: 0.1, value: 1, label: '演示速度', ticks: [0.6, 1, 1.6], fmt: (v) => v.toFixed(1) + '×', onChange: (v) => { state.speed = v; stage.S.speed = v; } });
    buildSettings();
    GLASS.specular(document.body);

    $('#planApply').addEventListener('click', () => { stage.actions.enter(); resume(); });
    $('#planCancel').addEventListener('click', () => { stage.actions.esc(); resume(); });
    $('#btnReplay').addEventListener('click', () => stage.restart());
    $('#btnHotkey').addEventListener('click', () => { stage.actions.hotkey(); resume(); });
    $('#btnArrange').addEventListener('click', () => { nav.select('stage'); go('stage'); setStageMode('daily'); stage.S.manual = true; stage.actions.hotkey(); stage.play(); });
    $('#btnDemo').addEventListener('click', () => { nav.select('stage'); go('stage'); setStageMode('full'); stage.restart(); });
    $('#btnFit').addEventListener('click', () => toast('已适配 栈台 · build → 1280 × 860，比原来小 23%'));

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
    mq.dark.addEventListener('change', () => { if (state.theme === 'system') applyLook(); });

    go(state.page);
    if (q.t !== undefined) { if (q.page !== 'stage') { nav.select('stage', true); go('stage'); } stage.setMode(state.stageMode); stage.seek(Number(q.t)); stage.frame(); syncCard(stage.S); }
    splash();
  }
  function resume() { stage.S.manual = true; stage.play(); }

  boot();
  window.WM.APP = { stage, state };
  // 姿态冻结（仅截图取证）：#pose=1 把几个控件停在“运动中”的一帧；#scroll=px 滚动主区
  if (q.pose) setTimeout(() => {
    const set = (el, kv) => el && Object.entries(kv).forEach(([k, v]) => el.style.setProperty(k, v));
    set(document.querySelector('#stageRows .gsl'), { '--v': '0.52', '--s': '2.1', '--sx': '1.12', '--frost': '0.1' });
    set(document.querySelector('#sysRows .gsw'), { '--p': '0.55', '--s': '1.5', '--sx': '1.14', '--frost': '0.14' });
    const seg = document.querySelector('#appearanceRows .gseg');
    if (seg) set(seg, { '--x': (parseFloat(getComputedStyle(seg).getPropertyValue('--x')) + 34) + 'px', '--s': '1.14', '--sx': '1.16', '--frost': '0.3' });
    const b = document.querySelector('#btnArrange'); if (b) b.classList.add('press');
  }, 900);
  if (q.scroll) setTimeout(() => { $('#main').scrollTop = Number(q.scroll); }, 300);  // 调试取点：#dbg=x,y 把该点元素链写进 body 的 data-dbg（仅样片自检用）
  if (q.dbg) setTimeout(() => { const [x, y] = q.dbg.split(',').map(Number); let el = document.elementFromPoint(x, y), out = []; while (el && out.length < 6) { out.push(el.tagName + '.' + (el.className && el.className.baseVal !== undefined ? el.className.baseVal : el.className) + '[' + getComputedStyle(el).backgroundColor + ']'); el = el.parentElement; } const g = document.querySelector('#p-settings .gsl'); const rr = [...g.querySelectorAll('*')].map((e) => { const b = e.getBoundingClientRect(); return e.tagName + '.' + (e.className.baseVal !== undefined ? e.className.baseVal : e.className) + ':' + Math.round(b.x) + ',' + Math.round(b.y) + ',' + Math.round(b.width) + 'x' + Math.round(b.height) + ':' + getComputedStyle(e).backgroundColor; }); document.body.dataset.dbg = out.join(' < ') + ' || ' + rr.slice(0, 14).join(' ; '); }, 1200);
})();
