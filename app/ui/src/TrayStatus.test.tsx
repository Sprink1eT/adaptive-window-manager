import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { TauriIpcClient, type PauseOutcome, type TrayMode, type TrayRecent, type TrayGroups, type TrayPolicy, type ExclusionOutcome } from "./ipc/real";
import { TrayStatus } from "./TrayStatus";
import memoryFixture from "./ipc/fixtures/smart-tray-memory-v1.json";
import scope from "./ipc/fixtures/smart-tray-scope-v1.json";
import fixture from "./ipc/fixtures/smart-tray-pause-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

function actions() {
  const controls = Array.from(document.querySelectorAll("[data-tray-control]"));
  expect(controls.length).toBeGreaterThan(0);
  return controls;
}

function onlyAction() {
  const controls = actions();
  expect(controls).toHaveLength(1);
  return controls[0];
}

function source(mode: TrayMode, memory: TrayPolicy["memory"] = "off") {
  const nextMode = vi.fn(async (): Promise<TrayMode> => mode);
  const notices = { refresh: () => {}, invalid: () => {} };
  return {
    notices, nextMode,
    readTrayHotkeys: vi.fn<TauriIpcClient["readTrayHotkeys"]>(async () => null),
    setTrayHotkeys: vi.fn<TauriIpcClient["setTrayHotkeys"]>(async () => null),
    readTrayGroups: vi.fn(async (): Promise<TrayGroups | null> => ({ state: "off", revision: 1 })),
    setTrayGroups: vi.fn<TauriIpcClient["setTrayGroups"]>(async () => "accepted" as const),
    readTrayExceptionActions: vi.fn<TauriIpcClient["readTrayExceptionActions"]>(async () => null),
    openTrayUndo: vi.fn<TauriIpcClient["openTrayUndo"]>(async () => "cancelled" as const),
    readTrayRecent: vi.fn(async (): Promise<TrayRecent | null> => null),
    readTrayPolicy: vi.fn(async (): Promise<TrayPolicy | null> => ({ mode: await nextMode(), memory })),
    setTrayMemory: vi.fn(async (): Promise<PauseOutcome> => "settled"),
    openTrayExclusions: vi.fn(async (): Promise<ExclusionOutcome> => "excluded"),
    readTrayMode: vi.fn(async (): Promise<TrayMode> => mode),
    setTrayGlobal: vi.fn(async (): Promise<PauseOutcome> => "settled"),
    openTrayExceptions: vi.fn(async (): Promise<"skipped"> => "skipped"),
    setTrayPaused: vi.fn(async (): Promise<PauseOutcome> => "settled"),
    watchTrayMode: vi.fn(async (refresh: () => void, invalid: () => void) => {
      Object.assign(notices, { refresh, invalid });
      return () => undefined;
    }),
  };
}

it("只发送目标暂停位，拒绝样例中的非法结果", async () => {
  const api = new TauriIpcClient();
  for (const { request, response } of fixture.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.setTrayPaused(request.paused)).resolves.toBe(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(fixture.command, { request });
  }
  for (const invalid of fixture.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(api.setTrayPaused(true)).rejects.toBeTruthy();
  }
});

it("通知先到也不能重复提交，命令完成后重新读取，迟到的读取不能覆盖", async () => {
  const client = source("global");
  let finish!: (result: PauseOutcome) => void;
  let stale!: (mode: TrayMode) => void;
  client.setTrayPaused.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<TrayStatus client={client}/>);
  const pause = await screen.findByText("暂停自动适配");
  fireEvent.click(pause);
  fireEvent.click(pause);
  expect(client.setTrayPaused).toHaveBeenCalledTimes(1);
  expect(client.setTrayPaused).toHaveBeenCalledWith(true);
  client.nextMode.mockResolvedValueOnce("paused");
  await act(async () => client.notices.refresh());
  expect(screen.getByText("自动适配已暂停")).toBeTruthy();
  expect(actions().every(button => button.getAttribute("aria-disabled") === "true")).toBe(true);
  client.nextMode.mockReturnValueOnce(new Promise(resolve => { stale = resolve; }));
  await act(async () => finish("settled"));
  expect(client.readTrayPolicy).toHaveBeenCalledTimes(3);
  expect(actions().every(button => button.getAttribute("aria-disabled") === "true")).toBe(true);
  await act(async () => client.notices.refresh());
  await act(async () => stale("paused"));
  expect(screen.getByText("暂停自动适配")).toBeTruthy();
});

