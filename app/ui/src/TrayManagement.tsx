import { useEffect, useRef, useState, type ReactNode } from "react";
import type { GroupTarget, LoginTarget, TauriIpcClient, TrayLogin, TrayGroups, TrayKeys, TrayMode, TrayRecent } from "./ipc/real";
import { applyTrayTheme, readTrayTheme } from "./tray-theme";
import { TrayIcon, TrayMark, type TraySymbol } from "./TrayIcon";
import { useExceptionCheck } from "./useExceptionCheck";
import "./tray-status.css";
import { GroupGuide } from "./GroupGuide";
import { formatShortcut, TrayHotkeys, type HotkeyPage, type KeyDraft } from "./TrayHotkeys";
import type { NoticeTone } from "./TrayStatus";

const pages = { home: "首页", fit: "自动适配", groups: "窗口编组", keys: "快捷键", settings: "设置" };
type Page = keyof typeof pages;
const pageKeys = Object.keys(pages) as Page[];

// 兼顾两版托盘。只说明已有的操作路径，不推断当前目标、按键绑定或撤销资格。
const panelPath = "右键适窗托盘图标，选「试调和快捷键（原生面板）」。没有该项时选「打开适窗」。";
const undoPath = "切回要还原的窗口，按「撤销本窗」快捷键。在原生面板的「快捷键」中查看当前组合。";

function Row({ icon, name, detail, children }: {
  icon: TraySymbol; name: string; detail: ReactNode; children?: ReactNode;
}) {
  return <div className="tray-row">
    <TrayIcon name={icon}/>
    <div className="tray-row-label">{name}<p>{detail}</p></div>
    {children}
  </div>;
}

function KeyGuide() {
  return <>
    <h1>{pages.keys}</h1>
    <Row icon="panel" name="打开原生面板" detail={panelPath}/>
    <Row icon="keys" name="查看或修改快捷键" detail="在「快捷键」中选择数字行、字母区或自定义组合，点「保存并启用」。"/>
    <Row icon="fit" name="试调当前窗" detail="在原生面板核对试调快捷键是否已启用。"/>
    <Row icon="undo" name="撤销本窗" detail={undoPath}/>
  </>;
}

const groupLabels = {
  off: ["编组未开启", "开启后自行选窗，退出适窗时结束。", "开启编组"],
  starting: ["正在开启…", "正在准备选窗快捷键。", "请稍候"],
  on: ["编组已开启", "关闭会结束本次所有编组。", "关闭编组"],
  stopping: ["正在关闭…", "正在结束本次编组。", "请稍候"],
  conflict: ["编组快捷键被占用", "检查适窗或其他应用是否使用了 Ctrl + Alt + G。", "重新开启"],
  failed: ["编组未能运行", "请检查隐私设置与快捷键。", "重新开启"],
  unavailable: ["暂时无法读取", panelPath, ""],
  legacy: ["在原生面板管理编组", panelPath + "进入「窗口编组」。", ""],
  pending: ["读取中…", "正在读取本次编组状态。", "请稍候"],
};

