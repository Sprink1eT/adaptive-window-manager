import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type HotkeyOutcome, type TrayKeys, type TrayPolicy, type TrayRecent } from "./ipc/real";
import { read } from "./ipc/fixtures/smart-tray-hotkeys-v1.json";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

const numbers = read.cases[0].response.active as [string, string, string];
const letters = read.cases[1].response.active as [string, string, string];
const manual: TrayPolicy = { mode: "manual", memory: "off" };
const adjusted = { outcome: "adjusted", recheckOriginal: true } as const;

function setup(active: TrayKeys | null = numbers, policy: TrayPolicy = { mode: "paused", memory: "off" },
  initial: TrayRecent | null = null) {
  const client = new TauriIpcClient();
  let refresh!: () => void;
  let disconnect!: () => void;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async (callback, invalid) => {
    refresh = callback;
    disconnect = invalid;
    return () => undefined;
  });
  vi.spyOn(client, "readTrayPolicy").mockResolvedValue(policy);
  const resume = vi.spyOn(client, "setTrayPaused").mockResolvedValue("settled");
  const recent = vi.spyOn(client, "readTrayRecent").mockResolvedValue(initial);
  const get = vi.spyOn(client, "readTrayHotkeys").mockResolvedValue({ active, revision: 1, problem: active ? null : "invalid" });
  const save = vi.spyOn(client, "setTrayHotkeys").mockResolvedValue("rejected");
  render(<TrayStatus client={client}/>);
  return { client, get, save, resume, recent, invalidate: () => act(async () => refresh()), disconnect: () => act(() => disconnect()) };
}

const fmt = (value: string) => value.split("+").join(" + ");
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const trial = () => screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" });

it("单独适配显示当前添加键，失效、旧回复和断连均不保留旧组合", async () => {
  const { client, get, invalidate, disconnect, save, resume } = setup(letters, { mode: "global", memory: "active" });
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  await screen.findByText("已开启，等待新窗口");
  expect(get).not.toHaveBeenCalled();
  click("自动适配");
  expect(get).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("添加或管理应用"));
  await screen.findByText(fmt(letters[1]));
  expect(screen.getByText(/全局适配无需逐个添加/)).toBeTruthy();
  expect(screen.getByText(/确认后.*替换.*规则/)).toBeTruthy();
  let late!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    late = () => resolve({ active: letters, revision: 1, problem: null });
  }));
  await invalidate();
  expect(screen.queryByText(fmt(letters[1]))).toBeNull();
  get.mockResolvedValueOnce(null);
  await invalidate();
  await act(async () => late());
  expect(screen.queryByText(fmt(letters[1]))).toBeNull();
  expect(screen.getByText(/进入「应用管理」/)).toBeTruthy();
  await invalidate();
  await screen.findByText(fmt(letters[1]));
  disconnect();
  expect(screen.queryByText(fmt(letters[1]))).toBeNull();
  expect(save).not.toHaveBeenCalled();
  expect(resume).not.toHaveBeenCalled();
  expect(invoke).not.toHaveBeenCalled();
});

it("指定应用缺键可进设置且保留暂停入口", async () => {
  const { client, resume, get } = setup(null, { mode: "listed", memory: "off" });
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  await screen.findByText("仅适配指定应用");
  click("自动适配");
  await screen.findByText("设置快捷键");
  expect(screen.getByText("暂停自动适配")).toBeTruthy();
  click("设置快捷键");
  await screen.findByText("尚无生效的快捷键。");
  expect(resume).not.toHaveBeenCalled();
  expect(get).toHaveBeenCalledTimes(2);
});

it("暂停时只提示当前添加键和生效条件，不触发恢复或重复查询", async () => {
  const { get, client, resume } = setup();
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  await screen.findByText("自动适配已暂停");
  click("自动适配");
  await screen.findByText(fmt(numbers[1]));
  expect(screen.getByText(/恢复自动适配后才生效/)).toBeTruthy();
  expect(get).toHaveBeenCalledTimes(1);
  expect(resume).not.toHaveBeenCalled();
});

