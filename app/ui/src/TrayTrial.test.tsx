import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type TrayKeys, type TrayHotkeys } from "./ipc/real";
import legacy from "./ipc/fixtures/smart-tray-hotkeys-v1.json";
import { read, write, unauthorized } from "./ipc/fixtures/smart-tray-hotkeys-v2.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

const start = read.cases[0].response as TrayHotkeys;
const off = read.cases[2].response as TrayHotkeys;
const disable = write.cases[0].request as { bindings: TrayKeys; revision: number };

it("v2 只接受两键加明确关闭或三键生效，其他状态与回执均按契约核对", async () => {
  const client = new TauriIpcClient();
  for (const { response } of read.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.readTrayHotkeys()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(read.command, { request: read.request });
  }
  for (const invalid of [...read.invalid_responses, ...legacy.read.invalid_responses.map(v => ({ ...v, problem: null })),
    ...write.invalid_requests.map(({ bindings, revision }) => ({ active: bindings, revision, problem: null })),
    { ...off, extra: 1 }, legacy.read.cases[0].response]) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(client.readTrayHotkeys()).rejects.toBeTruthy();
  }
  for (const { request, response } of write.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.setTrayHotkeys({ ...request, bindings: request.bindings as TrayKeys })).resolves.toBe(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(write.command, { request });
  }
  for (const invalid of [...write.invalid_responses, ...legacy.write.invalid_responses]) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(client.setTrayHotkeys(disable)).rejects.toBeTruthy();
  }
});

it("只有明确缺命令才降级，拒绝与缺命令均不转发到旧写入", async () => {
  const client = new TauriIpcClient();
  for (const [command, invokeV2] of [
    [read.command, () => client.readTrayHotkeys()],
    [write.command, () => client.setTrayHotkeys(disable)],
  ] as const) {
    vi.mocked(invoke).mockRejectedValueOnce(unauthorized.error);
    await expect(invokeV2()).rejects.toBeTruthy();
    vi.mocked(invoke).mockRejectedValueOnce("Command " + command + " not found");
    await expect(invokeV2()).resolves.toBeNull();
  }
  expect(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd)).toEqual([read.command, read.command, write.command, write.command]);
});

function setup(initial: TrayHotkeys, mode: "manual" | "global" = "manual") {
  const client = new TauriIpcClient();
  let refresh!: () => void;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async callback => {
    refresh = callback;
    return () => undefined;
  });
  vi.spyOn(client, "readTrayPolicy").mockResolvedValue({ mode, memory: "off" });
  vi.spyOn(client, "readTrayRecent").mockResolvedValue({ outcome: "unchanged", recheckOriginal: false });
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  const get = vi.spyOn(client, "readTrayHotkeys").mockResolvedValue(initial);
  const save = vi.spyOn(client, "setTrayHotkeys").mockResolvedValue("settled");
  render(<TrayStatus client={client}/>);
  return { get, save, invalidate: () => act(async () => refresh()) };
}

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const trial = () => screen.getByRole<HTMLSelectElement>("combobox", { name: "试调快捷键" });
const select = (value: string) => fireEvent.change(trial(), { target: { value } });
const field = (name: string) => screen.getByRole<HTMLInputElement>("textbox", { name });

it("关闭试调只在保存后生效，另两键仍可见；草稿、预设、换页及编辑添加键不重开", async () => {
  const { get, save } = setup(start);
  await screen.findByText("Ctrl + Alt + 7");
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  select("off");
  expect(field("试调当前窗").disabled).toBe(true);
  click("还原「试调当前窗」的快捷键草稿");
  expect(document.activeElement).toBe(trial());
  expect(trial().value).toBe("on");
  select("off");
  click("首页");
  await screen.findByText("Ctrl + Alt + 7");
  click("快捷键");
  await screen.findByText("更改尚未保存。");
  expect(save).not.toHaveBeenCalled();
  get.mockResolvedValue(off);
  click("保存更改");
  await screen.findByText("已保存，试调快捷键已关闭。");
  expect(save).toHaveBeenCalledWith(disable);
  click("首页");
  await screen.findByText("Ctrl + Alt + 8");
  expect(screen.getByText("Ctrl + Alt + 9")).toBeTruthy();
  expect(screen.queryByText("Ctrl + Alt + 7")).toBeNull();
  click("自动适配");
  await screen.findByText("Ctrl + Alt + 8");
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  click("字母区");
  fireEvent.change(field("添加应用"), { target: { value: "Ctrl+Alt+X" } });
  expect(trial().value).toBe("off");
  expect(field("试调当前窗").disabled).toBe(true);
  save.mockResolvedValue("rejected");
  click("保存更改");
  await screen.findByText("组合被占用或系统拒绝，未更改。");
  expect(save).toHaveBeenLastCalledWith({ revision: 2, bindings: [{ disabled: true }, "Ctrl+Alt+X", "Ctrl+Alt+Shift+L"] });
  click("取消更改");
  select("on");
  expect(button("保存并启用").disabled).toBe(true);
  fireEvent.change(field("试调当前窗"), { target: { value: "Ctrl+Alt+7" } });
  save.mockResolvedValue("settled");
  get.mockResolvedValue({ ...start, revision: 3 });
  click("保存并启用");
  await screen.findByText("已保存并启用。");
  expect(save).toHaveBeenLastCalledWith({ bindings: start.active, revision: 2 });
});

it("全局适配仍可用，未调整的解释不引导按已关闭的试调键", async () => {
  setup(off, "global");
  fireEvent.click(await screen.findByText("如何试调"));
  await screen.findByText("试调快捷键已关闭。自动适配不受影响。");
  expect(screen.queryByText(/先切回目标窗口，再按/)).toBeNull();
});

it("别处已关闭时，核对旧草稿不能重开；损坏后填预设也须明确选择", async () => {
  const { get, save, invalidate } = setup(start);
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  click("字母区");
  get.mockResolvedValue(off);
  await invalidate();
  click("核对草稿");
  expect(trial().value).toBe("off");
  expect(save).not.toHaveBeenCalled();
  click("取消更改");
  get.mockResolvedValue({ active: null, revision: 3, problem: "invalid" });
  await invalidate();
  click("数字行");
  expect(trial().value).toBe("");
  expect(button("保存并启用").disabled).toBe(true);
  select("off");
  expect(button("保存更改").disabled).toBe(false);
});

it("成功回执与回读不符不宣称关闭，清理未完成需重启且不可授权", async () => {
  const { get, invalidate } = setup(start);
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  select("off");
  click("保存更改");
  await screen.findByText("无法确认保存结果，请核对当前组合。");
  expect(trial().value).toBe("on");
  get.mockResolvedValue({ active: null, revision: null, problem: "restart_required" });
  await invalidate();
  await screen.findByText("快捷键未完全释放，请重启适窗。");
  expect(screen.queryByRole("textbox")).toBeNull();
  click("首页");
  await screen.findByText("快捷键未完全释放，请重启适窗。");
  expect(screen.queryByText("仅本次开启")).toBeNull();
  expect(screen.queryByText("Ctrl + Alt + 7")).toBeNull();
});
