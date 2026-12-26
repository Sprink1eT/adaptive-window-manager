import { useState } from "react";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { setForceReducedMotion } from "../theme";
import { GroupDesk, initialGroup, translateGroup } from "./GroupDesk";

vi.mock("./Landscape", () => ({ Landscape: () => null }));

function Example() {
  const [group, change] = useState(initialGroup);
  return <GroupDesk group={group} change={change}/>;
}

function setup() {
  setForceReducedMotion(true);
  const ui = render(<Example/>);
  const click = (name: string) => fireEvent.click(ui.getByRole("button", { name }));
  const strip = () => ui.getByLabelText("组标签");
  const current = () => ui.getByRole("status").textContent;
  return { ...ui, click, strip, current };
}

afterEach(() => {
  cleanup();
  setForceReducedMotion(false);
  vi.useRealTimers();
});

it("滚轮累加到一格才预选，高亮即时更新，停 150ms 才换内容，首尾不绕回", () => {
  vi.useFakeTimers();
  const { strip, current, getByLabelText } = setup();
  const wheel = (deltaY: number) => fireEvent.wheel(strip(), { deltaY });
  const width = (name: string) => getByLabelText("切换到" + name).style.width;
  wheel(40);
  expect(width("相册")).toBe("47px");
  wheel(60);
  expect(width("笔记")).toBe("47px");
  act(() => vi.advanceTimersByTime(100));
  wheel(400);
  expect(width("文件")).toBe("47px");
  act(() => vi.advanceTimersByTime(149));
  expect(current()).toBe("相册");
  act(() => vi.advanceTimersByTime(1));
  expect(current()).toBe("文件");
  wheel(-500);
  act(() => vi.advanceTimersByTime(150));
  expect(current()).toBe("相册");
  fireEvent.wheel(strip(), { deltaY: 3, deltaMode: 1 });
  act(() => vi.advanceTimersByTime(150));
  expect(current()).toBe("笔记");
});

