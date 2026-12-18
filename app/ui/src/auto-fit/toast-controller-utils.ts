import type { SurfaceMark } from "./toast-controller-base";

export function sameMark(a: SurfaceMark | null, b: SurfaceMark | null): boolean {
  return (
    a !== null && b !== null && a.sessionId === b.sessionId && a.toastSeq === b.toastSeq && a.revision === b.revision
  );
}

export function defaultTimer(callback: () => void, delayMs: number): () => void {
  const handle = setTimeout(callback, delayMs);
  return () => clearTimeout(handle);
}
