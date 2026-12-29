import { useRef, useState, type ReactNode } from "react";
import type { TrayMode } from "./ipc/real";
import { setThemeMode, type ThemeMode } from "./theme";
import { TrayIcon, TrayMark, type TraySymbol } from "./TrayIcon";
import "./tray-status.css";

const pages = { home: "首页", fit: "自动适配", groups: "窗口编组", keys: "快捷键", settings: "设置" };
type Page = keyof typeof pages;
const pageKeys = Object.keys(pages) as Page[];

// 兼顾两版托盘。只说明已有的操作路径，不推断当前目标、按键绑定或撤销资格。
const panelPath = "右键适窗托盘图标，选「试调和快捷键（原生面板）」。没有该项时选「打开适窗」。";
const undoPath = "切回要还原的窗口，按「撤销本窗」快捷键。在原生面板的「快捷键」中查看当前组合。";

function Row({ icon, name, detail, children }: {
  icon: TraySymbol; name: string; detail: string; children?: ReactNode;
}) {
  return <div className="tray-row">
    <TrayIcon name={icon}/>
    <div>{name}<p>{detail}</p></div>
    {children}
  </div>;
}

function NativeGuide({ page }: { page: "keys" | "groups" }) {
  return <>
    <h1>{pages[page]}</h1>
    <Row icon="panel" name="打开原生面板" detail={panelPath}/>
    {page === "groups" ? <>
      <Row icon="groups" name="本次开启编组" detail="在「窗口编组」中选「开启编组」。退出适窗后，本次编组结束。"/>
      <Row icon="keys" name="选择窗口" detail="回到第一扇窗口，按 Ctrl + Alt + G。点击或用 Alt + Tab 加选，按 Enter 成组或 Esc 取消。"/>
      <Row icon="next" name="切换与移出" detail="点击窗边便签切换，右键便签移出窗口或解散编组。暂停适配不会结束编组。"/>
    </> : <>
      <Row icon="keys" name="查看或修改快捷键" detail="在「快捷键」中选择数字行、字母区或自定义组合，点「保存并启用」。"/>
      <Row icon="fit" name="试调当前窗" detail="先切回目标窗口，再按对应快捷键。只想试一次时，无需开启全局适配。"/>
      <Row icon="undo" name="撤销本窗" detail={undoPath}/>
    </>}
  </>;
}

function Settings() {
  return <>
    <h1>设置</h1>
    <Row icon="settings" name="管理页外观" detail="仅本页生效。关闭再打开后跟随 Windows。">
      <select aria-label="管理页外观" defaultValue={document.documentElement.dataset.theme ?? "system"}
        onChange={event => setThemeMode(event.target.value as ThemeMode)}>
        <option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option>
      </select>
    </Row>
    <Row icon="power" name="关闭与退出" detail="关闭此页后，适窗继续在托盘运行。如需退出，右键托盘图标选「退出适窗」。"/>
  </>;
}

function Recent() {
  return <section className="tray-recent">
    <h2><TrayIcon name="clock" size={15}/>最近一次评估</h2>
    <div className="tray-sheet">
      <div className="tray-row">
        <TrayIcon name="panel" size={24}/>
        <div><strong>在原生面板查看结果</strong><p>{panelPath}</p></div>
      </div>
      <details>
        <summary><TrayIcon name="undo" size={16}/>如何撤销调整<TrayIcon name="next" size={15}/></summary>
        <p>{undoPath}</p>
      </details>
    </div>
  </section>;
}

interface ManagementProps {
  mode: TrayMode | "pending";
  title: string;
  hint: string;
  checking: boolean;
  notice: string;
  statusAction: ReactNode;
  globalAction: ReactNode;
  exceptionsAction: ReactNode;
}

// 操作由 TrayStatus 按可信快照提供。页面切换只改视图，不重新连接，不复制授权状态。
export function TrayManagement({
  mode, title, hint, checking, notice, statusAction, globalAction, exceptionsAction,
}: ManagementProps) {
  const [page, setPage] = useState<Page>("home");
  const main = useRef<HTMLElement>(null);
  const home = page === "home";
  const known = mode !== "pending" && mode !== "unavailable";
  function open(next: Page, focusContent = true) {
    setPage(next);
    if (main.current) {
      main.current.scrollTop = 0;
      if (focusContent) main.current.focus();
    }
  }

  return <div className="tray-shell">
    <nav aria-label="管理页">
      <div className="tray-brand"><TrayMark/><span>适窗</span></div>
      {pageKeys.map(item => <button key={item} type="button"
        aria-current={item === page ? "page" : undefined} aria-label={pages[item]} title={pages[item]}
        onClick={() => open(item)}><TrayIcon name={item}/><span>{pages[item]}</span></button>)}
      <select aria-label="切换页面" value={page} onChange={event => open(event.target.value as Page, false)}>
        {pageKeys.map(item => <option key={item} value={item}>{pages[item]}</option>)}
      </select>
    </nav>
    <main ref={main} tabIndex={-1} aria-label={pages[page]}>
      {home || page === "fit" ? <>
        <header data-mode={mode} className="tray-state">
          <div>
            <h1><span role="status" aria-busy={checking}>{title}</span></h1>
            <p>{hint}</p>
          </div>
          {statusAction ?? (home && globalAction)}
        </header>
        <div className="tray-notice" aria-live="polite">{notice}</div>
        {home && <Recent/>}
        <section>
          <h2>{home ? "常用操作" : "适配范围与例外"}</h2>
          {!home && globalAction && <Row icon="fit" name="全局适配 · 仅本次"
            detail={mode === "global" ? "结束后，单独启用的应用仍会自动适配。"
              : "确认后评估所有合格的新窗口，已停用的应用仍会跳过。"}>
            {globalAction}
          </Row>}
          {exceptionsAction && <Row icon="except" name="跳过或恢复应用" detail="本次有效，只影响新打开的窗口。">
            {exceptionsAction}
          </Row>}
          {home ? <button className="tray-row" type="button" onClick={() => open("fit")}>
            <TrayIcon name="fit"/>
            <span>适配范围与例外{known && <small>{mode === "global" ? "全局适配仅本次运行有效。" : "查看授权范围和窗口保护规则。"}</small>}</span>
            <TrayIcon name="next" size={16}/>
          </button> : <>
            <Row icon="shield" name="哪些窗口会保持原样" detail="已有窗口、隐私应用、全屏窗口，以及无法可靠核实的窗口。"/>
            <Row icon="panel" name="管理单独启用的应用" detail={panelPath + "进入「应用管理」。"}/>
          </>}
        </section>
      </> : page === "settings" ? <Settings/> : <NativeGuide page={page}/>}
    </main>
  </div>;
}
