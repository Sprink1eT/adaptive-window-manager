// #244 高度报告增量样例对拍（前端侧）：请求/响应/拉取的正反例、枚举、授权、
// 以及模拟后端按「原生检查顺序」前两步给出的结果。真实改窗、DPI 换算与写前复核是原生端的事，
// 样例里只有原生端能判的场景（beforeWrite、sameRect、dispatchFailed、afterInactive）在这里跳过。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";

import { describe, expect, it } from "vitest";

import { parseGetAutoFitToastStateResponse, type AutoFitToastSnapshot } from "./m3a-auto-fit-shapes";
import { MockAutoFitBackend, sampleToast } from "./m3a-auto-fit-mock";
import { MockSurfaceHeight } from "./m3a-toast-height-mock";
import {
  REPORT_TOAST_SURFACE_HEIGHT_RESULTS,
  parseReportToastSurfaceHeightRequest,
  parseReportToastSurfaceHeightResponse,
  type ReportToastSurfaceHeightRequest,
} from "./m3a-toast-height-shapes";

interface Scenario {
  name: string;
  requestOverride: Record<string, unknown>;
  response?: { result: string };
  acceptedLayoutSeq: number;
  visible?: boolean;
  lastRevision?: number;
  [key: string]: unknown;
}

interface HeightFixture {
  contract_version: string;
  profile: string;
  extends: string;
  get_auto_fit_toast_state: { legacy: unknown; current: unknown };
  commands: { report_toast_surface_height: { request: ReportToastSurfaceHeightRequest; response: unknown } };
  enums: { result: string[] };
  authorization: { authorizedCallerLabelsByAction: Record<string, string[]> };
  invalid_requests: Array<{ name: string; requestOverride: Record<string, unknown>; omit?: string[] }>;
  invalid_responses: unknown[];
  invalid_pull_responses: unknown[];
  state_scenarios: Scenario[];
  state_baseline: {
    sessionId: string;
    surfaceEpoch: string;
    lastToastSeq: number;
    lastRevision: number;
    layoutSeq: number;
    visible: boolean;
  };
}

function load(): HeightFixture {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  const path = join(appDir, "ui", "src", "ipc", "fixtures", "m3a-toast-height-v1.json");
  return JSON.parse(readFileSync(path, "utf8")) as HeightFixture;
}

const fixture = load();
const positive = fixture.commands.report_toast_surface_height.request;

/** 样例读法：从命令正例浅拷贝，覆盖 requestOverride，再删 omit 里的键。 */
function derive(override: Record<string, unknown>, omit: string[] = []): Record<string, unknown> {
  const request: Record<string, unknown> = { ...positive, ...override };
  for (const key of omit) {
    delete request[key];
  }
  return request;
}

describe("#244 高度报告增量样例：形状", () => {
  it("沿用 v1 并扩展 M3a 样例", () => {
    expect(fixture.contract_version).toBe("1.0.0");
    expect(fixture.profile).toBe("m3a-toast-height-v1");
    expect(fixture.extends).toBe("m3a-auto-fit-v1.json");
    expect([...REPORT_TOAST_SURFACE_HEIGHT_RESULTS]).toEqual(fixture.enums.result);
  });

  it("只授权提示窗调用", () => {
    expect(fixture.authorization.authorizedCallerLabelsByAction).toEqual({
      "command:report_toast_surface_height": ["auto-fit-toast"],
    });
  });

  it("请求与响应正例逐字段通过", () => {
    expect(parseReportToastSurfaceHeightRequest(positive)).toEqual(positive);
    expect(parseReportToastSurfaceHeightResponse(fixture.commands.report_toast_surface_height.response)).toEqual({
      result: "applied",
    });
    for (const result of fixture.enums.result) {
      expect(parseReportToastSurfaceHeightResponse({ result })).toEqual({ result });
    }
  });

  it.each(fixture.invalid_requests.map((item) => [item.name, item] as const))("请求反例 %s 被拒", (_name, item) => {
    expect(() => parseReportToastSurfaceHeightRequest(derive(item.requestOverride, item.omit))).toThrow();
  });

  it.each(fixture.invalid_responses.map((item, index) => [index, item] as const))("响应反例 %i 被拒", (_i, item) => {
    expect(() => parseReportToastSurfaceHeightResponse(item)).toThrow();
  });

  it("拉取：旧后端无文档代次照常可用，新后端带代次", () => {
    expect(parseGetAutoFitToastStateResponse(fixture.get_auto_fit_toast_state.legacy)).toEqual({ toast: null });
    expect(parseGetAutoFitToastStateResponse(fixture.get_auto_fit_toast_state.current)).toEqual({
      toast: null,
      surfaceEpoch: "0123456789abcdef0123456789abcdef",
    });
  });

  it.each(fixture.invalid_pull_responses.map((item, index) => [index, item] as const))(
    "拉取反例 %i（代次存在但非法）整份拒收",
    (_i, item) => {
      expect(() => parseGetAutoFitToastStateResponse(item)).toThrow();
    },
  );
});

