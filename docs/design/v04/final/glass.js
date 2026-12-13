/* 玻璃量具控制器。每个控件一个“动词”：按（按钮）、翻（开关）、滑（滑块）、走（分段 / 导航）。
 * 约定：动画只在弹簧没停时跑，静止时不占帧；减少动态时一律直接到位；键盘与指针结果一致。 */
(function () {
  'use strict';
  const { TOKENS: T, MOTION } = window.WM;
  const { Spring } = MOTION;
  const env = { reduced: () => document.documentElement.dataset.rm === '1', flat: () => { const d = document.documentElement.dataset; return d.hc === '1' || d.transp === 'off' || d.optics === 'flat'; }, lite: () => document.documentElement.dataset.optics === 'lite' };

  /* 统一的弹簧驱动：注册若干弹簧和一个 apply 回调，有运动才排帧。 */
  function driver(apply) {
    const springs = [];
    let raf = 0, last = 0;
    function tick(now) {
      const dt = Math.min(0.05, (now - last) / 1000); last = now;
      springs.forEach((s) => s.step(dt));
      apply();
      raf = springs.every((s) => s.resting) ? 0 : requestAnimationFrame(tick);
    }
    return {
      add(s) { springs.push(s); return s; },
      kick() { if (env.reduced()) { springs.forEach((s) => s.snap(s.target)); apply(); return; } if (!raf) { last = performance.now(); raf = requestAnimationFrame(tick); } },
    };
  }

  /* 指针高光：所有 .g 元素的 --mx/--my 跟随指针。 */
  function specular(root) {
    root.addEventListener('pointermove', (e) => {
      const el = e.target.closest && e.target.closest('.g'); if (!el) return;
      const r = el.getBoundingClientRect();
      el.style.setProperty('--mx', `${((e.clientX - r.left) / r.width) * 100}%`);
      el.style.setProperty('--my', `${((e.clientY - r.top) / r.height) * 100}%`);
    });
  }

  // ---------- 开关 ----------
  function trackMarkup() { return '<span class="fill"></span><span class="mk-on"></span><span class="mk-off"></span><span class="tk"></span>'; }
  function GSwitch(btn, onChange) {
    btn.classList.add('gsw');
    btn.setAttribute('role', 'switch');
    btn.innerHTML = `<span class="trk">${trackMarkup()}</span><span class="knob"><span class="clone">${trackMarkup()}</span><span class="frost"></span><span class="rim"></span></span>`;
    let on = btn.getAttribute('aria-checked') === 'true';
    const d = driver(apply);
    const p = d.add(new Spring(on ? 1 : 0, T.spring.spatial));
    const s = d.add(new Spring(1, T.spring.press));
    let lastP = p.x;
    function apply() {
      const v = (p.x - lastP) * 60; lastP = p.x;
      const flat = env.flat();
      const sx = flat || env.reduced() ? 1 : 1 + Math.min(0.25, Math.abs(v) * 0.12);
      btn.style.setProperty('--p', p.x.toFixed(4));
      btn.style.setProperty('--s', (flat || env.lite() ? 1 : s.x).toFixed(4));
      btn.style.setProperty('--sx', sx.toFixed(4));
      // 磨砂度：静止 0.9（白药丸），鼓起时降到 0.12（看得见底下被放大的轨道）
      btn.style.setProperty('--frost', flat ? 1 : Math.max(0.12, 0.9 - (s.x - 1) * 1.4).toFixed(3));
      if (s.target > 1 && Math.abs(p.x - p.target) < 0.02) s.to(1);
    }
    function set(next, silent) {
      on = next; btn.setAttribute('aria-checked', String(on));
      p.to(on ? 1 : 0); s.to(T.glass.lensScale * 0.95); d.kick();
      if (!silent && onChange) onChange(on);
    }
    btn.addEventListener('click', () => { if (!btn.disabled) set(!on); });
    // 按住即开镜（不松手也能看到透镜）
    btn.addEventListener('pointerdown', () => { if (!btn.disabled) { s.to(T.glass.lensScale * 0.8); d.kick(); } });
    btn.addEventListener('pointerleave', () => { if (Math.abs(p.x - p.target) < 0.02) { s.to(1); d.kick(); } });
    apply();
    return { set, get: () => on };
  }

  // ---------- 滑块 ----------
  function GSlider(root, opt) {
    const { min, max, step, value, label, fmt, ticks, onChange, hideLabel } = opt;
    root.classList.add('gsl');
    const id = 'sl-' + Math.random().toString(36).slice(2, 7);
    const tickSvg = (w) => {
      let s = '';
      const n = Math.round((max - min) / step);
      for (let i = 0; i <= n; i++) {
        const x = (i / n) * (w - 30) + 15, v = min + i * step, major = ticks.includes(+v.toFixed(3));
        s += `<line x1="${x.toFixed(1)}" x2="${x.toFixed(1)}" y1="0" y2="${major ? 7 : 4}"/>`;
        if (major) s += `<text x="${x.toFixed(1)}" y="20" text-anchor="middle">${fmt(v)}</text>`;
      }
      return `<svg viewBox="0 0 ${w} 24" preserveAspectRatio="none" aria-hidden="true">${s}</svg>`;
    };
    root.innerHTML = `<div class="head"><label for="${id}"${hideLabel ? ' class="sr-only"' : ''}>${label}</label><output for="${id}">${fmt(value)}</output></div>
      <div class="box"><div class="ruler"></div><div class="thumb"><div class="clone"></div><i class="frost"></i><i class="rim"></i></div>
      <input id="${id}" type="range" min="${min}" max="${max}" step="${step}" value="${value}"></div>`;
    const box = root.querySelector('.box'), input = root.querySelector('input'), out = root.querySelector('output');
    const ruler = root.querySelector('.ruler'), clone = root.querySelector('.thumb .clone');
    function build() {
      const w = Math.round(box.clientWidth || 300);
      root.style.setProperty('--w', w + 'px');
      const html = `<div class="gsl-rail"></div><div class="fill"></div><div class="ticks">${tickSvg(w)}</div>`;
      ruler.innerHTML = html; clone.innerHTML = html;
    }
    const d = driver(apply);
    const frac = (v) => (v - min) / (max - min);
    const v = d.add(new Spring(frac(value), T.spring.spatial));
    const s = d.add(new Spring(1, T.spring.press));
    let lastV = v.x, held = false;
    function apply() {
      const vel = (v.x - lastV) * 60; lastV = v.x;
      const flat = env.flat();
      root.style.setProperty('--v', v.x.toFixed(4));
      root.style.setProperty('--s', (flat || env.lite() ? 1 : s.x).toFixed(4));
      root.style.setProperty('--sx', (flat || env.lite() || env.reduced() ? 1 : 1 + Math.min(0.3, Math.abs(vel) * 0.35)).toFixed(4));
      root.style.setProperty('--frost', flat ? 1 : Math.max(0.1, 0.9 - (s.x - 1) * 1.1).toFixed(3));
    }
    let prev = value;
    input.addEventListener('input', () => {
      const nv = Number(input.value);
      out.style.setProperty('--rolldir', nv > prev ? '6px' : '-6px');
      out.textContent = fmt(nv); out.classList.remove('roll'); void out.offsetWidth; out.classList.add('roll');
      prev = nv; v.to(frac(nv)); d.kick();
      if (!held) { s.to(T.glass.lensScale + 0.2); d.kick(); clearTimeout(input._t); input._t = setTimeout(() => { s.to(1); d.kick(); }, T.motion.slow); }
      if (onChange) onChange(nv);
    });
    input.addEventListener('pointerdown', () => { held = true; s.to(T.glass.lensScale + 0.3); d.kick(); });
    const release = () => { if (!held) return; held = false; s.to(1); d.kick(); };
    input.addEventListener('pointerup', release); input.addEventListener('pointercancel', release); input.addEventListener('blur', release);
    build(); apply();
    new ResizeObserver(() => build()).observe(box);
    return { input, set(nv) { input.value = nv; input.dispatchEvent(new Event('input')); } };
  }

  // ---------- 分段 / 导航 ----------
  function GSeg(root, opt) {
    const vertical = !!opt.vertical;
    root.classList.add('gseg'); if (vertical) root.classList.add('v');
    root.setAttribute('role', 'radiogroup');
    if (opt.label) root.setAttribute('aria-label', opt.label);
    const items = opt.items;
    const btns = items.map((it, i) => `<button type="button" role="radio" aria-checked="${i === opt.value}" tabindex="${i === opt.value ? 0 : -1}" data-v="${it.value}">${it.html}</button>`).join('');
    root.innerHTML = `<div class="opts">${btns}</div><div class="lens"><span class="frost"></span><div class="clone" aria-hidden="true">${items.map((it) => `<button type="button" tabindex="-1">${it.html}</button>`).join('')}</div><span class="rim"></span></div>${vertical ? '<span class="bar"></span>' : ''}`;
    const real = [...root.querySelectorAll('.opts button')];
    const d = driver(apply);
    const X = d.add(new Spring(0, T.spring.spatial)), Y = d.add(new Spring(0, T.spring.spatial));
    const W = d.add(new Spring(60, T.spring.spatial)), H = d.add(new Spring(32, T.spring.spatial));
    const S = d.add(new Spring(1, T.spring.press));
    let idx = opt.value, lx = 0, ly = 0;
    function geom(i) { const b = real[i]; return { x: b.offsetLeft, y: b.offsetTop, w: b.offsetWidth, h: b.offsetHeight }; }
    function apply() {
      const vel = vertical ? (Y.x - ly) * 60 : (X.x - lx) * 60; lx = X.x; ly = Y.x;
      const flat = env.flat();
      const sx = flat || env.reduced() ? 1 : 1 + Math.min(0.22, Math.abs(vel) / 5000);
      root.style.setProperty('--x', X.x.toFixed(2) + 'px'); root.style.setProperty('--y', Y.x.toFixed(2) + 'px');
      root.style.setProperty('--w', W.x.toFixed(2) + 'px'); root.style.setProperty('--h', H.x.toFixed(2) + 'px');
      root.style.setProperty('--s', (flat || env.lite() ? 1 : S.x).toFixed(4));
      root.style.setProperty('--sx', (vertical ? 1 / sx : sx).toFixed(4));
      root.style.setProperty('--frost', flat ? 1 : Math.max(0.15, 0.92 - (S.x - 1) * 4).toFixed(3));
      if (vertical) root.style.setProperty('--rw', root.clientWidth + 'px');
      if (S.target > 1 && Math.abs((vertical ? Y.x - Y.target : X.x - X.target)) < 1.5) S.to(1);
    }
    function select(i, focus, silent) {
      if (i < 0 || i >= real.length) return;
      idx = i;
      real.forEach((b, k) => { b.setAttribute('aria-checked', String(k === i)); b.tabIndex = k === i ? 0 : -1; });
      const g = geom(i);
      X.to(g.x); Y.to(g.y); W.to(g.w); H.to(g.h); S.to(vertical ? 1.04 : 1.14); d.kick();
      if (focus) real[i].focus();
      if (!silent && opt.onChange) opt.onChange(items[i].value, i);
    }
    real.forEach((b, i) => b.addEventListener('click', () => select(i, false)));
    root.addEventListener('keydown', (e) => {
      const fwd = vertical ? 'ArrowDown' : 'ArrowRight', back = vertical ? 'ArrowUp' : 'ArrowLeft';
      if (e.key === fwd) { e.preventDefault(); select((idx + 1) % real.length, true); }
      else if (e.key === back) { e.preventDefault(); select((idx - 1 + real.length) % real.length, true); }
      else if (e.key === 'Home') { e.preventDefault(); select(0, true); }
      else if (e.key === 'End') { e.preventDefault(); select(real.length - 1, true); }
    });
    function place() { const g = geom(idx); X.snap(g.x); Y.snap(g.y); W.snap(g.w); H.snap(g.h); apply(); }
    requestAnimationFrame(place);
    new ResizeObserver(place).observe(root);
    return { select: (v, silent) => select(items.findIndex((it) => it.value === v), false, silent), get value() { return items[idx].value; } };
  }

  window.WM.GLASS = { GSwitch, GSlider, GSeg, specular };
})();
