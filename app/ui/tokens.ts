// 设计令牌：颜色、字号、间距、圆角、阴影与动效只在这里定义（任务 71、ADR 0010 第 3、4 节）。
// 组件与样式表不写颜色/字号字面量，只引用 ui/src/theme.ts 由本文件生成的 CSS 变量。
// 智能托盘管理页按 ADR 0022 使用独立的中性底色，常规页和提示窗沿用原配色。

/** 一套外壳配色（浅色或深色）。 */
export interface ShellColors {
  trayBase: string;
  trayCard: string;
  trayText: string;
  trayMuted: string;
  trayAccent: string;
  trayOnAccent: string;
  trayMark: string;
  groupPhoto: string;
  groupNote: string;
  groupFile: string;
  background: string;
  surface: string;
  surface2: string;
  divider: string;
  /** 悬停态边框与键帽描边，比常规分隔线略清晰。 */
  dividerStrong: string;
  text: string;
  textSecondary: string;
  success: string;
  /** 暂停或热键冲突等温和警示语义色，亮暗两套均保证 ≥ 4.5:1 对比度。 */
  caution: string;
  danger: string;
  /** 状态徽标与反馈卡片的克制底色，避免刺眼大色块。 */
  successSurface: string;
  cautionSurface: string;
  dangerSurface: string;
  dangerBorder: string;
  /** 模态对话框遮罩，深浅两套独立定值，避免深色下反白发灰。 */
  backdrop: string;
  /** 浮起层（菜单、提示、组标签）的柔和阴影。 */
  floatingShadow: string;
  /** 叠放中被取代的较早提示所用的轻阴影，与前景主卡拉开层次。 */
  floatingShadowSubtle: string;
  /** 读数签在该外壳上的描边：浅色无，深色加 1 px，防止墨底融进深色背景。 */
  readoutStroke: string;
  /** 墨色主按钮（ADR 0010 用户已定：主按钮用墨色）。 */
  primaryBackground: string;
  primaryHover: string;
  primaryPressed: string;
  primaryText: string;
  primaryStroke: string;
  /** 次要按钮悬停与按压底色，替代滤镜提亮以免浅色发白、深色无感。 */
  secondaryHover: string;
  secondaryPressed: string;
}

const light: ShellColors = {
  trayBase: "#F1F4F8",
  trayCard: "#F9FBFD",
  trayText: "#1C2026",
  trayMuted: "#565F6E",
  trayAccent: "#005FB8",
  trayOnAccent: "#FFFFFF",
  trayMark: "#376BFF",
  groupPhoto: "#3B76CB",
  groupNote: "#875AC9",
  groupFile: "#D89114",
  background: "#F6F5F1",
  surface: "#FFFFFF",
  surface2: "#EFEDE7",
  divider: "#E2DFD7",
  dividerStrong: "#CFCBC2",
  text: "#1C1B19",
  textSecondary: "#6A665E",
  success: "#1E7A3C",
  caution: "#9A5B00",
  danger: "#C62F35",
  successSurface: "#EDF7F0",
  cautionSurface: "#FDF6E7",
  dangerSurface: "#FDF1F1",
  dangerBorder: "#E5B4B6",
  backdrop: "rgba(28, 27, 25, 0.36)",
  floatingShadow: "0 6px 20px rgba(28, 27, 25, 0.14)",
  floatingShadowSubtle: "0 2px 8px rgba(28, 27, 25, 0.08)",
  readoutStroke: "transparent",
  primaryBackground: "#1C1B19",
  primaryHover: "#312F2C",
  primaryPressed: "#121110",
  primaryText: "#FFFFFF",
  primaryStroke: "transparent",
  secondaryHover: "#E6E3DB",
  secondaryPressed: "#DDD9CF",
};

