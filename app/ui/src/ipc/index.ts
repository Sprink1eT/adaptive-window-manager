// 适配器选择开关：业务层调用 createIpcClient() 拿统一接口，不感知实现类。
// 优先级：显式 mode 入参 > VITE_IPC_ADAPTER 环境变量 > 按运行环境默认。

import type { IpcClient, IpcMode } from "./client";
import { MockIpcClient } from "./mock";
import { TauriIpcClient } from "./real";

export type { IpcClient, IpcMode, Unsubscribe } from "./client";
export { MockIpcClient } from "./mock";
export type { MockIpcClientOptions } from "./mock";
export { TauriIpcClient } from "./real";
export * from "./types";

function envMode(): IpcMode | undefined {
  const meta = import.meta.env as
    | Record<string, string | boolean | undefined>
    | undefined;
  const named = meta?.VITE_IPC_ADAPTER;
  if (named === "real" || named === "mock") {
    return named;
  }
  if (meta?.MODE === "test") {
    return "mock";
  }
  // Tauri WebView（含 tauri dev）里运行时注入在 window 上，走真实层；
  // 纯浏览器开发没有运行时，默认用模拟层方便前端不等后端。
  const inTauri =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  if (!inTauri && meta?.DEV === true) {
    return "mock";
  }
  return undefined;
}

/** 按开关创建客户端。单测环境默认模拟层，测试文件也可显式传参锁定。 */
export function createIpcClient(mode?: IpcMode): IpcClient {
  const resolved = mode ?? envMode() ?? "real";
  const client: IpcClient =
    resolved === "mock" ? new MockIpcClient() : new TauriIpcClient();
  // 默认接线（第二轮复审 N-2）：事件违规不静默，进应用日志。
  // 违规对象只有事件名、字段路径与原因码，不含负载内容，可以安全记录。
  void client
    .onContractViolation((violation) => {
      console.warn("IPC 事件契约违规", violation);
    })
    .catch(() => undefined);
  return client;
}
