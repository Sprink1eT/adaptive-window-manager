import { describe, expect, it } from "vitest";

import { parseIpcError } from "./errors";
import {
  ACTIVATE_RESULTS,
  REMOVE_RESULTS,
  SELECTION_PHASES,
  canonicalSessionId,
  fixture,
  parseActivateResponse,
  parseGroupRequest,
  parseGroupSnapshot,
  parseRemoveResponse,
  parseSelectionSnapshot,
  requestSessionMatches,
} from "./m2-group-mirror";
import { recordOf } from "./primitives";
import { CONTRACT_VERSION, HOTKEY_ACTIONS } from "./types";
import { parseEmptyRequest } from "./validate";

// M2 形状层对拍（#153）：命令/事件正例逐字段解析、请求完整校验、
// 枚举/错误/授权矩阵/热键兼容锁定、反例独立断言。状态语义在
// m2-group-state-machine.test.ts；真实运行时未注册、未测。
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

  it("命令请求与响应都逐字段合形状（含全部请求校验）", () => {
    expect(parseEmptyRequest(fixture.commands.get_group_state.request)).toEqual({});
    expect(parseEmptyRequest(fixture.commands.get_selection_state.request)).toEqual({});
    const groupResponse = recordOf(fixture.commands.get_group_state.response, "response");
    expect(parseGroupSnapshot(groupResponse.group)).toEqual(groupResponse.group);
    const selectionResponse = recordOf(fixture.commands.get_selection_state.response, "response");
    expect(parseSelectionSnapshot(selectionResponse.selection)).toEqual(
      selectionResponse.selection,
    );
    const activate = fixture.commands.activate_group_member;
    expect(parseGroupRequest(activate.request)).toEqual(activate.request);
    expect(parseActivateResponse(activate.response)).toEqual(activate.response);
    const remove = fixture.commands.remove_group_member;
    expect(parseGroupRequest(remove.request)).toEqual(remove.request);
    expect(parseRemoveResponse(remove.response)).toEqual(remove.response);
    expect(parseGroupSnapshot(fixture.events["ipc://group-state-changed"])).toEqual(
      fixture.events["ipc://group-state-changed"],
    );
    expect(parseSelectionSnapshot(fixture.events["ipc://selection-state-changed"])).toEqual(
      fixture.events["ipc://selection-state-changed"],
    );
  });

  it("命令变体样例合形状（含无组与各拒绝结果）", () => {
    const variants = fixture.command_variants;
    expect(variants.get_group_state.no_group).toEqual({ group: null });
    expect(variants.get_selection_state.no_selection).toEqual({ selection: null });
    const activateVariants = variants.activate_group_member;
    for (const key of [
      "foreground_mismatch",
      "stale_state",
      "identity_unverifiable",
      "member_not_found",
      "dissolved",
      "no_group_stale_state",
    ]) {
      expect(parseActivateResponse(activateVariants[key]), key).toEqual(activateVariants[key]);
    }
    const removeVariants = variants.remove_group_member;
    for (const key of ["dissolved", "stale_state", "member_not_found", "no_group_stale_state"]) {
      expect(parseRemoveResponse(removeVariants[key]), key).toEqual(removeVariants[key]);
    }
  });

  it("枚举与错误集合与样例锁定值一致", () => {
    expect([...SELECTION_PHASES]).toEqual(fixture.enums.selectionPhase);
    expect([...ACTIVATE_RESULTS]).toEqual(fixture.enums.activateResult);
    expect([...REMOVE_RESULTS]).toEqual(fixture.enums.removeResult);
    const codes = fixture.errors.map((error) => {
      expect(parseIpcError(error)).toEqual(error);
      return recordOf(error, "error").code;
    });
    expect(codes).toEqual(["invalid_argument"]);
  });

  it("授权矩阵全覆盖 6 动作 × 3 标签且无重复", () => {
    const labels = ["group-tab", "main", "other-view"];
    const actions = [
      "event:ipc://group-state-changed",
      "event:ipc://selection-state-changed",
      "command:get_group_state",
      "command:get_selection_state",
      "command:activate_group_member",
      "command:remove_group_member",
    ];
    const expected = new Set(labels.flatMap((label) => actions.map((a) => `${label}|${a}`)));
    const actual = fixture.authorization.cases.map((c) => `${c.callerLabel}|${c.action}`);
    expect(actual).toHaveLength(18);
    expect(new Set(actual)).toEqual(expected);
    expect(fixture.authorization.authorizedCallerLabels).toEqual(["group-tab"]);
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

  it("不合形状样例被拒绝（含请求缺参/错会话门禁）", () => {
    const parsers: Record<string, (value: unknown) => unknown> = {
      groupSnapshot: (value) => parseGroupSnapshot(value),
      selectionSnapshot: (value) => parseSelectionSnapshot(value),
      activateGroupMemberResponse: (value) => parseActivateResponse(value),
      removeGroupMemberResponse: (value) => parseRemoveResponse(value),
      groupRequest: (value) => parseGroupRequest(value),
      groupRequestWrongSession: (value) => {
        const request = parseGroupRequest(value);
        if (!requestSessionMatches(request, canonicalSessionId())) {
          throw new Error("request.sessionId");
        }
        return request;
      },
    };
    for (const sample of fixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
    }
  });
});