const dark: ShellColors = {
  trayBase: "#22262C",
  trayCard: "#2D3137",
  trayText: "#F2F4F9",
  trayMuted: "#C0C7D1",
  trayAccent: "#77C7FF",
  trayOnAccent: "#112637",
  trayMark: "#6897FF",
  groupPhoto: "#87B8FF",
  groupNote: "#C1A5FF",
  groupFile: "#FFCA63",
  background: "#131416",
  surface: "#1C1D20",
  surface2: "#26272B",
  divider: "#33343A",
  dividerStrong: "#464850",
  text: "#F2F1EE",
  textSecondary: "#A9A69F",
  success: "#7FD99A",
  caution: "#F2C75C",
  danger: "#FF6B6B",
  successSurface: "#1A2920",
  cautionSurface: "#2B2518",
  dangerSurface: "#2C1D1F",
  dangerBorder: "#6E3539",
  backdrop: "rgba(0, 0, 0, 0.62)",
  floatingShadow: "0 6px 20px rgba(0, 0, 0, 0.45)",
  floatingShadowSubtle: "0 2px 10px rgba(0, 0, 0, 0.32)",
  readoutStroke: "#33343A",
  primaryBackground: "#1C1B19",
  primaryHover: "#2B2C30",
  primaryPressed: "#161719",
  primaryText: "#FFFFFF",
  primaryStroke: "#33343A",
  secondaryHover: "#313238",
  secondaryPressed: "#222327",
};

export const tokens = {
  colors: {
    light,
    dark,
    /** 读数签：墨色底、白字，深浅色都不反色。 */
    readout: {
      background: "#1C1B19",
      text: "#FFFFFF",
    },
    /** 取不到图标色时的中性灰（ADR 0010 第 3 节），图标决策落地前所有应用都用它。 */
    neutralApp: "#B9B6AE",
    /** 开关、焦点框、选中态跟随系统强调色（CSS 系统色关键字，不支持时退回正文色）。 */
    accent: "AccentColor",
  },
  fontFamilies: {
    ui: '"Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", system-ui, sans-serif',
    // JetBrains Mono 子集（约 18 KB）随应用打包另开单处理；未打包前依次退回系统等宽字体。
    readout: '"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, monospace',
  },
  fontSizes: {
    display: "28px",
    title: "22px",
    subtitle: "16px",
    body: "14px",
    bodySmall: "13px",
    caption: "12px",
    readoutLarge: "40px",
    readoutSmall: "13px",
  },
  fontWeights: {
    regular: "400",
    semibold: "600",
    bold: "700",
  },
  lineHeights: {
    title: "1.28",
    body: "1.5",
    caption: "1.45",
    readout: "1.35",
  },
  spacing: {
    xxs: "2px",
    xs: "4px",
    sm: "8px",
    md: "12px",
    lg: "16px",
    xl: "24px",
    xxl: "32px",
  },
  radii: {
    control: "4px",
    sheet: "6px",
    window: "8px",
    block: "12px",
    card: "14px",
    pill: "999px",
  },
  borders: {
    hairline: "1px",
    focusRing: "2px",
  },
  sizes: {
    controlHeight: "32px",
    pageMaxWidth: "640px",
    dialogWidth: "440px",
    toastWidth: "320px",
  },
  motion: {
    pressMs: 100,
    panelMs: 220,
    readoutInMs: 120,
    /** “已撤销”停留时长，之后淡出。 */
    undoneHoldMs: 1000,
    /** 加载/恢复态状态点的温和呼吸周期，减动时关闭。 */
    pulseMs: 1600,
    /** 约 4% 回弹的弹簧近似。 */
    springEasing: "cubic-bezier(0.34, 1.32, 0.64, 1)",
    standardEasing: "cubic-bezier(0.2, 0, 0, 1)",
    pressScale: "0.98",
  },
} as const;

export type Tokens = typeof tokens;

