// #244 提示宿主高度报告的线缆形状（生产与测试共用）。
// 契约见 docs/tasks/77-ipc-contract.md「非空提示的实际高度」，增量样例 fixtures/m3a-toast-height-v1.json。
// 请求与响应都是精确键集：多一个键、少一个键都拒收，另叠加 M3a 递归禁用清单。
// 前端只报告内容高度；宽度、位置、DPI 与工作区由原生端自己算，绝不上线缆。
import { enumOf, fail, recordOf, uIntOf } from "./primitives";
import { assertNoForbiddenKeys, parseSurfaceEpoch } from "./m3a-auto-fit-shapes";

export const REPORT_TOAST_SURFACE_HEIGHT_RESULTS = ["applied", "limited", "stale_state", "inactive"] as const;
export type ReportToastSurfaceHeightResult = (typeof REPORT_TOAST_SURFACE_HEIGHT_RESULTS)[number];

/** 内容高度上限：与 Rust i32 对齐（契约：1 至 2147483647）。 */
export const MAX_CONTENT_HEIGHT = 2147483647;

export interface ReportToastSurfaceHeightRequest {
  sessionId: string;
  surfaceEpoch: string;
  lastToastSeq: number;
  lastRevision: number;
  layoutSeq: number;
  contentHeight: number;
}

export interface ReportToastSurfaceHeightResponse {
  result: ReportToastSurfaceHeightResult;
}

const REQUEST_KEYS = ["sessionId", "surfaceEpoch", "lastToastSeq", "lastRevision", "layoutSeq", "contentHeight"];
const RESPONSE_KEYS = ["result"];

function exactKeys(raw: Record<string, unknown>, keys: readonly string[], field: string): void {
  for (const key of Object.keys(raw)) {
    if (!keys.includes(key)) {
      fail(`${field}.${key}`);
    }
  }
  for (const key of keys) {
    if (!Object.hasOwn(raw, key)) {
      fail(`${field}.${key}`);
    }
  }
}

/** 正安全整数（≥1），不接受布尔与数字字符串。 */
function positiveSafe(value: unknown, field: string, max: number = Number.MAX_SAFE_INTEGER): number {
  const number = uIntOf(value, field, max);
  if (number < 1) {
    fail(field);
  }
  return number;
}

export function parseReportToastSurfaceHeightRequest(value: unknown): ReportToastSurfaceHeightRequest {
  assertNoForbiddenKeys(value, "request");
  const raw = recordOf(value, "request");
  exactKeys(raw, REQUEST_KEYS, "request");
  const sessionId = raw.sessionId;
  if (typeof sessionId !== "string" || sessionId.length === 0) {
    fail("request.sessionId");
  }
  return {
    sessionId,
    surfaceEpoch: parseSurfaceEpoch(raw.surfaceEpoch, "request.surfaceEpoch"),
    lastToastSeq: positiveSafe(raw.lastToastSeq, "request.lastToastSeq"),
    lastRevision: positiveSafe(raw.lastRevision, "request.lastRevision"),
    layoutSeq: positiveSafe(raw.layoutSeq, "request.layoutSeq"),
    contentHeight: positiveSafe(raw.contentHeight, "request.contentHeight", MAX_CONTENT_HEIGHT),
  };
}

/** 成功响应只含 result：回带高度、屏幕信息或提示快照一律拒收。 */
export function parseReportToastSurfaceHeightResponse(value: unknown): ReportToastSurfaceHeightResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  exactKeys(raw, RESPONSE_KEYS, "response");
  return { result: enumOf(raw.result, "response.result", REPORT_TOAST_SURFACE_HEIGHT_RESULTS) };
}
