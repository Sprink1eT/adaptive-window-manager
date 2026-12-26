import { useLayoutEffect, useRef, useState } from "react";
import { prefersReducedMotion } from "../theme";
import type { Frame, Size } from "./comfort";
import { atTime, layout, shift, type Dock, type Motion } from "./strip";

export function useStrip(win: Frame, desk: Size, dock: Dock, open: boolean, count: number, current: number) {
  const [drawn, draw] = useState(() => layout(dock, win, count, current, open));
  const last = useRef({ dock, open, count, current, win, drawn });
  const motion = useRef<(Motion & { since: number }) | null>(null);

  useLayoutEffect(() => {
    const old = last.current;
    const target = layout(dock, win, count, current, open);
    const dx = win.x - old.win.x, dy = win.y - old.win.y;
    const now = performance.now();
    if (old.count !== count || prefersReducedMotion()) motion.current = null;
    else if (old.dock !== dock || ((!motion.current || motion.current.from === motion.current.to)
      && (old.open !== open || old.current !== current))) {
      motion.current = { from: old.dock, to: dock, start: old.drawn, since: now,
        interrupted: motion.current !== null };
    }
    // 手拖时把轨迹也带着走。一步跨到另一处（例如最大化）从旧位置起飞。
    if (motion.current && (dx || dy) && Math.max(Math.abs(dx), Math.abs(dy)) <= 40) {
      motion.current.start = shift(motion.current.start, dx, dy);
    }
    let raf = 0;
    function tick(time: number) {
      const m = motion.current;
      const frame = m && !prefersReducedMotion()
        ? atTime(m, target, Math.max(0, time - m.since), win, desk) : target;
      last.current = { dock, open, count, current, win, drawn: frame };
      draw(frame);
      if (frame === target) motion.current = null;
      else raf = requestAnimationFrame(tick);
    }
    tick(now);
    return () => cancelAnimationFrame(raf);
  }, [win.x, win.y, win.width, win.height, desk.width, desk.height, dock, open, count, current]);

  return drawn.blocks.length === count ? drawn : layout(dock, win, count, current, open);
}
