/* 第五轮 · 制图台控件（不含液态玻璃）：每个控件同时生成 A 拟物、B 流线两套皮肤，CSS 按 html[data-lang] 显示其一。
 * 动作只表达一个动词：按键（按下行程）、拨动（开关）、旋转 / 汇聚（方案选择）、推杆（滑块）。
 * 节奏从令牌读：日用 / 完整演示 / 减动（0）。流线只在“状态变化中”流动，静止时停帧。 */
(function () {
  'use strict';
  const { TOKENS: T, MOTION } = window.WM;
  const { Spring } = MOTION;
  const html = document.documentElement;
  const NS = 'http://www.w3.org/2000/svg';
  const rhythm = () => T.rhythm[html.dataset.rhythm || 'daily'];
  const reduced = () => (html.dataset.rhythm || 'daily') === 'reduced';
  const cfgFor = () => (html.dataset.rhythm === 'full' ? T.spring.gentle : T.spring.snappy);

  /* 只在弹簧运动时排帧；静止即停。 */
  function driver(apply) {
    const springs = [];
    let raf = 0, last = 0;
    function tick(now) {
      const dt = Math.min(0.05, (now - last) / 1000); last = now;
      springs.forEach((s) => s.step(dt));
      apply(true);
      if (springs.every((s) => s.resting)) { raf = 0; apply(false); } else raf = requestAnimationFrame(tick);
    }
    return {
      add(s) { springs.push(s); return s; },
      kick() { springs.forEach((s) => { s.cfg = cfgFor(); }); if (reduced()) { springs.forEach((s) => s.snap(s.target)); apply(false); return; } if (!raf) { last = performance.now(); raf = requestAnimationFrame(tick); } },
      // 无头自检用：按固定步长推进
      advance(sec) { const h = 1 / 120; for (let t = 0; t < sec; t += h) springs.forEach((s) => s.step(h)); apply(false); },
    };
  }

  /* ---------- 流线几何：n 条平行线绕过（split）或汇入（pinch）一个“体” ---------- */
  function flowPaths(w, ys, bx, opt) {
    const { r = 8, amp = 5, mode = 'split', yc = (ys[0] + ys[ys.length - 1]) / 2, x0 = 0, x1 = w } = opt;
    return ys.map((y0) => {
      let d = '';
      const steps = 28;
      for (let i = 0; i <= steps; i++) {
        const x = x0 + ((x1 - x0) * i) / steps;
        const g = Math.exp(-Math.pow((x - bx) / r, 2));
        let y = y0;
        if (mode === 'split') y = y0 + Math.sign(y0 - yc || 1) * amp * g * (1 - Math.abs(y0 - yc) / (Math.abs(ys[0] - yc) * 2.2 || 1));
        else y = y0 + (yc - y0) * g * amp;   // amp 0–1：汇聚程度
        d += `${i ? 'L' : 'M'}${x.toFixed(2)} ${y.toFixed(2)}`;
      }
      return d;
    });
  }
  function svgEl(tag, attrs, parent) {
    const e = document.createElementNS(NS, tag);
    Object.entries(attrs || {}).forEach(([k, v]) => e.setAttribute(k, v));
    if (parent) parent.appendChild(e);
    return e;
  }
  function roundRectPath(x, y, w, h, r) {
    r = Math.min(r, h / 2, w / 2);
    return `M${x + r} ${y}H${x + w - r}A${r} ${r} 0 0 1 ${x + w} ${y + r}V${y + h - r}A${r} ${r} 0 0 1 ${x + w - r} ${y + h}H${x + r}A${r} ${r} 0 0 1 ${x} ${y + h - r}V${y + r}A${r} ${r} 0 0 1 ${x + r} ${y}Z`;
  }

  /* ---------- 按钮：A 是有行程的实体键；B 是两圈流线框，按下时外圈汇入内圈 ---------- */
  function button(btn, opt) {
    const o = opt || {};
    btn.classList.add('lb');
    if (o.primary) btn.classList.add('pri');
    const label = btn.innerHTML;
    btn.innerHTML = `<span class="lb-a" aria-hidden="true"></span><svg class="lb-b" aria-hidden="true"></svg><span class="lb-t">${label}</span>`;
    const svg = btn.querySelector('.lb-b');
    function draw() {
      const w = btn.offsetWidth, h = btn.offsetHeight;
      if (!w) return;
      svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
      const r = Math.min(T.radius.pill, h / 2);
      svg.innerHTML = '';
      svgEl('path', { class: 'fl-out', d: roundRectPath(0.5, 0.5, w - 1, h - 1, r) }, svg);
      svgEl('path', { class: 'fl-in', d: roundRectPath(3.5, 3.5, w - 7, h - 7, Math.max(0, r - 3)) }, svg);
      if (o.primary) svgEl('path', { class: 'fl-core', d: roundRectPath(6.5, 6.5, w - 13, h - 13, Math.max(0, r - 6)) }, svg);
    }
    new ResizeObserver(draw).observe(btn);
    draw();
    return btn;
  }

  /* ---------- 开关 ---------- */
  function toggle(btn, onChange) {
    btn.classList.add('lsw');
    btn.setAttribute('role', 'switch');
    btn.innerHTML = `<span class="lsw-a" aria-hidden="true"><i class="well"></i><i class="led"></i><i class="knob"><i class="knurl"></i></i></span><svg class="lsw-b" viewBox="0 0 52 28" aria-hidden="true"></svg>`;
    const svg = btn.querySelector('.lsw-b');
    let on = btn.getAttribute('aria-checked') === 'true';
    const d = driver(apply);
    const p = d.add(new Spring(on ? 1 : 0, cfgFor()));
    const press = d.add(new Spring(0, T.spring.press));
    // B：双线胶囊做外形（第 2 轮加：第 1 轮流线没有边界，看不出是开关），三条流线只在胶囊里流
    const cid = 'cap' + Math.random().toString(36).slice(2, 7);
    const defs = svgEl('defs', {}, svg);
    svgEl('path', { d: roundRectPath(3, 3, 46, 22, 11) }, svgEl('clipPath', { id: cid }, defs));
    svgEl('path', { class: 'fl-cap', d: roundRectPath(0.5, 0.5, 51, 27, 13.5) }, svg);
    svgEl('path', { class: 'fl-cap2', d: roundRectPath(3, 3, 46, 22, 11) }, svg);
    const g = svgEl('g', { 'clip-path': `url(#${cid})` }, svg);
    const ys = [9.5, 14, 18.5];
    const lines = ys.map(() => svgEl('path', { class: 'fl' }, g));
    const body = svgEl('circle', { class: 'fl-body', r: 7, cy: 14 }, svg);
    const core = svgEl('circle', { class: 'fl-dot', r: 2, cy: 14 }, svg);
    function apply(moving) {
      btn.style.setProperty('--p', p.x.toFixed(4));
      btn.style.setProperty('--press', press.x.toFixed(3));
      // 关：体在左，流线在它身后分开、向右平行流走；开：体在右，流线从左汇入体（汇聚 = 接通）
      const bx = 14 + p.x * 24;
      const paths = p.x < 0.5
        ? flowPaths(52, ys, bx, { r: 6, amp: 3.5, mode: 'split', yc: 14 })
        : flowPaths(52, ys, bx, { r: 12, amp: 1, mode: 'pinch', yc: 14, x0: 3, x1: bx });
      lines.forEach((l, i) => { l.setAttribute('d', paths[i]); l.classList.toggle('flowing', !!moving); });
      body.setAttribute('cx', bx.toFixed(2)); core.setAttribute('cx', bx.toFixed(2));
      body.setAttribute('r', (7 - press.x * 1).toFixed(2));
      btn.classList.toggle('on-b', p.x >= 0.5);
    }
    function set(next, silent) {
      on = next; btn.setAttribute('aria-checked', String(on));
      p.to(on ? 1 : 0); d.kick();
      if (!silent && onChange) onChange(on);
    }
    btn.addEventListener('click', () => { if (!btn.disabled) set(!on); });
    btn.addEventListener('pointerdown', () => { press.to(1); d.kick(); });
    const up = () => { press.to(0); d.kick(); };
    btn.addEventListener('pointerup', up); btn.addEventListener('pointerleave', up);
    apply(false);
    return { set, get: () => on, advance: d.advance };
  }

  /* ---------- 方案选择：A 三档旋钮（有止点），B 流线汇聚点在选项间移动 ---------- */
  function selector(root, opt) {
    const items = opt.items;
    root.classList.add('lsel');
    root.setAttribute('role', 'radiogroup');
    root.setAttribute('aria-label', opt.label || '方案');
    const ANG = [-48, 0, 48];
    root.innerHTML = `
      <span class="lsel-a" aria-hidden="true"><span class="dial"><i class="tick t0"></i><i class="tick t1"></i><i class="tick t2"></i>
        <span class="knob"><i class="knurl"></i><i class="ptr"></i></span></span></span>
      <svg class="lsel-b" aria-hidden="true"></svg>
      <span class="opts">${items.map((it, i) => `<button type="button" role="radio" aria-checked="${i === opt.value}" tabindex="${i === opt.value ? 0 : -1}"><b>${i + 1}</b>${it.label}</button>`).join('')}</span>`;
    const btns = [...root.querySelectorAll('.opts button')];
    const svg = root.querySelector('.lsel-b');
    let idx = opt.value;
    const d = driver(apply);
    const pos = d.add(new Spring(idx, cfgFor()));
    function apply(moving) {
      root.style.setProperty('--ang', (ANG[0] + (ANG[2] - ANG[0]) * (pos.x / (items.length - 1))).toFixed(2) + 'deg');
      // B：四条流线贯穿整排选项，在当前位置汇聚成束
      const ow = root.querySelector('.opts');
      const w = ow.offsetWidth, h = 14;
      if (!w) return;
      svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
      const cx = btns.map((b) => b.offsetLeft + b.offsetWidth / 2);
      const k = Math.max(0, Math.min(items.length - 1, pos.x)), i0 = Math.floor(k), f = k - i0;
      const bx = cx[i0] + ((cx[Math.min(cx.length - 1, i0 + 1)] || cx[i0]) - cx[i0]) * f;
      const paths = flowPaths(w, [3, 5.7, 8.3, 11], bx, { r: 22, amp: 0.92, mode: 'pinch', yc: 7 });
      if (svg.childNodes.length !== 4) { svg.innerHTML = ''; paths.forEach(() => svgEl('path', { class: 'fl' }, svg)); }
      [...svg.childNodes].forEach((pth, i) => { pth.setAttribute('d', paths[i]); pth.classList.toggle('flowing', !!moving); });
    }
    function select(i, focus, silent) {
      if (i < 0 || i >= items.length) return;
      idx = i;
      btns.forEach((b, k) => { b.setAttribute('aria-checked', String(k === i)); b.tabIndex = k === i ? 0 : -1; });
      pos.to(i); d.kick();
      if (focus) btns[i].focus();
      if (!silent && opt.onChange) opt.onChange(i);
    }
    btns.forEach((b, i) => b.addEventListener('click', () => select(i)));
    root.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowRight' || e.key === 'ArrowDown') { e.preventDefault(); select((idx + 1) % items.length, true); }
      if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') { e.preventDefault(); select((idx - 1 + items.length) % items.length, true); }
    });
    // A：拖动旋钮转到止点
    const knob = root.querySelector('.lsel-a');
    let dragX = null;
    knob.addEventListener('pointerdown', (e) => { dragX = e.clientX; knob.setPointerCapture(e.pointerId); });
    knob.addEventListener('pointermove', (e) => { if (dragX === null) return; const dx = e.clientX - dragX; if (Math.abs(dx) > 18) { select(Math.max(0, Math.min(items.length - 1, idx + Math.sign(dx)))); dragX = e.clientX; } });
    knob.addEventListener('pointerup', () => { if (dragX !== null && Math.abs(0) < 1) dragX = null; });
    knob.addEventListener('click', () => select((idx + 1) % items.length));
    new ResizeObserver(() => apply(false)).observe(root);
    apply(false);
    return { select: (i, silent) => select(i, false, silent), get value() { return idx; }, advance: d.advance };
  }

  /* ---------- 推杆（教学页演示速度）：A 金属推子在凹槽里；B 流线在推子处分开 ---------- */
  function fader(root, opt) {
    const { min, max, step, value, label, fmt, onChange } = opt;
    root.classList.add('lfd');
    const id = 'fd' + Math.random().toString(36).slice(2, 6);
    root.innerHTML = `<label for="${id}">${label}</label><span class="lfd-box"><span class="lfd-a" aria-hidden="true"><i class="slot"></i><i class="cap"><i class="grip"></i></i></span>
      <svg class="lfd-b" aria-hidden="true"></svg><input id="${id}" type="range" min="${min}" max="${max}" step="${step}" value="${value}"></span><output for="${id}">${fmt(value)}</output>`;
    const input = root.querySelector('input'), out = root.querySelector('output'), svg = root.querySelector('.lfd-b');
    const d = driver(apply);
    const v = d.add(new Spring((value - min) / (max - min), cfgFor()));
    function apply(moving) {
      root.style.setProperty('--v', v.x.toFixed(4));
      const box = root.querySelector('.lfd-box'), w = box.offsetWidth;
      if (!w) return;
      svg.setAttribute('viewBox', `0 0 ${w} 24`);
      const bx = 10 + v.x * (w - 20);
      const ps = flowPaths(w, [8, 12, 16], bx, { r: 9, amp: 5, mode: 'split', yc: 12 });
      if (svg.childNodes.length !== 4) { svg.innerHTML = ''; ps.forEach(() => svgEl('path', { class: 'fl' }, svg)); svgEl('ellipse', { class: 'fl-body', cy: 12, rx: 6, ry: 6 }, svg); }
      ps.forEach((pd, i) => { svg.childNodes[i].setAttribute('d', pd); svg.childNodes[i].classList.toggle('flowing', !!moving); });
      svg.childNodes[3].setAttribute('cx', bx.toFixed(2));
    }
    input.addEventListener('input', () => { const nv = Number(input.value); out.textContent = fmt(nv); v.to((nv - min) / (max - min)); d.kick(); if (onChange) onChange(nv); });
    new ResizeObserver(() => apply(false)).observe(root);
    apply(false);
    return { input };
  }

  /* ---------- 导航：A 选中项是按下去的实体键 + 指示灯；B 三条流线从左侧汇入选中项 ---------- */
  function nav(root, opt) {
    root.classList.add('lnav');
    root.setAttribute('role', 'radiogroup');
    root.setAttribute('aria-label', opt.label);
    root.innerHTML = `<svg class="lnav-b" viewBox="0 0 24 40" aria-hidden="true"><path class="fl" d="M0 8C10 8 14 20 24 20"/><path class="fl" d="M0 20H24"/><path class="fl" d="M0 32C10 32 14 20 24 20"/></svg>` +
      opt.items.map((it, i) => `<button type="button" role="radio" aria-checked="${i === opt.value}" tabindex="${i === opt.value ? 0 : -1}">${it.html}</button>`).join('');
    const btns = [...root.querySelectorAll('button')];
    let idx = opt.value;
    function place() { const b = btns[idx]; root.style.setProperty('--ny', (b.offsetTop + b.offsetHeight / 2 - 20) + 'px'); }
    function select(i, focus) {
      idx = i; btns.forEach((b, k) => { b.setAttribute('aria-checked', String(k === i)); b.tabIndex = k === i ? 0 : -1; });
      place(); if (focus) btns[i].focus(); if (opt.onChange) opt.onChange(opt.items[i].value, i);
    }
    btns.forEach((b, i) => b.addEventListener('click', () => select(i)));
    root.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') { e.preventDefault(); select((idx + 1) % btns.length, true); }
      if (e.key === 'ArrowUp') { e.preventDefault(); select((idx - 1 + btns.length) % btns.length, true); }
    });
    new ResizeObserver(place).observe(root);
    requestAnimationFrame(place);
    return { select: (v) => select(opt.items.findIndex((it) => it.value === v)) };
  }

  window.WM.LC = { button, toggle, selector, fader, nav, flowPaths, roundRectPath };
})();
