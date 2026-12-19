import { describe, expect, it } from "vitest";

import { parseIpcError } from "./errors";
import {
  AUTO_FIT_FAILURE_CATEGORIES,
  AUTO_FIT_HOLD_ACTIONS,
  AUTO_FIT_HOLD_RESULTS,
  AUTO_FIT_TOAST_PHASES,
  FORBIDDEN_FIELDS,
  OPEN_MAIN_FOR_UNDO_RESULTS,
  REPORT_TOAST_SURFACE_EMPTY_RESULTS,
  UNDO_AUTO_FIT_TOAST_RESULTS,
  failureCategoryForReasonCode,
  fixture,
  parseAutoFitSnapshot,
  parseAutoFitToastSnapshot,
  parseGetAutoFitStateResponse,
  parseGetAutoFitToastStateResponse,
  parseM3aEmptyRequest,
  parseOpenMainForUndoRequest,
  parseOpenMainForUndoResponse,
  parseReportToastSurfaceEmptyRequest,
  parseReportToastSurfaceEmptyResponse,
  parseSetAutoFitToastHoldRequest,
  parseSetAutoFitToastHoldResponse,
  parseUndoAutoFitToastRequest,
  parseUndoAutoFitToastResponse,
} from "./m3a-auto-fit-mirror";
import { recordOf } from "./primitives";
import { CONTRACT_VERSION } from "./types";
import { parseEmptyRequest } from "./validate";

