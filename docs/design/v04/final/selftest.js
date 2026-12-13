/* 样片自检（#selftest=1）：用真实的事件处理路径走一遍主要交互，结果写进 body[data-selftest] 与标题。
 * 只检查本页状态，不碰任何真实窗口；由 tools/selftest.ps1 在无头 Edge 里读回。 */
(function () {
  'use strict';
  const q = window.WM.MOTION.hashParams();
  if (!q.selftest) return;
  const { STORY } = window.WM;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const key = (target, k) => target.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
  const out = [];
  const check = (name, ok, detail) => out.push({ name, ok: !!ok, detail: detail === undefined ? '' : String(detail) });
  const same = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 0.5);

  async function main() {
    await wait(400);
    const app = window.WM.APP, S = app.stage.S, html = document.documentElement;
    // 确定性驱动：把实时帧循环的速度设为 0（rAF 即使跑也不推进），由测试按固定步长推进舞台时间；
    // 这样无头模式和真浏览器得到同一组结果
    S.speed = 0;
    let advErr = '';
    const pass = async (ms) => { try { app.stage.advance(ms / 1000); } catch (e) { advErr = advErr || e.message; } await wait(ms); };
    check('驱动方式', true, '确定性步进（实时循环冻结）');
    // 导航：方向键在单个 Tab 停靠点里移动
    key(document.querySelector('#nav'), 'ArrowDown'); await wait(60);
    check('导航方向键 → 排布舞台', document.querySelector('#p-stage').classList.contains('on'));
    // 热键 → 预览；真实窗口不动
    key(window, 'a'); await pass(80);
    check('热键进入预览', S.phase === 'preview' && S.scheme === 0, S.phase);
    check('预览中真实窗口未移动', STORY.WINDOWS.every((w) => same(S.real[w.id], w.from)));
    check('方案卡可操作', document.querySelector('#plancard').dataset.live === '1' && !document.querySelector('#planApply').disabled, 'live=' + document.querySelector('#plancard').dataset.live + ' dis=' + document.querySelector('#planApply').disabled + ' cw=' + app.stage.S.t.toFixed(2));
    key(window, 'Tab'); await pass(40);
    check('Tab → 下一方案', S.scheme === 1, S.scheme);
    key(window, '3'); await pass(40);
    check('数字键直选方案 3', S.scheme === 2, S.scheme);
    // 运动中打断：幻影目标立即改向，不跳变
    const before = S.ghost.w1.value.slice();
    key(window, 'Tab'); await wait(16);
    const rm = S.mode === 'reduced';
    check(rm ? '减动：换方案直接到位' : '运动中换方案：目标改向且位置连续', same(S.ghost.w1.s.map((s) => s.target), STORY.SCHEMES[0].place.w1) && (rm ? same(S.ghost.w1.value, STORY.SCHEMES[0].place.w1) : Math.abs(S.ghost.w1.value[0] - before[0]) < 600));
    key(window, 'Escape'); await pass(40);
    check('Esc 取消', rm ? S.phase === 'desk' : S.phase === 'cancel', S.phase);
    check('取消后真实窗口从未移动', STORY.WINDOWS.every((w) => same(S.real[w.id], w.from)));
    await pass(1600);
    check('取消动画结束回到桌面', S.phase === 'desk', S.phase + ' scrim=' + S.scrim.x.toFixed(3) + '→' + S.scrim.target + ' rest=' + STORY.WINDOWS.filter((w) => S.ghost[w.id].resting).length + ' w1=' + S.ghost.w1.value.map(Math.round).join(',') + ' tgt=' + S.ghost.w1.s.map((s) => Math.round(s.target)).join(','));
    // 热键连按 5 次：第一次打开，后四次循环 → 方案 (0+4)%3 = 1
    for (let i = 0; i < 5; i++) { key(window, 'a'); await pass(30); }
    check('热键连按 5 次 = 方案 2（不排队、不重播入场）', S.phase === 'preview' && S.scheme === 1, `${S.phase}/${S.scheme}`);
    key(window, 'Enter'); await pass(40);
    check('Enter 执行', S.phase === 'commit', S.phase);
    check('执行后真实窗口一次到位', STORY.WINDOWS.every((w) => same(S.real[w.id], STORY.SCHEMES[1].place[w.id])));
    key(window, 'Tab'); await wait(30);
    check('执行中再按键被忽略', S.phase === 'commit' || S.phase === 'done', S.phase);
    // 隐私窗：数据里就没有任何内容字段
    const w5 = STORY.WINDOWS.find((w) => w.id === 'w5');
    check('隐私窗无内容字段', !w5.doc && !w5.term && !w5.chart && !w5.url);
    // 设置页
    key(document.querySelector('#nav'), 'ArrowDown'); await wait(30); key(document.querySelector('#nav'), 'ArrowDown'); await wait(60);
    check('导航到设置', document.querySelector('#p-settings').classList.contains('on'));
    const m0 = html.dataset.material;
    key(document.querySelector('#mats'), 'ArrowRight'); await wait(40);
    check('材质单选方向键切换', html.dataset.material !== m0, `${m0} → ${html.dataset.material}`);
    key(document.querySelector('#mats'), 'ArrowLeft'); await wait(40);
    const sw = document.querySelector('#sysRows .gsw');
    const rm0 = html.dataset.rm;
    sw.click(); await wait(40);
    check('开关点击切换减少动态', sw.getAttribute('aria-checked') === String(rm0 !== '1') && html.dataset.rm !== rm0, rm0 + ' → ' + html.dataset.rm);
    sw.click(); await wait(40);
    check('开关再点恢复', html.dataset.rm === rm0);
    const inp = document.querySelector('#stageRows input[type=range]');
    inp.value = '1.4'; inp.dispatchEvent(new Event('input')); await wait(40);
    check('滑块改舞台速度', Math.abs(S.speed - 1.4) < 1e-6 && inp.closest('.gsl').querySelector('output').textContent === '1.4×', S.speed);
    const seg = document.querySelector('#appearanceRows .gseg');
    const idx = () => [...seg.querySelectorAll('.opts button')].findIndex((x) => x.getAttribute('aria-checked') === 'true');
    const i0 = idx();
    key(seg, 'ArrowRight'); await wait(40);
    check('主题分段方向键', idx() === (i0 + 1) % 3, i0 + ' → ' + idx() + '（' + html.dataset.theme + '）');
    const opt = [...document.querySelectorAll('#appearanceRows .gseg')][1];
    key(opt, 'Home'); await wait(40);
    check('控件光学 Home → 平面', html.dataset.optics === 'flat', html.dataset.optics);
    // 外部请求：资源计时里只能有本机回环地址
    const ext = performance.getEntriesByType('resource').filter((e) => !/^http:\/\/127\.0\.0\.1/.test(e.name));
    check('无外部网络请求', ext.length === 0, ext.map((e) => e.name).join(','));
    check('步进无异常', !advErr, advErr);
    const ok = out.filter((r) => r.ok).length;
    document.body.dataset.selftest = JSON.stringify(out);
    document.title = `SELFTEST ${ok}/${out.length}`;
  }
  window.addEventListener('load', () => main().catch((e) => { document.title = 'SELFTEST ERROR ' + e.message; }));
})();