// 只用于交互样片的虚构壁纸、插画和贴签，避免给实装界面添加未定稿的令牌。
export const previewPalette = {
  mist: "#C8DCDF", ice: "#EDF5F2", haze: "#E4E1D8", pearl: "#FFFFFF",
  lake: "#6AA8A8", pine: "#166467", deep: "#103F4E", spruce: "#356975",
  sky: "#90C6DA", cloud: "#FFEBCD", sun: "#FFF8D7", sunset: "#EE956E",
  rust: "#AE5744", violet: "#726C98", lilac: "#C1B7D8", sand: "#E4AC55",
  ocean: "#3989BF", mint: "#299174", ink: "#152531",
  groupDesk: `radial-gradient(circle at 18% 28%, oklch(.72 .09 230 / .55), transparent 42%),
    radial-gradient(circle at 82% 74%, oklch(.78 .09 60 / .5), transparent 46%),
    radial-gradient(circle at 60% 10%, oklch(.8 .06 170 / .4), transparent 40%),
    linear-gradient(160deg, light-dark(#C3CED9,#1B222C), light-dark(#E2E6EA,#24272D) 55%, light-dark(#D8D0C2,#2C271F))`,
  signGood: "light-dark(#19805F,#84D8BA)", signInk: "light-dark(#FFFFFF,#15362C)",
  signChoice: "light-dark(#3973AA,#94C5F5)", signChoiceInk: "light-dark(#FFFFFF,#133856)",
  signLink: "light-dark(#265C90,#A8D3F8)", guidePink: "light-dark(#C45B8D,#E889B1)",
  guideShadow: "0 4px 18px rgba(0,0,0,.13), 0 0 0 1px rgba(0,0,0,.13)",
  groupTitle: "light-dark(#EEF0F2,#2A2B2F)",
  groupPaper: "light-dark(#FBFBFA,#1F2023)",
  groupShadow: "0 0 0 1px rgba(0,0,0,.18), 0 16px 38px rgba(0,0,0,.24)",
  stripShadow: "0 2px 8px rgba(0,0,0,.16)",
  stripLight: "#F4F1EA", stripDark: "#1F2023", stripSize: "11px",
};

// 样片三种虚构应用色。原型 OKLCH（浅/深 L=.62/.72、C=.14、H=25/255/85）
// 在 sRGB 的值，同时用于着色与相对亮度计算，不用读取窗口或画布。
export const previewMembers = {
  album: { light: "#CD605A", dark: "#F07F77" },
  notes: { light: "#4687D8", dark: "#65A7FA" },
  files: { light: "#AC7D00", dark: "#CC9C1F" },
} as const;

// SVG 透镜位移向量，R、G 通道分别对应 x、y，128 为零偏移，不参与界面着色。
export const lensChannels = {
  neutral: "#808000", left: "#FF8000", right: "#008000", top: "#80FF00", bottom: "#800000",
} as const;

// 模拟相册中八张原创插画各自的画材色，不参与应用色与读数的判断。
export const tripColors = {
  lake: ["#DDC9AE", "#FFF2C7", "#B2A48C", "#879794", "#E8CB9B", "#FFEDC4", "#4A696A", "#273F48"],
  peak: ["#92B9C9", "#DCE5E4", "#7593A2", "#FFF7E9", "#527983", "#255860", "#183F46"],
  beacon: ["#B5D4D3", "#F7EDE1", "#528A92", "#E0EDE1", "#51675E", "#8F9F6F", "#E9CF9E", "#FFF8E8", "#C5654E", "#25454D"],
  dawn: ["#EBBAA0", "#FFE3B9", "#C38475", "#9D6460", "#5A4C56", "#A24538", "#FFE2AE", "#CF674A", "#6B4A43", "#8E5848"],
  wood: ["#CDD3B9", "#FFF3C5", "#9EB6A3", "#718F81", "#47665E", "#253F40", "#B0A576", "#F6D49B"],
  bay: ["#91C1CF", "#F7EFDF", "#6797AA", "#3E8396", "#5EAAA9", "#F7EDDC", "#314455", "#D8C69D", "#656F5B"],
  desert: ["#EDD2B1", "#FFF2CE", "#D79B72", "#EDB376", "#B8704C", "#E5A763", "#945342", "#664740"],
  night: ["#576386", "#FBE7BB", "#8F88A0", "#404D6B", "#2A374D", "#F0C18D", "#703E3A", "#343446", "#1E293D"],
} as const;