it("全停用列表恢复后仍然停用，不用命令回执假定已开启", async () => {
  const client = source("paused");
  render(<TrayStatus client={client}/>);
  const resume = await screen.findByText("恢复自动适配");
  client.nextMode.mockResolvedValueOnce("disabled");
  fireEvent.click(resume);
  expect(await screen.findByText("列表中的应用均已停用")).toBeTruthy();
  expect(client.setTrayPaused).toHaveBeenCalledWith(false);
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  expect(screen.getByText("仅本次开启")).toBeTruthy();
});

it("旧服务缺少命令时只读，不重试，重连后才能再次操作", async () => {
  const client = source("listed");
  client.setTrayPaused.mockRejectedValueOnce(new Error());
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("暂停自动适配"));
  expect(await screen.findByText("无法确认，请检查托盘。")).toBeTruthy();
  await act(async () => client.notices.refresh());
  expect(screen.queryByText("暂停自动适配")).toBeNull();
  fireEvent.click(screen.getByText("重新连接"));
  expect(await screen.findByText("暂停自动适配")).toBeTruthy();
  expect(client.setTrayPaused).toHaveBeenCalledTimes(1);
});

it("断线重连后旧操作回执不能更新当前页面", async () => {
  let finish!: (result: PauseOutcome) => void;
  const client = source("paused");
  client.setTrayPaused.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("恢复自动适配"));
  act(() => client.notices.invalid());
  client.nextMode.mockResolvedValue("manual");
  fireEvent.click(screen.getByText("重新连接"));
  await screen.findByText("自动适配未开启");
  await act(async () => finish("cancelled"));
  expect(client.readTrayPolicy).toHaveBeenCalledTimes(2);
  expect(screen.queryByText("已取消恢复。")).toBeNull();
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  expect(screen.getByText("仅本次开启")).toBeTruthy();
});

it.each(["manual", "disabled"] as const)("读回 %s 仍显示当次冲突，后续变化清除", async (mode) => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  const button = await screen.findByText("暂停自动适配");
  client.setTrayPaused.mockResolvedValueOnce("conflict");
  client.nextMode.mockResolvedValueOnce(mode);
  await act(async () => button.click());
  expect(screen.queryByText("暂停自动适配")).toBeNull();
  expect(screen.getByText("仅本次开启")).toBeTruthy();
  expect(screen.getByText("操作未执行，请核对当前状态。")).toBeTruthy();
  await act(async () => client.notices.refresh());
  expect(screen.queryByText("操作未执行，请核对当前状态。")).toBeNull();
});

it("回包后失效事件抢先读回时保留反馈，断线后清空", async () => {
  const client = source("paused");
  render(<TrayStatus client={client}/>);
  const button = await screen.findByText("恢复自动适配");
  client.setTrayPaused.mockResolvedValueOnce("cancelled");
  let finish!: (mode: TrayMode) => void;
  client.nextMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  await act(async () => button.click());
  await act(async () => client.notices.refresh());
  await act(async () => finish("global"));
  expect(screen.getByText("已取消恢复。")).toBeTruthy();
  act(() => client.notices.invalid());
  expect(screen.queryByText("已取消恢复。")).toBeNull();
});

it("只读时不承诺恢复确认，切换服务后重置只读与反馈", async () => {
  const client = source("paused");
  client.setTrayPaused.mockRejectedValueOnce(new Error());
  const view = render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("恢复自动适配"));
  await screen.findByText("重新连接");
  expect(screen.queryByText(/恢复前会/)).toBeNull();
  const next = source("listed");
  view.rerender(<TrayStatus client={next}/>);
  expect(await screen.findByText("暂停自动适配")).toBeTruthy();
  await screen.findByText("在原生面板查看结果");
  expect(next.watchTrayMode.mock.invocationCallOrder[0]).toBeLessThan(next.readTrayRecent.mock.invocationCallOrder[0]);
  expect(screen.queryByText(/本次状态 · 只读/)).toBeNull();
});

