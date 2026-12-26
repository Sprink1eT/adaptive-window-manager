import { useCallback, useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch } from "react";
import { Icon } from "./Icon";
import { Landscape } from "./Landscape";
import { Setup, sizeText } from "./Setup";
import { apps, message, samples, type Action, type AppId, type Feedback, type Scene } from "./model";
import type { Frame } from "./comfort";

export function Tile({ id }: { id: AppId }) {
  return <span className="tile" style={{ background: "var(--" + samples[id].color + ")" }}>
    <Icon name={id === "album" ? "photo" : id === "notes" ? "note" : "folder"} size={14}/>
  </span>;
}

function Content({ id }: { id: AppId }) {
  if (id === "album") return <div className="album">
    <div className="photoHeading"><strong>旅途拾光</strong><span>3 张照片</span><Icon name="heart"/><Icon name="apps"/></div>
    <div className="photos">{(["mountain", "coast", "dusk"] as const).map((item, i) =>
      <div key={item}><Landscape scene={item}/>{["雪峰", "海风", "暮色"][i]}</div>)}</div>
  </div>;
  if (id === "notes") return <div className="notes">
    <strong>湖边的周末</strong><p>沿着东岸的小路出发，赶在第一班渡船前看日出。</p>
    <div>✓ 带上相机和备用电池</div><div>○ 寄一张手写明信片</div>
  </div>;
  return <div className="files">
    <strong>我的文档</strong>
    {["旅行照片", "周末计划", "读书摘录"].map((title, i) =>
      <div key={title}><Icon name="folder"/>{title}<span>6 月 {21 - i} 日</span></div>)}
  </div>;
}

type StageProps = {
  scene: Scene;
  dispatch: Dispatch<Action>;
  style: Feedback;
  replay: number;
  review: () => void;
};

export function Stage({ scene: s, dispatch, style, replay, review }: StageProps) {
  const id = s.active;
  const { area } = s;
  const { opening, applied } = s.windows[id];
  const current = applied?.frame ?? opening;
  const position = (axis: "x" | "y") => applied?.kind === "move" && opening[axis] !== current[axis]
    ? opening[axis] + " → " + current[axis] : current[axis];
  const pos = (r: Frame): CSSProperties => ({
    left: r.x * 100 / area.width + "%", top: r.y * 100 / area.height + "%",
    width: r.width * 100 / area.width + "%", height: r.height * 100 / area.height + "%",
  });

  // 保持外框和工作区同比。贴签不够放时改用独立控制条，避免遮住窗口。
  const stage = useRef<HTMLElement>(null);
  const [space, setSpace] = useState({ width: 0, height: 0 });
  useLayoutEffect(() => {
    if (!stage.current) return;
    setSpace(stage.current.getBoundingClientRect());
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => setSpace(entry.contentRect));
    observer.observe(stage.current);
    return () => observer.disconnect();
  }, []);
  const ratio = Math.min(space.width / area.width, space.height / area.height);
  const flush = current.y * ratio < 39;
  const bottom = (area.height - current.y - current.height) * ratio;
  const detached = ratio > 0 && (current.width * ratio < 140 || (flush && bottom < 39));

  // 贴签组在窗沿和独立条之间换位会重建 DOM。仅在卸载时焦点确实属于它时接回。
  const tabFocus = useRef(-1);
  const trackTabs = useCallback((group: HTMLDivElement | null) => {
    if (!group) return;
    const buttons = Array.from(group.querySelectorAll("button"));
    if (tabFocus.current >= 0 && document.activeElement === document.body) {
      buttons[tabFocus.current]?.focus({ preventScroll: true });
    }
    tabFocus.current = -1;
    return () => {
      tabFocus.current = buttons.findIndex(button => button === document.activeElement);
    };
  }, []);

  // 从设置或托盘返回不重播过去的判断。只有当次操作和显式示例会浮出反馈。
  const opened = useRef(s.serial);
  const animated = s.serial !== opened.current && ["manual", "auto", "keep"].includes(s.result);
  const label = replay ? "这样就好" : s.result === "keep" ? "保留原样"
    : applied?.kind === "move" ? "仅移动" : s.result === "auto" ? "已调整" : "已试调";
  const feedbackKey = s.serial + "-" + replay;
  const [finished, finish] = useState<string>();
  const rail = <div className={"rail" + (detached ? " detached" : flush ? " flush" : "")}>
    <div ref={trackTabs} className="tabs" role="group" aria-label="切换模拟应用">
      {apps.map(app => <button key={app} aria-pressed={app === id} title={samples[app].title}
        aria-label={samples[app].title} onClick={() => dispatch({ type: "switch", id: app })}>
        <Tile id={app}/><span className="tabName">{samples[app].title}</span>
      </button>)}
    </div>
    {(animated || replay > 0) && finished !== feedbackKey && <div className={"feedback" + (style === "这样就好" ? " words" : "")}
      key={feedbackKey} aria-hidden="true" onAnimationEnd={e => {
        if (e.target === e.currentTarget) finish(feedbackKey);
      }}>
      <Icon name="check" size={16}/>{style === "这样就好" && <b>{label}</b>}
    </div>}
  </div>;
  return <>
    <div className={"experiment" + (area.height > area.width ? " portrait" : "")}>
      <Setup scene={s} send={dispatch}/>
      <section className="stage" aria-label="模拟桌面" ref={stage}>
        <div className="desktop" style={{ "--ratio": area.width / area.height } as CSSProperties}>
          <Landscape scene="desk"/>
          {applied && animated && s.result !== "keep" &&
            <div aria-hidden="true" className="origin" style={pos(opening)}/>}
          <div className="frame" style={pos(current)}>
            {!detached && rail}
            <div className="window" aria-hidden="true">
              <div className="bar"><Tile id={id}/>{samples[id].title}<i/><Icon name="min"/><Icon name="max"/><Icon name="close"/></div>
              <Content id={id}/>
            </div>
          </div>
        </div>
      </section>
    </div>
    {detached && rail}
    <div className="actions">
      <div className="readout" role="status">
        <strong>{samples[id].title}</strong>
        <span>{applied?.kind === "resize" && sizeText(opening) + " → "}{sizeText(current)}</span>
        <span>左 {position("x")} · 上 {position("y")}</span>
        <p>{message(s)}{s.result === "changed" && <button onClick={review}>查看建议</button>}</p>
      </div>
      <div className="pair">
        <button className="secondary" disabled={!applied} onClick={() => dispatch({ type: "undo" })}><Icon name="undo"/>撤销</button>
        <button className="primary" onClick={() => dispatch({ type: "fit" })}><Icon name="fit"/>试调当前窗口</button>
      </div>
    </div>
  </>;
}
