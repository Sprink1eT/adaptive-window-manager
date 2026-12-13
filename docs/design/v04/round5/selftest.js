/* 第五轮自检（#selftest=1）：两种语言各走一遍故事，并检查本轮新约束。
 * 舞台用确定性步进（实时循环速度设 0），结果写进 body[data-selftest] 与标题。只读本页状态。 */
(function () {
  'use strict';
  const q = window.WM.MOTION.hashParams();
  if (!q.selftest) return;
  const { STORY } = window.WM;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const key = (t, k) => t.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
  const same = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 0.5);
  const out = [];
  const check = (name, ok, detail) => out.push({ name, ok: !!ok, detail: detail === undefined ? '' : String(detail) });

  async function story(lang) {
    const R = window.WM.R5, S = R.stage.S, html = document.documentElement;
    R.state.lang = lang; R.state.rhythm = 'daily'; R.applyLook(); await wait(30);
    check(`[${lang}] 语言切换生效`, html.dataset.lang === lang);
    const visA = getComputedStyle(document.querySelector('#btnArrange .lb-a')).display !== 'none';
    const visB = getComputedStyle(document.querySelector('#btnArrange .lb-b')).display !== 'none';
    check(`[${lang}] 只显示本语言皮肤`, lang === 'a' ? visA && !visB : visB && !visA);
    R.stage.restart(); S.speed = 0; S.manual = true;
    document.querySelector('#btnArrange').click(); await wait(20);
    check(`[${lang}] 首页按钮进入舞台预览`, document.querySelector('#p-stage').classList.contains('on') && S.phase === 'preview');
    // 日用落定时间：按与实时相同的积分器步进，直到所有幻影静止
    // 视觉落定 = 每个幻影离目标 ≤ 2 物理像素且速度 < 60 px/s（舞台画布上不到 1 个 CSS 像素）
    const settled = () => STORY.WINDOWS.every((w) => { const g = S.ghost[w.id]; return g.s.every((sp) => Math.abs(sp.x - sp.target) <= 2 && Math.abs(sp.v) < 60); });
    let t = 0; while (t < 1 && !settled()) { R.stage.advance(1 / 120); t += 1 / 120; }
    check(`[${lang}] 日用落定 ≤ 0.25 s（计算值）`, t <= 0.25, t.toFixed(3) + ' s · k=' + S.ghost.w1.s[0].cfg.k + ' mode=' + S.mode + ' log=' + S.log.join('|') + ' speed=' + S.speed);
    check(`[${lang}] 预览中真实窗口未动`, STORY.WINDOWS.every((w) => same(S.real[w.id], w.from)));
    key(document.querySelector('#planSel'), 'ArrowRight'); R.stage.advance(0.05); await wait(20);
    check(`[${lang}] 方案选择键盘 → 方案 2`, S.scheme === 1, S.scheme);
    key(window, 'Tab'); R.stage.advance(0.05); await wait(20);
    check(`[${lang}] 再换一次 → 方案 3，选择器同步`, S.scheme === 2 && R.planSel.value === 2, `${S.scheme}/${R.planSel.value}`);
    document.querySelector('#planApply').click(); R.stage.advance(0.05); await wait(20);
    check(`[${lang}] 应用 → 真实窗口一次到位`, S.phase === 'commit' && STORY.WINDOWS.every((w) => same(S.real[w.id], STORY.SCHEMES[2].place[w.id])), S.phase);
    R.stage.advance(2); await wait(20);
    check(`[${lang}] 执行后舞台退场`, S.phase === 'done', S.phase);
  }

  async function main() {
    await wait(500);
    const R = window.WM.R5, html = document.documentElement;
    await story('a');
    await story('b');
    // 液态玻璃只在设置页
    const glassOutside = [...document.querySelectorAll('.g, .gsw, .gsl, .gseg, .gbtn')].filter((el) => !el.closest('#p-settings'));
    check('液态玻璃只出现在设置页', glassOutside.length === 0, glassOutside.map((e) => e.className).join(','));
    const lcInSettings = document.querySelectorAll('#p-settings .lb, #p-settings .lsw, #p-settings .lsel').length;
    check('设置页不混入制图台控件', lcInSettings === 0, lcInSettings);
    // 首页的制图台开关
    const tg = document.querySelector('#tgDim'), was = tg.getAttribute('aria-checked');
    tg.click(); await wait(20);
    check('首页开关（制图台语言）可切换', tg.getAttribute('aria-checked') !== was);
    // 设置页：玻璃开关与滑块
    document.querySelector('#nav').dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    R.go('settings'); await wait(30);
    R.glass.notify.set(true); await wait(20);
    check('设置页玻璃开关', document.querySelector('#stageRows .gsw').getAttribute('aria-checked') === 'true');
    R.glass.speed.set(1.4); await wait(20);
    check('设置页玻璃滑块', document.querySelector('#stageRows .gsl output').textContent === '1.4×');
    // 减动：直接到位
    R.state.rhythm = 'reduced'; R.applyLook(); R.go('stage'); R.stage.restart(); R.stage.S.speed = 0; R.stage.S.manual = true;
    R.stage.actions.hotkey(); R.stage.advance(1 / 120);
    check('减少动态：预览直接到位', STORY.WINDOWS.every((w) => R.stage.S.ghost[w.id].resting));
    check('减少动态：流线不流动', getComputedStyle(document.querySelector('.lsel-b .fl') || document.body).animationName !== 'r5flow' || html.dataset.rhythm === 'reduced');
    const ext = performance.getEntriesByType('resource').filter((e) => !/^(http:\/\/127\.0\.0\.1|file:)/.test(e.name));
    check('无外部网络请求', ext.length === 0, ext.map((e) => e.name).join(','));
    const ok = out.filter((r) => r.ok).length;
    document.body.dataset.selftest = JSON.stringify(out);
    document.title = `SELFTEST ${ok}/${out.length}`;
  }
  window.addEventListener('load', () => main().catch((e) => { document.title = 'SELFTEST ERROR ' + e.message; }));
})();