it("手动首页只显示已生效的试调与撤销键，换页时不带回草稿，保存后重新核对", async () => {
  const { get, save } = setup(numbers, manual);
  await screen.findByText("先切回目标窗口，再按对应快捷键。");
  expect(screen.getByText("试调当前窗").nextElementSibling?.textContent).toBe(fmt(numbers[0]));
  expect(screen.getByText("撤销本窗").nextElementSibling?.textContent).toBe(fmt(numbers[2]));
  expect(screen.queryByText(fmt(numbers[1]))).toBeNull();
  expect(get).toHaveBeenCalledTimes(1);
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  fireEvent.change(trial(), { target: { value: "Alt+Shift+," } });
  click("首页");
  await screen.findByText(fmt(numbers[0]));
  expect(screen.queryByText("Alt + Shift + ,")).toBeNull();
  expect(save).not.toHaveBeenCalled();
  click("快捷键");
  await screen.findByText("更改尚未保存。");
  save.mockResolvedValueOnce("settled");
  get.mockResolvedValue({ active: ["Alt+Shift+,", numbers[1], numbers[2]], revision: 2, problem: null });
  click("保存并启用");
  await screen.findByText("已保存并启用。");
  click("首页");
  await screen.findByText("Alt + Shift + ,");
  expect(screen.queryByText(fmt(numbers[0]))).toBeNull();
  expect(screen.getByText(fmt(numbers[2]))).toBeTruthy();
  expect(invoke).not.toHaveBeenCalled();
});

it("手动首页失效即撤下组合，迟到或失败不能恢复，缺键可修复，断连后不沿用", async () => {
  const { get, invalidate, disconnect } = setup(numbers, manual);
  await screen.findByText(fmt(numbers[0]));
  let finish!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ active: numbers, revision: 1, problem: null });
  }));
  await invalidate();
  expect(screen.queryByText(fmt(numbers[0]))).toBeNull();
  get.mockRejectedValueOnce(new Error());
  await invalidate();
  await act(async () => finish());
  expect(screen.queryByText("试调当前窗")).toBeNull();
  expect(screen.queryByText("设置快捷键")).toBeNull();
  get.mockResolvedValueOnce({ active: null, revision: 2, problem: "invalid" });
  await invalidate();
  expect(screen.getByText("设置快捷键")).toBeTruthy();
  expect(screen.queryByText("撤销本窗")).toBeNull();
  get.mockResolvedValueOnce({ active: letters, revision: 3, problem: null });
  await invalidate();
  expect(screen.getByText(fmt(letters[2]))).toBeTruthy();
  disconnect();
  expect(screen.queryByText(fmt(letters[2]))).toBeNull();
});

it("暂停中也可填预设和取消，冲突后保留输入，通知先到不会解锁在途写入", async () => {
  const { get, save, invalidate } = setup();
  await screen.findByText("自动适配已暂停");
  await waitFor(() => expect(get).toHaveBeenCalledTimes(1));
  expect(screen.queryByText(fmt(numbers[0]))).toBeNull();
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
  expect(screen.queryByText("还原")).toBeNull();
  get.mockResolvedValue({ active: letters, revision: 2, problem: null });
  await invalidate();
  click("保存并启用");
  expect(save).toHaveBeenCalledTimes(2);
  await act(async () => finish("settled"));
  await screen.findByText("已保存并启用。");
  expect(trial().value).toBe(letters[0]);
});

it("只还原指定行，保留其他输入，重算重复组合并将焦点交还输入框", async () => {
  const { get, save } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  const fields = screen.getAllByRole<HTMLInputElement>("textbox");
  const values = () => fields.map(field => field.value);
  const reads = get.mock.calls.length;
  expect(screen.queryByText("还原")).toBeNull();
  click("字母区");
  click("还原「添加应用」的快捷键草稿");
  expect(values()).toEqual([letters[0], numbers[1], letters[2]]);
  expect(document.activeElement).toBe(fields[1]);
  fireEvent.change(fields[2], { target: { value: letters[0] } });
  expect(screen.getByText(/组合重复/)).toBeTruthy();
  click("还原「撤销本窗」的快捷键草稿");
  expect(screen.queryByText(/组合重复/)).toBeNull();
  expect(values()).toEqual([letters[0], numbers[1], numbers[2]]);
  click("还原「试调当前窗」的快捷键草稿");
  expect(values()).toEqual(numbers);
  expect(document.activeElement).toBe(fields[0]);
  expect(screen.queryByText("还原")).toBeNull();
  expect(screen.getByText("当前组合已生效。")).toBeTruthy();
  click("保存并启用");
  expect(get).toHaveBeenCalledTimes(reads);
  expect(save).not.toHaveBeenCalled();
});

