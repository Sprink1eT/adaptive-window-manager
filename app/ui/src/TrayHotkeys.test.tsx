import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type HotkeyOutcome, type TrayKeys } from "./ipc/real";
import { read, write } from "./ipc/fixtures/smart-tray-hotkeys-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

it("只展示实际生效的规范组合，按固定顺序整体提交并核对回执", async () => {
  const client = new TauriIpcClient();
  for (const { request, response } of read.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.readTrayHotkeys()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(read.command, { request });
  }
  for (const invalid of read.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(client.readTrayHotkeys()).rejects.toBeTruthy();
  }
  for (const { request, response } of write.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.setTrayHotkeys({ ...request, bindings: request.bindings as TrayKeys })).resolves.toBe(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(write.command, { request });
  }
  for (const invalid of write.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(client.setTrayHotkeys({ bindings: numbers, revision: 1 })).rejects.toBeTruthy();
  }
});

const numbers = read.cases[0].response.active as TrayKeys;
const letters = read.cases[1].response.active as TrayKeys;

function setup(active: TrayKeys | null = numbers, memory: "paused" | "off" = "off") {
  const client = new TauriIpcClient();
  let refresh!: () => void;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async callback => {
    refresh = callback;
    return () => undefined;
  });
  vi.spyOn(client, "readTrayPolicy").mockResolvedValue({ mode: "paused", memory });
  const resume = vi.spyOn(client, "setTrayPaused").mockResolvedValue("settled");
  vi.spyOn(client, "readTrayRecent").mockResolvedValue(null);
  const get = vi.spyOn(client, "readTrayHotkeys").mockResolvedValue({ active, revision: 1 });
  const save = vi.spyOn(client, "setTrayHotkeys").mockResolvedValue("rejected");
  render(<TrayStatus client={client}/>);
  return { get, save, resume, invalidate: () => act(async () => refresh()) };
}

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const trial = () => screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" });

it("暂停中也可填预设和取消，冲突后保留输入，通知先到不会解锁在途写入", async () => {
  const { get, save, invalidate } = setup();
  await screen.findByText("自动适配已暂停");
  expect(get).toHaveBeenCalledTimes(1);
  expect(screen.queryByText("设置快捷键")).toBeNull();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  click("字母区");
  expect(trial().value).toBe(letters[0]);
  click("取消更改");
  expect(trial().value).toBe(numbers[0]);
  expect(save).not.toHaveBeenCalled();
  click("字母区");
  click("保存并启用");
  await screen.findByText("组合被占用或系统拒绝，未更改。");
  expect(trial().value).toBe(letters[0]);
  expect(save).toHaveBeenCalledWith({ bindings: letters, revision: 1 });
  let finish!: (value: HotkeyOutcome) => void;
  save.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click("保存并启用");
  get.mockResolvedValue({ active: letters, revision: 2 });
  await invalidate();
  click("保存并启用");
  expect(save).toHaveBeenCalledTimes(2);
  await act(async () => finish("settled"));
  await screen.findByText("已保存并启用。");
  expect(trial().value).toBe(letters[0]);
});

it("启动时无生效组合，从首页换键后仍须手动恢复长期适配", async () => {
  const { get, save, resume } = setup(null, "paused");
  await screen.findByText("快捷键未启用，可能被占用或配置无效。");
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  click("自动适配");
  expect(screen.getByText("撤回全局授权")).toBeTruthy();
  click("首页");
  click("设置快捷键");
  await screen.findByText("尚无生效的快捷键。");
  click("字母区");
  expect(save).not.toHaveBeenCalled();
  save.mockResolvedValueOnce("settled");
  get.mockResolvedValue({ active: letters, revision: 2 });
  click("保存并启用");
  await screen.findByText("已保存并启用。");
  click("首页");
  await screen.findByText("恢复自动适配");
  expect(screen.queryByText("设置快捷键")).toBeNull();
  expect(screen.getByText("自动适配已暂停")).toBeTruthy();
  expect(resume).not.toHaveBeenCalled();
});

it("首页只认本轮有效的空组合，失效、读取失败和迟到响应不能报冲突", async () => {
  const { get, invalidate } = setup(null);
  await screen.findByText("设置快捷键");
  let finish!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ active: null, revision: 1 });
  }));
  await invalidate();
  expect(screen.queryByText("设置快捷键")).toBeNull();
  get.mockResolvedValueOnce({ active: null, revision: null });
  await invalidate();
  await act(async () => finish());
  expect(screen.queryByText("设置快捷键")).toBeNull();
  get.mockRejectedValueOnce(new Error());
  await invalidate();
  expect(screen.queryByText("设置快捷键")).toBeNull();
});

it("原生端已改时不能用旧草稿覆盖，明确缺写命令才回到原生入口", async () => {
  const { get, save, invalidate } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  fireEvent.change(trial(), { target: { value: "Ctrl+Alt+Z" } });
  get.mockResolvedValue({ active: letters, revision: 2 });
  await invalidate();
  expect(trial().value).toBe("Ctrl+Alt+Z");
  click("核对草稿");
  expect(save).not.toHaveBeenCalled();
  save.mockResolvedValueOnce(null);
  click("保存并启用");
  await screen.findByText("打开原生面板");
  click("首页");
  click("快捷键");
  await screen.findByText("打开原生面板");
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(save).toHaveBeenLastCalledWith({ bindings: ["Ctrl+Alt+Z", numbers[1], numbers[2]], revision: 2 });
});

it("保存时切页并隐藏，读回规范名称也不掩盖释放未完成的警告", async () => {
  const { get, save } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  fireEvent.change(trial(), { target: { value: "alt+Ctrl+Z" } });
  let finish!: (value: HotkeyOutcome) => void;
  save.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click("保存并启用");
  click("首页");
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  fireEvent(document, new Event("visibilitychange"));
  get.mockResolvedValue({ active: ["Ctrl+Alt+Z", numbers[1], numbers[2]], revision: 2 });
  await act(async () => finish("restart_required"));
  hidden.mockReturnValue(false);
  fireEvent(document, new Event("visibilitychange"));
  click("快捷键");
  await screen.findByText("当前 Ctrl+Alt+Z");
  expect(screen.getByText("快捷键未完全释放，请重启适窗。")).toBeTruthy();
  expect(trial().value).toBe("alt+Ctrl+Z");
});