// M3a 形状层对拍（#169/#174）：命令/事件正例逐字段解析、失败分类映射、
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
      "open_main_for_undo",
      "report_toast_surface_empty",
      "set_auto_fit_toast_hold",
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
    const hold = fixture.commands.set_auto_fit_toast_hold;
    expect(parseSetAutoFitToastHoldRequest(hold.request)).toEqual(hold.request);
    expect(parseSetAutoFitToastHoldResponse(hold.response)).toEqual(hold.response);
    const openMain = fixture.commands.open_main_for_undo;
    expect(parseOpenMainForUndoRequest(openMain.request)).toEqual(openMain.request);
    expect(parseOpenMainForUndoResponse(openMain.response)).toEqual(openMain.response);
    const reportEmpty = fixture.commands.report_toast_surface_empty;
    expect(parseReportToastSurfaceEmptyRequest({ ...(reportEmpty.request as Record<string, unknown>), surfaceEpoch: "11111111111111111111111111111111" })).toEqual({ ...(reportEmpty.request as Record<string, unknown>), surfaceEpoch: "11111111111111111111111111111111" });
    // 全 0 水位表示本会话仅见过 toast: null 初始空态，合法。
    expect(
      parseReportToastSurfaceEmptyRequest({
        sessionId: "session-1",
        surfaceEpoch: "11111111111111111111111111111111",
        lastToastSeq: 0,
        lastRevision: 0,
      }),
    ).toEqual({ sessionId: "session-1", surfaceEpoch: "11111111111111111111111111111111", lastToastSeq: 0, lastRevision: 0 });
    expect(parseReportToastSurfaceEmptyResponse(reportEmpty.response)).toEqual(
      reportEmpty.response,
    );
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
    for (const variant of Object.values(variants.set_auto_fit_toast_hold)) {
      expect(parseSetAutoFitToastHoldResponse(variant)).toEqual(variant);
    }
    for (const variant of Object.values(variants.open_main_for_undo)) {
      expect(parseOpenMainForUndoResponse(variant)).toEqual(variant);
    }
    for (const variant of Object.values(variants.report_toast_surface_empty)) {
      expect(parseReportToastSurfaceEmptyResponse(variant)).toEqual(variant);
    }
  });

  it("失败分类映射与样例表一致且未识别一律降级 unknown", () => {
    for (const pair of fixture.failure_category_mapping) {
      expect(failureCategoryForReasonCode(pair.reasonCode), pair.reasonCode).toBe(
        pair.failureCategory,
      );
    }
    for (const bad of [
      null,
      undefined,
      42,
      "",
      "Bad Code!",
      "restore_failed",
      "query_failed",
      // 真实产生码但不证明用户移动：身份/状态不符一律降级 unknown（#174 补充）。
      "state_mismatch",
      "identity_mismatch",
      "state_changed_during_write",
    ]) {
      expect(failureCategoryForReasonCode(bad)).toBe("unknown");
    }
  });

  it("枚举、禁用字段清单与错误集合与样例锁定值一致", () => {
    expect([...AUTO_FIT_TOAST_PHASES]).toEqual(fixture.enums.autoFitToastPhase);
    expect([...UNDO_AUTO_FIT_TOAST_RESULTS]).toEqual(fixture.enums.undoAutoFitToastResult);
    expect([...AUTO_FIT_HOLD_ACTIONS]).toEqual(fixture.enums.autoFitHoldAction);
    expect([...AUTO_FIT_HOLD_RESULTS]).toEqual(fixture.enums.autoFitHoldResult);
    expect([...OPEN_MAIN_FOR_UNDO_RESULTS]).toEqual(fixture.enums.openMainForUndoResult);
    expect([...REPORT_TOAST_SURFACE_EMPTY_RESULTS]).toEqual(
      fixture.enums.reportToastSurfaceEmptyResult,
    );
    expect([...AUTO_FIT_FAILURE_CATEGORIES]).toEqual(fixture.enums.autoFitFailureCategory);
    expect([...FORBIDDEN_FIELDS]).toEqual(fixture.forbidden_fields);
    const codes = fixture.errors.map((error) => {
      expect(parseIpcError(error)).toEqual(error);
      return recordOf(error, "error").code;
    });
    expect(codes).toEqual(["invalid_argument", "not_implemented"]);
  });

  it("授权矩阵全覆盖 8 动作 × 4 标签且按动作收窄", () => {
    const labels = ["auto-fit-toast", "main", "group-tab", "other-view"];
    const actions = [
      "command:get_auto_fit_state",
      "command:get_auto_fit_toast_state",
      "command:undo_auto_fit_toast",
      "command:set_auto_fit_toast_hold",
      "command:open_main_for_undo",
      "command:report_toast_surface_empty",
      "event:ipc://auto-fit-state-changed",
      "event:ipc://auto-fit-toast-changed",
    ];
    const expected = new Set(labels.flatMap((label) => actions.map((a) => `${label}|${a}`)));
    const actual = fixture.authorization.cases.map((c) => `${c.callerLabel}|${c.action}`);
    expect(actual).toHaveLength(32);
    expect(new Set(actual)).toEqual(expected);
    expect(fixture.authorization.authorizedCallerLabelsByAction).toEqual({
      "command:get_auto_fit_state": ["main"],
      "command:get_auto_fit_toast_state": ["auto-fit-toast"],
      "command:undo_auto_fit_toast": ["auto-fit-toast"],
      "command:set_auto_fit_toast_hold": ["auto-fit-toast"],
      "command:open_main_for_undo": ["auto-fit-toast"],
      "command:report_toast_surface_empty": ["auto-fit-toast"],
      "event:ipc://auto-fit-state-changed": ["main"],
      "event:ipc://auto-fit-toast-changed": ["auto-fit-toast"],
    });
    for (const item of fixture.authorization.cases) {
      const authorized = fixture.authorization.authorizedCallerLabelsByAction[item.action] ?? [];
      expect(item.allowed).toBe(authorized.includes(item.callerLabel));
    }
  });

  it("不合形状样例被拒绝（含禁用字段、旁路键与泄漏字段）", () => {
    const parsers: Record<string, (value: unknown) => unknown> = {
      autoFitSnapshot: (value) => parseAutoFitSnapshot(value),
      autoFitToastSnapshot: (value) => parseAutoFitToastSnapshot(value),
      undoAutoFitToastRequest: (value) => parseUndoAutoFitToastRequest(value),
      undoAutoFitToastResponse: (value) => parseUndoAutoFitToastResponse(value),
      getAutoFitToastStateResponse: (value) => parseGetAutoFitToastStateResponse(value),
      getAutoFitStateResponse: (value) => parseGetAutoFitStateResponse(value),
      m3aEmptyRequest: (value) => parseM3aEmptyRequest(value),
      setAutoFitToastHoldRequest: (value) => parseSetAutoFitToastHoldRequest(value),
      setAutoFitToastHoldResponse: (value) => parseSetAutoFitToastHoldResponse(value),
      openMainForUndoResponse: (value) => parseOpenMainForUndoResponse(value),
      reportToastSurfaceEmptyRequest: (value) => parseReportToastSurfaceEmptyRequest(value),
      reportToastSurfaceEmptyResponse: (value) => parseReportToastSurfaceEmptyResponse(value),
    };
    for (const sample of fixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
    }
  });
});