it("重新读取期间不播报按钮且保留焦点，拒绝重复操作", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  const button = await screen.findByText("暂停自动适配");
  button.focus();
  let finish!: (mode: TrayMode) => void;
  client.nextMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  act(() => client.notices.refresh());
  expect(document.activeElement).toBe(button);
  expect(button.closest('[role="status"]')).toBeNull();
  expect(button.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(button);
  expect(client.setTrayPaused).not.toHaveBeenCalled();
  await act(async () => finish("paused"));
  expect(document.activeElement).toBe(screen.getByText("恢复自动适配"));
});

it("全局许可和例外仅发指定字段，回执不互用", async () => {
  const api = new TauriIpcClient();
  for (const group of [scope.global, scope.exceptions]) {
    const run = (request: object) => "enabled" in request
      ? api.setTrayGlobal(Boolean(request.enabled)) : api.openTrayExceptions();
    for (const { request, response } of group.cases) {
      vi.mocked(invoke).mockResolvedValueOnce(response);
      expect(await run(request)).toBe(response.outcome);
      expect(invoke).toHaveBeenLastCalledWith(group.command, { request });
    }
    for (const invalid of group.invalid_responses) {
      vi.mocked(invoke).mockResolvedValueOnce(invalid);
      await expect(run(group.cases[0].request)).rejects.toBeTruthy();
    }
  }
});

it("例外不改变全局，结束全局后仍按真实列表展示", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("本次例外"));
  expect(await screen.findByText("本次运行将跳过这款应用。")).toBeTruthy();
  expect(client.openTrayExceptions).toHaveBeenCalledWith();
  client.nextMode.mockResolvedValueOnce("listed");
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(screen.getByText("结束本次全局"));
  expect(await screen.findByText("仅适配指定应用")).toBeTruthy();
  expect(client.setTrayGlobal).toHaveBeenCalledWith(false);
  expect(screen.queryByText("本次例外")).toBeNull();
});

it("拒绝开启不误报，确认期间不重复提交", async () => {
  const client = source("manual");
  client.setTrayGlobal.mockResolvedValueOnce("cancelled");
  render(<TrayStatus client={client}/>);
  const start = await screen.findByText("仅本次开启");
  fireEvent.click(start);
  fireEvent.click(start);
  expect(await screen.findByText("已取消。")).toBeTruthy();
  expect(client.setTrayGlobal).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).toHaveBeenCalledWith(true);
  expect(screen.getByText("自动适配未开启")).toBeTruthy();
});

it("命令和回读期间禁用其他操作，例外按钮焦点及本轮反馈不因失效通知丢失", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  const exceptions = await screen.findByText("本次例外");
  exceptions.focus();
  const end = screen.getByText("结束本次全局");
  let finish!: (mode: TrayMode) => void;
  client.nextMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  await act(async () => { exceptions.click(); end.click(); });
  expect(document.activeElement).toBe(exceptions);
  expect(screen.queryByText("本次例外")).toBeNull();
  expect(onlyAction()).toBe(exceptions);
  fireEvent.click(exceptions);
  expect(client.openTrayExceptions).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
  await act(async () => client.notices.refresh());
  await act(async () => finish("manual"));
  expect(document.activeElement).toBe(screen.getByText("本次例外"));
  expect(screen.getByText("本次运行将跳过这款应用。")).toBeTruthy();
  client.nextMode.mockResolvedValueOnce("paused");
  await act(async () => client.notices.refresh());
  expect(screen.queryByText("本次例外")).toBeNull();
  expect(screen.getByText("恢复自动适配")).toBeTruthy();
});

