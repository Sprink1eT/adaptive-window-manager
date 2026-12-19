// M3a 契约测试镜像（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 共享样例加载与失败分类映射。形状校验器、线缆类型与枚举已拆到
// m3a-auto-fit-shapes.ts（#171，生产与测试共用），此处原样再导出，测试入口不变。
// 真实运行时（命令注册、权限、提示窗、不激活保证、悬停保活与主窗聚焦执行）
// 不在此声明范围。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";

import type { AutoFitFailureCategory } from "./m3a-auto-fit-shapes";

export * from "./m3a-auto-fit-shapes";

function fixturePath(name = "m3a-auto-fit-v1.json"): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", name);
}

export interface M3aFixture {
  contract_version: string;
  profile: string;
  status: string;
  forbidden_fields: string[];
  failure_category_mapping: Array<{ reasonCode: string; failureCategory: string }>;
  commands: Record<string, { request: unknown; response: unknown }>;
  command_variants: Record<string, Record<string, unknown>>;
  events: Record<string, unknown>;
  enums: Record<string, string[]>;
  errors: unknown[];
  authorization: {
    authorizedCallerLabelsByAction: Record<string, string[]>;
    cases: Array<{ callerLabel: string; action: string; allowed: boolean }>;
  };
  invalid_samples: Array<{ name: string; kind: string; value: unknown }>;
  state_scenarios: Array<{ name: string; steps: unknown[] }>;
}

/** #214 增补样例：悬停暂停、逐卡关闭与提示面租约。 */
export interface M3aHoverFixture {
  contract_version: string;
  profile: string;
  status: string;
  extends: string;
  constants: Record<string, number>;
  supersedes: {
    commands: string[];
    command_variants: string[];
    invalid_samples: string[];
    state_scenarios: string[];
  };
  commands: Record<string, { request: unknown; response: unknown }>;
  enums: Record<string, string[]>;
  authorization: M3aFixture["authorization"];
  valid_snapshots: Record<string, unknown>;
  valid_responses: Array<{ name: string; kind: string; value: unknown }>;
  invalid_samples: Array<{ name: string; kind: string; value: unknown }>;
  hold_cases: Array<{ name: string; before: unknown; action: "hold" | "release"; nowMs: number; result: string; after: unknown }>;
  dismiss_cases: Array<{ name: string; before: unknown; request: unknown; nowMs: number; response: unknown }>;
  lease_cases: Array<{
    name: string;
    state: { latest: [number, number] | null; fallbackDeadlineMs: number | null };
    request: unknown;
    nowMs: number;
    result: string | null;
    fallbackDeadlineAfterMs: number | null;
    fallbackFires?: boolean;
  }>;
  reconnect_cases: Array<{ name: string; request?: unknown; response?: unknown }>;
  surface_epoch_lease_cases: Array<{ name: string; request: unknown; result: string }>;
  surface_epoch_empty_cases: Array<{ name: string; surfaceEpoch?: string; result: string }>;
  display_cases: Array<{
    name: string;
    snapshot: unknown;
    nowMs: number;
    expect: { remainingMs: number | null; frozen: boolean; barFraction: number | null };
  }>;
  /** 按新算术移植的旧悬停状态场景，接在基础样例的 state_scenarios 后面一起对拍。 */
  state_scenarios: M3aFixture["state_scenarios"];
}

export const hoverFixture = JSON.parse(
  readFileSync(fixturePath("m3a-toast-hover-v1.json"), "utf8"),
) as M3aHoverFixture;

/**
 * 基础样例，已去掉被 #214 取代的旧悬停样例（60 秒硬上限与固定 2 秒释放）。
 * 被取代的 set_auto_fit_toast_hold 主样例换成增补样例里的新版本。
 */
function withoutSuperseded(raw: M3aFixture): M3aFixture {
  const gone = hoverFixture.supersedes;
  const variants: M3aFixture["command_variants"] = {};
  for (const [command, byName] of Object.entries(raw.command_variants)) {
    variants[command] = Object.fromEntries(
      Object.entries(byName).filter(([name]) => !gone.command_variants.includes(`${command}.${name}`)),
    );
  }
  const commands = { ...raw.commands };
  for (const command of gone.commands) {
    const replacement = hoverFixture.commands[command];
    if (replacement !== undefined) {
      commands[command] = replacement;
    }
  }
  return {
    ...raw,
    commands,
    command_variants: variants,
    invalid_samples: raw.invalid_samples.filter((sample) => !gone.invalid_samples.includes(sample.name)),
    state_scenarios: [
      ...raw.state_scenarios.filter((scenario) => !gone.state_scenarios.includes(scenario.name)),
      ...hoverFixture.state_scenarios,
    ],
  };
}

export const rawFixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as M3aFixture;
export const fixture = withoutSuperseded(rawFixture);

/**
 * 后端失败原因码到最小脱敏分类的映射（契约表，样例 failure_category_mapping 锁定）：
 * 仅命中表内 reasonCode 才归类，其余（含缺失、非字符串、未识别码）一律 unknown。
 * 原始 reasonCode 只允许存在于 main 的 UndoState 内，绝不进入提示窗形状。
 */
export function failureCategoryForReasonCode(reasonCode: unknown): AutoFitFailureCategory {
  if (typeof reasonCode !== "string") {
    return "unknown";
  }
  const hit = fixture.failure_category_mapping.find((pair) => pair.reasonCode === reasonCode);
  if (hit === undefined) {
    return "unknown";
  }
  return hit.failureCategory as AutoFitFailureCategory;
}
