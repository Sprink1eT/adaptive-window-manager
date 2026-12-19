// 提示窗真实适配器的空面报告（#189）：经 mockIPC 走官方 invoke，验证命令名与参数包装、
// 合法回包透传、非法回包（结果与快照不耦合、未知结果、禁用字段）一律拒绝，
// 以及控制器接上真实适配器后首次失败即停用、同一水位只报一次。
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";

import { AutoFitToastController } from "../auto-fit/toast-controller";
import { ManualClock, flush } from "../auto-fit/test-clock";
import { TauriAutoFitToastClient } from "./m3a-auto-fit-client";
import { sampleToast } from "./m3a-auto-fit-mock";

afterEach(() => {
  clearMocks();
  Reflect.deleteProperty(window, "__awmSurfaceEpoch");
});

const REQUEST = { surfaceEpoch: "11111111111111111111111111111111", sessionId: "session-1", lastToastSeq: 1, lastRevision: 2 };
const expiredToast = () => ({ ...sampleToast(), phase: "expired", revision: 2 });

describe("TauriAutoFitToastClient.reportToastSurfaceEmpty（mockIPC）", () => {
  it("命令名为 report_toast_surface_empty，参数包在 request 键下", async () => {
    const seen: Array<{ cmd: string; args: unknown }> = [];
    mockIPC((cmd, args) => {
      seen.push({ cmd, args });
      return { result: "hidden", toast: null };
    });
    await expect(new TauriAutoFitToastClient().reportToastSurfaceEmpty(REQUEST)).resolves.toEqual({
      result: "hidden",
      toast: null,
    });
    expect(seen).toEqual([{ cmd: "report_toast_surface_empty", args: { request: REQUEST } }]);
  });

  it("合法回包原样透传", async () => {
    for (const response of [
      { result: "hidden", toast: expiredToast() },
      { result: "still_active", toast: sampleToast() },
      { result: "stale_state", toast: null },
      { result: "stale_state", toast: sampleToast() },
    ]) {
      mockIPC(() => response);
      await expect(new TauriAutoFitToastClient().reportToastSurfaceEmpty(REQUEST)).resolves.toEqual(response);
    }
  });

  it("非法回包一律转成 invalid_argument / response", async () => {
    for (const response of [
      { result: "hidden", toast: sampleToast() }, // hidden 不得配 shown
      { result: "still_active", toast: null }, // still_active 必须带快照
      { result: "still_active", toast: expiredToast() }, // still_active 只配 shown / undo_failed
      { result: "gone", toast: null }, // 未知结果
      { result: "hidden" }, // 缺 toast
      { result: "hidden", toast: null, reasonCode: "x" }, // 禁用字段
      null,
    ]) {
      mockIPC(() => response);
      await expect(new TauriAutoFitToastClient().reportToastSurfaceEmpty(REQUEST)).rejects.toMatchObject({
        code: "invalid_argument",
        field: "response",
        reason: "contract_validation_failed",
      });
    }
  });

  it("后端拒绝（未注册的旧后端）透传为契约错误", async () => {
    mockIPC(() => {
      throw { code: "not_implemented", message: "未实现", command: "report_toast_surface_empty" };
    });
    await expect(new TauriAutoFitToastClient().reportToastSurfaceEmpty(REQUEST)).rejects.toMatchObject({
      code: "not_implemented",
      command: "report_toast_surface_empty",
    });
  });
});

describe("控制器接真实适配器", () => {
  async function controllerWith(reply: () => unknown) {
    Object.defineProperty(window, "__awmSurfaceEpoch", {value:"11111111111111111111111111111111", configurable:true});
    const toast = sampleToast();
    const clock = new ManualClock(toast.issuedAtMs);
    const reports: unknown[] = [];
    const errors: string[] = [];
    mockIPC((cmd, args) => {
      if (cmd === "get_auto_fit_toast_state") {
        return { toast, surfaceEpoch: "11111111111111111111111111111111" };
      }
      if (cmd === "report_toast_surface_empty") {
        reports.push((args as { request: unknown }).request);
        return reply();
      }
      if (cmd.startsWith("plugin:event|")) {
        return 1; // 订阅与退订
      }
      throw { code: "internal", message: "测试未预期的命令" };
    });
    const controller = new AutoFitToastController({
      client: new TauriAutoFitToastClient(),
      now: clock.now,
      setTimer: clock.setTimer,
      onError: (operation) => errors.push(operation),
    });
    await controller.start();
    clock.advance(10_000);
    return { controller, reports, errors };
  }

  it("发出的参数是已观察的最高水位；同一水位只报一次", async () => {
    const h = await controllerWith(() => ({ result: "hidden", toast: null }));
    h.controller.reportSurfaceEmpty();
    await flush();
    h.controller.reportSurfaceEmpty();
    await flush();
    expect(h.reports).toEqual([{ surfaceEpoch: "11111111111111111111111111111111", sessionId: "session-1", lastToastSeq: 1, lastRevision: 1 }]);
    expect(h.controller.surfaceReportState().available).toBe(true);
    h.controller.dispose();
  });

  it("非法回包：首次即停用，不再调用", async () => {
    const h = await controllerWith(() => ({ result: "hidden", toast: sampleToast() }));
    h.controller.reportSurfaceEmpty();
    await flush();
    expect(h.controller.surfaceReportState().available).toBe(false);
    expect(h.errors).toContain("report_toast_surface_empty");
    h.controller.reportSurfaceEmpty();
    await flush();
    expect(h.reports).toHaveLength(1);
    h.controller.dispose();
  });
});
