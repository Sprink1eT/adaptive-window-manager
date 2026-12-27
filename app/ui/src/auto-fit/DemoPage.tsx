// 模拟数据演示页（#171，仅浏览器开发的模拟模式加载，不进真实窗口）：
// 左边模拟“主屏工作区右下角”的撤销提示，右边是主窗“常规”页，共用一个模拟后端，
// 可演示 shown / 悬停 / 撤销成功 / 四种失败 / 取代 / 过期 / 开关与暂停，
// 并切换浅色、深色、跟随系统与减少动画，供验收看效果。
import { useEffect, useMemo, useState } from "react";

import { App } from "../App";
import { MockAutoFitBackend, sampleAutoFitState, type MockUndoOutcome } from "../ipc/m3a-auto-fit-mock";
import { setForceReducedMotion, setThemeMode, type ThemeMode } from "../theme";
import { ToastHost } from "./ToastHost";

const SAMPLE_SIZES = [
  { width: 1280, height: 900 },
  { width: 820, height: 640 },
  { width: 1024, height: 768 },
];

const OUTCOME_LABELS: Record<MockUndoOutcome, string> = {
  success: "撤销成功",
  window_closed: "失败：窗口已关",
  blocked_by_system: "失败：系统阻止",
  moved_by_user: "失败：用户挪过",
  unknown: "失败：状态不符",
};

export function DemoPage() {
  const backend = useMemo(
    () => new MockAutoFitBackend({ initialToast: null, initialState: sampleAutoFitState() }),
    [],
  );
  const toastClient = useMemo(() => backend.toastClient(), [backend]);
  const autoFit = useMemo(() => backend.mainClient(), [backend]);
  const undo = useMemo(() => backend.undoActions(), [backend]);

  const [sizeIndex, setSizeIndex] = useState(0);
  const [outcome, setOutcome] = useState<MockUndoOutcome>("success");
  const [switchOn, setSwitchOn] = useState(true);
  const [paused, setPaused] = useState(false);
  const [busy, setBusy] = useState(false);
  const [unavailable, setUnavailable] = useState(false);
  const [theme, setTheme] = useState<ThemeMode>("system");
  const [reduceMotion, setReduceMotion] = useState(false);
  const [mainOpened, setMainOpened] = useState(false);
  const [lastFit, setLastFit] = useState("");

  useEffect(() => backend.onOpenMain(() => setMainOpened(true)), [backend]);

  useEffect(() => setThemeMode(theme), [theme]);
  useEffect(() => setForceReducedMotion(reduceMotion), [reduceMotion]);

  const fit = (withSize: boolean) => {
    const size = SAMPLE_SIZES[sizeIndex % SAMPLE_SIZES.length];
    setSizeIndex(sizeIndex + 1);
    const toast = backend.fitNewWindow(withSize ? size : undefined);
    setMainOpened(false);
    setLastFit(toast === null ? "开关关闭或暂停中：新窗口不适配、不出提示" : "");
  };

  return (
    <div className="demo-shell">
      <header className="page-header">
        <h1 className="page-title">撤销提示演示（模拟数据）</h1>
      </header>
      <section className="card demo-toolbar" aria-label="演示控制栏">
        <div className="demo-controls">
          <button type="button" className="button button--primary" onClick={() => fit(true)}>
            适配一个新窗口
          </button>
          <button type="button" className="button button--secondary" onClick={() => fit(false)}>
            适配（不带尺寸）
          </button>
          <label className="demo-label">
            <span>下次撤销</span>
            <select
              className="demo-select"
              value={outcome}
              onChange={(event) => {
                const next = event.target.value as MockUndoOutcome;
                setOutcome(next);
                backend.setNextUndoOutcome(next);
              }}
            >
              {Object.entries(OUTCOME_LABELS).map(([value, label]) => (
                <option key={value} value={value}>
                  {label}
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="card-divider" aria-hidden="true" />
        <div className="demo-controls">
          <button
            type="button"
            className="button button--secondary"
            aria-pressed={switchOn}
            onClick={() => {
              backend.setSwitchEnabled(!switchOn);
              setSwitchOn(!switchOn);
            }}
          >
            托盘开关：{switchOn ? "开" : "关"}
          </button>
          <button
            type="button"
            className="button button--secondary"
            aria-pressed={paused}
            onClick={() => {
              backend.setPaused(!paused);
              setPaused(!paused);
            }}
          >
            {paused ? "恢复" : "暂停 1 小时"}
          </button>
          <button
            type="button"
            className="button button--secondary"
            aria-pressed={busy}
            onClick={() => {
              backend.setBusy(!busy);
              setBusy(!busy);
            }}
          >
            后台忙：{busy ? "是" : "否"}
          </button>
          <button
            type="button"
            className="button button--secondary"
            aria-pressed={unavailable}
            onClick={() => {
              backend.setUnavailable(!unavailable);
              setUnavailable(!unavailable);
            }}
          >
            读不到状态：{unavailable ? "是" : "否"}
          </button>
          <label className="demo-label">
            <span>主题</span>
            <select
              className="demo-select"
              value={theme}
              onChange={(event) => setTheme(event.target.value as ThemeMode)}
            >
              <option value="system">跟随系统</option>
              <option value="light">浅色</option>
              <option value="dark">深色</option>
            </select>
          </label>
          <label className="demo-label demo-checkbox-label">
            <input
              className="demo-checkbox"
              type="checkbox"
              checked={reduceMotion}
              onChange={(event) => setReduceMotion(event.target.checked)}
            />
            <span>减少动画</span>
          </label>
        </div>
      </section>
      {lastFit !== "" && <p className="card-hint" role="status">{lastFit}</p>}
      <div className="demo-stage">
        <div className="demo-desktop" aria-label="主屏工作区右下角（模拟）">
          <ToastHost client={toastClient} forceReducedMotion={reduceMotion} />
        </div>
        <div className="demo-main" data-opened={mainOpened ? "true" : undefined}>
          {/* 切换“读不到状态”时重新挂载，模拟主窗重新打开后重新拉取。 */}
          <App key={unavailable ? "unavailable" : "available"} autoFit={autoFit} undo={undo} />
        </div>
      </div>
    </div>
  );
}
