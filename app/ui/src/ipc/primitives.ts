// 校验原语：把线缆上的未知形状逐字段拆成基本类型。
// 失败抛 ContractViolationError（带字段路径），适配器据字段区分
// 版本违规与形状违规；消息只含字段路径，不回显负载内容。

/** 契约违规错误：field 是失败字段路径，供事件违规报告使用。 */
export class ContractViolationError extends TypeError {
  readonly field: string;

  constructor(field: string) {
    super(`契约字段 ${field} 不合规`);
    this.field = field;
  }
}

export function fail(field: string): never {
  throw new ContractViolationError(field);
}

export function recordOf(value: unknown, field: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    fail(field);
  }
  return value as Record<string, unknown>;
}

export function stringOf(value: unknown, field: string): string {
  if (typeof value !== "string") {
    fail(field);
  }
  return value;
}

export function optStringOf(value: unknown, field: string): string | null {
  if (value !== null && typeof value !== "string") {
    fail(field);
  }
  return value;
}

/** 有符号整数（仅 Rect 坐标用，上界由调用方另行卡 i32 范围）。 */
export function intOf(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isInteger(value)) {
    fail(field);
  }
  return value;
}

/** 非负整数，与 Rust 的 u32/u64 对齐；max 默认安全整数，可传 u32 上限。 */
export function uIntOf(
  value: unknown,
  field: string,
  max: number = Number.MAX_SAFE_INTEGER,
): number {
  if (
    typeof value !== "number" ||
    !Number.isInteger(value) ||
    value < 0 ||
    value > max
  ) {
    fail(field);
  }
  return value;
}

export function boolOf(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    fail(field);
  }
  return value;
}

export function enumOf<T extends string>(
  value: unknown,
  field: string,
  allowed: readonly T[],
): T {
  const text = stringOf(value, field);
  if (!(allowed as readonly string[]).includes(text)) {
    fail(field);
  }
  return text as T;
}

/** 稳定码格式：小写字母、数字与下划线，长度 1..=48（与 Rust 同源）。 */
export function isStableCode(value: string): boolean {
  return /^[a-z0-9_]{1,48}$/.test(value);
}

export function stableCodeOf(value: unknown, field: string): string {
  const text = stringOf(value, field);
  if (!isStableCode(text)) {
    fail(field);
  }
  return text;
}

/** Rust u32 字段的 JSON 上限。 */
export const U32_MAX = 4294967295;
