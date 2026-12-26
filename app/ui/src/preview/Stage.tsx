import { useRef, type CSSProperties, type Dispatch } from "react";
import { Icon } from "./Icon";
import { Landscape } from "./Landscape";
import { apps, message, samples, type Action, type AppId, type Feedback, type Scene } from "./model";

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
  top: boolean;
  style: Feedback;
  replay: number;
};

export function Stage({ scene: s, dispatch, top, style, replay }: StageProps) {
  const id = s.active;
  const { before, after } = samples[id];
  const fitted = s.fitted[id];
  const [x, y, width, height] = fitted ? after : before;
  const pos = (frame: readonly number[]): CSSProperties => ({
    left: frame[0] / 16 + "%", top: top ? 0 : frame[1] / 9 + "%",
    width: frame[2] / 16 + "%", height: frame[3] / 9 + "%",
  });
  // 从设置或托盘返回不重播过去的判断。只有当次操作和显式示例会浮出贴签。
  const opened = useRef(s.serial);
  const animated = s.serial !== opened.current && ["manual", "auto", "keep"].includes(s.result);
  const positive = animated || replay > 0;
  return <>
    <section className={"stage" + (top ? " flush" : "")} aria-label="模拟桌面">
      <Landscape scene="desk"/>
      {fitted && animated && s.result !== "keep" && !top && <div aria-hidden="true" className="origin" style={pos(before)}/>}
      <div className={"window win-" + id + (fitted ? " fitted" : "")} style={pos([x, y, width, height])}>
        <div className="tabs" role="group" aria-label="切换模拟应用">
          {apps.map(app => <button key={app} aria-pressed={app === id} onClick={() => dispatch({ type: "switch", id: app })}>
            <Tile id={app}/>{samples[app].title}
          </button>)}
        </div>
        {positive && <div className={"feedback" + (style === "这样就好" ? " words" : "")}
          key={s.serial + "-" + replay + "-" + String(top)} aria-hidden="true">
          <Icon name="check" size={16}/>{style === "这样就好" && <b>这样就好</b>}
        </div>}
        <div className="dummy" aria-hidden="true">
          <div className="bar"><Tile id={id}/>{samples[id].title}<i/><Icon name="min"/><Icon name="max"/><Icon name="close"/></div>
          <Content id={id}/>
        </div>
      </div>
    </section>
    <div className="actions">
      <div className="readout" role="status">
        <strong>{samples[id].title}</strong><span>{width} × {height}</span>
        <p>{message(s)}</p>
      </div>
      <div className="pair">
        <button className="secondary" disabled={!fitted} onClick={() => dispatch({ type: "undo" })}><Icon name="undo"/>撤销</button>
        <button className="primary" onClick={() => dispatch({ type: "fit" })}><Icon name="fit"/>试调当前窗口</button>
      </div>
    </div>
  </>;
}
