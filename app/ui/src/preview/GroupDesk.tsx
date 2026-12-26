import { useEffectEvent, useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch,
  type KeyboardEvent, type PointerEvent, type SetStateAction } from "react";
import { prefersReducedMotion } from "../theme";
import { useExample } from "./FeedbackDemo";
import { Backdrop, TripAlbum } from "./TripAlbum";
import { GroupStrip } from "./GroupStrip";
import { Icon } from "./Icon";
import { Content, Tile, memberColor } from "./Sample";
import type { Frame, Size } from "./comfort";
import { apps, samples, type AppId, type Feedback } from "./model";
import { chooseDock, clamp, type Placement } from "./strip";

type Group = {
  members: AppId[];
  active: AppId;
  frame?: Frame;
  before?: Frame;
  maximized: boolean;
  placement: Placement;
};

export const initialGroup: Group = {
  members: apps, active: "album", maximized: false, placement: "auto",
};
const placements = { auto: "自动", top: "上沿", left: "左侧", right: "右侧", bottom: "下沿" };
type Flight = { id: AppId; from: Frame; to: Frame };
type Drag = { win: Frame; before?: Frame; x: number; y: number; resize: boolean; pointer: number };

function center(desk: Size, small = false): Frame {
  const width = small ? 126 : Math.min(Math.round(desk.width * .699), 482);
  const height = small ? 92 : Math.min(347, desk.height - 116);
  return { x: Math.round((desk.width - width) / 2), y: Math.round((desk.height - height) / 2), width, height };
}

function within(desk: Size, frame: Frame): Frame {
  const width = Math.min(frame.width, desk.width);
  const height = Math.min(frame.height, desk.height);
  return { x: clamp(frame.x, 0, desk.width - width), y: clamp(frame.y, 0, desk.height - height), width, height };
}

// 只移动窗口时，已采用的列数不变。还原只撤回加宽，不撤回用户刚刚拖过的距离。
export function translateGroup(desk: Size, win: Frame, before: Frame | undefined, dx: number, dy: number) {
  const frame = within(desk, { ...win, x: win.x + dx, y: win.y + dy });
  const original = before && within(desk, { ...before,
    x: before.x + frame.x - win.x, y: before.y + frame.y - win.y });
  return { frame, before: original };
}

// 散开时给每扇窗留出可点的标题栏。建组目标用用户最先选中的那一扇窗口。
function separate(desk: Size, id: AppId): Frame {
  const i = apps.indexOf(id);
  const narrow = desk.width < 480;
  const width = Math.round(desk.width * (narrow ? .8 : .59));
  const height = Math.round(desk.height * .42);
  return { width, height, x: Math.round((desk.width - width) * [.15, .86, .45][i]),
    y: Math.round(desk.height * [.08, .305, .53][i]) };
}

function position({ x, y, width, height }: Frame) {
  return { left: x, top: y, width, height };
}

type Props = {
  group: Group;
  change: Dispatch<SetStateAction<Group>>;
  intro?: boolean;
  mode?: Feedback;
  setMode?: (mode: Feedback) => void;
};

