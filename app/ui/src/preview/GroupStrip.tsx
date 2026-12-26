import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState,
  type CSSProperties, type KeyboardEvent } from "react";
import { previewMembers } from "../../tokens";
import { Tile, memberColor } from "./Sample";
import type { Frame, Size } from "./comfort";
import { samples, type AppId } from "./model";
import { clamp, inkFor, type Dock, type Piece } from "./strip";
import { useStrip } from "./useStrip";

type Props = {
  win: Frame;
  desk: Size;
  target: Dock;
  members: AppId[];
  active: AppId;
  activate: (id: AppId) => void;
  remove: (id?: AppId) => void;
};

function Digit({ number }: { number: number }) {
  return <span className="stripDigit">
    <span style={{ transform: "translateY(" + -number * 1.2 + "em)" }}>
      {Array.from("0123456789", d => <i key={d}>{d}</i>)}
    </span>
  </span>;
}

function shape(p: Piece, plate: Piece): CSSProperties {
  const size = Math.min(p.width, p.height);
  const cap = size > 4.5 && size < 12 ? size * .35 : size / 2;
  return {
    left: p.x - plate.x, top: p.y - plate.y, width: p.width, height: p.height,
    borderRadius: p.radius.map(r => Math.min(r, cap) + "px").join(" "),
    opacity: p.opacity, rotate: p.angle + "deg",
  };
}

// 预选不替换内容。每一串滚动只在停稳后提交一次；点选、开菜单及卸载都取消待提交项。
function useWheel(current: number, count: number, commit: (index: number) => void) {
  const root = useRef<HTMLDivElement>(null);
  const [pending, preview] = useState<number>();
  const wheel = useRef({ delta: 0, timer: 0, index: current });
  const cancel = () => {
    clearTimeout(wheel.current.timer);
    wheel.current = { delta: 0, timer: 0, index: current };
    preview(undefined);
  };
  const scroll = useEffectEvent((e: WheelEvent) => {
    if (e.ctrlKey || !e.deltaY || root.current?.querySelector('[role="menu"]')) return;
    e.preventDefault();
    const w = wheel.current;
    if (!w.timer) w.index = current;
    w.delta += e.deltaY * (e.deltaMode === 1 ? 100 / 3 : e.deltaMode === 2 ? 100 : 1);
    const steps = Math.trunc(w.delta / 100);
    if (steps) {
      w.delta -= 100 * steps;
      w.index = clamp(w.index + steps, 0, count - 1);
      preview(w.index);
    }
    clearTimeout(w.timer);
    w.timer = window.setTimeout(() => {
      if (w.index !== current) commit(w.index);
      cancel();
    }, 150);
  });
  useEffect(() => {
    const element = root.current!;
    element.addEventListener("wheel", scroll, { passive: false });
    return () => {
      element.removeEventListener("wheel", scroll);
      clearTimeout(wheel.current.timer);
    };
  }, []);
  return { root, cancel, highlighted: pending ?? current };
}

