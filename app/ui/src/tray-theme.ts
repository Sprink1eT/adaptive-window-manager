import { setThemeMode, type ThemeMode } from "./theme";

// 仅智能托盘管理页使用。跟随系统时不保存当前解析出的颜色。
const key = "awm.smart-tray.theme";

export function readTrayTheme(): ThemeMode | undefined {
  try {
    const value = localStorage.getItem(key);
    return value === "dark" || value === "light" ? value : "system";
  } catch {
    return undefined;
  }
}

export function applyTrayTheme(mode: ThemeMode): boolean {
  setThemeMode(mode);
  try {
    if (mode === "system") localStorage.removeItem(key);
    else localStorage.setItem(key, mode);
    return localStorage.getItem(key) === (mode === "system" ? null : mode);
  } catch {
    return false;
  }
}