function GroupPage({ source: { client, policy }, groups, openKeys }:
  Pick<ManagementProps, "source" | "groups"> & { openKeys(): void }) {
  const [reply, setReply] = useState<{ policy: object; value: TrayGroups | null }>();
  useEffect(() => {
    if (!policy || policy.mode === "unavailable" || policy.memory === "legacy" || groups.missing || document.hidden) return;
    let current = true;
    const accept = (value: TrayGroups | null) => {
      if (current && !document.hidden) setReply({ policy, value });
    };
    void client.readTrayGroups().then(accept, () => accept({ state: "unavailable", revision: null }));
    return () => { current = false; };
  }, [client, policy, groups.missing]);
  const result = reply?.policy === policy ? reply.value : undefined;
  const state = !policy ? "pending" : policy.mode === "unavailable" ? "unavailable"
    : policy.memory === "legacy" || groups.missing || result === null ? "legacy" : result?.state ?? "pending";
  const [label, detail, action] = groupLabels[state];
  const disabled = groups.disabled || !result?.revision || state === "starting" || state === "stopping";
  const toggleClass = state === "on" ? "tray-action tray-action--caution" : "tray-action tray-action--primary";
  const toggle = action && <button className={toggleClass} type="button" aria-disabled={disabled}
    onClick={() => {
      if (!disabled && result?.revision) groups.change({ enabled: state !== "on", revision: result.revision });
    }}>{action}</button>;
  return <>
    <h1>{pages.groups}</h1>
    <div className="tray-row">
      <TrayIcon name="groups"/>
      <div role="status" aria-busy={state === "pending"}>
        <strong>{label}</strong><p>{detail}</p>
      </div>
      {state === "conflict" ? <div className="tray-actions">
        <button type="button" className="tray-action" onClick={openKeys}>查看快捷键</button>
        {toggle}
      </div> : toggle}
    </div>
    {state !== "pending" && state !== "unavailable" && groups.notice && <div className="tray-notice" data-tone="caution" role="status">{groups.notice}</div>}
    <GroupGuide/>
    {state === "on" ? <>
      <Row icon="keys" name="开始选窗" detail="回到第一个窗口，按 Ctrl + Alt + G。"/>
      <Row icon="next" name="添加与切换" detail="点击或用 Alt + Tab 加选，按 Enter 成组或 Esc 取消。点窗边便签切换，右键可移出或解散。"/>
    </> : <>
      <Row icon="pause" name="独立于自动适配" detail="暂停自动适配不会结束编组。"/>
    </>}
  </>;
}

const loginDetails = {
  on: "已设置。静默启动到托盘，自动适配授权不变。",
  off: "未设置。可静默启动到托盘，自动适配授权不变。",
  other: "已有旧版或其他启动项，适窗不会覆盖。",
  blocked: "系统已禁用，请在 Windows 的「启动应用」中检查。",
  unavailable: "暂时无法读取登录启动状态，暂不可更改。",
  legacy: "此版本暂不支持管理登录启动。",
  pending: "正在读取登录启动状态…",
};

function LoginRow({ source: { client, policy }, login, checking }: Pick<ManagementProps, "source" | "login" | "checking">) {
  const [reply, setReply] = useState<{ policy: object; value: TrayLogin | null }>();
  const [notice, announce] = useState<{ policy: object; message: string }>();
  useEffect(() => {
    if (checking || !policy || policy.mode === "unavailable" || policy.memory === "legacy" || document.hidden) return;
    let current = true;
    const accept = (value: TrayLogin | null) => {
      if (current && !document.hidden) setReply({ policy, value });
    };
    void client.readTrayLogin().then(accept, () => accept({ state: "unavailable", revision: null }));
    return () => { current = false; };
  }, [client, policy, checking]);
  // 每次订阅失效都会换一份 policy，旧页、旧读回和旧回执均不得复用。
  const result = !checking && reply?.policy === policy ? reply.value : undefined;
  const state = checking || !policy ? "pending" : policy.mode === "unavailable" ? "unavailable"
    : policy.memory === "legacy" || result === null ? "legacy" : result?.state ?? "pending";
  const disabled = login.locked || !result?.revision;
  const enabled = state === "off";
  return <Row icon="startup" name="登录时启动适窗" detail={<span role="status" id="login-note">
    {result && notice?.policy === policy && notice.message && (
      <span className="tray-login-feedback">{notice.message}</span>
    )}
    <span>{loginDetails[state]}</span>
    {login.locked && result?.revision && <span className="tray-login-feedback">当前只读。</span>}
  </span>}>
    <button className="tray-action tray-login" type="button" aria-describedby="login-note" aria-disabled={disabled}
      onClick={() => {
        if (!disabled && result?.revision) login.change({ enabled, revision: result.revision },
          (policy, message) => announce({ policy, message }));
      }}>{state === "pending" ? "读取中…" : disabled ? "不可更改" : enabled ? "开启登录启动…" : "关闭登录启动…"}</button>
  </Row>;
}

