import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";

import { createIpcClient } from "./index";
import { TauriIpcClient } from "./real";
import { CONTRACT_VERSION, IPC_EVENTS } from "./types";

// 真实适配器经 mockIPC 走官方 invoke/listen 的假后端：验证参数包装、
// 握手不兼容转码、脏响应转 invalid_argument、事件违规走回调三条通路。
afterEach(() => {
  clearMocks();
});

describe("TauriIpcClient（mockIPC）", () => {
  it("核对撤销只发空请求，不接受恢复声明或额外信息", async () => {
    const fixture = (await import("./fixtures/smart-tray-undo-v1.json")).default;
    const api = new TauriIpcClient();
    const invoke = vi.fn();
    mockIPC(invoke);
    for (const { response } of fixture.cases) {
      invoke.mockReturnValueOnce(response);
      await expect(api.openTrayUndo()).resolves.toBe(response.outcome);
      expect(invoke).toHaveBeenLastCalledWith(fixture.command, { request: {} });
    }
    for (const value of fixture.invalid_responses) {
      invoke.mockReturnValueOnce(value);
      await expect(api.openTrayUndo()).rejects.toBeTruthy();
    }
  });

  it("命令参数包在 request 键下发出", async () => {
    const seen: Array<{ cmd: string; args: unknown }> = [];
    mockIPC((cmd, args) => {
      seen.push({ cmd, args });
      return { contractVersion: CONTRACT_VERSION, compatible: true };
    });
    const client = new TauriIpcClient();
    await expect(
      client.handshake({ requestedContractVersion: CONTRACT_VERSION }),
    ).resolves.toEqual({ contractVersion: CONTRACT_VERSION, compatible: true });
    expect(seen).toEqual([
      {
        cmd: "ipc_handshake",
        args: { request: { requestedContractVersion: CONTRACT_VERSION } },
      },
    ]);
  });

  it("握手 compatible=false 转成 incompatible_contract", async () => {
    mockIPC(() => ({ contractVersion: "2.0.0", compatible: false }));
    const client = new TauriIpcClient();
    await expect(
      client.handshake({ requestedContractVersion: CONTRACT_VERSION }),
    ).rejects.toMatchObject({
      code: "incompatible_contract",
      expected: CONTRACT_VERSION,
      actual: "2.0.0",
    });
  });

  it("响应形状脏时转成 invalid_argument", async () => {
    mockIPC(() => ({ windows: [{ windowId: 42 }], capturedAtMs: 1 }));
    const client = new TauriIpcClient();
    await expect(client.listWindows()).rejects.toMatchObject({
      code: "invalid_argument",
      field: "response",
    });
  });

  it("事件版本不合时走违规回调且不进业务回调", async () => {
    mockIPC(() => undefined, { shouldMockEvents: true });
    const client = new TauriIpcClient();
    const onViolation = vi.fn();
    const onWindows = vi.fn();
    await client.onContractViolation(onViolation);
    await client.onWindowsChanged(onWindows);
    await emit(IPC_EVENTS.windowsChanged, {
      contractVersion: "2.0.0",
      windows: [],
      changedAtMs: 1,
    });
    await vi.waitFor(() => expect(onViolation).toHaveBeenCalledTimes(1));
    expect(onWindows).not.toHaveBeenCalled();
    expect(onViolation).toHaveBeenCalledWith({
      eventName: IPC_EVENTS.windowsChanged,
      field: "event.contractVersion",
      reasonCode: "incompatible_version",
    });
  });

  it("createIpcClient 默认接线把违规记到 console.warn 且不含负载", async () => {
    mockIPC(() => undefined, { shouldMockEvents: true });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    try {
      const client = createIpcClient("real");
      await client.onWindowsChanged(vi.fn());
      await emit(IPC_EVENTS.windowsChanged, {
        contractVersion: "2.0.0",
        windows: [
          {
            windowId: "win-x",
            appId: "notepad.exe",
            appName: "记事本",
            iconRef: null,
            visibleBounds: null,
            monitorId: null,
            dpi: 96,
            windowState: "normal",
            isPrivate: false,
            title: "负载标记不应出现",
          },
        ],
        changedAtMs: 1,
      });
      await vi.waitFor(() => expect(warn).toHaveBeenCalledTimes(1));
      expect(warn).toHaveBeenCalledWith("IPC 事件契约违规", {
        eventName: IPC_EVENTS.windowsChanged,
        field: "event.contractVersion",
        reasonCode: "incompatible_version",
      });
      const logged = JSON.stringify(warn.mock.calls);
      expect(logged).not.toContain("负载标记不应出现");
    } finally {
      warn.mockRestore();
    }
  });

  it("事件形状脏时以 invalid_payload 报告", async () => {
    mockIPC(() => undefined, { shouldMockEvents: true });
    const client = new TauriIpcClient();
    const onViolation = vi.fn();
    await client.onContractViolation(onViolation);
    await client.onOperationProgress(vi.fn());
    await emit(IPC_EVENTS.operationProgress, {
      contractVersion: CONTRACT_VERSION,
      operationId: "op-1",
      phase: "bogus-phase",
      detailCode: null,
      changedAtMs: 1,
    });
    await vi.waitFor(() => expect(onViolation).toHaveBeenCalledTimes(1));
    expect(onViolation).toHaveBeenCalledWith({
      eventName: IPC_EVENTS.operationProgress,
      field: "event.phase",
      reasonCode: "invalid_payload",
    });
  });
});

it("托盘失效事件接受 v1 次版本，区分错误负载和版本", async () => {
  mockIPC(() => undefined, { shouldMockEvents: true });
  const client = new TauriIpcClient();
  const violation = vi.fn(), refresh = vi.fn(), invalid = vi.fn();
  await client.onContractViolation(violation);
  await client.watchTrayMode(refresh, invalid);
  const eventName = "ipc://smart-tray-state-invalidated";
  await emit(eventName, { contractVersion: "1.1.0" });
  expect(refresh).toHaveBeenCalledTimes(1);
  for (const payload of [null, 1, [], { contractVersion: "1.1.0", extra: true }]) {
    await emit(eventName, payload);
    expect(violation).toHaveBeenLastCalledWith({ eventName, field: "event", reasonCode: "invalid_payload" });
  }
  await emit(eventName, { contractVersion: "2.0.0" });
  expect(violation).toHaveBeenLastCalledWith({
    eventName, field: "event.contractVersion", reasonCode: "incompatible_version",
  });
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(invalid).toHaveBeenCalledTimes(5);
});

it("M3a 两种订阅均上报违规，丢弃负载且不进入业务回调", async () => {
  mockIPC(() => undefined, { shouldMockEvents: true });
  const { TauriAutoFitMainClient, TauriAutoFitToastClient, AUTO_FIT_EVENTS } = await import("./m3a-auto-fit-client");
  const main = new TauriAutoFitMainClient(), toast = new TauriAutoFitToastClient();
  const violation = vi.fn(), handler = vi.fn();
  await main.onContractViolation(violation);
  await toast.onContractViolation(violation);
  await main.onAutoFitStateChanged(handler);
  await toast.onToastChanged(handler);
  for (const eventName of Object.values(AUTO_FIT_EVENTS)) {
    await emit(eventName, { title: "禁止回显" });
    expect(violation).toHaveBeenLastCalledWith({
      eventName, field: expect.any(String), reasonCode: "invalid_payload",
    });
  }
  expect(JSON.stringify(violation.mock.calls)).not.toContain("禁止回显");
  expect(handler).not.toHaveBeenCalled();
});
