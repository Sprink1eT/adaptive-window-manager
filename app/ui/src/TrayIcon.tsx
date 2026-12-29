// 与「收放」页标共用两角、双向箭头。托盘及原生标题栏仍由 Windows 绘制。
export function TrayMark() {
  return <svg className="tray-mark" aria-hidden="true" width="22" height="22" viewBox="0 0 96 96">
    <path fill="var(--color-tray-mark)" d="M6 43V22Q6 10 18 10H44V24H24Q21 24 21 27V43Z M90 53V74Q90 86 78 86H52V72H72Q75 72 75 69V53Z"/>
    <path fill="currentColor" d="M82 5Q85 2 88 5L92 9Q95 12 92 15L74 33H84Q89 33 89 38V42Q89 47 84 47H57Q51 47 51 41V14Q51 9 56 9H60Q65 9 65 14V22Z M14 91Q11 94 8 91L4 87Q1 84 4 81L22 63H12Q7 63 7 58V54Q7 49 12 49H39Q45 49 45 55V82Q45 87 40 87H36Q31 87 31 82V74Z"/>
  </svg>;
}

const paths = {
  home: "M3 10 12 2l9 8v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z",
  fit: "M3 9V5Q3 3 5 3H10M14 3h5q2 0 2 2v4M3 15v4q0 2 2 2h5M21 15v4q0 2-2 2h-5M7 8h10v8H7z",
  groups: "M4 6h11q1 0 1 1v8H3V7q0-1 1-1ZM8 3h4M20 10h1v10H8v-1M3 10h13",
  keys: "M4 5h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2ZM6 9h.3M10 9h.3M14 9h.3M18 9h.3M6 12h.3M10 12h.3M14 12h.3M18 12h.3M8 15h8",
  settings: "M10 2.4h4l.75 2.3 2.1.9 2.2-1.1 2.65 3-1.45 2.1.6 2.4 2 1.35-1.15 3.65-2.55.15-1.55 1.8.1 2.25-3.55 1.3-1.5-1.9h-2.2L8.8 22.5l-3.5-1.55.25-2.45-1.45-1.85-2.4-.3-.6-3.75 2.1-1.2.55-2.2-1.2-2.05L5.3 4.5l2.2 1 1.95-.85ZM15.3 12a3.3 3.3 0 1 1-6.6 0 3.3 3.3 0 1 1 6.6 0",
  next: "M9 5l7 7-7 7",
  pause: "M8 6v12M16 6v12",
  play: "M6 4v16l13-8Z",
  shield: "m12 2 8 3v6c0 5-4 9-8 11-8-3-8-7-8-11V5zM8 11l3 3 5-5",
  except: "M3 12a9 9 0 1 1 18 0 9 9 0 1 1-18 0M6 6l12 12",
  panel: "M3 4h18v16H3zM3 9h18M8 9v11",
  clock: "M3 12a9 9 0 1 1 18 0 9 9 0 1 1-18 0M12 6v6l4 2",
  undo: "M9 5l-6 6 6 6M3 11h11q7 0 7 8",
  power: "M12 2v10M6 5a9 9 0 1 0 12 0",
};
export type TraySymbol = keyof typeof paths;

export function TrayIcon({ name, size = 18 }: { name: TraySymbol; size?: number }) {
  return <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round"><path d={paths[name]}/></svg>;
}
