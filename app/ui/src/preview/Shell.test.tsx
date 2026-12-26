import { useReducer } from "react";
import { fireEvent, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Shell } from "./Shell";
import { simulator } from "./model";

// 交互测试聚焦于状态与可访问控件，无需在 jsdom 中反复生成壁纸的 SVG 路径。
vi.mock("./Landscape", () => ({ Landscape: () => null }));

const { initial, simulate } = simulator((_, frame) => ({
  kind: "move", frame: { ...frame, x: frame.x + 20 },
}));

function Example() {
  const [scene, send] = useReducer(simulate, initial);
  return <Shell scene={scene} send={send}/>;
}

it("只有新判断或显式重播会触发成功动效", () => {
  const ui = render(<Example/>);
  const click = (name: string) => fireEvent.click(ui.getByText(name, { selector: "button" }));
  const sign = () => ui.container.querySelector(".feedback");
  click("窗口体验");
  click("试调当前窗口");
  const original = sign();
  expect(original).not.toBeNull();
  click("重播示例");
  const sample = sign();
  expect(sample).not.toBeNull();
  expect(sample).not.toBe(original);
  click("窗口体验");
  expect(sign()).toBe(sample);
  fireEvent.click(ui.getByLabelText("关闭到模拟托盘"));
  click("重新打开适窗");
  expect(sign()).toBeNull();
  click("试调当前窗口");
  expect(sign()).not.toBeNull();
  click("设置");
  expect(sign()).toBeNull();
  expect(ui.container.querySelector("[data-sample]")).not.toBeNull();
  click("同心圆角");
  expect(ui.getByText("同心圆角").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(ui.getByRole("switch", { name: "液态玻璃" }));
  expect(ui.container.querySelector(".lensFilter")).toBeNull();
  click("窗口体验");
  expect(sign()).toBeNull();
  click("撤销");
  expect(ui.getByRole("status").textContent).toContain("已恢复");
  ui.unmount();
});

it("竖屏、细调和重新认可相互独立，贴顶有下沿反馈", () => {
  const ui = render(<Example/>);
  const click = (name: string) => fireEvent.click(ui.getByText(name, { selector: "button" }));
  const choose = (name: string, value: string) =>
    fireEvent.change(ui.getByLabelText(name, { selector: "select" }), { target: { value } });
  click("窗口体验");
  choose("工作区", "竖屏");
  choose("缩放", "125");
  choose("初始窗口", "下方横窗");
  const height = ui.getByLabelText("窗口高");
  expect((height as HTMLInputElement).value).toBe("399");
  fireEvent.change(height, { target: { value: "400" } });
  fireEvent.blur(height);
  click("模拟重新打开");
  expect(ui.getByRole("status").textContent).toContain("713 × 400");
  expect(ui.container.querySelector(".feedback")).toBeNull();
  click("查看建议");
  expect(ui.getByText(/已认可 702 × 474/)).toBeTruthy();
  expect(ui.getByText(/当前建议 713 × 400 · 工作区 970 × 1860 · 125%/)).toBeTruthy();
  fireEvent.click(ui.getByLabelText("查看相册窗口"));
  choose("初始窗口", "贴顶");
  click("重播示例");
  expect(ui.container.querySelector(".flush .feedback")?.textContent).toBe("这样就好");
  ui.unmount();
});

it("单窗样例独立于编组，切换不重建选择框或触发成功提示", () => {
  const ui = render(<Example/>);
  fireEvent.click(ui.getByText("窗口体验", { selector: "button" }));
  const select = ui.getByLabelText("模拟应用");
  select.focus();
  fireEvent.change(select, { target: { value: "notes" } });
  expect(document.activeElement).toBe(select);
  expect(ui.getByRole("status").textContent).toContain("笔记");
  expect(ui.container.querySelector(".feedback")).toBeNull();
  ui.unmount();
});
