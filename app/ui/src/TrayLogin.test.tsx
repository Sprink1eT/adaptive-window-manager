import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type LoginTarget, type TrayLogin } from "./ipc/real";
import fixture from "./ipc/fixtures/smart-tray-login-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.resetAllMocks(); });

const { read, write } = fixture;
const on = { state: "on", revision: 2 } as const;
const off = { state: "off", revision: 1 } as const;
const open = "开启登录启动…";
const close = "关闭登录启动…";
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));

it("遵守共享登录样例，写请求只接受目标和一次性修订号", async () => {
  const client = new TauriIpcClient();
  for (const { request, response } of read.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.readTrayLogin()).resolves.toEqual(response);
    expect(invoke).toHaveBeenLastCalledWith(read.command, { request });
  }
  for (const response of [...read.invalid_responses, null, { ...off, revision: 1.5 }, { ...off, state: "ready" }]) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.readTrayLogin()).rejects.toBeTruthy();
  }
  for (const { request, response } of write.cases) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.setTrayLogin(request)).resolves.toBe(response.outcome);
    expect(invoke).toHaveBeenLastCalledWith(write.command, { request });
  }
  for (const response of write.invalid_responses) {
    vi.mocked(invoke).mockResolvedValueOnce(response);
    await expect(client.setTrayLogin(write.cases[0].request)).rejects.toBeTruthy();
  }
  vi.clearAllMocks();
  for (const request of write.invalid_requests) {
    await expect(client.setTrayLogin(request as LoginTarget)).rejects.toBeTruthy();
  }
  expect(invoke).not.toHaveBeenCalled();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}

function setup(ready = Promise.resolve()) {
  const client = new TauriIpcClient();
  let invalidate!: () => void;
  let disconnect!: () => void;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async (notify, invalid) => {
    invalidate = notify;
    disconnect = invalid;
    await ready;
    return () => undefined;
  });
  vi.spyOn(client, "readTrayPolicy").mockResolvedValue({ mode: "global", memory: "off" });
  vi.spyOn(client, "readTrayRecent").mockResolvedValue(null);
  const pause = vi.spyOn(client, "setTrayPaused").mockResolvedValue("settled");
  const get = vi.spyOn(client, "readTrayLogin");
  const set = vi.spyOn(client, "setTrayLogin");
  render(<TrayStatus client={client}/>);
  return { get, set, pause, refresh: () => act(async () => invalidate()), disconnect: () => act(() => disconnect()) };
}

it("等待订阅与当前页，失效后清空，丢弃离页、过期和断连的回复", async () => {
  const ready = deferred<void>();
  const first = deferred<TrayLogin>();
  const late = deferred<TrayLogin>();
  const { get, set, refresh, disconnect } = setup(ready.promise);
  get.mockReturnValueOnce(first.promise).mockReturnValueOnce(late.promise).mockResolvedValue(on);
  click("设置");
  expect(get).not.toHaveBeenCalled();
  await act(async () => ready.resolve());
  expect(get).toHaveBeenCalledTimes(1);
  click("首页");
  await refresh();
  expect(get).toHaveBeenCalledTimes(1);
  click("设置");
  await refresh();
  expect(button(close)).toBeTruthy();
  await act(async () => { late.resolve(off); first.resolve(off); });
  expect(button(close)).toBeTruthy();
  const pending = deferred<TrayLogin>();
  get.mockReturnValueOnce(pending.promise);
  await refresh();
  expect(screen.queryByText(close)).toBeNull();
  disconnect();
  await act(async () => pending.resolve(off));
  expect(button("不可更改").getAttribute("aria-disabled")).toBe("true");
  expect(set).not.toHaveBeenCalled();
});

