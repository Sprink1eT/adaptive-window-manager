// M3a 契约测试镜像（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 共享样例加载与失败分类映射。形状校验器、线缆类型与枚举已拆到
// m3a-auto-fit-shapes.ts（#171，生产与测试共用），此处原样再导出，测试入口不变。
// 真实运行时（命令注册、权限、提示窗、不激活保证、悬停保活与主窗聚焦执行）
// 不在此声明范围。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";

import type { AutoFitFailureCategory } from "./m3a-auto-fit-shapes";

export * from "./m3a-auto-fit-shapes";

function fixturePath(): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", "m3a-auto-fit-v1.json");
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

export const fixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as M3aFixture;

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
