import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DockView } from "../dock/DockView";
import { SPEED_TIERS, applyTokens, resolveDark, type Appearance, type Member } from "../dock/tokens";
import "../dock/dock.css";
import { Card, Segmented, Slider, SwitchRow, TitleBar } from "./widgets";

const MATERIALS: Appearance["material"][] = ["minimal", "mica", "glass"];
const THEMES: Appearance["theme"][] = ["auto", "light", "dark"];
const ANCHORS: Appearance["dock_anchor"][] = ["screen_edge", "group"];
// 预览用的演示成员：只有字母徽标，不取真实窗口信息
const DEMO: Member[] = ["A", "B", "C", "D"].map((label, i) => ({ id: i + 1, label, protected: label === "D", icon: null }));

const FALLBACK: Appearance = { material: "minimal", speed: 1, idle_opacity: 0.55, hover_preview: true, wheel_switch: true, theme: "auto", reduce_motion: false, dock_anchor: "screen_edge" };

export function App() {
  const [s, setS] = useState<Appearance>(FALLBACK);
  const [tokens, setTokens] = useState<unknown>(null);
  const [expanded, setExpanded] = useState(true);
  const [current, setCurrent] = useState(1);
  const [fellBack, setFellBack] = useState(false);
  const stage = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void invoke<{ tokens: unknown; settings: Appearance }>("dock_init").then((i) => { setTokens(i.tokens); setS(i.settings); });
    const subs = [
      listen<Appearance>("appearance", (e) => setS(e.payload)),
      listen("material-fallback", () => setFellBack(true)),
    ];
    return () => { subs.forEach((p) => void p.then((off) => off())); };
  }, []);

  // 窗口自身与预览共用同一份明暗解析
  useEffect(() => {
    document.documentElement.dataset.theme = resolveDark(s) ? "dark" : "light";
    if (stage.current && tokens) applyTokens(stage.current, tokens, s);
  }, [s, tokens]);

  const patch = (p: Partial<Appearance>) => {
    setS((o) => ({ ...o, ...p })); // 先乐观更新，界面立刻可见；后端校验后会用 appearance 事件回写
    void invoke("settings_patch", { patch: p });
  };
  const speedIdx = Math.max(0, SPEED_TIERS.findIndex(([, v]) => v === s.speed));

  return (
    <div className="window">
      <TitleBar title="外观设置" />
      <main className="content">
        <span className="caption">实时预览</span>
        <div className="preview-stage" ref={stage} aria-label="切换坞预览">
          <DockView members={DEMO} current={current} expanded={expanded} hoverId={null}
            onEnter={() => setExpanded(true)} onLeave={() => setExpanded(false)} onClick={setCurrent} />
        </div>
        <span className="caption">外观</span>
        <Card>
          <div className="row"><span>材质</span>
            <Segmented label="材质" options={["极简", "云母", "玻璃"]} value={MATERIALS.indexOf(s.material)} onChange={(i) => patch({ material: MATERIALS[i] })} /></div>
          {fellBack && s.material !== "minimal" && <p className="hint">当前系统不支持该材质，已降级为纯色。</p>}
          <div className="row"><span>主题</span>
            <Segmented label="主题" options={["跟随系统", "亮色", "暗色"]} value={THEMES.indexOf(s.theme)} onChange={(i) => patch({ theme: THEMES[i] })} /></div>
          <div className="row"><span>吸附位置</span>
            <Segmented label="吸附位置" options={["屏幕边缘", "分组旁"]} value={ANCHORS.indexOf(s.dock_anchor)} onChange={(i) => patch({ dock_anchor: ANCHORS[i] })} /></div>
          <div className="row"><span>动画速度</span>
            <Segmented label="动画速度" options={SPEED_TIERS.map(([n]) => n)} value={speedIdx} onChange={(i) => patch({ speed: SPEED_TIERS[i][1] })} /></div>
          <div className="row"><span>闲置透明度</span>
            <Slider label="闲置透明度" min={0.2} max={1} step={0.05} value={s.idle_opacity} onChange={(v) => patch({ idle_opacity: v })} /></div>
          <SwitchRow label="减少动态效果" checked={s.reduce_motion} onChange={(v) => patch({ reduce_motion: v })} />
        </Card>
        <span className="caption">行为</span>
        <Card>
          <SwitchRow label="悬停预览" checked={s.hover_preview} onChange={(v) => patch({ hover_preview: v })} />
          <SwitchRow label="滚轮切换" checked={s.wheel_switch} onChange={(v) => patch({ wheel_switch: v })} />
        </Card>
      </main>
    </div>
  );
}
