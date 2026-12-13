import { describe, expect, it } from "vitest";

import { createIpcClient } from "./index";
import { CONTRACT_VERSION } from "./types";
import { MockIpcClient } from "./mock";
import { TauriIpcClient } from "./real";

describe("createIpcClient 选择开关", () => {
  it("测试环境默认用模拟适配器", async () => {
    const client = createIpcClient();
    expect(client).toBeInstanceOf(MockIpcClient);
    const result = await client.listWindows();
    expect(result.windows).toHaveLength(3);
  });

  it("显式传 mock 时用模拟适配器", () => {
    expect(createIpcClient("mock")).toBeInstanceOf(MockIpcClient);
  });

  it("显式传 real 时用真实适配器且无 Tauri 运行时失败为 internal", async () => {
    const client = createIpcClient("real");
    expect(client).toBeInstanceOf(TauriIpcClient);
    await expect(
      client.handshake({ requestedContractVersion: CONTRACT_VERSION }),
    ).rejects.toMatchObject({ code: "internal" });
  });
});
