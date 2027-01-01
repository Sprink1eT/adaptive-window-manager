import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type TrayPolicy } from "./ipc/real";
import fixture from "./ipc/fixtures/smart-tray-rules-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

it("只发送空请求，拒绝未知回执及夹带的应用信息", async () => {
  const client = new TauriIpcClient();
  for (const { response } of fixture.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.openTrayRules()).resolves.toBe(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(fixture.command, { request: {} });
  }
  for (const response of fixture.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.openTrayRules()).rejects.toBeTruthy();
  }
});

const manage = "管理单独适配…";
const button = (name: string) => screen.getByRole("button", { name });
async function enter(mode: TrayPolicy["mode"] = "listed") {
  const client = new TauriIpcClient();
  let notify!: () => void;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async callback => {
    notify = callback;
    return () => undefined;
  });
  const read = vi.spyOn(client, "readTrayPolicy").mockResolvedValue({ mode, memory: "off" });
  const recent = vi.spyOn(client, "readTrayRecent").mockResolvedValue(null);
  vi.spyOn(client, "readTrayHotkeys").mockResolvedValue({ active: null, revision: 2 });
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  const pause = vi.spyOn(client, "setTrayPaused");
  render(<TrayStatus client={client}/>);
  await waitFor(() => expect(recent).toHaveBeenCalled());
  fireEvent.click(button("自动适配"));
  expect(invoke).not.toHaveBeenCalled();
  return { read, recent, pause, invalidate: () => act(async () => notify()) };
}

it("没有试调快捷键仍能收回授权，结果只按最新回读展示，操作槽防止并发", async () => {
  const { read, recent, pause } = await enter();
  const reads = recent.mock.calls.length;
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const trigger = button(manage);
  trigger.focus();
  fireEvent.click(trigger);
  fireEvent.click(trigger);
  fireEvent.click(button("暂停自动适配"));
  expect(invoke).toHaveBeenCalledTimes(1);
  expect(pause).not.toHaveBeenCalled();
  read.mockResolvedValue({ mode: "manual", memory: "off" });
  finish({ outcome: "removed" });
  await screen.findByText(/已移除规则/);
  expect(screen.getByText("自动适配未开启")).toBeTruthy();
  expect(recent.mock.calls.length).toBeGreaterThan(reads);
  expect(document.activeElement).toBe(screen.getByRole("main"));
  expect(screen.queryByRole("button", { name: manage })).toBeNull();
});

it("明确缺命令时首次点击展示步骤，保留键盘位置，重复展开不再请求", async () => {
  await enter("paused");
  vi.mocked(invoke).mockRejectedValueOnce("Command open_smart_tray_rules not found");
  const trigger = button(manage);
  trigger.focus();
  fireEvent.click(trigger);
  await screen.findByRole("button", { name: "收起管理步骤" });
  expect(screen.getByText(/进入「应用管理」.*停用所选.*移除/)).toBeTruthy();
  expect(document.activeElement).toBe(trigger);
  fireEvent.click(trigger);
  fireEvent.click(button("查看管理步骤"));
  expect(invoke).toHaveBeenCalledTimes(1);
});

it("空结果、未持久化、被拒绝分别说明，不降级、不重试", async () => {
  const { invalidate } = await enter("global");
  vi.mocked(invoke).mockResolvedValueOnce({ outcome: "empty" })
    .mockResolvedValueOnce({ outcome: "session_only" }).mockRejectedValueOnce("denied");
  fireEvent.click(button(manage));
  await screen.findByText("当前没有可管理的应用规则。");
  fireEvent.click(button(manage));
  await screen.findByText(/未能保存。重启后请核对规则/);
  await invalidate();
  expect(screen.queryByText(/未能保存/)).toBeNull();
  fireEvent.click(button(manage));
  await screen.findByText(/无法确认操作结果/);
  expect(invoke).toHaveBeenCalledTimes(3);
});

it("切页再返回不能收到旧操作提示", async () => {
  await enter("disabled");
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(button(manage));
  fireEvent.click(button("首页"));
  fireEvent.click(button("自动适配"));
  await act(async () => finish({ outcome: "enabled" }));
  expect(screen.queryByText(/已重新启用该规则/)).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(1);
});

it("失效通知先于未保存的回执时，仍告知重启需核对", async () => {
  const { invalidate } = await enter();
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(button(manage));
  await invalidate();
  finish({ outcome: "session_only" });
  await screen.findByText(/未能保存。重启后请核对规则/);
  expect(invoke).toHaveBeenCalledTimes(1);
});

it.each([
  ["disabled", "已停用该应用的单独适配。"],
  ["enabled", "已重新启用该规则，仍遵守暂停和例外设置。"],
  ["removed", "已移除规则，本次运行仍会跳过该应用。"],
] as const)("通知早于 %s 回执，模式不变也只在回读后显示，新失效撤下", async (outcome, message) => {
  const { read, invalidate } = await enter("paused");
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(button(manage));
  await invalidate();
  let verify!: (policy: TrayPolicy) => void;
  read.mockReturnValueOnce(new Promise(resolve => { verify = resolve; }));
  await act(async () => finish({ outcome }));
  expect(screen.queryByText(message)).toBeNull();
  await act(async () => verify({ mode: "paused", memory: "off" }));
  expect(screen.getByText(message)).toBeTruthy();
  expect(screen.getByText("自动适配已暂停")).toBeTruthy();
  await invalidate();
  expect(screen.queryByText(message)).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(1);
});

it("命令期间失联，恢复连接后不补发成功提示", async () => {
  const { read, invalidate } = await enter();
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(button(manage));
  read.mockRejectedValueOnce(new Error("offline"));
  await invalidate();
  fireEvent.click(button("重新连接"));
  await screen.findByText("仅适配指定应用");
  await act(async () => finish({ outcome: "disabled" }));
  expect(screen.queryByText(/已停用该应用/)).toBeNull();
  expect(invoke).toHaveBeenCalledTimes(1);
});

it("命令期间策略一度不可核实，回读恢复也不沿用旧提示", async () => {
  const { read, invalidate } = await enter();
  let finish!: (result: unknown) => void;
  vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(button(manage));
  read.mockResolvedValueOnce({ mode: "unavailable", memory: "unknown" });
  await invalidate();
  await act(async () => finish({ outcome: "disabled" }));
  expect(screen.getByText("仅适配指定应用")).toBeTruthy();
  expect(screen.queryByText(/已停用该应用/)).toBeNull();
});
