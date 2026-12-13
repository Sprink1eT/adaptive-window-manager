/* 令牌：颜色、字号、字体、间距、圆角、时长、曲线、弹簧的唯一来源。
 * 其他文件一律读 TOKENS 或 CSS 变量 --wm-*，不写颜色和字号字面量。
 * 颜色以 [r,g,b,a] 存，方便 Canvas 与 CSS 共用；高对比主题全部换成系统颜色关键字。 */
(function () {
  'use strict';
  const rgba = (r, g, b, a = 1) => `rgba(${r},${g},${b},${a})`;

  // 色相只有两组：中性灰阶 + 一个强调色“朱”（印章红偏橙）。应用身份色只给图标底，饱和度压低。
  const light = {
    canvas: rgba(246, 246, 244),        // 窗口纯色底（纯白档用 paper）
    paper: rgba(255, 255, 255),
    ink: rgba(22, 22, 24),
    ink2: rgba(22, 22, 24, 0.62),
    ink3: rgba(22, 22, 24, 0.38),
    ink4: rgba(22, 22, 24, 0.14),
    hair: rgba(22, 22, 24, 0.10),
    hairStrong: rgba(22, 22, 24, 0.22),
    panel: rgba(255, 255, 255, 0.86),   // 不透明面板（在材质上叠一层，保证文字对比）
    panelSolid: rgba(255, 255, 255),
    control: rgba(22, 22, 24, 0.06),
    controlHover: rgba(22, 22, 24, 0.09),
    accent: rgba(222, 72, 40),
    accentInk: rgba(255, 255, 255),
    accentSoft: rgba(222, 72, 40, 0.14),
    accentLine: rgba(222, 72, 40, 0.9),
    focus: rgba(222, 72, 40),
    shadow: rgba(10, 10, 12, 0.18),
    scrim: rgba(250, 250, 248, 0.72),
    glassRim: rgba(255, 255, 255, 0.95),
    glassShade: rgba(0, 0, 0, 0.16),
    glassTint: rgba(255, 255, 255, 0.10),
    glassFringeA: rgba(255, 120, 60, 0.30),
    glassFringeB: rgba(60, 140, 255, 0.30),
    winFrame: rgba(255, 255, 255),
    winTitle: rgba(244, 244, 242),
    winText: rgba(28, 28, 30),
    winMute: rgba(28, 28, 30, 0.45),
    winSkel: rgba(28, 28, 30, 0.12),
    termBg: rgba(28, 30, 34),
    termText: rgba(214, 220, 214),
    termDim: rgba(214, 220, 214, 0.45),
    privateFill: rgba(232, 232, 230),
    privateHatch: rgba(22, 22, 24, 0.10),
    chartA: rgba(222, 72, 40),
    chartB: rgba(22, 22, 24, 0.55),
    wallA: rgba(198, 214, 226), wallB: rgba(236, 214, 196), wallC: rgba(210, 222, 206), wallD: rgba(226, 220, 236),
    clear: rgba(0, 0, 0, 0),
    sheet: rgba(249, 248, 245, 0.94),        // 舞台图纸（几乎不透明，压住桌面杂讯）
    micaTint: rgba(243, 243, 241, 0.80), micaAltTint: rgba(236, 236, 238, 0.62), acrylicTint: rgba(250, 250, 248, 0.58),
    noise: rgba(0, 0, 0, 0.035), solidWhite: rgba(255, 255, 255), solidBlack: rgba(0, 0, 0),
    knob: rgba(255, 255, 255),
    // 第五轮 · A 拟物：金属、按键、木杆、石墨。只用渐变与阴影合成，不用位图
    metalHi: rgba(252, 252, 250), metalMid: rgba(218, 219, 218), metalLo: rgba(172, 174, 174), metalEdge: rgba(112, 114, 116),
    metalShade: rgba(0, 0, 0, 0.24), wellBg: rgba(208, 209, 205), wellShade: rgba(0, 0, 0, 0.30), wellLight: rgba(255, 255, 255, 0.9),
    keyTop: rgba(252, 252, 250), keySide: rgba(196, 197, 193), keyText: rgba(40, 40, 42),
    woodA: rgba(226, 190, 134), woodB: rgba(198, 152, 96), graphite: rgba(52, 54, 58), graphiteSoft: rgba(52, 54, 58, 0.55),
    alu: rgba(226, 228, 230), aluDark: rgba(150, 154, 160), anodize: rgba(40, 42, 46), paperGrain: rgba(120, 100, 60, 0.05),
    // 第五轮 · B 流线：三档线重 + 强调色流线
    flowA: rgba(22, 22, 24, 0.82), flowB: rgba(22, 22, 24, 0.36), flowC: rgba(22, 22, 24, 0.14),
  };
  const dark = {
    canvas: rgba(24, 24, 26),
    paper: rgba(10, 10, 11),
    ink: rgba(238, 238, 236),
    ink2: rgba(238, 238, 236, 0.64),
    ink3: rgba(238, 238, 236, 0.40),
    ink4: rgba(238, 238, 236, 0.14),
    hair: rgba(238, 238, 236, 0.10),
    hairStrong: rgba(238, 238, 236, 0.22),
    panel: rgba(36, 36, 38, 0.84),
    panelSolid: rgba(36, 36, 38),
    control: rgba(238, 238, 236, 0.07),
    controlHover: rgba(238, 238, 236, 0.11),
    accent: rgba(255, 106, 72),
    accentInk: rgba(20, 10, 8),
    accentSoft: rgba(255, 106, 72, 0.18),
    accentLine: rgba(255, 106, 72, 0.92),
    focus: rgba(255, 128, 98),
    shadow: rgba(0, 0, 0, 0.5),
    scrim: rgba(12, 12, 14, 0.74),
    glassRim: rgba(255, 255, 255, 0.55),
    glassShade: rgba(0, 0, 0, 0.45),
    glassTint: rgba(255, 255, 255, 0.06),
    glassFringeA: rgba(255, 120, 60, 0.28),
    glassFringeB: rgba(60, 150, 255, 0.28),
    winFrame: rgba(44, 44, 46),
    winTitle: rgba(36, 36, 38),
    winText: rgba(232, 232, 230),
    winMute: rgba(232, 232, 230, 0.45),
    winSkel: rgba(232, 232, 230, 0.12),
    termBg: rgba(16, 17, 19),
    termText: rgba(206, 214, 206),
    termDim: rgba(206, 214, 206, 0.42),
    privateFill: rgba(52, 52, 54),
    privateHatch: rgba(238, 238, 236, 0.08),
    chartA: rgba(255, 106, 72),
    chartB: rgba(238, 238, 236, 0.55),
    wallA: rgba(38, 56, 72), wallB: rgba(76, 52, 40), wallC: rgba(42, 62, 46), wallD: rgba(58, 48, 76),
    clear: rgba(0, 0, 0, 0),
    sheet: rgba(13, 13, 14, 0.93),
    micaTint: rgba(32, 32, 34, 0.82), micaAltTint: rgba(26, 26, 30, 0.66), acrylicTint: rgba(30, 30, 32, 0.60),
    noise: rgba(255, 255, 255, 0.03), solidWhite: rgba(255, 255, 255), solidBlack: rgba(0, 0, 0),
    knob: rgba(236, 236, 234),
    metalHi: rgba(120, 122, 126), metalMid: rgba(74, 76, 80), metalLo: rgba(44, 46, 50), metalEdge: rgba(18, 18, 20),
    metalShade: rgba(0, 0, 0, 0.6), wellBg: rgba(20, 20, 22), wellShade: rgba(0, 0, 0, 0.7), wellLight: rgba(255, 255, 255, 0.10),
    keyTop: rgba(64, 66, 70), keySide: rgba(28, 28, 30), keyText: rgba(232, 232, 230),
    woodA: rgba(170, 128, 80), woodB: rgba(128, 90, 52), graphite: rgba(210, 212, 216), graphiteSoft: rgba(210, 212, 216, 0.5),
    alu: rgba(132, 136, 142), aluDark: rgba(70, 74, 80), anodize: rgba(16, 17, 19), paperGrain: rgba(255, 255, 255, 0.025),
    flowA: rgba(238, 238, 236, 0.86), flowB: rgba(238, 238, 236, 0.40), flowC: rgba(238, 238, 236, 0.15),
  };
  // 高对比：只用系统颜色关键字，材质、玻璃、阴影、半透明全部关闭（由 theme.js 判定）。
  const hc = {};
  const HC_MAP = {
    canvas: 'Canvas', paper: 'Canvas', ink: 'CanvasText', ink2: 'CanvasText', ink3: 'GrayText', ink4: 'GrayText',
    hair: 'CanvasText', hairStrong: 'CanvasText', panel: 'Canvas', panelSolid: 'Canvas', control: 'ButtonFace',
    controlHover: 'Highlight', accent: 'Highlight', accentInk: 'HighlightText', accentSoft: 'Canvas', accentLine: 'Highlight',
    focus: 'Highlight', shadow: 'Canvas', scrim: 'Canvas', glassRim: 'CanvasText', glassShade: 'Canvas', glassTint: 'Canvas',
    glassFringeA: 'Canvas', glassFringeB: 'Canvas', winFrame: 'Canvas', winTitle: 'Canvas', winText: 'CanvasText',
    winMute: 'GrayText', winSkel: 'GrayText', termBg: 'Canvas', termText: 'CanvasText', termDim: 'GrayText',
    privateFill: 'Canvas', privateHatch: 'GrayText', chartA: 'Highlight', chartB: 'CanvasText',
    wallA: 'Canvas', wallB: 'Canvas', wallC: 'Canvas', wallD: 'Canvas', clear: 'transparent', sheet: 'Canvas',
    micaTint: 'Canvas', micaAltTint: 'Canvas', acrylicTint: 'Canvas', noise: 'transparent', solidWhite: 'Canvas', solidBlack: 'Canvas', knob: 'CanvasText',
    metalHi: 'Canvas', metalMid: 'Canvas', metalLo: 'Canvas', metalEdge: 'CanvasText', metalShade: 'transparent', wellBg: 'Canvas',
    wellShade: 'transparent', wellLight: 'transparent', keyTop: 'ButtonFace', keySide: 'ButtonText', keyText: 'ButtonText',
    woodA: 'Canvas', woodB: 'Canvas', graphite: 'CanvasText', graphiteSoft: 'GrayText', alu: 'Canvas', aluDark: 'CanvasText',
    anodize: 'CanvasText', paperGrain: 'transparent', flowA: 'CanvasText', flowB: 'CanvasText', flowC: 'GrayText',
  };
  Object.keys(light).forEach((k) => { hc[k] = HC_MAP[k] || 'CanvasText'; });

  // 应用身份色：只给图标底，亮暗共用一组（低饱和，避免抢强调色）。
  const app = {
    ink: rgba(38, 70, 120), tour: rgba(36, 116, 112), stack: rgba(40, 40, 44),
    whisper: rgba(96, 92, 104), timer: rgba(160, 112, 40), note: rgba(176, 150, 52), glyph: rgba(255, 255, 255),
  };

  const TOKENS = {
    palettes: { light, dark, hc },
    app,
    font: {
      ui: '"Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif',
      display: '"Segoe UI Variable Display", "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif',
      mono: '"Cascadia Mono", "Cascadia Code", Consolas, "Microsoft YaHei UI", monospace',
    },
    // 字阶（CSS px）。中文正文 14，标签 12，最小 11；一屏只有一个 display。
    type: { micro: 11, caption: 12, body: 14, bodyLg: 16, title: 20, headline: 28, display: 44, hero: 64 },
    weight: { regular: 400, medium: 500, semibold: 600 },
    space: { 1: 4, 2: 8, 3: 12, 4: 16, 5: 20, 6: 24, 8: 32, 10: 40, 12: 48, 16: 64 },
    radius: { control: 6, card: 10, panel: 14, window: 8, pill: 999 },
    size: { hair: 1, focus: 2, row: 40, rowLg: 48, rail: 64, switchW: 46, switchH: 26, sliderH: 40 },
    // 时长（ms）。界面层单段 ≤ normal；舞台按节奏表另算。
    motion: { instant: 0, faster: 83, fast: 167, normal: 250, slow: 400, draw: 1100, splash: 800, notice: 1800, toast: 6000 },
    ease: {
      standard: 'cubic-bezier(0.2, 0, 0, 1)',
      decel: 'cubic-bezier(0, 0, 0, 1)',
      accel: 'cubic-bezier(0.3, 0, 1, 1)',
      draw: 'linear',
    },
    // 弹簧（每秒）：k 刚度、c 阻尼。spatial 位置尺寸；press 玻璃开镜；snappy 日用快速。
    spring: {
      spatial: { k: 420, c: 40 },
      gentle: { k: 180, c: 24 },
      press: { k: 520, c: 26 },
      snappy: { k: 3025, c: 110 },  // 临界阻尼 ω=55：1000 px 位移约 0.2 s 进入 2 px（按同一积分器计算，未真机测）
    },
    // 舞台节奏（秒）：完整演示 / 日用快速。减动全部为 0。
    stage: {
      full: { board: 0.7, tools: 0.9, plan: 0.9, move: 1.1, settle: 0.6, stagger: 0.07 },
      daily: { board: 0.06, tools: 0, plan: 0.12, move: 0.2, settle: 0.1, stagger: 0.005 },
    },
    glass: { lensScale: 1.6, magnify: 1.28, rim: 1.2, fringe: 1.2, stretch: 0.0018 },
  };

  // 第五轮：强调色与圆角取向仍未拍板，做成可切换的两套（高对比时强调色一律交给系统 Highlight）
  TOKENS.accents = {
    zhu: { light: { accent: rgba(222, 72, 40), accentInk: rgba(255, 255, 255), accentSoft: rgba(222, 72, 40, 0.14), accentLine: rgba(222, 72, 40, 0.9), focus: rgba(222, 72, 40), chartA: rgba(222, 72, 40) },
      dark: { accent: rgba(255, 106, 72), accentInk: rgba(20, 10, 8), accentSoft: rgba(255, 106, 72, 0.18), accentLine: rgba(255, 106, 72, 0.92), focus: rgba(255, 128, 98), chartA: rgba(255, 106, 72) } },
    sys: { light: { accent: rgba(0, 95, 184), accentInk: rgba(255, 255, 255), accentSoft: rgba(0, 95, 184, 0.14), accentLine: rgba(0, 95, 184, 0.9), focus: rgba(0, 95, 184), chartA: rgba(0, 95, 184) },
      dark: { accent: rgba(96, 205, 255), accentInk: rgba(0, 20, 32), accentSoft: rgba(96, 205, 255, 0.18), accentLine: rgba(96, 205, 255, 0.92), focus: rgba(96, 205, 255), chartA: rgba(96, 205, 255) } },
  };
  TOKENS.radii = {
    soft: { control: 6, card: 10, panel: 14, window: 8, pill: 999 },
    fluent: { control: 4, card: 8, panel: 8, window: 8, pill: 4 },
  };
  // 第五轮控件节奏（ms）：日用 / 完整演示；减动为 0
  TOKENS.rhythm = {
    daily: { control: 160, flow: 220, press: 90 },
    full: { control: 420, flow: 900, press: 160 },
    reduced: { control: 0, flow: 0, press: 0 },
  };

  // 第六轮舞台：描图纸、晒图蓝、曲线与节奏表（前端直接按名取用）
  Object.assign(light, { tracing: rgba(250, 249, 244, 0.64), tracingFiber: rgba(120, 110, 90, 0.06), cyan: rgba(22, 74, 140, 0.96), cyanLine: rgba(236, 246, 255, 0.95),
    armHi: rgba(236, 238, 240), armLo: rgba(150, 154, 160), joint: rgba(54, 56, 60), pin: rgba(200, 204, 210), contour: rgba(22, 22, 24, 0.20) });
  Object.assign(dark, { tracing: rgba(30, 31, 34, 0.66), tracingFiber: rgba(255, 255, 255, 0.04), cyan: rgba(16, 52, 104, 0.96), cyanLine: rgba(220, 236, 255, 0.92),
    armHi: rgba(150, 154, 160), armLo: rgba(70, 74, 80), joint: rgba(20, 20, 22), pin: rgba(170, 174, 180), contour: rgba(238, 238, 236, 0.22) });
  Object.assign(hc, { tracing: 'Canvas', tracingFiber: 'transparent', cyan: 'Canvas', cyanLine: 'CanvasText', armHi: 'Canvas', armLo: 'CanvasText', joint: 'CanvasText', pin: 'Canvas', contour: 'GrayText' });
  // 三次贝塞尔控制点（x1, y1, x2, y2）。名字即语义：飞入 / 贴合 / 飞出 / 描线 / 抬纸 / 加深
  TOKENS.curves = {
    flyIn: [0.16, 1, 0.3, 1], conform: [0.65, 0, 0.35, 1], flyOut: [0.7, 0, 0.84, 0],
    draw: [0.33, 0, 0.2, 1], lift: [0.4, 0, 0.2, 1], ink: [0.2, 0, 0, 1], linear: [0, 0, 1, 1],
  };
  // 绘图机惯性：欠阻尼弹簧（ζ<1 有一点过冲，像金属臂的惯性）；日用不用机器
  TOKENS.arm = { omega: 9.5, zeta: 0.78 };
  // 节奏表（秒）。日用：几何稳定 ≤ 0.25 s；完整演示：教学用；减动：0
  TOKENS.r6 = {
    daily: { paperIn: 0.06, draw: 0.12, enter: 0.12, conform: 0.07, move: 0.2, ink: 0.08, exit: 0.18, stagger: 0.012, staggerCap: 0.06 },
    full: { paperIn: 0.5, draw: 0.6, enter: 0.7, conform: 0.45, move: 0.9, ink: 0.5, exit: 0.7, stagger: 0.045, staggerCap: 0.36, machine: 1.0, print: 1.4 },
    reduced: { paperIn: 0, draw: 0, enter: 0, conform: 0, move: 0, ink: 0, exit: 0, stagger: 0, staggerCap: 0, fade: 0.06 },
  };

  const MATERIALS = ['mica', 'micaAlt', 'acrylic', 'solidLight', 'solidDark'];

  /* 把当前主题写成 :root 上的 CSS 变量，组件只读 var(--wm-*)。opts.accent / opts.radius 选可切换的两套。 */
  function apply(themeName, opts) {
    const o = opts || {};
    const base = TOKENS.palettes[themeName];
    const acc = themeName !== 'hc' && o.accent && TOKENS.accents[o.accent] ? TOKENS.accents[o.accent][themeName] : null;
    const pal = acc ? Object.assign({}, base, acc) : base;
    if (o.radius && TOKENS.radii[o.radius]) Object.assign(TOKENS.radius, TOKENS.radii[o.radius]);
    const root = document.documentElement.style;
    Object.keys(pal).forEach((k) => root.setProperty(`--wm-c-${k}`, pal[k]));
    Object.keys(app).forEach((k) => root.setProperty(`--wm-app-${k}`, app[k]));
    Object.keys(TOKENS.font).forEach((k) => root.setProperty(`--wm-font-${k}`, TOKENS.font[k]));
    Object.keys(TOKENS.type).forEach((k) => root.setProperty(`--wm-t-${k}`, TOKENS.type[k] + 'px'));
    Object.keys(TOKENS.weight).forEach((k) => root.setProperty(`--wm-w-${k}`, TOKENS.weight[k]));
    Object.keys(TOKENS.space).forEach((k) => root.setProperty(`--wm-s-${k}`, TOKENS.space[k] + 'px'));
    Object.keys(TOKENS.radius).forEach((k) => root.setProperty(`--wm-r-${k}`, TOKENS.radius[k] + 'px'));
    Object.keys(TOKENS.size).forEach((k) => root.setProperty(`--wm-z-${k}`, TOKENS.size[k] + 'px'));
    Object.keys(TOKENS.motion).forEach((k) => root.setProperty(`--wm-m-${k}`, TOKENS.motion[k] + 'ms'));
    Object.keys(TOKENS.ease).forEach((k) => root.setProperty(`--wm-e-${k}`, TOKENS.ease[k]));
    return pal;
  }

  window.WM = window.WM || {};
  window.WM.TOKENS = TOKENS;
  window.WM.MATERIALS = MATERIALS;
  window.WM.applyTokens = apply;
})();
