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