it("失效时撤下还原操作，重新核对后只用最新生效值", async () => {
  const { get, invalidate, disconnect, save } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  fireEvent.change(trial(), { target: { value: "Ctrl+Alt+Z" } });
  expect(screen.getByText("还原")).toBeTruthy();
  let finish!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ active: letters, revision: 2, problem: null });
  }));
  await invalidate();
  expect(screen.queryByText("还原")).toBeNull();
  await act(async () => finish());
  expect(screen.queryByText("还原")).toBeNull();
  click("核对草稿");
  click("还原「试调当前窗」的快捷键草稿");
  expect(trial().value).toBe(letters[0]);
  disconnect();
  expect(screen.queryByText("还原")).toBeNull();
  expect(save).not.toHaveBeenCalled();
});

it("启动时无生效组合，从首页换键后仍须手动恢复长期适配", async () => {
  const { get, save, resume } = setup(null, { mode: "paused", memory: "paused" });
  await screen.findByText("快捷键未启用，可能被占用或配置无效。");
  expect(screen.queryByText("恢复自动适配")).toBeNull();
  click("自动适配");
  expect(screen.getByText("撤回全局授权")).toBeTruthy();
  click("首页");
  click("设置快捷键");
  await screen.findByText("尚无生效的快捷键。");
  click("字母区");
  fireEvent.change(screen.getByRole("combobox", { name: "试调快捷键" }), { target: { value: "on" } });
  expect(screen.queryByText("还原")).toBeNull();
  expect(save).not.toHaveBeenCalled();
  save.mockResolvedValueOnce("settled");
  get.mockResolvedValue({ active: letters, revision: 2, problem: null });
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
    finish = () => resolve({ active: null, revision: 1, problem: "invalid" });
  }));
  await invalidate();
  expect(screen.queryByText("设置快捷键")).toBeNull();
  get.mockResolvedValueOnce({ active: null, revision: null, problem: "unavailable" });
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
  get.mockResolvedValue({ active: letters, revision: 2, problem: null });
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

it.each(["manual", "global"] as const)("%s 保存时切页并隐藏，读回规范名称也不掩盖释放未完成的警告", async mode => {
  const { get, save } = setup(numbers, { mode, memory: "off" }, adjusted);
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  fireEvent.change(trial(), { target: { value: "alt+Ctrl+Z" } });
  let finish!: (value: HotkeyOutcome) => void;
  save.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click("保存并启用");
  click("首页");
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  fireEvent(document, new Event("visibilitychange"));
  get.mockResolvedValue({ active: ["Ctrl+Alt+Z", numbers[1], numbers[2]], revision: 2, problem: null });
  await act(async () => finish("restart_required"));
  hidden.mockReturnValue(false);
  await act(async () => { fireEvent(document, new Event("visibilitychange")); });
  await screen.findByText("已调整窗口");
  expect(screen.queryByText("试调当前窗")).toBeNull();
  expect(screen.queryByText(fmt(numbers[2]))).toBeNull();
  click("快捷键");
  await screen.findByText("当前 Ctrl + Alt + Z");
  expect(screen.queryByText("还原")).toBeNull();
  expect(screen.getByText("快捷键未完全释放，请重启适窗。")).toBeTruthy();
  expect(trial().value).toBe("alt+Ctrl+Z");
});

it("已调整但缺核对入口时仅说明本页限制，不读取撤销键", async () => {
  const { get } = setup(numbers, { mode: "global", memory: "active" }, { ...adjusted, recheckOriginal: false });
  await screen.findByText("已调整窗口");
  expect(screen.getByText("暂时无法从本页撤销。")).toBeTruthy();
  expect(screen.queryByText("确认并撤销…")).toBeNull();
  expect(get).not.toHaveBeenCalled();
});

it("核对入口失效时只接住该按钮上的焦点", async () => {
  const { recent, invalidate } = setup(numbers, { mode: "global", memory: "active" }, adjusted);
  (await screen.findByText("确认并撤销…")).focus();
  recent.mockResolvedValueOnce({ ...adjusted, recheckOriginal: false });
  await invalidate();
  expect(document.activeElement).toBe(screen.getByRole("main"));
  await invalidate();
  await screen.findByText("确认并撤销…");
  const other = screen.getByRole("button", { name: "快捷键" });
  other.focus();
  recent.mockResolvedValueOnce({ ...adjusted, recheckOriginal: false });
  await invalidate();
  expect(document.activeElement).toBe(other);
});

