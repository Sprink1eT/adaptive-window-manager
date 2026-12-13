/* 第六轮界面层清理：舞台语言不外溢。
 * - 首页的线稿示意（编号圈、剖面线）换成普通的窗口列表；
 * - “排布舞台”不再是应用内页面（舞台只出现在桌面上），从导航移除；
 * - 教学页的线稿插图换成明确的“舞台画框”：框内放舞台片段，框外是普通界面。 */
(function () {
  'use strict';
  const { STORY, ICONS } = window.WM;
  const $ = (s) => document.querySelector(s);

  // 首页：窗口列表（图标 + 名称 + 尺寸），不画任何线稿
  const board = $('#mini');
  if (board) {
    const list = document.createElement('div'); list.className = 'winlist';
    list.innerHTML = STORY.WINDOWS.map((w) => {
      const app = STORY.APPS[w.app];
      return `<div class="wl-row">${ICONS.appSvg(w.app, 'wl-ico')}<span class="wl-name">${app.name}${app.privacy ? '' : ' · ' + w.title}</span><span class="wl-size">${w.from[2]} × ${w.from[3]}</span>${app.privacy ? '<span class="wl-tag">受保护</span>' : ''}</div>`;
    }).join('');
    board.replaceWith(list);
  }
  const badge = $('#langBadge'); if (badge) badge.textContent = '';

  // 导航：去掉“排布舞台”
  document.querySelectorAll('#nav button').forEach((b) => { if (b.textContent.includes('排布舞台')) b.remove(); });

  // 教学：三张卡片的插图换成舞台画框（静帧取自第六轮样片），并给一个打开舞台播放器的链接
  const frames = [['frames/m5-c.png', '单窗口适配 · 日用'], ['frames/m2-c.png', '多窗口排布 · 预览'], ['frames/m3-c.png', '换方案 · 编号跟着窗口走']];
  document.querySelectorAll('#p-learn .step').forEach((step, i) => {
    const svg = step.querySelector('svg'); if (!svg || !frames[i]) return;
    const fig = document.createElement('figure'); fig.className = 'stageframe';
    fig.innerHTML = `<img src="${frames[i][0]}" alt="${frames[i][1]}的舞台画面"><figcaption>舞台片段 · ${frames[i][1]}</figcaption>`;
    svg.replaceWith(fig);
  });
  const demo = $('#btnDemo');
  if (demo) {
    const a = document.createElement('a'); a.className = 'framelink'; a.href = '../index.html#route=c&scene=multi&rhythm=full'; a.textContent = '在舞台画框里播放完整演示';
    demo.replaceWith(a);
  }
})();
