import { CONTRACT_VERSION } from "./types";
import { TOAST_SURFACE_LEASE_GRACE_MS, type AutoFitSnapshot, type AutoFitToastSnapshot, type RenewToastSurfaceLeaseRequest, type RenewToastSurfaceLeaseResponse } from "./m3a-auto-fit-shapes";

export const SESSION_ID = "session-1";
export const SAMPLE_ISSUED_AT_MS = 1760000001000;
export const SAMPLE_LIFETIME_MS = 10000;

/** 样例默认开关快照：开启、未暂停。 */
export function sampleAutoFitState(): AutoFitSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: SESSION_ID,
    switchEnabled: true,
    paused: false,
    effectiveEnabled: true,
    stateVersion: 2,
    changedAtMs: SAMPLE_ISSUED_AT_MS,
  };
}

/** 样例默认提示：toast-1 首次签发，适配到 820 × 640。 */
export function sampleToast(): AutoFitToastSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: SESSION_ID,
    toastId: "toast-1",
    toastSeq: 1,
    undoToken: "undo-token-toast-1",
    revision: 1,
    phase: "shown",
    held: false,
    issuedAtMs: SAMPLE_ISSUED_AT_MS,
    expiresAtMs: SAMPLE_ISSUED_AT_MS + SAMPLE_LIFETIME_MS,
    affectedCount: 1,
    changedAtMs: SAMPLE_ISSUED_AT_MS,
    fittedSize: { width: 820, height: 640 },
  };
}

/** 续租判定的输入（#214，后端义务的参考写法，样例 lease_cases 锁定）。 */
export interface LeaseState {
  sessionId: string;
  surfaceEpoch: string;
  /** 最新一轮的水位 [toastSeq, revision]；本会话未签发过为 null。 */
  latest: [number, number] | null;
  /** 原生兜底截止；未布防（最新一轮仍需要提示面）为 null。 */
  fallbackDeadlineMs: number | null;
}

/** 续租：会话或水位不合回 stale_state；兜底已布防时截止推到 max(原截止, now + 15000)。 */
export function decideLease(
  state: LeaseState,
  request: RenewToastSurfaceLeaseRequest,
  nowMs: number,
): { result: RenewToastSurfaceLeaseResponse["result"]; fallbackDeadlineMs: number | null } {
  const latest = state.latest;
  if (
    request.sessionId !== state.sessionId ||
    request.surfaceEpoch !== state.surfaceEpoch ||
    latest === null ||
    request.lastToastSeq !== latest[0] ||
    request.lastRevision !== latest[1]
  ) {
    return { result: "stale_state", fallbackDeadlineMs: state.fallbackDeadlineMs };
  }
  if (state.fallbackDeadlineMs === null) {
    return { result: "not_needed", fallbackDeadlineMs: null };
  }
  if (nowMs >= state.fallbackDeadlineMs) return { result: "stale_state", fallbackDeadlineMs: state.fallbackDeadlineMs };
  return {
    result: "renewed",
    fallbackDeadlineMs: Math.max(state.fallbackDeadlineMs, nowMs + TOAST_SURFACE_LEASE_GRACE_MS),
  };
}
