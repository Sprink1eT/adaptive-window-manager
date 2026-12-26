import { useReducer } from "react";
import { fireEvent, render } from "@testing-library/react";
import { expect, it } from "vitest";
import { Shell } from "./Shell";
import { initial, simulate } from "./model";

function Example() {
  const [scene, send] = useReducer(simulate, initial);
  return <Shell scene={scene} send={send}/>;
}

it("只有新判断或显式重播会触发成功动效", () => {
  const ui = render(<Example/>);
  const click = (name: string) => fireEvent.click(ui.getByRole("button", { name }));
  const sign = () => ui.container.querySelector(".feedback");
  click("试调当前窗口");
  const original = sign();
  expect(original).not.toBeNull();
  click("重播示例");
  const sample = sign();
  expect(sample).not.toBeNull();
  expect(sample).not.toBe(original);
  click("窗口体验");
  expect(sign()).toBe(sample);
  click("关闭到模拟托盘");
  click("重新打开适窗");
  expect(sign()).toBeNull();
  click("试调当前窗口");
  expect(sign()).not.toBeNull();
  click("设置");
  click("窗口体验");
  expect(sign()).toBeNull();
  click("撤销");
  expect(ui.getByRole("status").textContent).toContain("已恢复");
  ui.unmount();
});
