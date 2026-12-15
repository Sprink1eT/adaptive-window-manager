import { describe, expect, it } from "vitest";

import { parseIpcError } from "./errors";
import {
  AUTO_FIT_TOAST_PHASES,
  FORBIDDEN_FIELDS,
  UNDO_AUTO_FIT_TOAST_RESULTS,
  fixture,
  parseAutoFitSnapshot,
  parseAutoFitToastSnapshot,
  parseGetAutoFitStateResponse,
  parseGetAutoFitToastStateResponse,
  parseM3aEmptyRequest,
  parseUndoAutoFitToastRequest,
  parseUndoAutoFitToastResponse,
} from "./m3a-auto-fit-mirror";
import { recordOf } from "./primitives";
import { CONTRACT_VERSION } from "./types";
import { parseEmptyRequest } from "./validate";

// M3a 形状层对拍（#169）：命令/事件正例逐字段解析（含嵌套 UndoState）、
// 枚举线缆集合、禁用隐私字段清单、授权矩阵笛卡尔积、反例独立断言。
// 状态语义在 m3a-auto-fit-state-machine.test.ts；真实运行时未注册、未测。
describe("M3a 共享样例形状与兼容边界", () => {
  it("版本保持 v1 且明确尚未注册接线", () => {
    expect(fixture.contract_version).toBe(CONTRACT_VERSION);
    expect(fixture.profile).toBe("m3a-auto-fit-v1");
    expect(fixture.status).toBe("contract_defined_not_registered");
    expect(Object.keys(fixture.commands).sort()).toEqual([
      "get_auto_fit_state",
      "get_auto_fit_toast_state",
      "undo_auto_fit_toast",
    ]);
    expect(Object.keys(fixture.events).sort()).toEqual([
      "ipc://auto-fit-state-changed",
      "ipc://auto-fit-toast-changed",
    ]);
  });

  it("命令请求与响应、事件都逐字段合形状", () => {
    expect(parseEmptyRequest(fixture.commands.get_auto_fit_state.request)).toEqual({});
    expect(parseEmptyRequest(fixture.commands.get_auto_fit_toast_state.request)).toEqual({});
    expect(parseM3aEmptyRequest(fixture.commands.get_auto_fit_state.request)).toEqual({});
    expect(parseM3aEmptyRequest(fixture.commands.get_auto_fit_toast_state.request)).toEqual({});
    const stateResponse = fixture.commands.get_auto_fit_state.response;
    expect(parseGetAutoFitStateResponse(stateResponse)).toEqual(stateResponse);
    const toastResponse = fixture.commands.get_auto_fit_toast_state.response;
    expect(parseGetAutoFitToastStateResponse(toastResponse)).toEqual(toastResponse);
    const undo = fixture.commands.undo_auto_fit_toast;
    expect(parseUndoAutoFitToastRequest(undo.request)).toEqual(undo.request);
    expect(parseUndoAutoFitToastResponse(undo.response)).toEqual(undo.response);
    expect(parseAutoFitSnapshot(fixture.events["ipc://auto-fit-state-changed"])).toEqual(
      fixture.events["ipc://auto-fit-state-changed"],
    );
    expect(parseAutoFitToastSnapshot(fixture.events["ipc://auto-fit-toast-changed"])).toEqual(
      fixture.events["ipc://auto-fit-toast-changed"],
    );
  });

  it("命令变体样例合形状（含组合态、墓碑与全部竞态结果）", () => {
    const variants = fixture.command_variants;
    for (const variant of Object.values(variants.get_auto_fit_state)) {
      expect(parseGetAutoFitStateResponse(variant)).toEqual(variant);
    }
    for (const variant of Object.values(variants.get_auto_fit_toast_state)) {
      expect(parseGetAutoFitToastStateResponse(variant)).toEqual(variant);
    }
    for (const variant of Object.values(variants.undo_auto_fit_toast)) {
      expect(parseUndoAutoFitToastResponse(variant)).toEqual(variant);
    }
  });

  it("枚举、禁用字段清单与错误集合与样例锁定值一致", () => {
    expect([...AUTO_FIT_TOAST_PHASES]).toEqual(fixture.enums.autoFitToastPhase);
    expect([...UNDO_AUTO_FIT_TOAST_RESULTS]).toEqual(fixture.enums.undoAutoFitToastResult);
    expect([...FORBIDDEN_FIELDS]).toEqual(fixture.forbidden_fields);
    const codes = fixture.errors.map((error) => {
      expect(parseIpcError(error)).toEqual(error);
      return recordOf(error, "error").code;
    });
    expect(codes).toEqual(["invalid_argument", "not_implemented"]);
  });

  it("授权矩阵全覆盖 5 动作 × 3 标签且按动作收窄", () => {
    const labels = ["auto-fit-toast", "main", "other-view"];
    const actions = [
      "command:get_auto_fit_state",
      "command:get_auto_fit_toast_state",
      "command:undo_auto_fit_toast",
      "event:ipc://auto-fit-state-changed",
      "event:ipc://auto-fit-toast-changed",
    ];
    const expected = new Set(labels.flatMap((label) => actions.map((a) => `${label}|${a}`)));
    const actual = fixture.authorization.cases.map((c) => `${c.callerLabel}|${c.action}`);
    expect(actual).toHaveLength(15);
    expect(new Set(actual)).toEqual(expected);
    expect(fixture.authorization.authorizedCallerLabelsByAction).toEqual({
      "command:get_auto_fit_state": ["main"],
      "command:get_auto_fit_toast_state": ["auto-fit-toast"],
      "command:undo_auto_fit_toast": ["auto-fit-toast"],
      "event:ipc://auto-fit-state-changed": ["main"],
      "event:ipc://auto-fit-toast-changed": ["auto-fit-toast"],
    });
    for (const item of fixture.authorization.cases) {
      const authorized = fixture.authorization.authorizedCallerLabelsByAction[item.action] ?? [];
      expect(item.allowed).toBe(authorized.includes(item.callerLabel));
    }
  });

  it("不合形状样例被拒绝（含禁用字段与嵌套 UndoState 不变量）", () => {
    const parsers: Record<string, (value: unknown) => unknown> = {
      autoFitSnapshot: (value) => parseAutoFitSnapshot(value),
      autoFitToastSnapshot: (value) => parseAutoFitToastSnapshot(value),
      undoAutoFitToastRequest: (value) => parseUndoAutoFitToastRequest(value),
      undoAutoFitToastResponse: (value) => parseUndoAutoFitToastResponse(value),
      getAutoFitToastStateResponse: (value) => parseGetAutoFitToastStateResponse(value),
      getAutoFitStateResponse: (value) => parseGetAutoFitStateResponse(value),
      m3aEmptyRequest: (value) => parseM3aEmptyRequest(value),
    };
    for (const sample of fixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
    }
  });
});
