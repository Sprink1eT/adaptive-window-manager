import { cleanup, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, expect, it, vi } from "vitest";
import sample from "./ipc/fixtures/group-availability-v1.json";
import { GroupsCard } from "./GroupsCard";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(cleanup);

it("仅在快捷键注册成功后给出成组操作，并用键帽标出快捷键", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(sample.responses[1]);
  render(<GroupsCard />);
  expect(invoke).toHaveBeenCalledWith(sample.command);
  const shortcut = await screen.findByText("Ctrl + Alt + G");
  expect(shortcut.tagName).toBe("KBD");
  expect(shortcut.className).toContain("keycap");
  expect(document.querySelector('.status-dot[data-status="ready"]')).toBeTruthy();
  expect(screen.getByText(/右键移出窗口/)).toBeTruthy();
});

it("快捷键冲突时说明如何恢复并给出温和警示态", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(sample.responses[2]);
  render(<GroupsCard />);
  const notice = await screen.findByText(/分组快捷键被占用/);
  expect(notice.closest("section")?.className).toContain("card--caution");
  expect(document.querySelector('.status-dot[data-status="conflict"]')).toBeTruthy();
  expect(screen.queryByText(/按 Enter 成组/)).toBeNull();
});

it("命令失败时降级为不可用态并标出警示边框", async () => {
  vi.mocked(invoke).mockRejectedValueOnce(new Error("unavailable"));
  render(<GroupsCard />);
  const notice = await screen.findByText(/窗口分组暂不可用/);
  expect(notice.closest("section")?.className).toContain("card--attention");
  expect(document.querySelector('.status-dot[data-status="unavailable"]')).toBeTruthy();
});
