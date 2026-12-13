import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { describe, expect, it, vi } from "vitest";

import { MockIpcClient } from "./mock";
import { CONTRACT_VERSION } from "./types";
import type { WindowInfo } from "./types";

// 与 contract.test.ts 相同的 cwd 约定：样例是默认数据的对拍真源。
function loadFixture(): {
  commands: Record<string, { response: unknown }>;
} {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  const path = join(appDir, "ui", "src", "ipc", "fixtures", "contract-v1.json");
  return JSON.parse(readFileSync(path, "utf8")) as {
    commands: Record<string, { response: unknown }>;
  };
}

const fixture = loadFixture();

const oneWindow: WindowInfo[] = [
  {
    windowId: "win-1001",
    appId: "notepad.exe",
    appName: "记事本",
    iconRef: null,
    visibleBounds: { x: 0, y: 0, width: 640, height: 480 },
    monitorId: "mon-0",
    dpi: 96,
    windowState: "normal",
    isPrivate: false,
    title: null,
  },
];

describe("MockIpcClient 默认数据", () => {
  it("默认命令响应与样例逐值一致", async () => {
    const client = new MockIpcClient();
    expect(await client.listWindows()).toEqual(
      fixture.commands.list_windows.response,
    );
    expect(await client.getUndoState()).toEqual(
      fixture.commands.get_undo_state.response,
    );
    expect(await client.listHotkeyBindings()).toEqual(
      fixture.commands.list_hotkey_bindings.response,
    );
    expect(await client.getSettings()).toEqual(
      fixture.commands.get_settings.response,
    );
    await expect(
      client.handshake({ requestedContractVersion: CONTRACT_VERSION }),
    ).resolves.toEqual(fixture.commands.ipc_handshake.response);
  });

  it("设置写入后回读一致", async () => {
    const client = new MockIpcClient();
    await expect(
      client.setSettings({
        settings: { windowBackground: "acrylic", motionLevel: "reduced" },
      }),
    ).resolves.toEqual(fixture.commands.set_settings.response);
    await expect(client.getSettings()).resolves.toEqual(
      fixture.commands.set_settings.response,
    );
  });

  it("热键冲突时抛冲突错误且原绑定不变", async () => {
    const client = new MockIpcClient();
    await expect(
      client.setHotkeyBinding({ action: "fit", chord: "Ctrl+Alt+S" }),
    ).rejects.toMatchObject({
      code: "hotkey_conflict",
      action: "fit",
      conflictingAction: "save",
    });
    const { bindings } = await client.listHotkeyBindings();
    expect(bindings.find((item) => item.action === "fit")?.chord).toBe(
      "Ctrl+Alt+F",
    );
  });

  it("解绑后绑定变为未启用", async () => {
    const client = new MockIpcClient();
    await expect(
      client.setHotkeyBinding({ action: "fit", chord: null }),
    ).resolves.toEqual({
      binding: { action: "fit", chord: null, enabled: false },
    });
  });

  it("故障注入按命令抛出配置的错误", async () => {
    const client = new MockIpcClient({
      failures: {
        list_windows: { code: "internal", message: "内部错误" },
      },
    });
    await expect(client.listWindows()).rejects.toMatchObject({
      code: "internal",
    });
    await expect(client.getSettings()).resolves.toBeTruthy();
  });

  it("延迟选项下仍能正常返回", async () => {
    const client = new MockIpcClient({ delayMs: 5 });
    await expect(client.listWindows()).resolves.toEqual(
      fixture.commands.list_windows.response,
    );
  });
});

describe("MockIpcClient 握手与撤销语义", () => {
  it("版本不兼容时抛 incompatible_contract", async () => {
    const client = new MockIpcClient();
    await expect(
      client.handshake({ requestedContractVersion: "2.0.0" }),
    ).rejects.toMatchObject({
      code: "incompatible_contract",
      expected: "2.0.0",
      actual: CONTRACT_VERSION,
    });
  });

  it("待重试相位下 undoLast 抛 busy", async () => {
    const client = new MockIpcClient();
    await expect(client.undoLast()).rejects.toMatchObject({ code: "busy" });
  });

  it("空历史时 undoLast 抛 undo_empty", async () => {
    const client = new MockIpcClient({
      undoState: {
        canUndo: false,
        phase: "idle",
        historyDepth: 0,
        activeItemCount: 0,
        lastFailure: null,
      },
    });
    await expect(client.undoLast()).rejects.toMatchObject({
      code: "undo_empty",
    });
  });

  it("空闲且有历史时 undoLast 进入 restoring", async () => {
    const client = new MockIpcClient({
      undoState: {
        canUndo: true,
        phase: "idle",
        historyDepth: 3,
        activeItemCount: 0,
        lastFailure: null,
      },
    });
    await expect(client.undoLast()).resolves.toMatchObject({
      undoState: { phase: "restoring", historyDepth: 2, canUndo: false },
    });
  });
});

describe("MockIpcClient 事件推送", () => {
  it("窗口推送送达订阅者，取消订阅后不再送达", async () => {
    const client = new MockIpcClient();
    const handler = vi.fn();
    const unsubscribe = await client.onWindowsChanged(handler);
    client.pushWindowsChanged(oneWindow);
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler.mock.calls[0][0]).toMatchObject({
      contractVersion: CONTRACT_VERSION,
      windows: oneWindow,
    });
    unsubscribe();
    client.pushWindowsChanged(oneWindow);
    expect(handler).toHaveBeenCalledTimes(1);
    await expect(client.listWindows()).resolves.toMatchObject({
      windows: oneWindow,
    });
  });

  it("进度与终态推送送达订阅者", async () => {
    const client = new MockIpcClient();
    const progress = vi.fn();
    const finished = vi.fn();
    await client.onOperationProgress(progress);
    await client.onOperationFinished(finished);
    client.pushOperationProgress({
      operationId: "op-1001",
      phase: "started",
      detailCode: null,
    });
    client.pushOperationFinished({
      operationId: "op-1001",
      outcome: "succeeded",
      error: null,
    });
    expect(progress).toHaveBeenCalledTimes(1);
    expect(progress.mock.calls[0][0]).toMatchObject({
      operationId: "op-1001",
      phase: "started",
    });
    expect(finished).toHaveBeenCalledTimes(1);
    expect(finished.mock.calls[0][0]).toMatchObject({ outcome: "succeeded" });
  });
});