function Settings(props: Pick<ManagementProps, "source" | "login" | "checking">) {
  const initial = document.documentElement.dataset.theme ?? "system";
  const [saved, setSaved] = useState(() => readTrayTheme() === initial);
  return <>
    <h1>设置</h1>
    <LoginRow {...props}/>
    <Row icon="settings" name="管理页外观" detail={<span role="status" id="theme-note">
      {saved ? "仅影响管理页，下次打开时沿用。" : "本页已生效，下次打开时可能无法保留。"}
    </span>}>
      <select aria-label="管理页外观" aria-describedby="theme-note" defaultValue={initial}
        onChange={event => {
          const mode = event.target.value;
          if (mode === "system" || mode === "light" || mode === "dark") setSaved(applyTrayTheme(mode));
        }}>
        <option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option>
      </select>
    </Row>
    <Row icon="power" name="关闭与退出" detail="关页后仍在托盘运行。右键托盘图标选「退出适窗」。"/>
  </>;
}

const recentLabels = {
  none: ["暂无评估记录", "本次运行暂无可显示的自动评估。"],
  unchanged: ["未调整窗口", "暂时无法确认未调整的具体原因。"],
  adjusted: ["已调整窗口", "暂时无法从本页撤销。"],
  unconfirmed: ["未能确认调整结果", "窗口可能只接受了部分调整，请以实际显示为准。"],
  restored: ["已恢复原样", "已核对这次自动调整的撤销结果。"],
  unavailable: ["暂时无法读取", "请从托盘检查适窗的运行状态。"],
  legacy: ["在原生面板查看结果", panelPath],
  pending: ["正在读取评估结果", "正在读取本次运行的记录…"],
};

type PageSource = {
  undo?: { busy: boolean; open(report: (policy: object, message: string) => void): void };
  client: Pick<TauriIpcClient, "readTrayLogin" | "readTrayRecent" | "readTrayGroups" | "readTrayExceptionActions">;
  policy: { mode: TrayMode; memory: string } | null;
};

function Recent({ client, policy, undo, hotkeys }: PageSource & { hotkeys: HotkeyPage }) {
  const [notice, announce] = useState<{ policy: object; message: string }>();
  if (!policy) return <RecentCard result="pending"/>;
  if (policy.mode === "unavailable") return <RecentCard result="unavailable"/>;
  if (policy.memory === "legacy") return <RecentCard result="legacy"/>;
  const button = undo && <button ref={keepActionFocus} type="button" className="tray-action" disabled={undo.busy} aria-disabled={undo.busy}
    onClick={() => undo.open((policy, message) => announce({ policy, message }))}>确认并撤销…</button>;
  return <RecentRead client={client} policy={policy} button={button} hotkeys={hotkeys}
    notice={notice?.policy === policy && !undo?.busy ? notice.message : ""}/>;
}

// 一次有效状态读取对应一个独立快照。隐藏、失联或换页即卸载，恢复结果只信新读回。
type RecentAction = { button?: ReactNode; shortcut?: ReactNode; notice?: string };
function RecentRead({ client, policy, button, hotkeys, notice }:
  PageSource & { policy: object; button?: ReactNode; hotkeys: HotkeyPage; notice: string }) {
  const [answer, setAnswer] = useState<{ policy: object; value: TrayRecent | null }>();
  useEffect(() => {
    if (document.hidden) return;
    let current = true;
    const accept = (value: TrayRecent | null) => {
      if (current && !document.hidden) setAnswer({ policy, value });
    };
    void client.readTrayRecent(() => current && !document.hidden).then(accept, () => accept({ outcome: "unavailable", recheckOriginal: false }));
    return () => { current = false; };
  }, [client, policy]);
  const record = answer?.policy === policy ? answer.value : undefined;
  const working = policy.mode === "global" || policy.mode === "listed";
  if (record?.outcome === "unchanged") {
    const canTry = working && !hotkeys.disabled && !hotkeys.readOnly;
    return <UnchangedCard hotkeys={canTry ? hotkeys : undefined} reason={record.reason}/>;
  }
  const recheck = working && !hotkeys.readOnly && record?.outcome === "adjusted" && record.recheckOriginal;
  return <RecentCard result={record === null ? "legacy" : record?.outcome ?? "pending"}
    notice={notice} recheck={recheck} button={recheck && button}
    shortcut={recheck && <UndoShortcut hotkeys={hotkeys}/>}/>;
}

type TrialInfo = { hotkeys?: HotkeyPage; reason: TrayRecent["reason"] };

