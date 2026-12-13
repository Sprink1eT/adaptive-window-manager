/* 动效基础：弹簧（可打断、保留速度）、确定性步进（截关键帧用）、缓动。
 * 为什么用弹簧：方案切换、取消随时会打断正在进行的运动，弹簧从“当前位置 + 当前速度”接着走，不会跳。 */
(function () {
  'use strict';
  const DT = 1 / 120;

  class Spring {
    constructor(value, cfg) { this.x = value; this.v = 0; this.target = value; this.cfg = cfg; }
    to(target, cfg) { this.target = target; if (cfg) this.cfg = cfg; }
    snap(value) { this.x = value; this.v = 0; this.target = value; }
    step(dt) {
      // 半隐式欧拉，固定小步长保证同一输入同一输出（截图可复现）
      let left = dt;
      while (left > 1e-9) {
        const h = Math.min(DT, left);
        const a = -this.cfg.k * (this.x - this.target) - this.cfg.c * this.v;
        this.v += a * h;
        this.x += this.v * h;
        left -= h;
      }
      if (Math.abs(this.x - this.target) < 0.05 && Math.abs(this.v) < 0.5) { this.x = this.target; this.v = 0; }
    }
    get resting() { return this.x === this.target && this.v === 0; }
  }

  /* 矩形弹簧：x、y、w、h 四个分量共用一组参数。 */
  class RectSpring {
    constructor(r, cfg) { this.s = r.map((v) => new Spring(v, cfg)); }
    to(r, cfg) { this.s.forEach((s, i) => s.to(r[i], cfg)); }
    snap(r) { this.s.forEach((s, i) => s.snap(r[i])); }
    step(dt) { this.s.forEach((s) => s.step(dt)); }
    get value() { return this.s.map((s) => s.x); }
    get speed() { return Math.hypot(this.s[0].v, this.s[1].v); }
    get resting() { return this.s.every((s) => s.resting); }
  }

  const clamp01 = (t) => Math.max(0, Math.min(1, t));
  const ease = {
    linear: (t) => clamp01(t),
    out: (t) => 1 - Math.pow(1 - clamp01(t), 3),
    inOut: (t) => { t = clamp01(t); return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; },
    in: (t) => Math.pow(clamp01(t), 3),
  };
  const lerp = (a, b, t) => a + (b - a) * t;
  const lerpRect = (a, b, t) => a.map((v, i) => lerp(v, b[i], t));

  /* 读地址参数：#t=1.2 冻结在某一时刻（截关键帧），其余是样片开关。 */
  function hashParams() {
    const out = {};
    location.hash.replace(/^#/, '').split('&').filter(Boolean).forEach((kv) => {
      const [k, v] = kv.split('=');
      out[decodeURIComponent(k)] = v === undefined ? '1' : decodeURIComponent(v);
    });
    return out;
  }

  window.WM = window.WM || {};
  window.WM.MOTION = { Spring, RectSpring, ease, lerp, lerpRect, clamp01, hashParams, DT };
})();
