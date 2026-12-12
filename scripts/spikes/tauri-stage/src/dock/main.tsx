import { StrictMode, useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DockView } from "./DockView";
import { applyTokens, resolveDark, type Appearance, type Member } from "./tokens";
import "./dock.css";

interface DockState { order: number[]; current: number | null; expanded: boolean; visible: boolean; notice: { id: number; text: string } | null }
interface Init { tokens: unknown; members: Member[]; state: DockState; settings: Appearance }

/** 浏览器一格滚轮的 deltaY 约 100，Win32 的一格是 120；换算成标准增量交给后端的状态机累积。 */
const WHEEL_PX_PER_NOTCH = 100;
const NOTCH = 120;
const NOTICE_MS = 1800;

const intent = (kind: string, extra: { id?: number | null; delta?: number } = {}) =>
  invoke("dock_intent", { kind, id: extra.id ?? null, delta: extra.delta ?? null });

function Dock({ init }: { init: Init }) {
  const [state, setState] = useState(init.state);
  const [settings, setSettings] = useState(init.settings);
  const [hoverId, setHoverId] = useState<number | null>(null);
  const [notices, setNotices] = useState<Record<number, string>>({});
  const [idle, setIdle] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const idleTimer = useRef<number>(0);
  const byId = new Map(init.members.map((m) => [m.id, m]));
  const members = state.order.map((id) => byId.get(id)).filter((m): m is Member => !!m);

  const wake = useCallback(() => {
    setIdle(false);
    window.clearTimeout(idleTimer.current);
    // 闲置 idle_ms 后淡化（展开态由 CSS 忽略）
    idleTimer.current = window.setTimeout(() => setIdle(true), 1500);
  }, []);

  useEffect(() => {
    wake();
    const subs = [
      listen<DockState>("dock-state", (e) => {
        setState(e.payload);
        const n = e.payload.notice;
        if (n) {
          setNotices((o) => ({ ...o, [n.id]: n.text }));
          window.setTimeout(() => setNotices((o) => { const c = { ...o }; delete c[n.id]; return c; }), NOTICE_MS);
        }
      }),
      listen<Appearance>("appearance", (e) => setSettings(e.payload)),
    ];
    return () => { subs.forEach((s) => void s.then((off) => off())); };
  }, [wake]);

  // 状态可见（两次 rAF = 浏览器已提交一帧）后上报，供延迟定位；首次也报“ready”
  const first = useRef(true);
  useEffect(() => {
    const what = first.current ? "ready" : state.expanded ? "expanded" : "state";
    first.current = false;
    requestAnimationFrame(() => requestAnimationFrame(() => void invoke("dock_visible", { what, expanded: state.expanded, current: state.current })));
  }, [state.expanded, state.current]);

  // 主题/令牌：设置变化或系统明暗变化时重写 CSS 变量，并把解析出的明暗告诉后端（用于原生预览窗配色与材质）
  useEffect(() => {
    const apply = () => {
      if (!rootRef.current) return;
      applyTokens(document.documentElement, init.tokens, settings);
      void invoke("report_theme", { dark: resolveDark(settings) });
    };
    apply();
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [settings, init.tokens]);

  // 滚轮：必须是非 passive 监听才能 preventDefault，不然页面会尝试滚动
  useEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      wake();
      void intent("wheel", { delta: Math.round((-e.deltaY * NOTCH) / WHEEL_PX_PER_NOTCH) });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [wake]);

  return (
    <div ref={rootRef} style={{ position: "absolute", inset: 0 }}>
      <DockView members={members} current={state.current} expanded={state.expanded} idle={idle} hoverId={hoverId} notices={notices}
        onEnter={() => { wake(); void intent("enter"); }}
        onLeave={() => { setHoverId(null); wake(); void intent("leave"); }}
        onRowEnter={(id) => { setHoverId(id); void intent("row_hover", { id }); }}
        onClick={(id) => void intent("click", { id })}
        onContext={() => void invoke("open_settings")} />
    </div>
  );
}

void invoke<Init>("dock_init").then((init) => {
  createRoot(document.getElementById("root")!).render(<StrictMode><Dock init={init} /></StrictMode>);
});