it("切换不移动窗口，键盘焦点跟随色块。点击取消此前滚轮，悬停锁形，离开后改贴边", () => {
  vi.useFakeTimers();
  const { strip, current, container, click, getByLabelText } = setup();
  const frame = container.querySelector(".shared")!;
  const geometry = frame.getAttribute("style");
  const notes = getByLabelText("切换到笔记");
  fireEvent.wheel(strip(), { deltaY: 200 });
  click("切换到笔记");
  act(() => vi.advanceTimersByTime(200));
  expect(current()).toBe("笔记");
  expect(container.querySelector(".shared")).toBe(frame);
  expect(frame.getAttribute("style")).toBe(geometry);
  fireEvent.keyDown(notes, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(getByLabelText("切换到相册"));
  fireEvent.pointerOver(strip(), { pointerType: "mouse" });
  fireEvent.change(getByLabelText("便签位置"), { target: { value: "bottom" } });
  expect(strip().dataset.dock).toBe("top");
  fireEvent.pointerOut(strip(), { pointerType: "mouse" });
  expect(strip().dataset.dock).toBe("bottom");
  expect(document.activeElement).toBe(getByLabelText("切换到相册"));
});

it("移出非当前成员保持激活项，最后只剩一窗时解散；重新点选按顺序确认，允许取消", () => {
  const { click, current, getByText, getByLabelText, queryByLabelText, container } = setup();
  click("切换到笔记");
  click("组菜单");
  fireEvent.click(getByText("从组里移出「相册」"));
  expect(current()).toBe("笔记");
  expect(container.querySelectorAll(".stripBlock")).toHaveLength(2);
  click("组菜单");
  fireEvent.click(getByText("从组里移出「笔记」"));
  expect(queryByLabelText("组标签")).toBeNull();
  click("选择文件");
  expect((getByText("建组") as HTMLButtonElement).disabled).toBe(true);
  click("选择相册");
  fireEvent.keyDown(getByLabelText("选择相册"), { key: "Enter" });
  expect(current()).toBe("文件");
  click("重新编组");
  fireEvent.keyDown(getByLabelText("选择笔记"), { key: "Escape" });
  expect(current()).toBe("文件");
  click("组菜单");
  fireEvent.click(getByText("解散这个组"));
  expect(queryByLabelText("组标签")).toBeNull();
});

it("触摸收起线先展开。模拟桌面快捷键取消未提交的滚轮，并短暂展开收起线", () => {
  vi.useFakeTimers();
  const { click, strip, current, getByLabelText } = setup();
  click("小窗");
  const middle = getByLabelText("切换到笔记");
  fireEvent.pointerDown(middle, { pointerType: "touch" });
  fireEvent.pointerOut(middle, { pointerType: "touch" });
  fireEvent.click(middle, { detail: 1 });
  expect(current()).toBe("相册");
  expect(strip().classList.contains("collapsed")).toBe(false);
  act(() => vi.advanceTimersByTime(1200));
  expect(strip().classList.contains("collapsed")).toBe(true);
  fireEvent.wheel(strip(), { deltaY: 200 });
  fireEvent.keyDown(getByLabelText("编组模拟桌面"), { ctrlKey: true, altKey: true, code: "Period" });
  act(() => vi.advanceTimersByTime(300));
  expect(current()).toBe("笔记");
  expect(strip().classList.contains("collapsed")).toBe(false);
});

it("移出成员时作废尚未停稳的滚轮目标，不访问旧组的第三个色块", () => {
  vi.useFakeTimers();
  const { click, strip, current, container } = setup();
  fireEvent.wheel(strip(), { deltaY: 200 });
  click("从组中移出相册");
  act(() => vi.advanceTimersByTime(220));
  expect(container.querySelectorAll(".stripBlock")).toHaveLength(2);
  expect(current()).toBe("笔记");
});

it("建议需点开才试摆，取消和切换不留预览。可采用、重播和撤销，没把握不动", () => {
  const { click, container, getByLabelText } = setup();
  const select = (value: string) => fireEvent.change(getByLabelText("反馈示例"), { target: { value } });
  const width = () => (container.querySelector(".shared") as HTMLElement).style.width;
  const open = () => click("每行多一张，点击预览");
  const start = width();
  select("有建议");
  expect(width()).toBe(start);
  open();
  const wider = width();
  expect(parseInt(wider)).toBeGreaterThan(parseInt(start));
  click("还原");
  expect(width()).toBe(start);
  select("有建议");
  open();
  click("切换到笔记");
  expect(width()).toBe(start);
  expect(container.querySelector(".signal")).toBeNull();
  click("切换到相册");
  select("有建议");
  open();
  click("采用");
  select("没把握");
  expect(container.querySelector(".signal")).toBeNull();
  expect(width()).toBe(wider);
  select("有建议");
  expect(width()).toBe(start);
  open();
  click("还原");
  select("自动调整");
  expect(width()).toBe(wider);
  click("已加宽，撤销调整");
  expect(width()).toBe(start);
});

it("自动演示中途切换成员，停止重播，不用旧计时器改新成员", () => {
  vi.useFakeTimers();
  const { click, container, getByLabelText } = setup();
  setForceReducedMotion(false);
  const frame = container.querySelector(".shared") as HTMLElement;
  const start = frame.style.width;
  fireEvent.change(getByLabelText("反馈示例"), { target: { value: "自动调整" } });
  act(() => vi.advanceTimersByTime(600));
  fireEvent.change(getByLabelText("反馈示例"), { target: { value: "有建议" } });
  click("切换到文件");
  act(() => vi.advanceTimersByTime(1000));
  expect(container.querySelector(".signal")).toBeNull();
  expect(frame.style.width).toBe(start);
  fireEvent.change(getByLabelText("反馈示例"), { target: { value: "自动调整" } });
  act(() => vi.advanceTimersByTime(150));
  click("切换到相册");
  act(() => vi.advanceTimersByTime(1000));
  expect(frame.style.width).toBe(start);
  expect(container.querySelector(".returnSize")).toBeNull();
});

it("加宽后只拖位置，恢复原宽时也跟随实际位移，不跟随越界的指针", () => {
  const desk = { width: 833, height: 529 };
  const narrow = { x: 176, y: 91, width: 482, height: 347 };
  const wide = { ...narrow, x: 99, width: 635 };
  expect(translateGroup(desk, wide, narrow, 48, 22)).toEqual({
    frame: { ...wide, x: 147, y: 113 }, before: { ...narrow, x: 224, y: 113 },
  });
  expect(translateGroup(desk, wide, narrow, -350, -250).before).toEqual({ ...narrow, x: 77, y: 0 });
});
