import { useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch,
  type KeyboardEvent, type PointerEvent, type SetStateAction } from "react";
import { prefersReducedMotion } from "../theme";
import { GroupStrip } from "./GroupStrip";
import { Icon } from "./Icon";
import { Content, Tile, memberColor } from "./Sample";
import type { Frame, Size } from "./comfort";
import { apps, samples, type AppId } from "./model";
import { chooseDock, clamp, type Placement } from "./strip";

type Group = {
  members: AppId[];
  active: AppId;
  frame?: Frame;
  maximized: boolean;
  placement: Placement;
};

export const initialGroup: Group = {
  members: apps, active: "album", maximized: false, placement: "auto",
};
const placements = { auto: "自动", top: "上沿", left: "左侧", right: "右侧", bottom: "下沿" };
type Flight = { id: AppId; from: Frame; to: Frame };
type Drag = { win: Frame; x: number; y: number; resize: boolean; pointer: number };

function center(desk: Size, small = false): Frame {
  const width = small ? 126 : Math.round(Math.min(desk.width - 56, Math.max(488, desk.width * .653)));
  const height = small ? 92 : Math.round(desk.height * .72);
  return { x: Math.round((desk.width - width) / 2), y: Math.round((desk.height - height) / 2), width, height };
}

function within(desk: Size, frame: Frame): Frame {
  const width = Math.min(frame.width, desk.width);
  const height = Math.min(frame.height, desk.height);
  return { x: clamp(frame.x, 0, desk.width - width), y: clamp(frame.y, 0, desk.height - height), width, height };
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

export function GroupDesk({ group, change }: { group: Group; change: Dispatch<SetStateAction<Group>> }) {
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
  const win = maximized ? { ...desk, x: 0, y: 0 } : normal;
  const loose = apps.find(id => !members.includes(id));
  const neighbor = loose && separate(desk, loose);
  const dock = choosing ? "top" : chooseDock(win, desk, members.length, placement, neighbor);

  useLayoutEffect(() => {
    const element = desktop.current!;
    function resize() {
      const { clientWidth: width, clientHeight: height } = element;
      if (width && height) measure({ width, height });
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
    fly([]);
    change(old => old.members.includes(id) ? { ...old, active: id } : old);
  }
  function move(frame: Frame, edge = placement) {
    change({ ...group, frame: within(desk, frame), maximized: false, placement: edge });
  }
  function place(edge: Placement) {
    if (edge !== "auto" && chooseDock(win, desk, members.length, edge, neighbor) !== edge) {
      move(center(desk), edge);
    } else change({ ...group, placement: edge });
  }
  function maximize() {
    change({ ...group, maximized: !maximized });
  }
  function startDrag(e: PointerEvent<HTMLElement>, resize: boolean) {
    if (e.button || drag.current) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    let base = win;
    if (maximized) {
      const x = e.clientX - desktop.current!.getBoundingClientRect().left - normal.width / 2;
      base = within(desk, { ...normal, x: Math.round(x), y: 0 });
    }
    drag.current = { win: base, x: e.clientX, y: e.clientY, pointer: e.pointerId, resize };
  }
  function dragTo(e: PointerEvent) {
    const start = drag.current;
    if (!start || e.pointerId !== start.pointer) return;
    if (!(e.buttons & 1)) { drag.current = null; return; }
    const dx = Math.round(e.clientX - start.x), dy = Math.round(e.clientY - start.y);
    const { x, y, width, height } = start.win;
    if (start.resize) move({ x, y, width: clamp(width + dx, 120, desk.width - x),
      height: clamp(height + dy, 84, desk.height - y) });
    else move({ x: x + dx, y: y + dy, width, height });
  }
  function keys(e: KeyboardEvent) {
    const target = e.target as Element;
    if (target.closest('select, [role="menu"]')) return;
    if (choosing && e.key === "Escape") cancel();
    else if (choosing && e.key === "Enter" && chosen.length >= 2 && desktop.current?.contains(target)) confirm();
    else if (!choosing && e.ctrlKey && e.altKey && e.code === "KeyG") begin();
    else if (!choosing && e.ctrlKey && e.altKey && (e.code === "Period" || e.code === "Comma")) {
      const delta = e.code === "Period" ? 1 : -1;
      activate(members[(members.indexOf(active) + delta + members.length) % members.length]);
    } else return;
    e.preventDefault();
  }

  return <div className="demo groupDemo" onKeyDown={keys}>
    <section className="groupDesktop" aria-label="编组模拟桌面" ref={desktop} tabIndex={-1}
      onPointerDown={e => {
        if (!(e.target as Element).closest("button, .groupStrip")) e.currentTarget.focus({ preventScroll: true });
      }}
      onPointerMove={dragTo} onLostPointerCapture={e => {
        if (e.pointerId === drag.current?.pointer) drag.current = null;
      }}>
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
        <div className={"window shared" + (maximized ? " maximized" : "")} style={position(win)}>
          <div className="groupTitle">
            <div className="dragTitle" onPointerDown={e => startDrag(e, false)} onDoubleClick={maximize}>
              <Tile id={active}/><span role="status">{samples[active].title}</span>
            </div>
            <button aria-label={maximized ? "还原组窗口" : "最大化组窗口"} onClick={maximize}><Icon name="max" size={15}/></button>
          </div>
          <Content id={active}/>
          {!maximized && <span className="groupResize" onPointerDown={e => startDrag(e, true)}/>}
        </div>
        <GroupStrip win={win} desk={desk} members={members} active={active} target={dock}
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
        <button className="secondary" onClick={begin}><Icon name="group" size={16}/>重新编组</button>
      </>}
    </div>
  </div>;
}
