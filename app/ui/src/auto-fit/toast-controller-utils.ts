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

/**
 * 订阅或首次拉取失败后的重试间隔（毫秒），共 4 次、约 15 秒内用完。
 * 第一次 1 秒：后端刚以不激活方式显示窗口、前端偶发失败时，用户几乎看不出延迟；
 * 之后翻倍，总时长 15 秒，长于一条普通提示的 10 秒寿命，提示到期后再重试没有意义。
 */
export const SYNC_RETRY_DELAYS_MS: readonly number[] = [1000, 2000, 4000, 8000];
