/* 同一个使用故事（所有方向共用）：周一上午，用户开着 7 个窗口，按 Ctrl+Alt+A 排布。
 * 坐标是物理像素，屏幕 2560×1440、任务栏 48 → 工作区 2560×1392。全部是自建假数据与原创应用。
 * 身份设计：同应用多窗靠编号（①②）+ 文档名；密集小窗靠图标 + 简名；隐私窗从第一帧只有图标、名称与盾牌。 */
(function () {
  'use strict';
  const WORK = { w: 2560, h: 1392 };

  const APPS = {
    ink: { name: '墨稿', icon: 'ink', kind: 'doc' },
    tour: { name: '游览', icon: 'tour', kind: 'browser' },
    stack: { name: '栈台', icon: 'stack', kind: 'terminal' },
    whisper: { name: '私语', icon: 'whisper', kind: 'chat', privacy: true },
    timer: { name: '计时', icon: 'timer', kind: 'mini' },
    note: { name: '便签', icon: 'note', kind: 'note' },
  };

  // 内容是自建的，看起来像真文档；隐私窗不定义任何内容字段。
  const WINDOWS = [
    { id: 'w1', no: 1, app: 'ink', title: '周报 · 第 50 周', dup: 1,
      doc: { h: '第 50 周工作周报', p: ['一、窗口适配：终端按 120 列装下，浏览器读站点表，命中缓存后 80 ms 内恢复。',
        '二、排布预览：Top-3 方案可以随时切换、取消，确认后才真正移动窗口。',
        '三、下周：教学页与设置页的玻璃控件，先做满配再拆开关。'], tag: '已保存' },
      from: [140, 130, 1180, 860] },
    { id: 'w2', no: 2, app: 'ink', title: '需求草案', dup: 2,
      doc: { h: '多窗排布 · 需求草案', p: ['目标：一次按键，散乱的窗口落进互不遮挡的格子。',
        '约束：隐私窗不截图；动画不推迟真实落位；Esc 立即回原位。'], tag: '草稿' },
      from: [880, 260, 1000, 780] },
    { id: 'w3', no: 3, app: 'tour', title: '站点统计 · 本周访问', url: 'stats.example/weekly',
      chart: [32, 41, 38, 52, 47, 61, 58, 66, 72, 69, 78, 84], from: [1320, 96, 1100, 880] },
    { id: 'w4', no: 4, app: 'stack', title: 'build', term: ['> cargo test --workspace', '   Compiling wm-core v0.4.0',
      '   running 128 tests', 'test layout::split ... ok', 'test layout::envelope ... ok', 'test result: ok. 128 passed'],
      from: [300, 780, 920, 540] },
    { id: 'w5', no: 5, app: 'whisper', title: '私语', from: [1640, 640, 700, 660] },
    { id: 'w6', no: 6, app: 'timer', title: '25:00', from: [2230, 150, 260, 190] },
    { id: 'w7', no: 7, app: 'note', title: '买牛奶', from: [2150, 1060, 300, 240] },
  ];

  // Top-3 方案（求解器输出的样子）；名称面向用户，说明这套排布为谁优先。
  const SCHEMES = [
    { id: 's1', name: '写作优先', score: 0.92, place: {
      w1: [0, 0, 1152, 1392], w3: [1152, 0, 768, 832], w4: [1152, 832, 768, 560],
      w2: [1920, 0, 640, 616], w5: [1920, 616, 640, 576], w6: [1920, 1192, 320, 200], w7: [2240, 1192, 320, 200] } },
    { id: 's2', name: '双稿对照', score: 0.88, place: {
      w1: [0, 0, 960, 1392], w2: [960, 0, 960, 1392], w3: [1920, 0, 640, 560], w4: [1920, 560, 640, 400],
      w5: [1920, 960, 640, 232], w6: [1920, 1192, 320, 200], w7: [2240, 1192, 320, 200] } },
    { id: 's3', name: '浏览为主', score: 0.81, place: {
      w3: [0, 0, 1536, 1392], w1: [1536, 0, 1024, 696], w2: [1536, 696, 512, 496], w4: [2048, 696, 512, 496],
      w5: [1536, 1192, 640, 200], w6: [2176, 1192, 192, 200], w7: [2368, 1192, 192, 200] } },
  ];

  window.WM = window.WM || {};
  window.WM.STORY = { WORK, APPS, WINDOWS, SCHEMES, HOTKEY: 'Ctrl + Alt + A' };
})();