// 入口消失时，只有正在使用这个入口的键盘用户需要焦点落点。
function keepActionFocus(button: HTMLButtonElement | null) {
  if (!button) return;
  return () => {
    if (!document.hidden && document.activeElement === button) {
      button.closest("main")?.focus({ preventScroll: true });
    }
  };
}

function UnchangedCard({ hotkeys, reason }: TrialInfo) {
  const [expanded, setExpanded] = useState(false);
  const detail = reason === "same_frame" ? "建议的大小和位置与原窗口相同。"
    : reason === "below_minimum" ? "建议尺寸低于应用允许的最小尺寸。"
    : undefined;
  return <RecentCard result="unchanged" detail={detail}
    button={hotkeys && <button ref={keepActionFocus} type="button" className="tray-action" aria-expanded={expanded}
      onClick={() => setExpanded(!expanded)}>{expanded ? "收起说明" : "如何试调"}</button>}
    shortcut={hotkeys && expanded && <TrialHelp hotkeys={hotkeys}/>}/>;
}

function TrialHelp({ hotkeys }: { hotkeys: HotkeyPage }) {
  const keys = useCheckedKeys(hotkeys, !hotkeys.warning);
  return <div className="tray-trial-help" role="status">
    {keys ? typeof keys[0] === "string"
      ? <><span>先切回目标窗口，再按「试调当前窗」</span><kbd>{formatShortcut(keys[0])}</kbd></>
      : "试调快捷键已关闭。自动适配不受影响。"
      : keys === null ? "「试调当前窗」未启用，可在「快捷键」页设置。"
      : "可在「快捷键」页查看「试调当前窗」组合。"}
  </div>;
}

function RecentCard({ result, recheck, button, shortcut, notice, detail }:
  RecentAction & { result: keyof typeof recentLabels; recheck?: boolean; detail?: string }) {
  const [title, fallback] = recentLabels[result];
  const icon: TraySymbol = result === "restored" ? "undo"
    : result === "adjusted" ? "fit"
    : result === "legacy" ? "panel"
    : "info";
  return <section className="tray-recent">
    <h2><TrayIcon name="clock" size={15}/>最近一次自动评估</h2>
    <div className="tray-sheet">
      <div className="tray-row" aria-live="polite" aria-busy={result === "pending"}>
        <TrayIcon name={icon} size={22}/>
        <div><strong>{title}</strong><p>{recheck
          ? (button ? "请在系统菜单中确认应用。" : "右键托盘图标查看上次自动调整。")
          : detail ?? fallback}</p>
          {notice && result === "adjusted" && <p>{notice}</p>}
        </div>
        {button}
      </div>
      {shortcut}
    </div>
  </section>;
}

interface ManagementProps {
  hotkeys: HotkeyPage;
  source: PageSource;
  rules: { missing: boolean; open(receive: (policy: object, message: string) => void): void };
  login: { locked: boolean; change(target: LoginTarget, receive: (policy: object, message: string) => void): void };
  groups: { disabled: boolean; missing: boolean; notice: string; change(target: GroupTarget): void };
  mode: TrayMode | "pending";
  title: string;
  hint: string;
  scope: string;
  remembered: boolean;
  checking: boolean;
  notice: string;
  noticeTone: NoticeTone;
  actions: Record<"status" | "global" | "memory" | "exceptions" | "exclusions", ReactNode>;
}

type ApplicationProps = Pick<ManagementProps, "mode" | "hotkeys" | "rules"> & {
  keys: TrayKeys | null | undefined;
  openKeys(): void;
};