it("重显只读一次，写入中失效也不得提前解锁或按 settled 翻转", async () => {
  const { get, set, refresh, pause } = setup();
  get.mockResolvedValue(off);
  const ack = deferred<"settled">();
  set.mockReturnValueOnce(ack.promise).mockResolvedValue("cancelled");
  click("设置");
  await screen.findByText(open);
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  fireEvent(document, new Event("visibilitychange"));
  expect(screen.queryByText(open)).toBeNull();
  hidden.mockReturnValue(false);
  fireEvent(document, new Event("visibilitychange"));
  await screen.findByText(open);
  expect(get).toHaveBeenCalledTimes(2);
  const trigger = button(open);
  fireEvent.click(trigger);
  await refresh();
  fireEvent.click(trigger);
  expect(set).toHaveBeenCalledExactlyOnceWith({ enabled: true, revision: 1 });
  expect(get).toHaveBeenCalledTimes(2);
  click("首页");
  click("暂停自动适配");
  expect(pause).not.toHaveBeenCalled();
  click("设置");
  const latest = deferred<TrayLogin>();
  get.mockReturnValueOnce(latest.promise);
  await act(async () => ack.resolve("settled"));
  expect(get).toHaveBeenCalledTimes(3);
  expect(screen.queryByText(close)).toBeNull();
  click("读取中…");
  expect(set).toHaveBeenCalledTimes(1);
  await act(async () => latest.resolve({ ...off, revision: 8 }));
  click(open);
  expect(set).toHaveBeenLastCalledWith({ enabled: true, revision: 8 });
  await screen.findByText("已取消。");
  expect(screen.getByText(/未设置。/)).toBeTruthy();
});

it.each(write.cases.filter(item => item.readback))("原生确认 $interaction 后仅按回读显示", async item => {
  const { get, set } = setup();
  vi.mocked(invoke).mockResolvedValueOnce({ state: item.before, revision: item.request.revision })
    .mockResolvedValueOnce(item.response).mockResolvedValueOnce(item.readback);
  click("设置");
  fireEvent.click(await screen.findByText(item.request.enabled ? open : close));
  const state = item.readback!.state;
  await screen.findByText(state === "on" ? close : state === "off" ? open : "不可更改");
  if (state === "blocked") expect(screen.getByText(/系统已禁用/)).toBeTruthy();
  if (state === "other") expect(screen.getByText(/已有旧版/)).toBeTruthy();
  expect(set).toHaveBeenCalledExactlyOnceWith(item.request);
  expect(get).toHaveBeenCalledTimes(2);
});

it.each([false, true])("读或写缺命令时只禁用登录，写入=%s", async writing => {
  const { get, set, pause } = setup();
  if (writing) vi.mocked(invoke).mockResolvedValueOnce(off);
  vi.mocked(invoke).mockRejectedValueOnce(`Command ${writing ? write.command : read.command} not found`)
    .mockResolvedValue(on);
  click("设置");
  if (writing) fireEvent.click(await screen.findByText(open));
  fireEvent.click(await screen.findByText("不可更改"));
  expect(set).toHaveBeenCalledTimes(writing ? 1 : 0);
  expect(get).toHaveBeenCalledTimes(writing ? 2 : 1);
  expect(screen.getByLabelText("管理页外观")).toBeTruthy();
  click("首页");
  await act(async () => { click("暂停自动适配"); });
  expect(pause).toHaveBeenCalledOnce();
});

it("无效读回不显示为未设置，异常写回后重进设置仍只读", async () => {
  const { set, refresh } = setup();
  vi.mocked(invoke).mockResolvedValueOnce({ ...off, revision: null }).mockResolvedValueOnce(on)
    .mockResolvedValueOnce({ outcome: "settled", state: "off" }).mockResolvedValue(off);
  click("设置");
  await screen.findByText(/暂时无法读取登录/);
  click("不可更改");
  expect(set).not.toHaveBeenCalled();
  await refresh();
  click(close);
  await screen.findByText(/当前只读/);
  click("首页");
  click("设置");
  await screen.findByText("不可更改");
  expect(set).toHaveBeenCalledOnce();
});
