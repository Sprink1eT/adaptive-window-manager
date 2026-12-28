import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { AutoFitMainClient } from "../ipc/m3a-auto-fit-client";
import type { AutoFitSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitStatusCard } from "./AutoFitStatusCard";

afterEach(cleanup);

const snapshot: AutoFitSnapshot = {
  contractVersion: "1.0.0", sessionId: "one", stateVersion: 1, changedAtMs: 1,
  switchEnabled: true, paused: false, effectiveEnabled: true,
};

it("首次读取失败即退订，迟到的推送不能重新启用", async () => {
  let push!: (state: AutoFitSnapshot) => void;
  const stop = vi.fn();
  const client: AutoFitMainClient = {
    async onAutoFitStateChanged(handler) { push = handler; return stop; },
    async getAutoFitState() { throw new Error(); },
  };
  const view = render(<AutoFitStatusCard client={client}/>);
  await screen.findByText("暂时读不到自动适配状态");
  expect(stop).toHaveBeenCalledTimes(1);
  act(() => push(snapshot));
  expect(screen.getByText("暂时读不到自动适配状态")).toBeTruthy();
  view.unmount();
  expect(stop).toHaveBeenCalledTimes(1);
});

it("切换服务不沿用上一次快照或不可用状态", async () => {
  const client: AutoFitMainClient = {
    async onAutoFitStateChanged() { return () => {}; },
    async getAutoFitState() { return { autoFitState: snapshot }; },
  };
  const view = render(<AutoFitStatusCard client={client}/>);
  await screen.findByText("自动适配：开");
  view.rerender(<AutoFitStatusCard client={{ ...client, async getAutoFitState() { throw new Error(); } }}/>);
  expect(screen.getByText("正在读取自动适配状态")).toBeTruthy();
  await screen.findByText("暂时读不到自动适配状态");
  view.rerender(<AutoFitStatusCard client={client}/>);
  expect(screen.getByText("正在读取自动适配状态")).toBeTruthy();
  await screen.findByText("自动适配：开");
});
