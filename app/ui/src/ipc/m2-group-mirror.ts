// M2 契约测试镜像（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 形状校验器、线缆类型与共享样例加载。与 Rust 侧 m2_contract_fixture/shapes.rs
// 逐字段对应；真实运行时（命令注册、权限、WebView）不在此声明范围。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";

import {
  boolOf,
  enumOf,
  fail,
  optStringOf,
  recordOf,
  stringOf,
  uIntOf,
} from "./primitives";
import { CONTRACT_VERSION } from "./types";
import { isContractCompatible } from "./validate";

function fixturePath(): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", "m2-group-v1.json");
}

export interface M2Fixture {
  contract_version: string;
  profile: string;
  status: string;
  commands: Record<string, { request: unknown; response: unknown }>;
  command_variants: Record<string, Record<string, unknown>>;
  events: Record<string, unknown>;
  enums: Record<string, string[]>;
  errors: unknown[];
  authorization: {
    authorizedCallerLabels: string[];
    cases: Array<{ callerLabel: string; action: string; allowed: boolean }>;
  };
  hotkey_compatibility: { existingActionsUnchanged: string[]; newActions: string[] };
  invalid_samples: Array<{ name: string; kind: string; value: unknown }>;
  state_scenarios: Array<{ name: string; steps: unknown[] }>;
  selection_scenarios: Array<{ name: string; steps: unknown[] }>;
}

export const fixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as M2Fixture;

export const SELECTION_PHASES = ["collecting", "confirmed", "cancelled"] as const;
export const ACTIVATE_RESULTS = [
  "activated",
  "stale_state",
  "member_not_found",
  "dissolved",
  "identity_unverifiable",
  "foreground_mismatch",
] as const;
export const REMOVE_RESULTS = ["removed", "dissolved", "stale_state", "member_not_found"] as const;

export type SelectionPhase = (typeof SELECTION_PHASES)[number];

export interface GroupMember {
  windowId: string;
  isPrivate: boolean;
  iconRef: string | null;
  privacyVersion: number;
}

export interface GroupSnapshot {
  contractVersion: string;
  sessionId: string;
  groupId: string;
  stateVersion: number;
  dissolved: boolean;
  members: GroupMember[];
  currentWindowId: string | null;
  changedAtMs: number;
}

export interface SelectionSnapshot {
  contractVersion: string;
  sessionId: string;
  selectionRoundId: string;
  stateVersion: number;
  phase: SelectionPhase;
  selectedCount: number;
  canConfirm: boolean;
  changedAtMs: number;
}

export type ActivateResult = (typeof ACTIVATE_RESULTS)[number];
export type RemoveResult = (typeof REMOVE_RESULTS)[number];

export interface ActivateResponse {
  result: ActivateResult;
  group: GroupSnapshot | null;
  confirmedForegroundWindowId: string | null;
}

export interface RemoveResponse {
  result: RemoveResult;
  group: GroupSnapshot | null;
}

export interface GroupRequest {
  sessionId: string;
  groupId: string;
  expectedStateVersion: number;
  windowId: string;
}

function eventVersion(value: unknown): string {
  const version = stringOf(value, "contractVersion");
  if (!isContractCompatible(version, CONTRACT_VERSION)) {
    fail("contractVersion");
  }
  return version;
}

function nonEmpty(value: unknown, field: string): string {
  const text = stringOf(value, field);
  if (text.length === 0) {
    fail(field);
  }
  return text;
}

function positiveVersion(value: unknown, field: string): number {
  const version = uIntOf(value, field);
  if (version < 1) {
    fail(field);
  }
  return version;
}

const FORBIDDEN_MEMBER_KEYS = new Set([
  "title",
  "appName",
  "appId",
  "visibleBounds",
  "color",
  "iconUrl",
  "iconPath",
  "path",
  "hwnd",
  "pid",
  "previewRef",
]);

function parseMember(value: unknown, field: string): GroupMember {
  const raw = recordOf(value, field);
  for (const key of Object.keys(raw)) {
    if (FORBIDDEN_MEMBER_KEYS.has(key)) {
      fail(`${field}.${key}`);
    }
  }
  const iconRef = optStringOf(raw.iconRef, `${field}.iconRef`);
  if (iconRef !== null && !/^[a-z0-9_-]{1,64}$/.test(iconRef)) {
    fail(`${field}.iconRef`);
  }
  return {
    windowId: nonEmpty(raw.windowId, `${field}.windowId`),
    isPrivate: boolOf(raw.isPrivate, `${field}.isPrivate`),
    iconRef,
    privacyVersion: uIntOf(raw.privacyVersion, `${field}.privacyVersion`),
  };
}

