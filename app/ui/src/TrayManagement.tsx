import { useEffect, useRef, useState, type ReactNode } from "react";
import type { TauriIpcClient, TrayMode, TrayRecent } from "./ipc/real";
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

const recentLabels = {
  none: ["暂无评估记录", "本次运行暂无可显示的自动评估。"],
  unchanged: ["未调整窗口", "这次保留了原有的大小和位置。"],
  adjusted: ["已调整窗口", "调整后已核对窗口的大小和位置。"],
  unconfirmed: ["未能确认调整结果", "窗口可能只接受了部分调整，请以实际显示为准。"],
  restored: ["已恢复原样", "已核对这次自动调整的撤销结果。"],
  unavailable: ["暂时无法读取", "请从托盘检查适窗的运行状态。"],
  legacy: ["在原生面板查看结果", panelPath],
  pending: ["正在读取评估结果", "正在核对本次运行的记录。"],
};

type RecentSource = {
  client: Pick<TauriIpcClient, "readTrayRecent">;
  policy: { mode: TrayMode; memory: string } | null;
};

function Recent({ client, policy }: RecentSource) {
  if (!policy) return <RecentCard result="pending"/>;
  if (policy.mode === "unavailable") return <RecentCard result="unavailable"/>;
  if (policy.memory === "legacy") return <RecentCard result="legacy"/>;
  return <RecentRead client={client} policy={policy}/>;
}

// 一次有效状态读取对应一个独立快照。隐藏、失联或换页即卸载，结果不会解锁任何操作。
function RecentRead({ client, policy }: RecentSource & { policy: object }) {
  const [answer, setAnswer] = useState<{ policy: object; value: TrayRecent | null }>();
  useEffect(() => {
    if (document.hidden) return;
    let current = true;
    const accept = (value: TrayRecent | null) => {
      if (current && !document.hidden) setAnswer({ policy, value });
    };
    void client.readTrayRecent().then(accept, () => accept({ outcome: "unavailable", recheckOriginal: false }));
    return () => { current = false; };
  }, [client, policy]);
  const record = answer?.policy === policy ? answer.value : undefined;
  return <RecentCard result={record === null ? "legacy" : record?.outcome ?? "pending"}
    recheck={record?.outcome === "adjusted" && record.recheckOriginal}/>;
}

function RecentCard({ result, recheck }: { result: keyof typeof recentLabels; recheck?: boolean }) {
  const [title, detail] = recentLabels[result];
  return <section className="tray-recent">
    <h2><TrayIcon name="clock" size={15}/>最近一次自动评估</h2>
    <div className="tray-sheet">
      <div className="tray-row" aria-live="polite" aria-busy={result === "pending"}>
        <TrayIcon name={result === "restored" ? "undo" : result === "adjusted" ? "fit" : "panel"} size={22}/>
        <div><strong>{title}</strong><p>{recheck ? "可切回原窗口，按「撤销本窗」核对能否恢复。" : detail}</p></div>
      </div>
      {recheck && <details>
        <summary><TrayIcon name="keys" size={16}/>查看快捷键的方法<TrayIcon name="next" size={15}/></summary>
        <p>{panelPath}进入「快捷键」查看当前组合。</p>
      </details>}
    </div>
  </section>;
}

interface ManagementProps {
  recent: RecentSource;
  mode: TrayMode | "pending";
  title: string;
  hint: string;
  scope: string;
  remembered: boolean;
  checking: boolean;
  notice: string;
  actions: Record<"status" | "global" | "memory" | "exceptions" | "exclusions", ReactNode>;
}

function FitOptions({ mode, remembered, actions }: Pick<ManagementProps, "mode" | "remembered" | "actions">) {
  const endHint = mode === "paused" ? "撤回后，单独启用的应用仍会暂停。" : "撤回后，本次已启用的单独规则仍有效。";
  return <>
    {(actions.global || actions.memory) && <section>
      <h2>全局授权</h2>
      {actions.global && <Row icon="fit" name="本次全局适配"
        detail={mode === "global" ? "结束后，本次已启用的单独规则仍有效。" : "只调整合格新窗口的大小和位置，退出适窗后结束。"}>
        {actions.global}
      </Row>}
      {actions.memory && <Row icon="power" name="长期全局适配"
        detail={remembered ? endHint : "单独确认后，重启适窗会保留授权和暂停状态。"}>
        {actions.memory}
      </Row>}
    </section>}
    {(actions.exceptions || actions.exclusions) && <section>
      <h2>应用例外</h2>
      {actions.exceptions && <Row icon="except" name="临时跳过" detail="按名称跳过或恢复。退出适窗后失效。">
        {actions.exceptions}
      </Row>}
      {actions.exclusions && <Row icon="except" name="长期跳过"
        detail={mode === "global" ? "按名称添加或移除。重启后仍有效。" : "移除后仍遵守原有授权和暂停状态。"}>
        {actions.exclusions}
      </Row>}
    </section>}
    <section>
      <h2>适配范围</h2>
      <Row icon="shield" name="哪些窗口会保持原样" detail="已有窗口、隐私应用、全屏窗口，以及无法可靠核实的窗口。"/>
      <Row icon="panel" name="管理单独启用的应用" detail={panelPath + "进入「应用管理」。"}/>
    </section>
  </>;
}

// 操作由 TrayStatus 按可信快照提供。页面切换只改视图，不重新连接，不复制授权状态。
export function TrayManagement({ recent, mode, title, hint, scope, remembered, checking, notice, actions }: ManagementProps) {
  const [page, setPage] = useState<Page>("home");
  const main = useRef<HTMLElement>(null);
  const home = page === "home";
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
            {!home && <small>{scope}</small>}
            <h1><span role="status" aria-busy={checking}>{title}</span></h1>
            <p>{hint}</p>
          </div>
          {actions.status ?? (home && (actions.global || actions.memory) &&
            <div className="tray-actions">{actions.global}{actions.memory}</div>)}
        </header>
        <div className="tray-notice" aria-live="polite">{notice}</div>
        {home ? <>
          <Recent {...recent}/>
          <section>
            <h2>常用操作</h2>
            {(actions.exceptions || actions.exclusions) && <Row icon="except" name="应用例外"
              detail={mode === "global" ? "按应用名跳过或恢复。" : "移除例外不会自动开启适配。"}>
              <div className="tray-actions">{actions.exceptions}{actions.exclusions}</div>
            </Row>}
            <button className="tray-row" type="button" onClick={() => open("fit")}>
              <TrayIcon name="fit"/>
              <span>自动适配管理<small>{scope}</small></span>
              <TrayIcon name="next" size={16}/>
            </button>
          </section>
        </> : <FitOptions mode={mode} remembered={remembered} actions={actions}/>}
      </> : page === "settings" ? <Settings/> : <NativeGuide page={page}/>}
    </main>
  </div>;
}