export function GroupDesk({ group, change, mode = "这样就好", setMode, intro = false }: Props) {
  const { members, active, placement, maximized } = group;
  const [desk, measure] = useState<Size>({ width: 835, height: 529 });
  const [selection, pick] = useState<AppId[] | null>(null);
  const [flights, fly] = useState<Flight[]>([]);
  const desktop = useRef<HTMLElement>(null);
  const drag = useRef<Drag | null>(null);
  const focusAfter = useRef(false);
  const choosing = !members.length || selection !== null;
  const chosen = selection ?? [];
  const normal = group.frame && group.frame.width <= desk.width && group.frame.height <= desk.height
    ? within(desk, group.frame) : center(desk);
  const base = maximized ? { ...desk, x: 0, y: 0 } : normal;
  const before = !maximized && group.frame?.width === normal.width ? group.before : undefined;
  const loose = apps.find(id => !members.includes(id));
  const neighbor = loose && separate(desk, loose);
  const edge = (frame: Frame) => choosing ? "top" : chooseDock(frame, desk, members.length, placement, neighbor);
  const example = useExample({ base, desk, before, mode, setMode, intro, album: active === "album",
    count: members.length || apps.length, edge,
    apply: (frame, original) => change({ ...group, frame, before: original }) });
  const { win } = example;
  const dock = edge(win);

  const stopExample = useEffectEvent(() => example.stop());
  useLayoutEffect(() => {
    const element = desktop.current!;
    let measured: Size | undefined;
    function resize() {
      const { clientWidth: width, clientHeight: height } = element;
      if (!width || !height || (measured?.width === width && measured.height === height)) return;
      if (measured) stopExample();
      measured = { width, height };
      measure(measured);
    }
    resize();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(resize);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    if (!focusAfter.current) return;
    focusAfter.current = false;
    desktop.current?.querySelector<HTMLButtonElement>(".chooseWindow, .stripBlock[aria-pressed=true]")?.focus({ preventScroll: true });
  });

  function transfer(items: Flight[]) {
    // 编组快捷键可在拖动途中卸载标题栏，此时原节点收不到捕获结束事件。
    drag.current = null;
    example.stop();
    fly(prefersReducedMotion() ? [] : items);
    focusAfter.current = true;
  }
  function begin() {
    pick([]);
    transfer(members.filter(id => id !== active).map(id => ({ id, from: win, to: separate(desk, id) })));
  }
  function toggle(id: AppId) {
    pick(chosen.includes(id) ? chosen.filter(item => item !== id) : [...chosen, id]);
  }
  function confirm() {
    if (chosen.length < 2) return;
    const first = chosen[0], frame = separate(desk, first);
    transfer(chosen.slice(1).map(id => ({ id, from: separate(desk, id), to: frame })));
    change({ ...initialGroup, members: chosen, active: first, frame });
    pick(null);
  }
  function cancel() {
    pick(null);
    transfer([]);
  }
  function remove(id?: AppId) {
    const remaining = id && members.length > 2 ? members.filter(app => app !== id) : [];
    const next = remaining.includes(active) ? active : remaining[Math.min(members.indexOf(active), remaining.length - 1)];
    const leaving = id ? [id] : members.filter(app => app !== active);
    transfer(leaving.map(app => ({ id: app, from: win, to: separate(desk, app) })));
    change({ ...group, members: remaining, active: next ?? active });
  }
  function activate(id: AppId) {
    example.stop();
    fly([]);
    change(old => old.members.includes(id) ? { ...old, active: id } : old);
  }
  function move(frame: Frame, edge = placement) {
    example.stop();
    change({ ...group, frame: within(desk, frame), before: undefined, maximized: false, placement: edge });
  }
  function place(edge: Placement) {
    example.stop();
    if (edge !== "auto" && chooseDock(win, desk, members.length, edge, neighbor) !== edge) {
      move(center(desk), edge);
    } else change({ ...group, placement: edge });
  }
  function maximize() {
    example.stop();
    change({ ...group, maximized: !maximized });
  }
  function startDrag(e: PointerEvent<HTMLElement>, resize: boolean) {
    if (e.button || drag.current) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    example.stop();
    let start = base;
    if (maximized) {
      const x = e.clientX - desktop.current!.getBoundingClientRect().left - normal.width / 2;
      start = within(desk, { ...normal, x: Math.round(x), y: 0 });
    }
    drag.current = { win: start, before, x: e.clientX, y: e.clientY, pointer: e.pointerId, resize };
  }
  function dragTo(e: PointerEvent) {
    const start = drag.current;
    if (!start || e.pointerId !== start.pointer) return;
    if (!(e.buttons & 1)) { drag.current = null; return; }
    const dx = Math.round(e.clientX - start.x), dy = Math.round(e.clientY - start.y);
    const { x, y, width, height } = start.win;
    if (start.resize) move({ x, y, width: clamp(width + dx, 120, desk.width - x),
      height: clamp(height + dy, 84, desk.height - y) });
    else change({ ...group, ...translateGroup(desk, start.win, start.before, dx, dy), maximized: false });
  }
  function keys(e: KeyboardEvent) {
    const target = e.target as Element;
    if (target.closest('select, [role="menu"]')) return;
    if (e.key === "Escape" && example.compare) example.cancel();
    else if (choosing && e.key === "Escape") cancel();
    else if (choosing && e.key === "Enter" && chosen.length >= 2 && desktop.current?.contains(target)) confirm();
    else if (!choosing && e.ctrlKey && e.altKey && e.code === "KeyG") begin();
    else if (!choosing && e.ctrlKey && e.altKey && (e.code === "Period" || e.code === "Comma")) {
      const delta = e.code === "Period" ? 1 : -1;
      activate(members[(members.indexOf(active) + delta + members.length) % members.length]);
    } else return;
    e.preventDefault();
  }

  return <>
    <div className="headline">
      <h1>窗口编组</h1>
      {choosing ? <p>按选择顺序加入，回车建组</p> : example.controls()}
    </div>
    <div className="demo groupDemo" onKeyDown={keys}>
    <section className="groupDesktop" aria-label="编组模拟桌面" ref={desktop} tabIndex={-1}
      onPointerDown={e => {
        if (!(e.target as Element).closest("button, .groupStrip")) e.currentTarget.focus({ preventScroll: true });
      }}
      onPointerMove={dragTo} onLostPointerCapture={e => {
        if (e.pointerId === drag.current?.pointer) drag.current = null;
      }}>
      {!choosing && !loose && <Backdrop/>}
      {apps.filter(id => choosing || !members.includes(id)).map(id => {
        const index = chosen.indexOf(id);
        return <div key={id} className={"window separate" + (index >= 0 ? " selected" : "")}
          style={{ ...position(separate(desk, id)), "--member": memberColor(id) } as CSSProperties}>
          <div className="groupTitle"><Tile id={id}/>{samples[id].title}
            {index >= 0 && <b>{index + 1}</b>}
          </div>
          <Content id={id}/>
          {choosing && <button className="chooseWindow" aria-label={"选择" + samples[id].title}
            aria-pressed={index >= 0} onClick={() => toggle(id)}/>}
        </div>;
      })}
      {!choosing && <>
        {example.feedback(dock)}
        <div className={"window shared" + (maximized ? " maximized" : "")} style={position(win)}>
          <div className="groupTitle">
            <div className="dragTitle" onPointerDown={e => startDrag(e, false)} onDoubleClick={maximize}>
              <Tile id={active}/><span role="status">{samples[active].title}</span>
            </div>
            <button aria-label={maximized ? "还原组窗口" : "最大化组窗口"} onClick={maximize}><Icon name="max" size={15}/></button>
            <button className="removeActive" aria-label={"从组中移出" + samples[active].title}
              title="从组中移出" onClick={() => remove(active)}><Icon name="close" size={15}/></button>
          </div>
          {active === "album" ? <TripAlbum four={example.wide} base={before?.width ?? base.width}/> : <Content id={active}/>}
          {!maximized && <span className="groupResize" onPointerDown={e => startDrag(e, true)}/>}
        </div>
        {/* 变更组员会使之前的滚轮下标失效，重建时同步取消预选。 */}
        <GroupStrip key={members.join("-")} win={win} desk={desk} members={members} active={active} target={dock}
          activate={activate} remove={remove}/>
      </>}
      {flights.map(({ id, from, to }, i) => <div className="groupFlight" key={id + i}
        aria-hidden="true" onAnimationEnd={e => {
          if (e.animationName === "groupFade" && i === flights.length - 1) fly([]);
        }} style={{ ...position(to), "--fromX": from.x + "px", "--fromY": from.y + "px",
          "--fromW": from.width + "px", "--fromH": from.height + "px", "--delay": 35 * i + "ms",
          background: memberColor(id) } as CSSProperties}/>)}
    </section>
    <div className="groupTools">
      {choosing ? <>
        <span role="status">{chosen.length ? "已选 " + chosen.length + " 个" : "点选 2–3 个窗口"}</span>
        <button className="secondary" onClick={cancel} disabled={!members.length && !chosen.length}>取消</button>
        <button className="primary" onClick={confirm} disabled={chosen.length < 2}>建组</button>
      </> : <>
        <label>贴边
          <select aria-label="便签位置" value={maximized ? "auto" : placement} onChange={e => place(e.target.value as Placement)}>
            {Object.entries(placements).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
          </select>
        </label>
        <div role="group" aria-label="窗口位置">
          <button onClick={() => move(center(desk), "auto")}>居中</button>
          <button onClick={() => move({ ...center(desk), y: 0 }, "auto")}>贴顶</button>
          <button onClick={() => move(center(desk, true), "auto")}>小窗</button>
          <button onClick={maximize}>{maximized ? "还原" : "最大化"}</button>
        </div>
        {before && <button className="returnSize" onClick={example.cancel}>
          <Icon name="undo" size={14}/>恢复原宽
        </button>}
        <button className="secondary" onClick={begin}><Icon name="group" size={16}/>重新编组</button>
      </>}
    </div>
  </div>
  </>;
}