function ApplicationGuide({ mode, hotkeys, keys, openKeys, rules }: ApplicationProps) {
  const [answer, setAnswer] = useState<{ policy: object; message: string }>();
  const [collapsed, collapse] = useState(false);
  // 全局用户按需展开，指定应用直接展示。两者都不改变暂停和撤权入口。
  const [expanded, setExpanded] = useState(false);
  const working = mode === "listed" || mode === "global";
  const activeKeys = useCheckedKeys(hotkeys, working && (mode === "listed" || expanded) && !hotkeys.warning);
  const current = hotkeys.disabled || hotkeys.warning ? undefined : working ? activeKeys : keys;
  const optional = mode === "global" ? "全局适配无需逐个添加。" : mode === "paused"
    ? "恢复自动适配后才生效。" : "无需开启全局适配。";
  const guide = <div className="tray-trial-help" role="status">
    {current ? <><span>切回目标应用，按「添加应用」</span><kbd>{formatShortcut(current[1])}</kbd></>
      : current === null ? <>
        「添加应用」未启用。
        {working &&
          <button type="button" className="tray-action" onClick={openKeys}>设置快捷键</button>}
      </> : "可在「快捷键」页查看「添加应用」组合。"}
  </div>;
  const available = !hotkeys.readOnly && hotkeys.policy?.memory !== "legacy" && mode !== "unavailable";
  const canManage = available && mode !== "manual";
  const helpOnly = canManage && rules.missing;
  const showSteps = helpOnly && !collapsed;
  const steps = panelPath + "进入「应用管理」，选中应用，再点「停用所选」「启用所选」或「移除」。";
  const message = answer?.policy === hotkeys.policy && !hotkeys.disabled ? answer?.message : "";
  return <section>
    <h2>单独适配（可选）</h2>
    <div className="tray-sheet tray-fit-scope">
      <Row icon="apps" name="单独授权" detail={mode === "pending" ? "读取中…"
        : available ? `${optional}添加时确认后替换原有规则，只影响新窗口。` : "暂时无法读取，请在原生面板管理。"}>
        {canManage && <button ref={keepActionFocus} type="button" className="tray-action"
          aria-disabled={hotkeys.disabled} aria-expanded={rules.missing ? showSteps : undefined}
          onClick={() => {
            if (hotkeys.disabled) return;
            if (rules.missing) collapse(!collapsed);
            else rules.open((policy, message) => setAnswer({ policy, message }));
          }}>{rules.missing ? (showSteps ? "收起管理步骤" : "查看管理步骤") : "管理单独适配…"}</button>}
      </Row>
      {showSteps ? <div role="status" className="tray-trial-help">{steps}</div>
        : message && <div role="status" className="tray-trial-help">{message}</div>}
      {available && mode !== "global" && mode !== "pending" && guide}
      {(!helpOnly || mode === "global") && <details onToggle={event => setExpanded(event.currentTarget.open)}>
        <summary><TrayIcon name="keys" size={16}/>{mode === "global"
          ? (helpOnly ? "如何添加应用" : "添加或管理应用") : "管理单独启用的应用"}<TrayIcon name="next" size={15}/></summary>
        {available && mode === "global" && expanded && guide}
        {!helpOnly && <p>{steps}</p>}
      </details>}
    </div>
  </section>;
}

function FitOptions({ rules, mode, remembered, actions, check, keys, openKeys, hotkeys }: ApplicationProps
  & Pick<ManagementProps, "remembered" | "actions"> & { check: ReturnType<typeof useExceptionCheck> }) {
  const endHint = mode === "paused" ? "撤回后，单独启用的应用仍会暂停。" : "撤回后，本次已启用的单独规则仍有效。";
  return <>
    {(actions.exclusions || actions.exceptions || mode === "pending") && <section className="tray-fit-rows">
      <div className="tray-exception-head">
        <h2>应用例外</h2>
        <button className="tray-action" type="button" aria-disabled={check.disabled}
          onClick={check.read}>刷新可用操作</button>
      </div>
      <div aria-live="polite" aria-busy={check.pending}>
        <Row icon="except" name="仅本次运行" detail={check.temporary}>{actions.exceptions}</Row>
        <Row icon="except" name="重启后仍有效" detail={check.persistent}>{actions.exclusions}</Row>
      </div>
    </section>}
    {(actions.global || actions.memory) && <section className="tray-fit-rows">
      <h2>全局授权</h2>
      {actions.global && <Row icon="fit" name="本次全局适配"
        detail={mode === "global" ? "结束后，本次单独授权仍有效。" : "只调整合格的新窗口，退出适窗后结束。"}>
        {actions.global}
      </Row>}
      {actions.memory && <Row icon="persist" name="长期全局适配"
        detail={remembered ? endHint : "单独确认后，重启仍保留授权和暂停。"}>
        {actions.memory}
      </Row>}
    </section>}
    <ApplicationGuide rules={rules} mode={mode} hotkeys={hotkeys} keys={keys} openKeys={openKeys}/>
    <section>
      <h2>适配范围</h2>
      <div className="tray-sheet tray-fit-scope">
        <Row icon="shield" name="哪些窗口会保持原样" detail="已有窗口、隐私应用、全屏窗口，以及无法可靠识别的窗口。"/>
        <details>
          <summary><TrayIcon name="fit" size={16}/>什么时候会调整窗口<TrayIcon name="next" size={15}/></summary>
          <p>全局适配按窗口外框、桌面可用空间和系统缩放估算。改善明显、结果稳定时才调整。</p>
          <p>缩小前还要核对应用给出的最小尺寸。仅凭这些信息，无法确认侧栏和文字能否完整显示。</p>
          <p>单独启用的应用按你确认的规则处理，条件不符就保持原样。</p>
        </details>
      </div>
    </section>
  </>;
}

