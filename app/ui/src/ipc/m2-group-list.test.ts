// #209 仅对拍线缆。复用 #153 的叶子解析器，不把时序中的故意过期包当成形状错误。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { expect, it } from "vitest";

import { parseIpcError } from "./errors";
import {
  parseActivateResponse, parseGroupRequest, parseGroupSnapshot,
  parseRemoveResponse, parseSelectionSnapshot, type GroupSnapshot,
} from "./m2-group-mirror";
import { ContractViolationError, enumOf, fail, recordOf, stringOf, uIntOf } from "./primitives";
import { CONTRACT_VERSION } from "./types";

const cwd = process.cwd();
const app = cwd.endsWith(sep + "ui") ? dirname(cwd) : cwd;
const fixture = recordOf(JSON.parse(readFileSync(
  join(app, "ui/src/ipc/fixtures/m2-group-list-v1.json"), "utf8",
)), "fixture");

const forbidden = new Set([
  "title", "windowTitle", "appName", "appId", "appPath", "path", "url", "hwnd",
  "pid", "processId", "handle", "visibleBounds", "bounds", "rect", "color",
  "iconUrl", "iconPath", "previewRef", "screenshot", "screenshotPath", "uia",
  "keyContent", "contentText", "total", "totalCount", "groupCount", "otherGroups",
  "globalVersion", "globalListVersion", "foregroundHistory", "caller", "callerLabel",
  "scope", "grant", "binding", "token",
]);
const restricted = new Set([
  "windowId", "groupId", "members", "groups", "currentWindowId",
  "confirmedForegroundWindowId", "listVersion", "privacyVersion", "isPrivate", "iconRef",
]);

// 对照解析器重组出的路径检查原文，扩展子树也不能私带身份。
function audit(raw: unknown, parsed: unknown): void {
  if (raw === null || typeof raw !== "object") return;
  for (const [key, child] of Object.entries(raw)) {
    const known = parsed !== null && typeof parsed === "object" && Object.hasOwn(parsed, key);
    if (forbidden.has(key) || (!known && restricted.has(key))) fail(key);
    audit(child, known ? Reflect.get(parsed, key) : undefined);
  }
}

function list(value: unknown) {
  const raw = recordOf(value, "list");
  const sessionId = stringOf(raw.sessionId, "sessionId");
  const listVersion = uIntOf(raw.listVersion, "listVersion");
  if (!sessionId || !Array.isArray(raw.groups) || raw.groups.length > 4) fail("groups");
  const groups = raw.groups.map(parseGroupSnapshot);
  if (groups.length && !listVersion) fail("listVersion");
  if (groups.some(g => g.sessionId !== sessionId || g.dissolved)) fail("groups");
  if (new Set(groups.map(g => g.groupId)).size !== groups.length) fail("groupId");
  const ids = groups.flatMap(g => g.members.map(m => m.windowId));
  if (new Set(ids).size !== ids.length) fail("members");
  if (groups.filter(g => g.currentWindowId !== null).length > 1) fail("currentWindowId");
  return { sessionId, listVersion, groups };
}

function checkProjection(group: GroupSnapshot, view: ReturnType<typeof list>) {
  const peer = view.groups.find(g => g.groupId === group.groupId);
  if (group.sessionId !== view.sessionId ||
      (group.dissolved ? !!peer : !isDeepStrictEqual(group, peer))) fail("group");
}

function event(raw: Record<string, unknown>) {
  const view = list(raw.list);
  const group = parseGroupSnapshot(raw.group);
  const change = enumOf(raw.change, "change", ["created", "updated", "dissolved"] as const);
  checkProjection(group, view);
  if ((change === "dissolved") !== group.dissolved ||
      (change === "created" && group.stateVersion !== 1)) fail("change");
  return { change, group, list: view };
}

function response(raw: Record<string, unknown>, activation: boolean) {
  const view = list(raw.list);
  if (activation !== Object.hasOwn(raw, "confirmedForegroundWindowId")) fail("confirmation");
  const reply = activation ? parseActivateResponse(raw) : parseRemoveResponse(raw);
  if (view.groups.length > 1) fail("scope");
  if (reply.group) {
    checkProjection(reply.group, view);
    if (reply.group.dissolved !== (reply.result === "dissolved") &&
        reply.result !== "stale_state") fail("result");
  } else if (view.groups.length) fail("group");
  return { ...reply, list: view };
}

const parsers = {
  list, event, selection: parseSelectionSnapshot, request: parseGroupRequest,
  response: (raw: Record<string, unknown>) => response(raw, Object.hasOwn(raw, "confirmedForegroundWindowId")),
};
type Kind = keyof typeof parsers;

