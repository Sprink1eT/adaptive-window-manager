import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { TauriIpcClient, type PauseOutcome, type TrayMode } from "./ipc/real";
import { TrayStatus } from "./TrayStatus";
import scope from "./ipc/fixtures/smart-tray-scope-v1.json";
import fixture from "./ipc/fixtures/smart-tray-pause-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

function onlyAction() {
  const controls = document.querySelectorAll("[data-tray-control]");
  expect(controls).toHaveLength(1);
  return controls[0];
}

function source(mode: TrayMode) {
  const notices = { refresh: () => {}, invalid: () => {} };
  return {
    notices,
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
  client.readTrayMode.mockResolvedValueOnce("paused");
  await act(async () => client.notices.refresh());
  expect(screen.getByText("自动适配已暂停")).toBeTruthy();
  expect(onlyAction().getAttribute("aria-disabled")).toBe("true");
  client.readTrayMode.mockReturnValueOnce(new Promise(resolve => { stale = resolve; }));
  await act(async () => finish("settled"));
  expect(client.readTrayMode).toHaveBeenCalledTimes(3);
  expect(onlyAction().getAttribute("aria-disabled")).toBe("true");
  await act(async () => client.notices.refresh());
  await act(async () => stale("paused"));
  expect(screen.getByText("暂停自动适配")).toBeTruthy();
});

it("全停用列表恢复后仍然停用，不用命令回执假定已开启", async () => {
  const client = source("paused");
  render(<TrayStatus client={client}/>);
  const resume = await screen.findByText("恢复自动适配");
  client.readTrayMode.mockResolvedValueOnce("disabled");
  fireEvent.click(resume);
  expect(await screen.findByText("列表中的应用均已停用")).toBeTruthy();
  expect(client.setTrayPaused).toHaveBeenCalledWith(false);
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  expect(screen.getByText("开启全局适配")).toBeTruthy();
});

it("旧服务缺少命令时只读，不重试，重连后才能再次操作", async () => {
  const client = source("listed");
  client.setTrayPaused.mockRejectedValueOnce(new Error());
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("暂停自动适配"));
  expect(await screen.findByText("暂时只能查看，请从托盘操作。")).toBeTruthy();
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
  client.readTrayMode.mockResolvedValue("manual");
  fireEvent.click(screen.getByText("重新连接"));
  await screen.findByText("自动适配未开启");
  await act(async () => finish("cancelled"));
  expect(client.readTrayMode).toHaveBeenCalledTimes(2);
  expect(screen.queryByText("已取消恢复。")).toBeNull();
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  expect(screen.getByText("开启全局适配")).toBeTruthy();
});

it.each(["manual", "disabled"] as const)("读回 %s 仍显示当次冲突，后续变化清除", async (mode) => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  const button = await screen.findByText("暂停自动适配");
  client.setTrayPaused.mockResolvedValueOnce("conflict");
  client.readTrayMode.mockResolvedValueOnce(mode);
  await act(async () => button.click());
  expect(screen.queryByText("暂停自动适配")).toBeNull();
  expect(screen.getByText("开启全局适配")).toBeTruthy();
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
  client.readTrayMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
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
  view.rerender(<TrayStatus client={source("listed")}/>);
  expect(await screen.findByText("暂停自动适配")).toBeTruthy();
  expect(screen.queryByText(/暂时只能查看/)).toBeNull();
});

it("重新读取期间不播报按钮且保留焦点，拒绝重复操作", async () => {
  const client = source("global");
  render(<TrayStatus client={client}/>);
  const button = await screen.findByText("暂停自动适配");
  button.focus();
  let finish!: (mode: TrayMode) => void;
  client.readTrayMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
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
  fireEvent.click(await screen.findByText("应用例外"));
  expect(await screen.findByText("本次运行将跳过这款应用。")).toBeTruthy();
  expect(client.openTrayExceptions).toHaveBeenCalledWith();
  client.readTrayMode.mockResolvedValueOnce("listed");
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(screen.getByText("结束全局适配"));
  expect(await screen.findByText("仅适配指定应用")).toBeTruthy();
  expect(client.setTrayGlobal).toHaveBeenCalledWith(false);
  expect(screen.queryByText("应用例外")).toBeNull();
});

it("拒绝开启不误报，确认期间不重复提交", async () => {
  const client = source("manual");
  client.setTrayGlobal.mockResolvedValueOnce("cancelled");
  render(<TrayStatus client={client}/>);
  const start = await screen.findByText("开启全局适配");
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
  const exceptions = await screen.findByText("应用例外");
  exceptions.focus();
  const end = screen.getByText("结束全局适配");
  let finish!: (mode: TrayMode) => void;
  client.readTrayMode.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  await act(async () => { exceptions.click(); end.click(); });
  expect(document.activeElement).toBe(exceptions);
  expect(screen.queryByText("应用例外")).toBeNull();
  expect(onlyAction()).toBe(exceptions);
  fireEvent.click(exceptions);
  expect(client.openTrayExceptions).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
  await act(async () => client.notices.refresh());
  await act(async () => finish("manual"));
  expect(document.activeElement).toBe(screen.getByText("应用例外"));
  expect(screen.getByText("本次运行将跳过这款应用。")).toBeTruthy();
  client.readTrayMode.mockResolvedValueOnce("paused");
  await act(async () => client.notices.refresh());
  expect(screen.queryByText("应用例外")).toBeNull();
  expect(onlyAction().textContent).toBe("恢复自动适配");
});

it("切换用途不重开订阅，不推测撤销目标或当前按键", async () => {
  const client = source("listed");
  render(<TrayStatus client={client}/>);
  await screen.findByText("仅适配指定应用");
  expect(screen.getByText("在原生面板查看结果")).toBeTruthy();
  expect(screen.queryByText("撤销调整")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
  expect(screen.getByText("撤销本窗")).toBeTruthy();
  expect(screen.queryByText(/Ctrl.*9/)).toBeNull();
  await act(async () => {
    client.readTrayMode.mockResolvedValueOnce("global");
    client.notices.refresh();
  });
  fireEvent.change(screen.getByLabelText("切换页面"), { target: { value: "home" } });
  expect(screen.getByText("应用例外")).toBeTruthy();
  expect(client.watchTrayMode).toHaveBeenCalledTimes(1);
  expect(client.setTrayGlobal).not.toHaveBeenCalled();
  expect(client.setTrayPaused).not.toHaveBeenCalled();
});

it("切页不重提正在等待原生确认的命令，拒绝后仍以后台为准", async () => {
  const client = source("manual");
  let finish!: (value: PauseOutcome) => void;
  client.setTrayGlobal.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<TrayStatus client={client}/>);
  fireEvent.click(await screen.findByText("开启全局适配"));
  fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
  fireEvent.click(screen.getByText("开启全局适配"));
  expect(client.setTrayGlobal).toHaveBeenCalledTimes(1);
  await act(async () => finish("cancelled"));
  expect(screen.getByText("已取消。")).toBeTruthy();
  expect(screen.getByText("自动适配未开启")).toBeTruthy();
});