export function parseGroupSnapshot(value: unknown): GroupSnapshot {
  const raw = recordOf(value, "group");
  if (!Array.isArray(raw.members)) {
    fail("group.members");
  }
  const members = raw.members.map((item, index) =>
    parseMember(item, `group.members[${index}]`),
  );
  const ids = new Set(members.map((member) => member.windowId));
  if (ids.size !== members.length) {
    fail("group.members");
  }
  const currentWindowId = optStringOf(raw.currentWindowId, "group.currentWindowId");
  const dissolved = boolOf(raw.dissolved, "group.dissolved");
  if (dissolved) {
    if (members.length !== 0 || currentWindowId !== null) {
      fail("group.members");
    }
  } else if (members.length < 2) {
    fail("group.members");
  }
  if (currentWindowId !== null && !ids.has(currentWindowId)) {
    fail("group.currentWindowId");
  }
  return {
    contractVersion: eventVersion(raw.contractVersion),
    sessionId: nonEmpty(raw.sessionId, "group.sessionId"),
    groupId: nonEmpty(raw.groupId, "group.groupId"),
    stateVersion: positiveVersion(raw.stateVersion, "group.stateVersion"),
    dissolved,
    members,
    currentWindowId,
    changedAtMs: uIntOf(raw.changedAtMs, "group.changedAtMs"),
  };
}

export function parseSelectionSnapshot(value: unknown): SelectionSnapshot {
  const raw = recordOf(value, "selection");
  const phase = enumOf(raw.phase, "selection.phase", SELECTION_PHASES);
  const selectedCount = uIntOf(raw.selectedCount, "selection.selectedCount");
  const canConfirm = boolOf(raw.canConfirm, "selection.canConfirm");
  if (phase === "collecting" && selectedCount < 1) {
    fail("selection.selectedCount");
  }
  if (phase === "confirmed" && selectedCount < 2) {
    fail("selection.selectedCount");
  }
  if (canConfirm !== (phase === "collecting" && selectedCount >= 2)) {
    fail("selection.canConfirm");
  }
  return {
    contractVersion: eventVersion(raw.contractVersion),
    sessionId: nonEmpty(raw.sessionId, "selection.sessionId"),
    selectionRoundId: nonEmpty(raw.selectionRoundId, "selection.selectionRoundId"),
    stateVersion: positiveVersion(raw.stateVersion, "selection.stateVersion"),
    phase,
    selectedCount,
    canConfirm,
    changedAtMs: uIntOf(raw.changedAtMs, "selection.changedAtMs"),
  };
}

export function parseGroupRequest(value: unknown): GroupRequest {
  const raw = recordOf(value, "request");
  return {
    sessionId: nonEmpty(raw.sessionId, "request.sessionId"),
    groupId: nonEmpty(raw.groupId, "request.groupId"),
    expectedStateVersion: positiveVersion(
      raw.expectedStateVersion,
      "request.expectedStateVersion",
    ),
    windowId: nonEmpty(raw.windowId, "request.windowId"),
  };
}

export function parseActivateResponse(value: unknown): ActivateResponse {
  const raw = recordOf(value, "response");
  const result = enumOf(raw.result, "response.result", ACTIVATE_RESULTS);
  const group = raw.group === null ? null : parseGroupSnapshot(raw.group);
  const confirmed = optStringOf(raw.confirmedForegroundWindowId, "response.confirmed");
  if (group === null) {
    if (result !== "stale_state" || confirmed !== null) {
      fail("response.group");
    }
    return { result, group, confirmedForegroundWindowId: confirmed };
  }
  if (result === "activated") {
    if (
      confirmed === null ||
      confirmed !== group.currentWindowId ||
      group.dissolved ||
      !group.members.some((member) => member.windowId === confirmed)
    ) {
      fail("response.confirmedForegroundWindowId");
    }
  } else if (confirmed !== null) {
    fail("response.confirmedForegroundWindowId");
  }
  if (result === "dissolved" && !group.dissolved) {
    fail("response.result");
  }
  return { result, group, confirmedForegroundWindowId: confirmed };
}

export function parseRemoveResponse(value: unknown): RemoveResponse {
  const raw = recordOf(value, "response");
  const result = enumOf(raw.result, "response.result", REMOVE_RESULTS);
  const group = raw.group === null ? null : parseGroupSnapshot(raw.group);
  if (group === null) {
    if (result !== "stale_state") {
      fail("response.group");
    }
    return { result, group };
  }
  if (result === "removed" && group.dissolved) {
    fail("response.result");
  }
  if (result === "dissolved" && !group.dissolved) {
    fail("response.result");
  }
  return { result, group };
}

/** 样例中的规范会话标识：取自 get_group_state 正例响应组。 */
export function canonicalSessionId(): string {
  const response = recordOf(fixture.commands.get_group_state.response, "response");
  return parseGroupSnapshot(response.group).sessionId;
}

/** 请求归属门禁（语义层）：先核对 sessionId，再由后端核对组与版本。 */
export function requestSessionMatches(request: GroupRequest, sessionId: string): boolean {
  return request.sessionId === sessionId;
}