// 首页提示和冲突修复共用一次读取。仅有效快照中的 null 代表缺键，未核实的状态为 undefined。
function useCheckedKeys(hotkeys: HotkeyPage, visible: boolean) {
  return useKeyStatus(hotkeys, visible)?.active;
}

function useKeyStatus({ client, policy, readOnly }: HotkeyPage, visible: boolean) {
  const [reply, setReply] = useState<{ policy: object; active?: TrayKeys | null; restart?: boolean }>();
  const needed = visible && !readOnly && policy?.memory !== "legacy";
  useEffect(() => {
    setReply(undefined);
    if (!needed || !policy || document.hidden) return;
    let current = true;
    void client.readTrayHotkeys().then(value => {
      if (!current || document.hidden) return;
      if (value?.revision) setReply({ policy, active: value.active });
      else if (value?.problem === "restart_required") setReply({ policy, restart: true });
    }, () => { /* 读取失败不代表没有生效的组合。 */ });
    return () => { current = false; };
  }, [client, policy, needed]);
  return needed && reply?.policy === policy ? reply : undefined;
}

// 只在能核对原窗口时挂载。未读回有效组合前保留查询路径，不推断撤销资格。
function UndoShortcut({ hotkeys }: { hotkeys: HotkeyPage }) {
  const keys = useCheckedKeys(hotkeys, !hotkeys.disabled && !hotkeys.warning);
  return <div className="tray-undo-key">
    {keys ? <><span>也可先切回原窗口，再按「撤销本窗」</span><kbd>{formatShortcut(keys[2])}</kbd></>
      : keys === null ? "「撤销本窗」未启用，可在「快捷键」页设置。"
      : "可在「快捷键」页查看「撤销本窗」组合。"}
  </div>;
}

