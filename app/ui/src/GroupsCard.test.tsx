import { cleanup, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import sample from "./ipc/fixtures/group-availability-v1.json";
import { GroupsCard } from "./GroupsCard";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(cleanup);

it("仅在快捷键注册成功后给出成组操作", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(sample.responses[1]);
  render(<GroupsCard />);
  expect(invoke).toHaveBeenCalledWith(sample.command);
  expect(await screen.findByText("Ctrl + Alt + G")).toBeTruthy();
  expect(screen.getByText(/右键移出窗口/)).toBeTruthy();
  expect(screen.getByText("Ctrl + Alt + L")).toBeTruthy();
  expect(screen.getByText(/空格换方案，Enter 确认，Esc 取消/)).toBeTruthy();
});

it("快捷键冲突时说明如何恢复", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(sample.responses[2]);
  render(<GroupsCard />);
  expect(await screen.findByText(/分组快捷键被占用/)).toBeTruthy();
  expect(screen.queryByText(/按 Enter 成组/)).toBeNull();
});