it("长期授权按共享样例精确读写，拒绝额外字段和不可能的组合", async () => {
  const api = new TauriIpcClient();
  const { read, memory, exclusions } = memoryFixture;
  for (const { response } of read.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayPolicy()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(read.command, { request: {} });
  }
  for (const response of [...read.invalid_responses, { mode: "paused", memory: "unknown" }]) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayPolicy()).rejects.toBeTruthy();
  }
  for (const group of [memory, exclusions]) {
    const run = (request: object) => "enabled" in request
      ? api.setTrayMemory(Boolean(request.enabled)) : api.openTrayExclusions();
    for (const { request, response } of group.cases) {
      vi.mocked(invoke).mockResolvedValueOnce(response);
      await expect(run(request)).resolves.toBe(response.outcome);
      expect(invoke).toHaveBeenLastCalledWith(group.command, { request });
    }
    for (const invalid of group.invalid_responses) {
      vi.mocked(invoke).mockResolvedValueOnce(invalid);
      await expect(run(group.cases[0].request)).rejects.toBeTruthy();
    }
  }
  vi.mocked(invoke).mockRejectedValueOnce("Command get_smart_tray_policy not found");
  await expect(api.readTrayPolicy()).resolves.toBeNull();
  vi.mocked(invoke).mockRejectedValueOnce("disconnected");
  await expect(api.readTrayPolicy()).rejects.toBeTruthy();
});

it("同为 global 也以最新期限显示，只有明确选择才跨重启，撤权不误报单独规则已停", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  await screen.findByText("全局适配 · 仅本次");
  client.readTrayPolicy.mockResolvedValueOnce({ mode: "global", memory: "active" });
  fireEvent.click(screen.getByRole("button", { name: /自动适配管理/ }));
  fireEvent.click(screen.getByText("重启后继续"));
  await screen.findByText("全局适配 · 重启后继续");
  expect(client.setTrayMemory).toHaveBeenCalledWith(true);
  expect(screen.queryByText("结束本次全局")).toBeNull();
  client.readTrayPolicy.mockResolvedValueOnce({ mode: "listed", memory: "off" });
  fireEvent.click(screen.getByText("撤回全局授权"));
  await screen.findByText("仅适配指定应用");
  expect(client.setTrayMemory).toHaveBeenLastCalledWith(false);
  expect(client.readTrayPolicy).toHaveBeenCalledTimes(3);
  expect(client.readTrayMode).not.toHaveBeenCalled();
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
});

it("长期暂停可撤权，恢复例外不恢复自动适配", async () => {
  const client = source("paused", "paused");
  render(<TrayStatus client={client}/>);
  await screen.findByText("全局适配 · 重启后仍暂停");
  expect(screen.queryByText("本次例外")).toBeNull();
  client.openTrayExclusions.mockResolvedValueOnce("restored");
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(screen.getByText("移除长期例外"));
  await screen.findByText("已移除长期例外，其他限制仍有效。");
  expect(client.openTrayExclusions).toHaveBeenCalledWith();
  client.readTrayPolicy.mockResolvedValueOnce({ mode: "paused", memory: "off" });
  fireEvent.click(screen.getByText("撤回全局授权"));
  await screen.findByText("本次运行");
  expect(screen.getByText("自动适配已暂停")).toBeTruthy();
  expect(screen.queryByText("重启后继续")).toBeNull();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
  expect(client.setTrayMemory).toHaveBeenCalledWith(false);
});

it("失效通知可改变许可期限，撤权写入失败只提示无法确认", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  await screen.findByText("全局适配 · 仅本次");
  expect(screen.getByText(/系统菜单.*新窗口.*退出适窗后仅保留长期例外/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "长期例外" }));
  await screen.findByText("已设为始终跳过，重启后仍有效。");
  expect(client.openTrayExceptions).not.toHaveBeenCalled();
  client.readTrayPolicy.mockResolvedValueOnce({ mode: "global", memory: "active" });
  await act(async () => client.notices.refresh());
  fireEvent.click(screen.getByRole("button", { name: /自动适配管理/ }));
  client.setTrayMemory.mockResolvedValueOnce("unavailable");
  client.readTrayPolicy.mockResolvedValueOnce({ mode: "unavailable", memory: "unknown" });
  fireEvent.click(screen.getByText("撤回全局授权"));
  await screen.findByText("无法确认，请检查托盘。");
  expect(onlyAction().textContent).toBe("重新连接");
  expect(screen.queryByText(/已停止/)).toBeNull();
});