// 操作由 TrayStatus 按可信快照提供。页面切换只改视图，不重新连接，不复制授权状态。
export function TrayManagement({ hotkeys, source, rules, login, groups, mode, title, hint, scope, remembered, checking, notice, noticeTone, actions }: ManagementProps) {
  const [page, setPage] = useState<Page>("home");
  const [draft, setDraft] = useState<KeyDraft>();
  const main = useRef<HTMLElement>(null);
  const home = page === "home";
  const canEditKeys = !hotkeys.readOnly
    && hotkeys.policy?.mode !== "unavailable"
    && hotkeys.policy?.memory !== "legacy"
    && hotkeys.warning !== "legacy";
  const hasKeyDraft = canEditKeys && draft?.client === hotkeys.client;
  const keyStatus = useKeyStatus(hotkeys, (home || page === "fit")
    && (mode === "manual" || mode === "disabled" || mode === "paused"));
  const keys = keyStatus?.active;
  const restart = keyStatus?.restart || hotkeys.warning === "restart_required";
  const missingKeys = keys === null || (restart && (mode === "manual" || mode === "disabled" || mode === "paused"));
  // 修复前不能开启或恢复，撤回长期授权和移除例外仍可用。
  const fitActions = missingKeys || restart
    ? { ...actions, global: mode === "global" ? actions.global : null, memory: remembered ? actions.memory : null }
    : actions;
  const check = useExceptionCheck(source.client, source.policy, checking || !actions.exclusions);
  function open(next: Page, focusContent = true) {
    if (page !== next) check.clear();
    setPage(next);
    if (main.current) {
      main.current.scrollTop = 0;
      if (focusContent) main.current.focus();
    }
  }

  return <div className="tray-shell">
    <nav aria-label="管理页">
      <div className="tray-brand"><TrayMark/><span>适窗</span></div>
      {pageKeys.map(item => {
        const unsaved = item === "keys" && hasKeyDraft;
        const tip = unsaved ? `${pages[item]}（有未保存更改）` : pages[item];
        return <button key={item} type="button"
          aria-current={item === page ? "page" : undefined}
          aria-label={pages[item]}
          aria-description={unsaved ? "有未保存更改" : undefined}
          title={tip}
          data-unsaved={unsaved || undefined}
          onClick={() => open(item)}>
          <TrayIcon name={item}/><span>{pages[item]}</span>
          {unsaved && <span className="tray-nav-dot" aria-hidden="true"/>}
        </button>;
      })}
      <select aria-label="切换页面" value={page} onChange={event => open(event.target.value as Page, false)}>
        {pageKeys.map(item => <option key={item} value={item}>{pages[item]}</option>)}
      </select>
    </nav>
    <main ref={main} className={home ? "tray-home" : undefined} tabIndex={-1} aria-label={pages[page]}>
      {home || page === "fit" ? <>
        <header data-mode={mode} className="tray-state">
          <div>
            {!home && <small>{scope}</small>}
            <h1><span role="status" aria-busy={checking}>{title}</span></h1>
            <p aria-live="polite">{restart ? "快捷键未完全释放，请重启适窗。"
              : missingKeys ? "快捷键未启用，可能被占用或配置无效。" : hint}</p>
          </div>
          {missingKeys ? !restart && <button type="button" className="tray-action tray-action--primary" onClick={() => open("keys")}>设置快捷键</button>
            : actions.status ?? (home && (actions.global || actions.memory) &&
            <div className="tray-actions">{actions.global}{actions.memory}</div>)}
        </header>
        <div className="tray-notice" data-tone={noticeTone} aria-live="polite">{notice}</div>
        {home ? <>
          {mode === "manual" && keys && !checking && !hotkeys.warning &&
            <section className="tray-manual-keys tray-sheet" aria-label="手动快捷键">
              <p>先切回目标窗口，再按对应快捷键。</p>
              <dl>
                {typeof keys[0] === "string" ? <div><dt>试调当前窗</dt><dd><kbd>{formatShortcut(keys[0])}</kbd></dd></div>
                  : <div><dt>添加应用</dt><dd><kbd>{formatShortcut(keys[1])}</kbd></dd></div>}
                <div><dt>撤销本窗</dt><dd><kbd>{formatShortcut(keys[2])}</kbd></dd></div>
              </dl>
            </section>}
          <Recent {...source} hotkeys={hotkeys}/>
          <section className="tray-common">
            <h2>常用操作</h2>
            {(actions.exceptions || actions.exclusions) && <Row icon="except" name="应用例外"
              detail={mode === "pending" ? "正在读取可用操作…" : mode === "global"
                ? "在系统菜单中选择应用，只影响新窗口。退出适窗后仅保留长期例外。"
                : "在系统菜单中移除例外，不会自动开启适配。"}>
              <div className="tray-actions">{actions.exceptions}{actions.exclusions}</div>
            </Row>}
            <button className="tray-row" type="button" onClick={() => open("fit")}>
              <TrayIcon name="fit"/>
              <span>自动适配管理<small>{scope}</small></span>
              <TrayIcon name="next" size={16}/>
            </button>
          </section>
        </> : <FitOptions rules={rules} mode={mode} remembered={remembered} actions={fitActions} check={check}
          keys={keys} hotkeys={hotkeys} openKeys={() => open("keys")}/>}
      </> : page === "settings" ? <Settings source={source} login={login} checking={checking}/> : page === "groups"
        ? <GroupPage source={source} groups={groups} openKeys={() => open("keys")}/>
        : <TrayHotkeys {...hotkeys} draft={draft} edit={setDraft} guide={<KeyGuide/>}/>}
    </main>
  </div>;
}
