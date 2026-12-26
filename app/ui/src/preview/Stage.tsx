import { useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch } from "react";
import { Icon } from "./Icon";
import { Landscape } from "./Landscape";
import { Setup, sizeText } from "./Setup";
import { Content, Tile } from "./Sample";
import { message, samples, type Action, type Feedback, type Scene } from "./model";
import type { Frame } from "./comfort";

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

  // 保持外框和工作区同比。勾选反馈不够放时移到桌面下方，避免遮住窗口。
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

  // 从设置或托盘返回不重播过去的判断。只有当次操作和显式示例会浮出反馈。
  const opened = useRef(s.serial);
  const animated = s.serial !== opened.current && ["manual", "auto", "keep"].includes(s.result);
  const label = replay ? "这样就好" : s.result === "keep" ? "保留原样"
    : applied?.kind === "move" ? "仅移动" : s.result === "auto" ? "已调整" : "已试调";
  const feedbackKey = s.serial + "-" + replay;
  const [finished, finish] = useState<string>();
  // 下方独立栏始终留位，提示淡出时不挪动用户正要点击的撤销按钮。
  const rail = <div className={"rail" + (detached ? " detached" : flush ? " flush" : "")}>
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