it("旧端只读本次状态，读取失败不回退旧接口", async () => {
  const client = source("global");
  client.readTrayPolicy.mockResolvedValueOnce(null);
  render(<TrayStatus client={client}/>);
  await screen.findByText("本次状态 · 只读");
  expect(onlyAction().textContent).toBe("重新连接");
  expect(screen.queryByText(/仅本次|重启后继续/)).toBeNull();
  client.readTrayPolicy.mockRejectedValueOnce(new Error());
  fireEvent.click(screen.getByText("重新连接"));
  await screen.findByText("未连接");
  expect(client.readTrayMode).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
});

it("无法核实例外时说明如何重试，不暗示已清空或恢复", async () => {
  const client = source("paused", "paused");
  client.openTrayExclusions.mockResolvedValueOnce("empty");
  render(<TrayStatus client={client}/>);
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(await screen.findByText("移除长期例外"));
  await screen.findByText("例外未变。请打开应用并退出最大化后重试。");
  expect(screen.getByText("全局适配 · 重启后仍暂停")).toBeTruthy();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
});

it("切换用途不重开订阅，不推测撤销目标或当前按键", async () => {
  const client = source("listed");
  render(<TrayStatus client={client}/>);
  await screen.findByText("仅适配指定应用");
  await screen.findByText("在原生面板查看结果");
  expect(screen.queryByText("撤销调整")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
  expect(await screen.findByText("撤销本窗")).toBeTruthy();
  expect(screen.queryByText(/Ctrl.*9/)).toBeNull();
  await act(async () => {
    client.nextMode.mockResolvedValueOnce("global");
    client.notices.refresh();
  });
  fireEvent.change(screen.getByLabelText("切换页面"), { target: { value: "home" } });
  expect(screen.getByText("本次例外")).toBeTruthy();
  expect(client.watchTrayMode).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
});

it("切页不重提正在等待原生确认的命令，拒绝后仍以后台为准", async () => {
  const client = source("manual");
  let finish!: (value: PauseOutcome) => void;
  client.setTrayGlobal.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("仅本次开启"));
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(screen.getByText("仅本次开启"));
  expect(client.setTrayGlobal).toHaveBeenCalledTimes(1);
  await act(async () => finish("cancelled"));
  expect(screen.getByText("已取消。")).toBeTruthy();
  expect(screen.getByText("自动适配未开启")).toBeTruthy();
});

it("只接受约定的匿名结论，旧端缺命令才提示查看原生面板", async () => {
  const fixture = (await import("./ipc/fixtures/smart-tray-recent-v1.json")).default;
  const api = new TauriIpcClient();
  for (const { response } of fixture.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayRecent()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(fixture.command, { request: {} });
  }
  for (const value of fixture.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(api.readTrayRecent()).rejects.toBeTruthy();
  }
  vi.mocked(invoke).mockRejectedValueOnce("Command get_smart_tray_recent not found");
  await expect(api.readTrayRecent()).resolves.toBeNull();
});

it("首页等待撤销读回，受理不等于恢复，旧端仍有撤销指引", async () => {
  const client = source("listed");
  client.readTrayRecent.mockResolvedValue({ outcome: "adjusted", recheckOriginal: true });
  render(<TrayStatus client={client}/>);
  const label = "核对并撤销…";
  fireEvent.click(await screen.findByText(label));
  await screen.findByText("已取消撤销。");
  client.openTrayUndo.mockResolvedValueOnce("accepted").mockResolvedValueOnce(null);
  await act(async () => fireEvent.click(screen.getByText(label)));
  expect(screen.queryByText("已恢复原样")).toBeNull();
  expect(screen.queryByText("已取消撤销。")).toBeNull();
  fireEvent.click(await screen.findByText(label));
  await screen.findByText(/右键托盘图标/);
  expect(screen.queryByText(label)).toBeNull();
  client.readTrayRecent.mockResolvedValue({ outcome: "restored", recheckOriginal: false });
  act(() => client.notices.refresh());
  await screen.findByText("已恢复原样");
});