const NATIVE_ONLY = ["beforeWrite", "sameRect", "dispatchFailed", "afterInactive"];

function latestFor(scenario: Scenario): AutoFitToastSnapshot {
  const base = fixture.state_baseline;
  return {
    ...sampleToast(),
    sessionId: base.sessionId,
    toastSeq: base.lastToastSeq,
    revision: scenario.lastRevision ?? base.lastRevision,
  };
}

describe("#244 高度报告增量样例：模拟后端的判序", () => {
  const scenarios = fixture.state_scenarios.filter((item) => !NATIVE_ONLY.some((key) => key in item));

  it("至少覆盖会话、代次、水位、序号与隐藏几类", () => {
    expect(scenarios.map((item) => item.name)).toEqual(
      expect.arrayContaining(["fit", "wrong-session", "old-document", "old-round", "duplicate", "out-of-order", "hidden"]),
    );
  });

  it.each(scenarios.map((item) => [item.name, item] as const))("%s", (_name, scenario) => {
    const height = new MockSurfaceHeight();
    height.enable(fixture.state_baseline.surfaceEpoch);
    height.acceptedLayoutSeq = fixture.state_baseline.layoutSeq;
    height.visible = scenario.visible ?? fixture.state_baseline.visible;
    const request = derive(scenario.requestOverride) as unknown as ReportToastSurfaceHeightRequest;
    expect(height.respond(request, latestFor(scenario))).toEqual(scenario.response);
    expect(height.acceptedLayoutSeq).toBe(scenario.acceptedLayoutSeq);
  });
});

describe("#244 模拟后端默认是旧后端", () => {
  it("拉取不带文档代次，高度命令按未注册拒绝", async () => {
    const backend = new MockAutoFitBackend({ schedule: null, legacySurfaceEpoch: true });
    const client = backend.toastClient();
    expect(await client.getToastState()).not.toHaveProperty("surfaceEpoch");
    await expect(client.reportToastSurfaceHeight?.(positive)).rejects.toMatchObject({ code: "not_implemented" });
  });

  it("启用后拉取带代次，按当前水位接受报告", async () => {
    const backend = new MockAutoFitBackend({ schedule: null, legacySurfaceEpoch: true });
    backend.surfaceHeight.enable("0123456789abcdef0123456789abcdef");
    const client = backend.toastClient();
    const pulled = await client.getToastState();
    expect(pulled.surfaceEpoch).toBe("0123456789abcdef0123456789abcdef");
    const toast = pulled.toast as AutoFitToastSnapshot;
    const request: ReportToastSurfaceHeightRequest = {
      sessionId: toast.sessionId,
      surfaceEpoch: "0123456789abcdef0123456789abcdef",
      lastToastSeq: toast.toastSeq,
      lastRevision: toast.revision,
      layoutSeq: 1,
      contentHeight: 68,
    };
    await expect(client.reportToastSurfaceHeight?.(request)).resolves.toEqual({ result: "applied" });
    await expect(client.reportToastSurfaceHeight?.(request)).resolves.toEqual({ result: "stale_state" });
  });
});