it("只读状态保留新读回的未调原因，不引导试调或撤销", async () => {
  const { resume, recent, invalidate, get } = setup(numbers, { mode: "global", memory: "off" },
    { outcome: "unchanged", recheckOriginal: false, reason: "below_minimum" });
  resume.mockRejectedValueOnce(new Error());
  await screen.findByText("如何试调");
  click("暂停自动适配");
  await screen.findByText("重新连接");
  await screen.findByText("未调整窗口");
  expect(screen.getByText("建议尺寸低于应用允许的最小尺寸。")).toBeTruthy();
  expect(screen.queryByText("如何试调")).toBeNull();
  recent.mockResolvedValueOnce(adjusted);
  await invalidate();
  expect(screen.getByText("暂时无法从本页撤销。")).toBeTruthy();
  expect(get).not.toHaveBeenCalled();
});

it("可核对原窗时只读一次生效的撤销键，草稿不替代它，撤销或不需调整后不再查询", async () => {
  const custom = read.cases[2].response.active as [string, string, string];
  const { get, save, recent, invalidate } = setup(custom, { mode: "global", memory: "active" }, adjusted);
  const key = await screen.findByText(fmt(custom[2]));
  expect(screen.getByText("请在系统菜单中确认应用。")).toBeTruthy();
  expect(key.tagName).toBe("KBD");
  expect(key.closest("details")).toBeNull();
  expect(screen.getByText(/也可先切回原窗口/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "确认并撤销…" })).toBeTruthy();
  expect(screen.queryByText(fmt(custom[0]))).toBeNull();
  expect(get).toHaveBeenCalledTimes(1);
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  click("字母区");
  click("首页");
  await screen.findByText(fmt(custom[2]));
  expect(screen.queryByText(fmt(letters[2]))).toBeNull();
  expect(save).not.toHaveBeenCalled();
  for (const outcome of ["restored", "unchanged", "adjusted"] as const) {
    recent.mockResolvedValueOnce({ outcome, recheckOriginal: false });
    await invalidate();
    expect(screen.queryByText(fmt(custom[2]))).toBeNull();
    expect(screen.queryByText("确认并撤销…")).toBeNull();
  }
  expect(get).toHaveBeenCalledTimes(3);
});

it("切页后丢弃迟到的撤销键，冲突或读取失败不猜组合，断连时撤下", async () => {
  const { get, invalidate, disconnect } = setup(numbers, { mode: "listed", memory: "off" }, adjusted);
  await screen.findByText(fmt(numbers[2]));
  let finish!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ active: numbers, revision: 1, problem: null });
  }));
  await invalidate();
  expect(screen.queryByText(fmt(numbers[2]))).toBeNull();
  click("设置");
  get.mockResolvedValueOnce({ active: null, revision: 2, problem: "invalid" });
  click("首页");
  await screen.findByText(/「撤销本窗」未启用/);
  await act(async () => finish());
  expect(screen.queryByText(fmt(numbers[2]))).toBeNull();
  get.mockRejectedValueOnce(new Error());
  await invalidate();
  expect(screen.queryByText(/「撤销本窗」未启用/)).toBeNull();
  expect(screen.queryByText(fmt(numbers[2]))).toBeNull();
  expect(screen.getByText("确认并撤销…")).toBeTruthy();
  await invalidate();
  expect(screen.getByText(fmt(numbers[2]))).toBeTruthy();
  disconnect();
  expect(screen.queryByText(fmt(numbers[2]))).toBeNull();
});

it("草稿中两项或三项等价时指出重复操作，更正后才提交，保留原组合", async () => {
  const { get, save, invalidate } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  const fields = screen.getAllByRole<HTMLInputElement>("textbox");
  fireEvent.change(fields[1], { target: { value: " alt + Control + 7 " } });
  expect(screen.getByText(/试调当前窗、添加应用的组合重复/)).toBeTruthy();
  expect(screen.getByText("当前 " + fmt(numbers[1]))).toBeTruthy();
  expect(fields.map(f => f.getAttribute("aria-invalid"))).toEqual(["true", "true", null]);
  expect(screen.getByRole("textbox", { name: "添加应用", description: /组合重复/ })).toBe(fields[1]);
  click("保存并启用");
  fireEvent.change(fields[2], { target: { value: numbers[0] } });
  expect(screen.getByText(/试调当前窗、添加应用、撤销本窗的组合重复/)).toBeTruthy();
  click("保存并启用");
  get.mockResolvedValue({ active: numbers, revision: 2, problem: null });
  await invalidate();
  await screen.findByText(/当前组合已变。.*组合重复/);
  click("核对草稿");
  click("保存并启用");
  expect(save).not.toHaveBeenCalled();
  click("取消更改");
  expect(fields.map(f => f.value)).toEqual(numbers);
  click("字母区");
  fireEvent.change(fields[2], { target: { value: "Shift+alt+CTRL+j" } });
  click("首页");
  click("快捷键");
  await screen.findByText(/试调当前窗、撤销本窗的组合重复/);
  click("保存并启用");
  expect(save).not.toHaveBeenCalled();
  fireEvent.change(screen.getByRole("textbox", { name: "撤销本窗" }), { target: { value: letters[2] } });
  expect(screen.queryByText(/组合重复/)).toBeNull();
  click("保存并启用");
  expect(save).toHaveBeenCalledWith({ bindings: letters, revision: 2 });
  await screen.findByText("组合被占用或系统拒绝，未更改。");
});