it("撤回提示和切页都丢弃旧结果，独立读取失败不影响暂停", async () => {
  const client = source("global");
  const verified = { outcome: "adjusted", recheckOriginal: true } as const;
  let stale!: (reply: TrayRecent) => void;
  client.readTrayRecent.mockResolvedValueOnce(verified)
    .mockReturnValueOnce(new Promise(resolve => { stale = resolve; }))
    .mockResolvedValueOnce({ ...verified, recheckOriginal: false });
  render(<TrayStatus client={client}/>);
  await screen.findByText("核对并撤销…");
  await act(async () => client.notices.refresh());
  expect(screen.queryByText("核对并撤销…")).toBeNull();
  await act(async () => client.notices.refresh());
  await act(async () => stale(verified));
  expect(screen.getByText("已调整窗口")).toBeTruthy();
  expect(screen.queryByText("核对并撤销…")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
  await act(async () => client.notices.refresh());
  expect(client.readTrayRecent).toHaveBeenCalledTimes(3);
  client.readTrayRecent.mockRejectedValueOnce(new Error());
  fireEvent.click(screen.getByRole("button", { name: "首页" }));
  await screen.findByText("暂时无法读取");
  expect(screen.getByText("暂停自动适配").getAttribute("aria-disabled")).toBe("false");
  expect(client.watchTrayMode).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
});

it("校验编组状态、有效修订号和受理回执，缺命令只回退原生入口", async () => {
  const { read, write } = (await import("./ipc/fixtures/smart-tray-groups-v1.json")).default;
  const api = new TauriIpcClient();
  for (const { response } of read.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayGroups()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(read.command, { request: {} });
  }
  for (const value of read.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(api.readTrayGroups()).rejects.toBeTruthy();
  }
  for (const { request, response } of write.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.setTrayGroups(request)).resolves.toEqual(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(write.command, { request });
  }
  for (const value of write.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(value);
    await expect(api.setTrayGroups(write.cases[0].request)).rejects.toBeTruthy();
  }
  vi.mocked(invoke).mockRejectedValueOnce("Command get_smart_tray_groups not found");
  await expect(api.readTrayGroups()).resolves.toBeNull();
  vi.mocked(invoke).mockRejectedValueOnce("Command set_smart_tray_groups not found");
  await expect(api.setTrayGroups(write.cases[0].request)).resolves.toBeNull();
});

it("编组关闭也能试点示意便签，切换不请求真实窗口或更改编组", async () => {
  const client = source("paused");
  render(<TrayStatus client={client}/>);
  await screen.findByText("自动适配已暂停");
  fireEvent.click(screen.getByRole("button", { name: "窗口编组" }));
  const start = await screen.findByText("开启编组");
  const photo = screen.getByRole("button", { name: /示意 · 相册/ });
  const note = screen.getByRole("button", { name: /示意 · 笔记，第 2 个/ });
  expect(photo.getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(note);
  expect(photo.getAttribute("aria-pressed")).toBe("false");
  expect(note.getAttribute("aria-pressed")).toBe("true");
  expect(start.getAttribute("aria-disabled")).toBe("false");
  expect(client.readTrayGroups).toHaveBeenCalledTimes(1);
  expect(client.setTrayGroups).not.toHaveBeenCalled();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
});

it("编组只在可见时读取，受理不等于开启，旧回包不能重新启用关闭按钮", async () => {
  const client = source("paused");
  render(<TrayStatus client={client}/>);
  await screen.findByText("自动适配已暂停");
  expect(client.readTrayGroups).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "窗口编组" }));
  const start = await screen.findByText("开启编组");
  client.readTrayGroups.mockResolvedValueOnce({ state: "starting", revision: 2 });
  fireEvent.click(start);
  fireEvent.click(start);
  await screen.findByText("正在开启…");
  expect(client.setTrayGroups).toHaveBeenCalledTimes(1);
  expect(client.setTrayGroups).toHaveBeenCalledWith({ enabled: true, revision: 1 });
  expect(screen.queryByText(/Ctrl \+ Alt \+ G/)).toBeNull();
  let stale!: (value: TrayGroups) => void;
  client.readTrayGroups.mockReturnValueOnce(new Promise(resolve => { stale = resolve; }))
    .mockResolvedValueOnce({ state: "on", revision: 7 })
    .mockResolvedValueOnce({ state: "stopping", revision: 8 })
    .mockResolvedValueOnce({ state: "conflict", revision: 11 });
  await act(async () => client.notices.refresh());
  await act(async () => client.notices.refresh());
  expect(screen.getByText(/关闭会结束本次所有编组/)).toBeTruthy();
  expect(screen.getByText(/Ctrl \+ Alt \+ G/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "关闭编组" }));
  await screen.findByText("正在关闭…");
  expect(client.setTrayGroups).toHaveBeenLastCalledWith({ enabled: false, revision: 7 });
  await act(async () => stale({ state: "on", revision: 3 }));
  expect(screen.queryByText("关闭编组")).toBeNull();
  await act(async () => client.notices.refresh());
  expect(screen.getByText("重新开启")).toBeTruthy();
  client.setTrayGroups.mockResolvedValueOnce(null);
  fireEvent.click(screen.getByText("重新开启"));
  await screen.findByText("在原生面板管理编组");
  expect(screen.queryByText("重新开启")).toBeNull();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
  expect(client.watchTrayMode).toHaveBeenCalledTimes(1);
});

