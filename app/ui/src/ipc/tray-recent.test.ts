import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { TauriIpcClient } from "./real";
import detail from "./fixtures/smart-tray-recent-detail-v1.json";
import old from "./fixtures/smart-tray-recent-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => vi.resetAllMocks());

const api = new TauriIpcClient();
const missing = `Command ${detail.command} not found`;

it("仅读取本轮匿名摘要，拒绝异常和旧格式响应", async () => {
  for (const { response } of detail.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayRecent()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(detail.command, { request: {} });
  }
  for (const value of [...detail.invalid_responses, ...old.cases.map(c => c.response)]) {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(api.readTrayRecent()).rejects.toBeTruthy();
  }
  for (const error of ["disconnected", missing + ".", { code: "not_implemented", command: old.command, message: "" }]) {
    vi.mocked(invoke).mockRejectedValueOnce(error);
    await expect(api.readTrayRecent()).rejects.toBeTruthy();
  }
  expect(vi.mocked(invoke).mock.calls.every(([name]) => name === detail.command)).toBe(true);
});

it("仅明确缺少新命令才独立拉取旧摘要，失效或两者均缺时不附带原因", async () => {
  for (const { response } of old.cases) {
    vi.mocked(invoke).mockRejectedValueOnce(missing).mockResolvedValueOnce(response);
    await expect(api.readTrayRecent()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(old.command, { request: {} });
  }
  for (const value of old.invalid_responses) {
    vi.mocked(invoke).mockRejectedValueOnce(missing).mockResolvedValueOnce(value);
    await expect(api.readTrayRecent()).rejects.toBeTruthy();
  }
  vi.mocked(invoke).mockRejectedValueOnce({ code: "not_implemented", command: detail.command, message: "" })
    .mockRejectedValueOnce(`Command ${old.command} not found`);
  await expect(api.readTrayRecent()).resolves.toBeNull();
  vi.mocked(invoke).mockRejectedValueOnce(missing);
  await expect(api.readTrayRecent(() => false)).resolves.toBeNull();
  expect(invoke).toHaveBeenLastCalledWith(detail.command, { request: {} });
});
