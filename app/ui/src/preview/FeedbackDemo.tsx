import { useEffectEvent, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { prefersReducedMotion } from "../theme";
import type { Frame, Size } from "./comfort";
import { Icon } from "./Icon";
import type { Feedback } from "./model";
import { clamp, layout, type Dock } from "./strip";
import { Signal, signalWidth } from "./Signal";
import { metrics } from "./TripAlbum";

const cases = ["已合适", "有建议", "自动调整", "没把握"] as const;
type Scene = typeof cases[number];
type Phase = "ok" | "offer" | "compare" | "auto" | "restored" | "rewind" | "growing" | "hidden";
type Entry = { phase: Phase; key: number };
type Props = {
  base: Frame;
  desk: Size;
  album: boolean;
  mode: Feedback;
  setMode?: (mode: Feedback) => void;
  before?: Frame;
  intro: boolean;
  count: number;
  edge: (frame: Frame) => Dock;
  apply: (frame: Frame, before?: Frame) => void;
};

export function widen(frame: Frame, desk: Size): Frame | null {
  const extra = metrics(frame.width).extra;
  const width = frame.width + extra;
  if (width > desk.width || frame.width < 180 || frame.height < 140) return null;
  return { ...frame, x: clamp(frame.x - Math.round(extra / 2), 0, desk.width - width), width };
}

// 预览途中组标签必须跟着外框。拖动和缩放直接交还控制，不让旧动画追上来。
function useFrame(target: Frame, entry: Entry, done: () => void) {
  const { phase, key } = entry;
  const animate = phase === "growing" || phase === "compare" || phase === "restored" || phase === "rewind";
  const arrived = useEffectEvent(done);
  const [painted, paint] = useState(target);
  const last = useRef(target);
  const { x, y, width, height } = target;
  useLayoutEffect(() => {
    const end = { x, y, width, height };
    const start = last.current;
    let raf = 0;
    const since = performance.now();
    const skip = !animate || prefersReducedMotion() || start.width === width;
    function step(now: number) {
      const t = skip ? 1 : clamp((now - since) / 460, 0, 1);
      const fraction = t * t * (3 - 2 * t);
      const value = (a: number, b: number) => Math.round(a + fraction * (b - a));
      last.current = t === 1 ? end : { x: value(start.x, x), y, width: value(start.width, width), height };
      paint(last.current);
      if (t < 1) raf = requestAnimationFrame(step);
      else arrived();
    }
    step(since);
    return () => cancelAnimationFrame(raf);
  }, [x, y, width, height, animate, key]);
  return animate ? painted : target;
}

// 从完整宽度预留空间，伸缩过程中锚点不变。上方偏移时先看下方能否居中。
export function seat(win: Frame, desk: Size, dock: Dock, count: number,
  width: number, compare: boolean, preferBelow = false) {
  if (dock === "max" || dock === "small") return null;
  const plate = layout(dock, win, count, 0, false).plate;
  const required = compare ? 56 : 30;
  const center = win.x + win.width / 2;
  const right = desk.width - 6 - width / 2;
  const bottom = win.y + win.height;
  function side(below: boolean) {
    if ((below ? desk.height - bottom : win.y) < required) return null;
    const beside = dock === (below ? "bottom" : "top");
    const left = (beside ? plate.x + plate.width + 8 : 6) + width / 2;
    if (left > right) return null;
    return { left: clamp(center, left, right), top: below ? bottom + 4 : win.y - 4, below };
  }
  const upper = side(false);
  if (!preferBelow && upper?.left === center) return upper;
  const lower = side(true);
  if (!upper || (lower && (preferBelow || Math.abs(lower.left - center) < Math.abs(upper.left - center)))) {
    return lower;
  }
  return upper;
}

export function useExample({ base, desk, album, mode, setMode, before, apply, count, edge, intro }: Props) {
  const [scene, setScene] = useState<Scene>("已合适");
  const [entry, setEntry] = useState<Entry>({ phase: intro ? "ok" : "hidden", key: 0 });
  const replay = useRef<HTMLButtonElement>(null);
  const { phase } = entry;
  const compare = phase === "compare";
  const source = before ?? base;
  const larger = widen(source, desk);
  const room = seat(source, desk, edge(source), count, 112, false);
  // 开始预览之前，先给加宽后的「还原 / 采用」留位置，避免窄屏上做了选择却退不回去。
  const controlsWidth = signalWidth("compare", "");
  const targetRoom = larger && seat(larger, desk, edge(larger), count, controlsWidth, true);
  const canTry = !!room && !!larger && !!targetRoom;
  const expanding = compare || phase === "growing";
  const wide = !!before || (expanding && canTry);
  const enter = (next: Phase) => setEntry(old => ({ phase: next, key: old.key + 1 }));
  const stop = () => enter("hidden");
  function replayWide(next: Scene) {
    if (!canTry) return stop();
    if (next === "自动调整") {
      enter("growing");
    } else {
      if (before) apply(source);
      enter("offer");
    }
  }
  // 只有完整走到目标位置才保留宽度。中途换成员、拖动或换页都会取消上一段运动。
  const win = useFrame(expanding && canTry ? larger : base, entry, () => {
    if (phase === "rewind") replayWide(scene);
    if (phase === "growing" && canTry) {
      apply(larger, source);
      enter("auto");
    }
  });
  function start(next: Scene, style = mode) {
    setScene(next);
    setMode?.(style);
    if (next === "没把握") return stop();
    if (next === "已合适") return enter("ok");
    if (canTry && before) {
      apply(source);
      enter("rewind");
    } else replayWide(next);
  }
  function finish(accept: boolean) {
    if (compare && accept && canTry) apply(larger, base);
    if (before && !accept) apply(before);
    enter(accept ? "ok" : "restored");
    replay.current?.focus({ preventScroll: true });
  }

  function feedback(dock: Dock) {
    if (phase === "hidden" || phase === "rewind" || phase === "growing" || ((compare || phase === "offer") && !canTry)) return null;
    const kind = phase === "restored" ? "ok" : phase;
    const label = kind === "offer" ? album ? "每行多一张" : "试试宽一点"
      : kind === "auto" ? "已加宽" : compare ? album ? "3 列 → 4 列" : "预览加宽"
      : phase === "restored" ? "已还原" : "这样就好";
    // 加宽前后只要有一端需要下沿，就从给出建议起保留这一侧，避免按钮半路换边。
    const belowForTrial = (kind === "offer" || compare) && (targetRoom?.below ||
      seat(source, desk, edge(source), count, controlsWidth, true)?.below);
    const anchor = seat(win, desk, dock, count, signalWidth(kind, label), compare, belowForTrial);
    if (!anchor) return null;
    const { left, top, below } = anchor;
    const act = kind === "offer" ? () => enter("compare")
      : compare ? () => finish(true) : kind === "auto" ? () => finish(false) : undefined;
    return <div className={"signalAnchor" + (below ? " below" : "")} style={{ left, top }}>
      <Signal key={entry.key} mode={phase === "restored" ? "这样就好" : mode} kind={kind} label={label}
        wait={phase === "restored" ? 460 : 0} act={act}
        decline={() => finish(false)} done={stop}/>
    </div>;
  }

  function controls() {
    const needsSpace = !room || ((scene === "有建议" || scene === "自动调整") && !canTry && !before);
    return <div className="exampleTools" role="group" aria-label="反馈动效示例">
      <label>反馈示例
        <select aria-label="反馈示例" value={scene} onChange={e => start(e.target.value as Scene)}>
          {cases.map(s => <option key={s}>{s}</option>)}
        </select>
      </label>
      <div className="options" role="group" aria-label="播放样式"
        style={{ "--count": 2, "--slot": mode === "一笔轻勾" ? 0 : 1 } as CSSProperties}>
        <div className="lens"/>
        {(["一笔轻勾", "这样就好"] as const).map(style => <button key={style}
          ref={style === mode ? replay : undefined} aria-pressed={mode === style}
          onClick={() => start(scene, style)}>
          <Icon name="play" size={12}/>{style}<small>{style === "一笔轻勾" ? "日常" : "初次"}</small>
        </button>)}
      </div>
      {needsSpace && scene !== "没把握" && <span>请先居中</span>}
    </div>;
  }
  return { win, wide, compare, controls, feedback, stop, cancel: () => finish(false) };
}