it("例外摘要只接受成对的匿名状态，旧端明确缺命令时保留原菜单", async () => {
  const data = (await import("./ipc/fixtures/smart-tray-exception-actions-v1.json")).default;
  const api = new TauriIpcClient();
  for (const { response } of data.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(api.readTrayExceptionActions()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(data.command, { request: {} });
  }
  for (const invalid of data.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(invalid);
    await expect(api.readTrayExceptionActions()).rejects.toBeTruthy();
  }
  vi.mocked(invoke).mockRejectedValueOnce(`Command ${data.command} not found`);
  await expect(api.readTrayExceptionActions()).resolves.toBeNull();
});

it("只在主动进入或核对时读，失效和切页后的迟到摘要不复活，暂停不受影响", async () => {
  const client = source("global");
  const add = { temporary: "add", persistent: "unavailable" } as const;
  let stale!: (value: typeof add) => void;
  const read = client.readTrayExceptionActions.mockResolvedValueOnce(add)
    .mockReturnValueOnce(new Promise(resolve => { stale = resolve; }));
  render(<TrayStatus client={client}/>);
  await screen.findByText("本次例外");
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  await screen.findByText("本次可添加例外。");
  fireEvent.click(screen.getByText("什么时候会调整窗口"));
  expect(screen.getByText(/无法确认侧栏/).closest("details")?.open).toBe(true);
  expect(screen.getByText("暂时无法核对长期例外。")).toBeTruthy();
  await act(async () => client.notices.refresh());
  expect(read).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByText("核对可用操作"));
  await act(async () => client.notices.refresh());
  await act(async () => stale(add));
  expect(screen.getByText("本次例外请重新核对。")).toBeTruthy();
  expect(read).toHaveBeenCalledTimes(2);
  read.mockReturnValueOnce(new Promise(resolve => { stale = resolve; }));
  fireEvent.click(screen.getByText("核对可用操作"));
  fireEvent.click(screen.getByRole("button", { name: "首页" }));
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  await act(async () => stale(add));
  expect(screen.getAllByText("旧版本请在菜单中核对。")).toHaveLength(2);
  fireEvent.click(screen.getByText("长期例外"));
  await screen.findByText("已设为始终跳过，重启后仍有效。");
  expect(client.openTrayExclusions).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(4);
});
