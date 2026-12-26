import { useState } from "react";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { setForceReducedMotion } from "../theme";
import { GroupDesk, initialGroup } from "./GroupDesk";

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
  expect(width("相册")).toBe("54px");
  wheel(60);
  expect(width("笔记")).toBe("54px");
  act(() => vi.advanceTimersByTime(100));
  wheel(400);
  expect(width("文件")).toBe("54px");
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
