import { useEffect, useEffectEvent, useRef, useState, type CSSProperties } from "react";
import { prefersReducedMotion } from "../theme";
import type { Feedback } from "./model";

type Kind = "ok" | "offer" | "auto" | "compare";
interface Props {
  kind?: Kind;
  label: string;
  mode: Feedback;
  wait?: number;
  act?: () => void;
  decline?: () => void;
  done?: () => void;
}

function Pen({ choice }: { choice: boolean }) {
  return <span className="signalPen" aria-hidden="true">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
      strokeWidth={choice ? 2.25 : 2.85} strokeLinecap="round" strokeLinejoin="round">
      {choice ? <>
        <path pathLength="1" d="M3 12H21"/>
        <path pathLength="1" d="M7.6 7.35 3 12l4.6 4.65"/>
        <path pathLength="1" d="M16.4 7.35 21 12l-4.6 4.65"/>
      </> : <path pathLength="1" d="M4.65 12.1 9.05 16.5Q9.5 16.95 9.95 16.47L19.35 6.4"/>}
    </svg>
  </span>;
}

export function signalWidth(kind: Kind, label: string) {
  if (kind === "compare") return 186;
  if (kind === "auto") return 116;
  if (kind === "offer") return 112;
  return Math.max(72, 36 + label.length * 12);
}

// 没有结束回调时只给设置页展示静态标本，不启动动画或计时器。
export function Signal({ kind = "ok", label, mode, wait = 0, act, decline, done }: Props) {
  const compare = kind === "compare";
  const [hover, setHover] = useState(false);
  const [noticed, setNoticed] = useState(false);
  const [focused, setFocused] = useState(false);
  const [phase, setPhase] = useState<"show" | "shrink" | "hide">("show");
  const first = useRef<HTMLButtonElement>(null);
  const reduced = prefersReducedMotion();
  const held = !!act && (hover || focused);
  const full = mode === "这样就好" || kind === "auto" || noticed;
  const end = useEffectEvent(() => done?.());
  const sample = !done;
  const stay = kind === "auto" ? 5000 : kind === "offer" ? 3000 : 1000;
  useEffect(() => {
    if (sample) return;
    if (compare) {
      first.current?.focus({ preventScroll: true });
      return;
    }
    if (held) return;
    const delay = reduced ? 0 : wait;
    const close = window.setTimeout(() => setPhase("shrink"), delay + stay + (reduced ? 0 : full ? 635 : 155));
    const hide = window.setTimeout(() => setPhase("hide"), delay + stay + (reduced ? 0 : full ? 945 : 155));
    const stop = window.setTimeout(() => end(), delay + stay + (reduced ? 0 : full ? 1361 : 571));
    return () => { clearTimeout(close); clearTimeout(hide); clearTimeout(stop); };
  }, [compare, full, held, reduced, stay, wait, sample]);

  const style = { "--spread": signalWidth(kind, label) + "px", "--begin": (reduced ? 0 : wait) + "ms" } as CSSProperties;
  const content = <span className="signalInk"><Pen choice={kind !== "ok"}/>
    <span className="signalWords">{label}
      {kind === "offer" && <svg width="12" height="12" viewBox="0 0 14 14" aria-hidden="true">
        <path d="m5 2.8 4.2 4.2L5 11.2" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round"/>
      </svg>}
      {kind === "auto" && <span>撤销</span>}
    </span>
  </span>;
  return <div className={sample ? "signal" : "signal feedback"} data-kind={kind} data-phase={phase}
    data-full={full} data-noticed={noticed} data-sample={sample || undefined} style={style}>
    {compare ? <div className="decide" role="group" aria-label="预览加宽">
      <span>{label}</span>
      <button ref={first} onClick={decline}>还原</button>
      <button className="take" onClick={act}>采用</button>
    </div> : act ? <button className="signalHit" onClick={act}
      aria-label={label + (kind === "auto" ? "，撤销调整" : "，点击预览")}
      onFocus={() => { setPhase("show"); setNoticed(true); setFocused(true); }} onBlur={() => setFocused(false)}
      onPointerEnter={e => { if (e.pointerType === "mouse") { setPhase("show"); setNoticed(true); setHover(true); } }}
      onPointerLeave={() => setHover(false)}>
      {content}
    </button> : <span className="signalHit" aria-hidden="true">{content}</span>}
  </div>;
}
