import { describe, expect, it } from "vitest";

import {
  fixture,
  parseActivateResponse,
  parseGroupSnapshot,
  parseSelectionSnapshot,
  type ActivateResponse,
  type GroupSnapshot,
  type SelectionSnapshot,
} from "./m2-group-mirror";
import { fail, recordOf, stringOf, uIntOf } from "./primitives";

// M2 状态语义层（模拟，非真实运行时）：本地订阅代次、拉取令牌、遮蔽态与
// 图标缓存只存在于本测试的参考状态机，不上线缆。场景数据与 Rust 侧共读
// m2-group-v1.json 的同一组 state_scenarios / selection_scenarios。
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
  deadGroupIds: Set<string>;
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
    deadGroupIds: new Set(),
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

function setBaseline(state: GroupConsumerState, incoming: GroupSnapshot): void {
  state.baseline = incoming;
  if (incoming.dissolved) {
    state.deadGroupIds.add(incoming.groupId);
  }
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

function contentEqual(left: GroupSnapshot, right: GroupSnapshot): boolean {
  return (
    JSON.stringify({ ...left, changedAtMs: 0 }) === JSON.stringify({ ...right, changedAtMs: 0 })
  );
}

function privacyRolledBack(baseline: GroupSnapshot, incoming: GroupSnapshot): boolean {
  const previous = new Map(
    baseline.members.map((member) => [member.windowId, member.privacyVersion]),
  );
  return incoming.members.some((member) => {
    const before = previous.get(member.windowId);
    return before !== undefined && member.privacyVersion < before;
  });
}

function markPushAdvance(state: GroupConsumerState): void {
  if (state.pendingToken !== null) {
    state.pushAdvancedDuringSync = true;
  }
}

function applyPush(state: GroupConsumerState, incoming: GroupSnapshot): void {
  const baseline = state.baseline;
  if (baseline === null) {
    setBaseline(state, incoming);
    markPushAdvance(state);
    return;
  }
  if (incoming.sessionId !== baseline.sessionId) {
    state.droppedWrongSession += 1;
    return;
  }
  if (incoming.groupId !== baseline.groupId) {
    if (baseline.dissolved) {
      setBaseline(state, incoming);
      markPushAdvance(state);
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
  setBaseline(state, incoming);
  markPushAdvance(state);
}

function applyTrustedPull(
  state: GroupConsumerState,
  incoming: GroupSnapshot,
  pushedAdvanced: boolean,
): void {
  const baseline = state.baseline;
  if (baseline === null) {
    setBaseline(state, incoming);
    state.masked = false;
    return;
  }
  if (incoming.sessionId !== baseline.sessionId) {
    state.deadGroupIds.clear();
    setBaseline(state, incoming);
    state.masked = false;
    return;
  }
  if (incoming.groupId !== baseline.groupId) {
    // 同会话换组：同步期间基线已被本代次推送推进、或来拉取属已解散旧组时，
    // 旧拉取绝不回滚到旧组（只闭环同步或保持遮蔽）。
    if (state.deadGroupIds.has(incoming.groupId) || pushedAdvanced) {
      state.droppedStalePull += 1;
      state.masked = !pushedAdvanced;
    } else {
      setBaseline(state, incoming);
      state.masked = false;
    }
    return;
  }
  if (baseline.dissolved) {
    if (incoming.dissolved && incoming.stateVersion >= baseline.stateVersion) {
      setBaseline(state, incoming);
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
    setBaseline(state, incoming);
    state.masked = false;
    return;
  }
  if (incoming.stateVersion === baseline.stateVersion) {
    if (contentEqual(incoming, baseline)) {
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

function applyActivationResponse(state: GroupConsumerState, response: ActivateResponse): void {
  const baseline = state.baseline;
  const incoming = response.group;
  if (incoming === null) {
    if (baseline !== null) {
      state.droppedStaleActivation += 1;
    }
    return;
  }
  if (
    baseline === null ||
    incoming.sessionId !== baseline.sessionId ||
    incoming.groupId !== baseline.groupId ||
    incoming.stateVersion < baseline.stateVersion ||
    (incoming.stateVersion === baseline.stateVersion && !contentEqual(incoming, baseline))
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
  setBaseline(state, incoming);
}

function handlePullStep(state: GroupConsumerState, step: Record<string, unknown>): void {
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
      state.deadGroupIds.clear();
    }
    state.masked = false;
    return;
  }
  applyTrustedPull(state, parseGroupSnapshot(step.snapshot), pushedAdvanced);
}

function handleActivateResponseStep(
  state: GroupConsumerState,
  step: Record<string, unknown>,
): void {
  const source = uIntOf(step.sourceGeneration, "step.sourceGeneration");
  if (source !== state.generation) {
    state.droppedStaleActivation += 1;
    return;
  }
  state.pendingActivationWindowId = null;
  applyActivationResponse(state, parseActivateResponse(step.response));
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
    handlePullStep(state, step);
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
    handleActivateResponseStep(state, step);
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

function freshSelectionState(): SelectionConsumerState {
  return {
    generation: 0,
    baseline: null,
    promptVisible: false,
    tombstonedRounds: new Set(),
    droppedOldSubSelectionPush: 0,
    droppedStaleSelectionPush: 0,
    droppedTombstonedRound: 0,
  };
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
      const state = freshSelectionState();
      for (const step of scenario.steps) {
        applySelectionStep(state, step);
        assertExpect(selectionView(state), step);
      }
    }
  });
});