function parse(kind: Kind, value: unknown) {
  const parsed = parsers[kind](recordOf(value, kind));
  audit(value, parsed);
  return parsed;
}

function rows(key: string): unknown[] {
  const values = fixture[key];
  if (!Array.isArray(values) || !values.length) fail(key);
  return values;
}

function entries(key: string) {
  const values = Object.entries(recordOf(fixture[key], key));
  if (!values.length) fail(key);
  return values;
}

it("逐值重组列表、通知、写回包、选态和拒绝错误", () => {
  expect(fixture.contract_version).toBe(CONTRACT_VERSION);
  expect(fixture.profile).toBe("m2-group-list-v1");
  expect(fixture.status).toBe("contract_defined_not_registered");
  expect(fixture.forbidden_fields).toStrictEqual([...forbidden]);
  expect(fixture.event_names).toStrictEqual({
    group: "ipc://group-list-changed", selection: "ipc://selection-state-changed",
  });
  for (const kind of ["list", "event"] as const) {
    for (const [name, value] of entries(kind + "s")) {
      expect(parse(kind, value), name).toStrictEqual(value);
    }
  }
  // 两类命令共享失败码，不能用待验的确认字段是否存在来判定正例类型。
  const activation = ["focus", "identity", "mismatch", "activateMissing", "activateAbsent"];
  const removal = [
    "remove", "gone", "stale", "rollback", "olderList", "olderGroup",
    "equalConflict", "removeMissing", "removeAbsent",
  ];
  const replies = entries("responses");
  expect(replies.map(([key]) => key).sort()).toEqual([...activation, ...removal].sort());
  for (const [key, value] of replies) {
    const parsed = response(recordOf(value, key), activation.includes(key));
    audit(value, parsed);
    expect(parsed, key).toStrictEqual(value);
  }
  for (const value of rows("selection_events")) expect(parse("selection", value)).toStrictEqual(value);
  for (const value of rows("errors")) {
    const error = parseIpcError(value);
    expect(error).toStrictEqual(value);
    expect(error).toStrictEqual({
      code: "invalid_argument", message: "请求不合契约", field: "caller", reason: "unauthorized_caller",
    });
  }
});

const commands = ["activate_list_member", "get_group_list", "get_selection_state", "remove_list_member"];
function request(name: string, value: unknown) {
  if (name === "activate_list_member" || name === "remove_list_member") return parse("request", value);
  if (!["get_selection_state", "get_group_list", "get_group_state"].includes(name)) fail("command");
  recordOf(value, "request");
  return {};
}

it("按命令校验请求、响应及授权行中的输入", () => {
  expect(entries("commands").map(([key]) => key).sort()).toEqual(commands);
  for (const [name, value] of entries("commands")) {
    const row = recordOf(value, name);
    const req = request(name, row.request);
    const raw = recordOf(row.response, "response");
    let parsed;
    if (name === "get_group_list") {
      parsed = list(raw);
      expect(parsed.groups.length).toBeLessThanOrEqual(1);
    } else if (name === "get_selection_state") {
      parsed = { selection: raw.selection === null ? null : parse("selection", raw.selection) };
    } else {
      parsed = response(raw, name === "activate_list_member");
      const target = recordOf(req, "request");
      expect(parsed.list.sessionId).toBe(target.sessionId);
      if (parsed.group) expect(parsed.group.groupId).toBe(target.groupId);
      if (parsed.result === "activated") expect(parsed.group?.currentWindowId).toBe(target.windowId);
    }
    expect({ request: req, response: parsed }).toStrictEqual(value);
  }
  for (const item of rows("authorization")) {
    const row = recordOf(item, "authorization");
    expect(request(stringOf(row.command, "command"), row.request)).toStrictEqual(row.request);
  }
});

for (const section of ["invalid_samples", "compatible_samples"]) {
  it(section + " 必须覆盖全部线缆种类", () => {
    const seen = new Set<string>();
    for (const item of rows(section)) {
      const row = recordOf(item, section);
      const kind = stringOf(row.kind, "kind");
      // 未知种类必须让测试失败，不能算作按预期拒绝。
      if (!Object.hasOwn(parsers, kind) || !Object.hasOwn(row, "value")) fail("sample");
      seen.add(kind);
      if (section === "invalid_samples") {
        expect(row.expect).toBe("reject");
        expect(() => parse(kind as Kind, row.value)).toThrow(ContractViolationError);
      } else {
        expect(parse(kind as Kind, row.value)).toStrictEqual(row.expect);
      }
    }
    expect(seen).toEqual(new Set(Object.keys(parsers)));
  });
}