it("不把缺键、重复修饰键、未知写法和不同主键误判成草稿重复", async () => {
  const { save } = setup(null);
  click("快捷键");
  await screen.findByText("尚无生效的快捷键。");
  const fields = screen.getAllByRole("textbox");
  for (const key of ["  ", "Alt+Ctrl+", "Ctrl+Ctrl+7", "Ctrl+Alt+ß", "Ctrl+Alt+7+8", "Ctrl+Alt+Control+7"]) {
    for (const field of fields) fireEvent.change(field, { target: { value: key } });
    expect(screen.queryByText(/组合重复/)).toBeNull();
  }
  click("数字行");
  fireEvent.change(screen.getByRole("combobox", { name: "试调快捷键" }), { target: { value: "on" } });
  fireEvent.change(trial(), { target: { value: "Ctrl+Shift+8" } });
  click("保存并启用");
  expect(save).toHaveBeenCalledWith({ bindings: ["Ctrl+Shift+8", numbers[1], numbers[2]], revision: 1 });
  await screen.findByText("组合被占用或系统拒绝，未更改。");
});

it("选窗键与三项自定义组合重合时指明用途，仍允许单独保存", async () => {
  const { save } = setup();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  const fields = screen.getAllByRole("textbox");
  for (const [i, value] of ["Ctrl+Alt+G", " ALT + g + Control ", "g+RMenu+LCtrl"].entries()) {
    fireEvent.change(fields[i], { target: { value } });
    const name = ["试调当前窗", "添加应用", "撤销本窗"][i];
    const hint = screen.getByText(new RegExp(name + ".*编组选窗"));
    expect(fields[i].getAttribute("aria-describedby")?.split(" ")).toContain(hint.id);
    click("取消更改");
    expect(screen.queryByText(/编组选窗/)).toBeNull();
  }
  for (const value of ["Ctrl+Alt+Shift+G", "Ctrl+Ctrl+G", "Ctrl+Alt+GG", "Ctrl+Alt+", "\ufeffCtrl+Alt+G"]) {
    fireEvent.change(trial(), { target: { value } });
    expect(screen.queryByText(/编组选窗/)).toBeNull();
  }
  fireEvent.change(trial(), { target: { value: "Ctrl+Alt+G" } });
  click("保存并启用");
  expect(save).toHaveBeenCalledWith({ bindings: ["Ctrl+Alt+G", numbers[1], numbers[2]], revision: 1 });
  await screen.findByText("组合被占用或系统拒绝，未更改。");
});

it("编组冲突可直接核对当前组合，保留草稿，不自动保存或重试", async () => {
  const { client, save } = setup(["Ctrl+Alt+G", numbers[1], numbers[2]]);
  vi.spyOn(client, "readTrayGroups").mockResolvedValue({ state: "conflict", revision: 2 });
  const retry = vi.spyOn(client, "setTrayGroups");
  click("快捷键");
  await screen.findByText(/试调当前窗.*编组选窗/);
  click("字母区");
  click("窗口编组");
  await screen.findByText(/Ctrl \+ Alt \+ G/);
  click("查看快捷键");
  await screen.findByText("更改尚未保存。");
  expect(trial().value).toBe(letters[0]);
  expect(screen.getByText("当前 Ctrl + Alt + G")).toBeTruthy();
  expect(save).not.toHaveBeenCalled();
  expect(retry).not.toHaveBeenCalled();
});
const unchanged = { outcome: "unchanged", recheckOriginal: false } as const;

