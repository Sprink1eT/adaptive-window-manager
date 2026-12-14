import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { describe, expect, it } from "vitest";

import { parseIpcError } from "./errors";
import {
  boolOf,
  enumOf,
  fail,
  optStringOf,
  recordOf,
  stringOf,
  uIntOf,
} from "./primitives";
import { CONTRACT_VERSION, HOTKEY_ACTIONS } from "./types";
import {
  isContractCompatible,
  parseEmptyRequest,
} from "./validate";

// 本文件是 #153 的 TS 侧契约对拍：只读共享样例 m2-group-v1.json，
// 在测试内镜像形状校验与消费端状态语义。不修改生产类型、适配器、
// 命令注册、权限或热键。
function fixturePath(): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", "m2-group-v1.json");
}

interface M2Fixture {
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

const fixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as M2Fixture;

const SELECTION_PHASES = ["collecting", "confirmed", "cancelled"] as const;
const ACTIVATE_RESULTS = [
  "activated",
  "stale_state",
  "member_not_found",
  "dissolved",
  "identity_unverifiable",
  "foreground_mismatch",
] as const;
const REMOVE_RESULTS = ["removed", "dissolved", "stale_state", "member_not_found"] as const;

type SelectionPhase = (typeof SELECTION_PHASES)[number];

interface GroupMember {
  windowId: string;
  isPrivate: boolean;
  iconRef: string | null;
  privacyVersion: number;
}

interface GroupSnapshot {
  contractVersion: string;
  sessionId: string;
  groupId: string;
  stateVersion: number;
  dissolved: boolean;
  members: GroupMember[];
  currentWindowId: string | null;
  changedAtMs: number;
}

interface SelectionSnapshot {
  contractVersion: string;
  sessionId: string;
  selectionRoundId: string;
  stateVersion: number;
  phase: SelectionPhase;
  selectedCount: number;
  canConfirm: boolean;
  changedAtMs: number;
}

type ActivateResult = (typeof ACTIVATE_RESULTS)[number];
type RemoveResult = (typeof REMOVE_RESULTS)[number];

interface ActivateResponse {
  result: ActivateResult;
  group: GroupSnapshot;
  confirmedForegroundWindowId: string | null;
}

interface RemoveResponse {
  result: RemoveResult;
  group: GroupSnapshot;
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

// 成员只允许四个线缆字段：标题、路径、颜色、字节引用等敏感字段
// 即使将来误发也必须在形状层拒绝，不能靠下游未展示蒙混。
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

function parseGroupSnapshot(value: unknown): GroupSnapshot {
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

function parseSelectionSnapshot(value: unknown): SelectionSnapshot {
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

function parseActivateResponse(value: unknown): ActivateResponse {
  const raw = recordOf(value, "response");
  const result = enumOf(raw.result, "response.result", ACTIVATE_RESULTS);
  const group = parseGroupSnapshot(raw.group);
  const confirmed = optStringOf(raw.confirmedForegroundWindowId, "response.confirmed");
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
  return { result, group, confirmedForegroundWindowId: confirmed };
}

function parseRemoveResponse(value: unknown): RemoveResponse {
  const raw = recordOf(value, "response");
  const result = enumOf(raw.result, "response.result", REMOVE_RESULTS);
  const group = parseGroupSnapshot(raw.group);
  if (result === "removed" && group.dissolved) {
    fail("response.result");
  }
  if (result === "dissolved" && !group.dissolved) {
    fail("response.result");
  }
  return { result, group };
}

describe("M2 共享样例形状与兼容边界", () => {
  it("版本保持 v1 且明确尚未注册接线", () => {
    expect(fixture.contract_version).toBe(CONTRACT_VERSION);
    expect(fixture.profile).toBe("m2-group-v1");
    expect(fixture.status).toBe("contract_defined_not_registered");
    expect(Object.keys(fixture.commands).sort()).toEqual([
      "activate_group_member",
      "get_group_state",
      "get_selection_state",
      "remove_group_member",
    ]);
    expect(Object.keys(fixture.events).sort()).toEqual([
      "ipc://group-state-changed",
      "ipc://selection-state-changed",
    ]);
  });

  it("命令与事件样例逐字段合形状", () => {
    expect(parseEmptyRequest(fixture.commands.get_group_state.request)).toEqual({});
    const groupResponse = recordOf(fixture.commands.get_group_state.response, "response");
    expect(parseGroupSnapshot(groupResponse.group)).toEqual(groupResponse.group);
    const selectionResponse = recordOf(fixture.commands.get_selection_state.response, "response");
    expect(parseSelectionSnapshot(selectionResponse.selection)).toEqual(
      selectionResponse.selection,
    );
    expect(parseActivateResponse(fixture.commands.activate_group_member.response)).toEqual(
      fixture.commands.activate_group_member.response,
    );
    expect(parseRemoveResponse(fixture.commands.remove_group_member.response)).toEqual(
      fixture.commands.remove_group_member.response,
    );
    expect(parseGroupSnapshot(fixture.events["ipc://group-state-changed"])).toEqual(
      fixture.events["ipc://group-state-changed"],
    );
    expect(parseSelectionSnapshot(fixture.events["ipc://selection-state-changed"])).toEqual(
      fixture.events["ipc://selection-state-changed"],
    );
  });

  it("命令变体样例合形状", () => {
    const noGroup = fixture.command_variants.get_group_state.no_group as { group: null };
    expect(noGroup).toEqual({ group: null });
    const activateVariants = fixture.command_variants.activate_group_member;
    expect(parseActivateResponse(activateVariants.foreground_mismatch)).toEqual(
      activateVariants.foreground_mismatch,
    );
    expect(parseActivateResponse(activateVariants.stale_state)).toEqual(
      activateVariants.stale_state,
    );
    expect(parseRemoveResponse(fixture.command_variants.remove_group_member.dissolved)).toEqual(
      fixture.command_variants.remove_group_member.dissolved,
    );
  });

  it("枚举、错误与授权矩阵与样例锁定值一致", () => {
    expect([...SELECTION_PHASES]).toEqual(fixture.enums.selectionPhase);
    expect([...ACTIVATE_RESULTS]).toEqual(fixture.enums.activateResult);
    expect([...REMOVE_RESULTS]).toEqual(fixture.enums.removeResult);
    for (const error of fixture.errors) {
      expect(parseIpcError(error)).toEqual(error);
    }
    expect(fixture.authorization.authorizedCallerLabels).toEqual(["group-tab"]);
    expect(fixture.authorization.cases).toHaveLength(18);
    for (const item of fixture.authorization.cases) {
      expect(item.allowed).toBe(
        fixture.authorization.authorizedCallerLabels.includes(item.callerLabel),
      );
    }
  });

  it("热键旧枚举不变且本轮不新增动作", () => {
    expect(fixture.hotkey_compatibility.existingActionsUnchanged).toEqual([...HOTKEY_ACTIONS]);
    expect(fixture.hotkey_compatibility.newActions).toEqual([]);
  });

  it("不合形状样例被拒绝", () => {
    const parsers: Record<string, (value: unknown) => unknown> = {
      groupSnapshot: (value) => parseGroupSnapshot(value),
      selectionSnapshot: (value) => parseSelectionSnapshot(value),
      activateGroupMemberResponse: (value) => parseActivateResponse(value),
      removeGroupMemberResponse: (value) => parseRemoveResponse(value),
    };
    for (const sample of fixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
    }
  });
});

// 以下状态机只存在于测试内，模拟消费端的订阅代次、拉取令牌与遮蔽态。
// 这些本地字段不上线缆；真实运行时（注册、权限、WebView）不在本测试声明范围。
interface GroupConsumerState {
  generation: number;
  begunGeneration: number;
  masked: boolean;
  baseline: GroupSnapshot | null;
  pendingToken: number | null;
  tokenCounter: number;
  pushAdvancedDuringSync: boolean;
  pendingActivationWindowId: string | null;
  liveListenerGenerations: number[];
  closedStaleListeners: number;
  pullCaptures: Map<string, { generation: number; token: number }>;
  droppedOldSubPush: number;
  droppedDuplicatePush: number;
  droppedStalePush: number;
  droppedWrongSession: number;
  droppedWrongGroupPush: number;
  droppedDissolvedResurrect: number;
  droppedPrivacyRollback: number;
  droppedOldSubPull: number;
  droppedStalePull: number;
  droppedStaleActivation: number;
}

function freshGroupState(): GroupConsumerState {
  return {
    generation: 0,
    begunGeneration: 0,
    masked: true,
    baseline: null,
    pendingToken: null,
    tokenCounter: 0,
    pushAdvancedDuringSync: false,
    pendingActivationWindowId: null,
    liveListenerGenerations: [],
    closedStaleListeners: 0,
    pullCaptures: new Map(),
    droppedOldSubPush: 0,
    droppedDuplicatePush: 0,
    droppedStalePush: 0,
    droppedWrongSession: 0,
    droppedWrongGroupPush: 0,
    droppedDissolvedResurrect: 0,
    droppedPrivacyRollback: 0,
    droppedOldSubPull: 0,
    droppedStalePull: 0,
    droppedStaleActivation: 0,
  };
}

function membersEqual(left: GroupSnapshot, right: GroupSnapshot): boolean {
  return JSON.stringify({ ...left, changedAtMs: 0 }) === JSON.stringify({ ...right, changedAtMs: 0 });
}

function privacyRolledBack(baseline: GroupSnapshot, incoming: GroupSnapshot): boolean {
  const previous = new Map(baseline.members.map((member) => [member.windowId, member.privacyVersion]));
  return incoming.members.some((member) => {
    const before = previous.get(member.windowId);
    return before !== undefined && member.privacyVersion < before;
  });
}

function groupView(state: GroupConsumerState): Record<string, unknown> {
  const baseline = state.baseline;
  return {
    generation: state.generation,
    masked: state.masked,
    clicksPaused: state.masked || baseline === null || baseline.dissolved,
    hasBaseline: baseline !== null,
    sessionId: baseline?.sessionId ?? null,
    groupId: baseline?.groupId ?? null,
    appliedVersion: baseline?.stateVersion ?? null,
    dissolved: baseline?.dissolved ?? false,
    memberWindowIds: baseline?.members.map((member) => member.windowId) ?? [],
    currentWindowId: baseline?.currentWindowId ?? null,
    cachedIconWindowIds:
      baseline?.members.filter((member) => member.iconRef !== null).map((m) => m.windowId) ?? [],
    pendingSyncActive: state.pendingToken !== null,
    pushAdvancedDuringSync: state.pushAdvancedDuringSync,
    pendingActivationWindowId: state.pendingActivationWindowId,
    liveListenerGenerations: state.liveListenerGenerations,
    closedStaleListeners: state.closedStaleListeners,
    droppedOldSubPush: state.droppedOldSubPush,
    droppedDuplicatePush: state.droppedDuplicatePush,
    droppedStalePush: state.droppedStalePush,
    droppedWrongSession: state.droppedWrongSession,
    droppedWrongGroupPush: state.droppedWrongGroupPush,
    droppedDissolvedResurrect: state.droppedDissolvedResurrect,
    droppedPrivacyRollback: state.droppedPrivacyRollback,
    droppedOldSubPull: state.droppedOldSubPull,
    droppedStalePull: state.droppedStalePull,
    droppedStaleActivation: state.droppedStaleActivation,
  };
}

function resetSubscription(state: GroupConsumerState, generation: number): void {
  state.generation = generation;
  state.begunGeneration = generation;
  state.masked = true;
  state.pendingToken = null;
  state.pushAdvancedDuringSync = false;
  state.pendingActivationWindowId = null;
  state.liveListenerGenerations = [generation];
}

function applyPush(state: GroupConsumerState, incoming: GroupSnapshot): void {
  const baseline = state.baseline;
  if (baseline === null) {
    state.baseline = incoming;
    if (state.pendingToken !== null) {
      state.pushAdvancedDuringSync = true;
    }
    return;
  }
  if (incoming.sessionId !== baseline.sessionId) {
    state.droppedWrongSession += 1;
    return;
  }
  if (incoming.groupId !== baseline.groupId) {
    if (baseline.dissolved) {
      state.baseline = incoming;
      if (state.pendingToken !== null) {
        state.pushAdvancedDuringSync = true;
      }
    } else {
      state.droppedWrongGroupPush += 1;
      state.masked = true;
    }
    return;
  }
  if (baseline.dissolved && !incoming.dissolved) {
    state.droppedDissolvedResurrect += 1;
    return;
  }
  if (incoming.stateVersion < baseline.stateVersion) {
    state.droppedStalePush += 1;
    return;
  }
  if (incoming.stateVersion === baseline.stateVersion) {
    state.droppedDuplicatePush += 1;
    return;
  }
  if (privacyRolledBack(baseline, incoming)) {
    state.droppedPrivacyRollback += 1;
    return;
  }
  state.baseline = incoming;
  if (state.pendingToken !== null) {
    state.pushAdvancedDuringSync = true;
  }
}

function applyTrustedPull(
  state: GroupConsumerState,
  incoming: GroupSnapshot,
  pushedAdvanced: boolean,
): void {
  const baseline = state.baseline;
  if (baseline === null) {
    state.baseline = incoming;
    state.masked = false;
    return;
  }
  if (incoming.sessionId !== baseline.sessionId || incoming.groupId !== baseline.groupId) {
    state.baseline = incoming;
    state.masked = false;
    return;
  }
  if (baseline.dissolved) {
    if (incoming.dissolved && incoming.stateVersion >= baseline.stateVersion) {
      state.baseline = incoming;
      state.masked = false;
    } else {
      state.droppedDissolvedResurrect += 1;
      state.masked = true;
    }
    return;
  }
  if (incoming.stateVersion > baseline.stateVersion) {
    if (privacyRolledBack(baseline, incoming)) {
      state.droppedPrivacyRollback += 1;
      return;
    }
    state.baseline = incoming;
    state.masked = false;
    return;
  }
  if (incoming.stateVersion === baseline.stateVersion) {
    if (membersEqual(incoming, baseline)) {
      state.masked = false;
    } else {
      state.droppedStalePull += 1;
      state.masked = true;
    }
    return;
  }
  state.droppedStalePull += 1;
  state.masked = !pushedAdvanced;
}

function applyActivationResponse(
  state: GroupConsumerState,
  response: ActivateResponse,
): void {
  const baseline = state.baseline;
  const incoming = response.group;
  if (
    baseline === null ||
    incoming.sessionId !== baseline.sessionId ||
    incoming.groupId !== baseline.groupId ||
    incoming.stateVersion < baseline.stateVersion ||
    (incoming.stateVersion === baseline.stateVersion && !membersEqual(incoming, baseline))
  ) {
    state.droppedStaleActivation += 1;
    return;
  }
  if (incoming.stateVersion === baseline.stateVersion) {
    return;
  }
  if (privacyRolledBack(baseline, incoming)) {
    state.droppedPrivacyRollback += 1;
    return;
  }
  state.baseline = incoming;
}

function applyGroupStep(state: GroupConsumerState, value: unknown): void {
  const step = recordOf(value, "step");
  const kind = stringOf(step.kind, "step.kind");
  if (kind === "subscribeFresh") {
    resetSubscription(state, state.generation + 1);
  } else if (kind === "beginSubscribe") {
    state.begunGeneration = Math.max(state.begunGeneration, state.generation) + 1;
  } else if (kind === "completeSubscribe") {
    const generation = uIntOf(step.subscribeGeneration, "step.subscribeGeneration");
    if (generation === state.begunGeneration) {
      resetSubscription(state, generation);
    } else {
      state.closedStaleListeners += 1;
    }
  } else if (kind === "resolveStaleListen") {
    const generation = uIntOf(step.subscribeGeneration, "step.subscribeGeneration");
    if (generation !== state.generation) {
      state.closedStaleListeners += 1;
    }
  } else if (kind === "startPull") {
    const pullId = stringOf(step.pullId, "step.pullId");
    state.tokenCounter += 1;
    state.pendingToken = state.tokenCounter;
    state.pullCaptures.set(pullId, { generation: state.generation, token: state.pendingToken });
    state.pushAdvancedDuringSync = false;
  } else if (kind === "pull") {
    const pullId = stringOf(step.pullId, "step.pullId");
    const capture = state.pullCaptures.get(pullId);
    if (
      capture === undefined ||
      capture.generation !== state.generation ||
      state.pendingToken === null ||
      capture.token !== state.pendingToken
    ) {
      state.droppedOldSubPull += 1;
      return;
    }
    const pushedAdvanced = state.pushAdvancedDuringSync;
    state.pendingToken = null;
    state.pushAdvancedDuringSync = false;
    if (step.snapshot === null) {
      if (!pushedAdvanced) {
        state.baseline = null;
      }
      state.masked = false;
      return;
    }
    applyTrustedPull(state, parseGroupSnapshot(step.snapshot), pushedAdvanced);
  } else if (kind === "push") {
    const source = uIntOf(step.sourceGeneration, "step.sourceGeneration");
    if (source !== state.generation) {
      state.droppedOldSubPush += 1;
      return;
    }
    applyPush(state, parseGroupSnapshot(step.snapshot));
  } else if (kind === "activateIntent") {
    state.pendingActivationWindowId = stringOf(step.windowId, "step.windowId");
  } else if (kind === "activateResponse") {
    const source = uIntOf(step.sourceGeneration, "step.sourceGeneration");
    if (source !== state.generation) {
      state.droppedStaleActivation += 1;
      return;
    }
    state.pendingActivationWindowId = null;
    applyActivationResponse(state, parseActivateResponse(step.response));
  } else {
    fail(`step.kind:${kind}`);
  }
}

interface SelectionConsumerState {
  generation: number;
  baseline: SelectionSnapshot | null;
  promptVisible: boolean;
  tombstonedRounds: Set<string>;
  droppedOldSubSelectionPush: number;
  droppedStaleSelectionPush: number;
  droppedTombstonedRound: number;
}

function selectionView(state: SelectionConsumerState): Record<string, unknown> {
  return {
    generation: state.generation,
    promptVisible: state.promptVisible,
    sessionId: state.baseline?.sessionId ?? null,
    selectionRoundId: state.baseline?.selectionRoundId ?? null,
    appliedVersion: state.baseline?.stateVersion ?? null,
    phase: state.baseline?.phase ?? null,
    selectedCount: state.baseline?.selectedCount ?? null,
    canConfirm: state.baseline?.canConfirm ?? null,
    droppedOldSubSelectionPush: state.droppedOldSubSelectionPush,
    droppedStaleSelectionPush: state.droppedStaleSelectionPush,
    droppedTombstonedRound: state.droppedTombstonedRound,
  };
}

function applySelectionPush(state: SelectionConsumerState, incoming: SelectionSnapshot): void {
  if (state.tombstonedRounds.has(incoming.selectionRoundId)) {
    state.droppedTombstonedRound += 1;
    return;
  }
  const baseline = state.baseline;
  if (
    baseline !== null &&
    baseline.sessionId === incoming.sessionId &&
    baseline.selectionRoundId === incoming.selectionRoundId &&
    incoming.stateVersion <= baseline.stateVersion
  ) {
    state.droppedStaleSelectionPush += 1;
    return;
  }
  state.baseline = incoming;
  if (incoming.phase === "collecting") {
    state.promptVisible = true;
  } else {
    state.promptVisible = false;
    state.tombstonedRounds.add(incoming.selectionRoundId);
  }
}

function applySelectionStep(state: SelectionConsumerState, value: unknown): void {
  const step = recordOf(value, "step");
  const kind = stringOf(step.kind, "step.kind");
  if (kind === "selectionSubscribeFresh") {
    state.generation += 1;
    state.promptVisible = false;
  } else if (kind === "selectionPush") {
    const source = uIntOf(step.sourceGeneration, "step.sourceGeneration");
    if (source !== state.generation) {
      state.droppedOldSubSelectionPush += 1;
      return;
    }
    applySelectionPush(state, parseSelectionSnapshot(step.snapshot));
  } else {
    fail(`step.kind:${kind}`);
  }
}

function assertExpect(view: Record<string, unknown>, step: unknown): void {
  const raw = recordOf(step, "step");
  if (raw.expect === undefined) {
    return;
  }
  const expected = recordOf(raw.expect, "step.expect");
  for (const [key, value] of Object.entries(expected)) {
    expect(view[key], key).toEqual(value);
  }
}

describe("M2 消费端状态语义（模拟，非真实运行时）", () => {
  it("组状态场景按夹具逐步一致", () => {
    for (const scenario of fixture.state_scenarios) {
      const state = freshGroupState();
      for (const step of scenario.steps) {
        applyGroupStep(state, step);
        assertExpect(groupView(state), step);
      }
    }
  });

  it("加选轮次场景按夹具逐步一致", () => {
    for (const scenario of fixture.selection_scenarios) {
      const state: SelectionConsumerState = {
        generation: 0,
        baseline: null,
        promptVisible: false,
        tombstonedRounds: new Set(),
        droppedOldSubSelectionPush: 0,
        droppedStaleSelectionPush: 0,
        droppedTombstonedRound: 0,
      };
      for (const step of scenario.steps) {
        applySelectionStep(state, step);
        assertExpect(selectionView(state), step);
      }
    }
  });
});