export function GroupStrip({ win, desk, target, active, members, activate, remove }: Props) {
  const current = members.indexOf(active);
  const [locked, lock] = useState<Dock>();
  const [peek, setPeek] = useState<Dock>();
  const [keyboard, setKeyboard] = useState(false);
  const [menu, showMenu] = useState(false);
  const timer = useRef(0);
  const more = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const firstTap = useRef(false);
  const lastActive = useRef(active);
  const { root, cancel, highlighted } = useWheel(current, members.length, i => activate(members[i]));
  const dock = locked ?? target;
  const line = dock === "small" || dock === "max";
  const open = line && (menu || peek === dock || keyboard || !!locked);
  const strip = useStrip(win, desk, dock, open, members.length, highlighted);
  const { plate } = strip;
  const color = previewMembers[members[highlighted]];
  const ink = "light-dark(" + inkFor(color.light) + "," + inkFor(color.dark) + ")";
  const left = clamp(plate.x, 0, desk.width - plate.width);
  const top = plate.opacity ? clamp(plate.y, 0, desk.height - plate.height) : plate.y;

  function reveal(delay = 1200) {
    if (!line) return;
    clearTimeout(timer.current);
    setPeek(dock);
    timer.current = window.setTimeout(() => setPeek(undefined), delay);
  }
  // 快捷键也可从模拟桌面切换，之前尚未停稳的滚轮不得覆盖它。
  useLayoutEffect(() => {
    if (lastActive.current !== active) {
      lastActive.current = active;
      cancel();
      reveal();
    }
  }, [active]);
  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => {
    if (peek && peek !== dock) setPeek(undefined);
  }, [peek, dock]);

  function select(i: number, focus = false) {
    cancel();
    activate(members[i]);
    if (focus) root.current?.querySelectorAll<HTMLButtonElement>(".stripBlock")[i].focus({ preventScroll: true });
    reveal();
  }
  function closeMenu() {
    showMenu(false);
    more.current?.focus({ preventScroll: true });
  }
  useLayoutEffect(() => {
    if (!menu) return;
    popup.current?.querySelector("button")?.focus({ preventScroll: true });
    function outside(e: PointerEvent) {
      if (!root.current?.contains(e.target as Node)) showMenu(false);
    }
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [menu]);

  function keys(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      cancel();
      if (menu) closeMenu();
      return;
    }
    const delta = ({ ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 } as Record<string, number>)[e.key];
    if (!delta && e.key !== "Home" && e.key !== "End") return;
    e.preventDefault();
    const items = Array.from(popup.current?.querySelectorAll("button") ?? []);
    const n = menu ? items.length : members.length;
    const i = menu ? items.indexOf(e.target as HTMLButtonElement) : highlighted;
    const next = e.key === "Home" ? 0 : e.key === "End" ? n - 1 : clamp(i + delta, 0, n - 1);
    if (menu) items[next].focus();
    else select(next, true);
  }
  const menuX = strip.more.x - plate.x, menuY = strip.more.y - plate.y;
  const menuHeight = 9 + 34 * (members.length + 1) + 8;
  const below = top + menuY + strip.more.height + 6;
  const menuStyle = {
    left: clamp(left + menuX, 6, desk.width - 186) - left,
    top: (below + menuHeight + 6 <= desk.height ? below : Math.max(6, top + menuY - menuHeight - 6)) - top,
  };
  return <div ref={root} role="group" aria-label="组标签" data-dock={dock}
    className={"groupStrip" + (line && !open ? " collapsed" : "")}
    style={{ left, top, width: plate.width, height: plate.height }}
    onKeyDown={keys}
    onFocus={e => { if (e.target.matches(":focus-visible")) setKeyboard(true); }}
    onBlur={e => {
      if (!e.currentTarget.contains(e.relatedTarget as Node)) { setKeyboard(false); showMenu(false); }
    }}
    onPointerEnter={e => { if (e.pointerType !== "touch") lock(dock); }}
    onPointerLeave={e => {
      if (e.pointerType !== "touch") { lock(undefined); reveal(1000); }
    }}
    onPointerDownCapture={e => {
      // 触摸的 pointerleave 会先于 click，必须以按下时是否收起为准。
      firstTap.current = line && !open && e.pointerType === "touch";
    }}
    onPointerCancel={() => { firstTap.current = false; }}
    onClickCapture={e => {
      if (firstTap.current || (line && !open && e.detail)) {
        firstTap.current = false;
        e.stopPropagation();
        reveal();
      }
    }}
    onContextMenu={e => { e.preventDefault(); cancel(); showMenu(true); }}>
    <span className="stripPlate" style={shape(plate, plate)}/>
    {members.map((id, i) => <button key={id} className="stripBlock"
      style={{ ...shape(strip.blocks[i], plate), background: memberColor(id) }}
      aria-label={"切换到" + samples[id].title} aria-pressed={i === current} title={samples[id].title}
      tabIndex={i === current ? 0 : -1} onClick={() => { showMenu(false); select(i); }}/>)}
    <span className="stripReadout" aria-hidden="true" style={{ ...shape(strip.label, plate), color: ink }}>
      <Digit number={highlighted + 1}/>/<Digit number={members.length}/>
    </span>
    <button ref={more} className="stripMore" aria-label="组菜单" aria-haspopup="menu" aria-expanded={menu}
      style={{ ...shape(strip.more, plate), pointerEvents: strip.more.opacity < .5 ? "none" : undefined }}
      tabIndex={line && !open ? -1 : 0} onClick={() => { cancel(); showMenu(!menu); }}>⋯</button>
    {menu && <div ref={popup} role="menu" aria-label="管理编组" className="groupMenu" style={menuStyle}>
      {members.map(id => <button role="menuitem" key={id} onClick={() => { closeMenu(); remove(id); }}>
        <Tile id={id}/>从组里移出「{samples[id].title}」
      </button>)}
      <hr/>
      <button role="menuitem" onClick={() => { closeMenu(); remove(); }}>解散这个组</button>
    </div>}
  </div>;
}