it("未调整时按需说明，只在展开后核对试调键，不采纳草稿或提供撤销", async () => {
  const { get, save, invalidate, recent } = setup(letters, { mode: "global", memory: "active" }, unchanged);
  await screen.findByText("未调整窗口");
  expect(get).not.toHaveBeenCalled();
  click("快捷键");
  await screen.findByText("当前组合已生效。");
  click("数字行");
  click("首页");
  const button = await screen.findByRole("button", { name: "如何试调" });
  expect(button.getAttribute("aria-expanded")).toBe("false");
  expect(get).toHaveBeenCalledTimes(1);
  button.focus();
  fireEvent.click(button);
  await screen.findByText(fmt(letters[0]));
  expect(document.activeElement).toBe(button);
  expect(get).toHaveBeenCalledTimes(2);
  expect(screen.getByText(/先切回目标窗口，再按「试调当前窗」/)).toBeTruthy();
  expect(screen.queryByText(fmt(numbers[0]))).toBeNull();
  expect(screen.queryByText("确认并撤销…")).toBeNull();
  click("收起说明");
  expect(document.activeElement).toBe(button);
  expect(screen.queryByText(fmt(letters[0]))).toBeNull();
  expect(get).toHaveBeenCalledTimes(2);
  recent.mockResolvedValueOnce({ outcome: "unconfirmed", recheckOriginal: false });
  await invalidate();
  expect(screen.queryByText("如何试调")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("main"));
  expect(save).not.toHaveBeenCalled();
});

it("说明展开时仍能按原顺序进入适配管理，取消例外后返回不重读试调键", async () => {
  const { client, get, save } = setup(letters, { mode: "global", memory: "off" }, unchanged);
  const check = vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue({ temporary: "add", persistent: "none" });
  vi.spyOn(client, "openTrayExceptions").mockResolvedValue("cancelled");
  await screen.findByText("未调整窗口");
  click("如何试调");
  await screen.findByText(fmt(letters[0]));
  const buttons = screen.getByRole("main").querySelectorAll("button");
  expect(Array.from(buttons, b => b.textContent)).toEqual([
    "暂停自动适配", "收起说明", "本次例外…", "长期例外…", expect.stringContaining("自动适配管理"),
  ]);
  expect(check).not.toHaveBeenCalled();
  fireEvent.click(buttons[4]);
  expect(check).not.toHaveBeenCalled();
  expect(screen.getAllByText(/刷新可用操作/)).toHaveLength(3);
  click("刷新可用操作");
  await screen.findByText("本次可添加例外。");
  click("本次例外…");
  await screen.findByText("已取消。");
  click("首页");
  await screen.findByText("如何试调");
  expect(check).toHaveBeenCalledTimes(1);
  expect(get).toHaveBeenCalledTimes(1);
  expect(save).not.toHaveBeenCalled();
});

it("新评估和断线收起说明，迟到、缺键或失败不冒充当前组合", async () => {
  const { get, invalidate, disconnect } = setup(null, { mode: "listed", memory: "off" }, unchanged);
  await screen.findByText("未调整窗口");
  let finish!: () => void;
  get.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ active: numbers, revision: 1, problem: null });
  }));
  click("如何试调");
  await invalidate();
  await screen.findByText("如何试调");
  click("如何试调");
  await screen.findByText(/「试调当前窗」未启用/);
  await act(async () => finish());
  expect(screen.queryByText(fmt(numbers[0]))).toBeNull();
  click("收起说明");
  get.mockRejectedValueOnce(new Error());
  click("如何试调");
  await screen.findByText(/可在「快捷键」页查看「试调当前窗」/);
  disconnect();
  expect(screen.queryByText("收起说明")).toBeNull();
});

it("例外核对不重入，隐藏后不保留结果或重查，失联不显示旧结论", async () => {
  const { client, disconnect } = setup(letters, { mode: "global", memory: "off" });
  let finish!: () => void;
  const check = vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null)
    .mockReturnValueOnce(new Promise(resolve => {
      finish = () => resolve({ temporary: "add", persistent: "none" });
    }));
  await screen.findByText("已开启，等待新窗口");
  click("自动适配");
  click("刷新可用操作");
  click("刷新可用操作");
  expect(check).toHaveBeenCalledTimes(1);
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  fireEvent(document, new Event("visibilitychange"));
  hidden.mockReturnValue(false);
  await act(async () => { fireEvent(document, new Event("visibilitychange")); finish(); });
  expect(screen.getAllByText(/刷新可用操作/)).toHaveLength(3);
  expect(check).toHaveBeenCalledTimes(1);
  click("刷新可用操作");
  expect(await screen.findAllByText("旧版本请在菜单中查看。")).toHaveLength(2);
  disconnect();
  expect(screen.queryByText("旧版本请在菜单中查看。")).toBeNull();
});
