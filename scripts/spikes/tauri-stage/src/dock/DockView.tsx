import type { CSSProperties } from "react";
import type { Member } from "./tokens";

/** 纯展示组件：坞与设置页的实时预览共用。不发 IPC，只通过回调上报用户意图。 */
export interface DockViewProps {
  members: Member[];
  current: number | null;
  expanded: boolean;
  idle?: boolean;
  hoverId?: number | null;
  notices?: Record<number, string>;
  onEnter?: () => void;
  onLeave?: () => void;
  onRowEnter?: (id: number) => void;
  onClick?: (id: number) => void;
  onContext?: () => void;
}

function Glyph({ m, size }: { m: Member; size: number }) {
  if (m.icon) return <img className="d-icon" src={`data:image/png;base64,${m.icon}`} width={size} height={size} alt="" draggable={false} />;
  // 受保护成员不取图标：用中性徽标，避免任何窗口内容泄漏到界面
  return <span className={`d-badge${m.protected ? " d-badge-lock" : ""}`} style={{ width: size, height: size }}>{m.protected ? "锁" : m.label}</span>;
}

export function DockView(p: DockViewProps) {
  const rows = p.members.length;
  const cur = p.members.find((m) => m.id === p.current) ?? p.members[0];
  const style: CSSProperties = {
    ["--d-rows" as string]: rows,
  };
  return (
    <div className="d-root" data-expanded={p.expanded} data-idle={p.idle && !p.expanded} style={style}
      onPointerEnter={p.onEnter} onPointerLeave={p.onLeave} onContextMenu={(e) => { e.preventDefault(); p.onContext?.(); }}>
      <div className="d-shell">
        <div className="d-face" aria-hidden={p.expanded}>
          {cur && <Glyph m={cur} size={24} />}
          <span className="d-count">{rows}</span>
        </div>
        <ul className="d-rows" role="listbox" aria-label="叠放窗口">
          {p.members.map((m, i) => (
            <li key={m.id} role="option" aria-selected={m.id === p.current}
              className={`d-row${m.id === p.current ? " is-current" : ""}${m.id === p.hoverId ? " is-hover" : ""}`}
              style={{ ["--d-i" as string]: i }}
              onPointerEnter={() => p.onRowEnter?.(m.id)} onClick={() => p.onClick?.(m.id)}>
              <Glyph m={m} size={28} />
              <span className="d-text">
                <span className="d-name">窗口 {m.label}</span>
                {p.notices?.[m.id] ? <span className="d-note">{p.notices[m.id]}</span> : m.protected ? <span className="d-sub">受保护</span> : null}
              </span>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
