//! #209 只验证线缆。组、轮次和命令结果复用 #153 的测试类型与校验器。
use super::shapes::{
    parse_activate, parse_group, parse_group_request, parse_remove, parse_selection, GroupSnapshot,
};
use crate::ipc::error::{IpcError, CONTRACT_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const SOURCE: &str = include_str!("../../../../ui/src/ipc/fixtures/m2-group-list-v1.json");
const KINDS: [&str; 5] = ["selection", "request", "list", "response", "event"];
const FORBIDDEN: &str = "title windowTitle appName appId appPath path url hwnd pid processId handle visibleBounds bounds rect color iconUrl iconPath previewRef screenshot screenshotPath uia keyContent contentText total totalCount groupCount otherGroups globalVersion globalListVersion foregroundHistory caller callerLabel scope grant binding token";
const RESTRICTED: &str = "windowId groupId members groups currentWindowId confirmedForegroundWindowId listVersion privacyVersion isPrivate iconRef";
type Parsed = Result<Value, String>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct List {
    session_id: String,
    list_version: u64,
    groups: Vec<GroupSnapshot>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Change {
    Created,
    Updated,
    Dissolved,
}

// serde 的 Option 会把缺键当成 null。重组后对照原文检查必填键，
// 同时遍历被忽略的加法字段，阻止扩展子树偷带身份。
fn audit(raw: &Value, parsed: Option<&Value>) -> Result<(), String> {
    if let Some(fields) = raw.as_object() {
        if let Some(Value::Object(known)) = parsed {
            if known.keys().any(|key| !fields.contains_key(key)) {
                return Err("missing field".into());
            }
        }
        for (key, child) in fields {
            let known = parsed.and_then(|p| p.get(key));
            if FORBIDDEN.split_whitespace().any(|k| k == key)
                || (known.is_none() && RESTRICTED.split_whitespace().any(|k| k == key))
            {
                return Err(format!("forbidden {key}"));
            }
            audit(child, known)?;
        }
    } else if let Some(items) = raw.as_array() {
        for (i, child) in items.iter().enumerate() {
            audit(child, parsed.and_then(|p| p.get(i)))?;
        }
    } else if parsed.is_some() && raw.as_u64().is_some_and(|n| n > 9_007_199_254_740_991) {
        return Err("unsafe integer".into());
    }
    Ok(())
}

fn list(raw: &Value) -> Result<List, String> {
    let session_id = raw["sessionId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("sessionId")?
        .to_owned();
    let list_version = raw["listVersion"].as_u64().ok_or("listVersion")?;
    let groups = raw["groups"]
        .as_array()
        .ok_or("groups")?
        .iter()
        .map(parse_group)
        .collect::<Result<Vec<_>, _>>()?;
    if groups.len() > 4 || (list_version == 0 && !groups.is_empty()) {
        return Err("list limit/version".into());
    }
    let mut ids = BTreeSet::new();
    let mut members = BTreeSet::new();
    for group in &groups {
        if group.session_id != session_id || group.dissolved || !ids.insert(&group.group_id) {
            return Err("group identity".into());
        }
        if group.members.iter().any(|m| !members.insert(&m.window_id)) {
            return Err("duplicate member".into());
        }
    }
    if groups
        .iter()
        .filter(|g| g.current_window_id.is_some())
        .count()
        > 1
    {
        return Err("multiple foreground windows".into());
    }
    Ok(List {
        session_id,
        list_version,
        groups,
    })
}

fn projection(group: &GroupSnapshot, view: &List) -> Result<(), String> {
    let peer = view.groups.iter().find(|g| g.group_id == group.group_id);
    if group.session_id != view.session_id || peer != (!group.dissolved).then_some(group) {
        return Err("group/list mismatch".into());
    }
    Ok(())
}

fn event(raw: &Value) -> Parsed {
    let view = list(&raw["list"])?;
    let group = parse_group(&raw["group"])?;
    let change: Change =
        serde_json::from_value(raw["change"].clone()).map_err(|e| e.to_string())?;
    projection(&group, &view)?;
    if (change == Change::Dissolved) != group.dissolved
        || (change == Change::Created && group.state_version != 1)
    {
        return Err("change".into());
    }
    Ok(json!({"change":change, "group":group, "list":view}))
}

fn response(raw: &Value, activation: bool) -> Parsed {
    let view = list(&raw["list"])?;
    if view.groups.len() > 1 || activation != raw.get("confirmedForegroundWindowId").is_some() {
        return Err("response scope/confirmation".into());
    }
    let (mut parsed, group) = if activation {
        let reply = parse_activate(raw)?;
        (json!(reply), reply.group)
    } else {
        let reply = parse_remove(raw)?;
        (json!(reply), reply.group)
    };
    if let Some(group) = group {
        projection(&group, &view)?;
        if group.dissolved && parsed["result"] != "dissolved" && parsed["result"] != "stale_state" {
            return Err("unexpected tombstone".into());
        }
    } else if !view.groups.is_empty() {
        return Err("null group".into());
    }
    parsed["list"] = json!(view);
    Ok(parsed)
}

fn parse(kind: &str, raw: &Value) -> Parsed {
    let parsed = match kind {
        "list" => json!(list(raw)?),
        "event" => event(raw)?,
        "selection" => json!(parse_selection(raw)?),
        "request" => json!(parse_group_request(raw)?),
        "response" => response(raw, raw.get("confirmedForegroundWindowId").is_some())?,
        _ => panic!("unknown kind {kind}"),
    };
    audit(raw, Some(&parsed))?;
    Ok(parsed)
}

fn rows<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
    doc[key]
        .as_array()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| panic!("empty {key}"))
}

#[test]
fn positive_wire_roundtrips() {
    let doc: Value = serde_json::from_str(SOURCE).unwrap();
    assert_eq!(doc["contract_version"], CONTRACT_VERSION);
    assert_eq!(doc["profile"], "m2-group-list-v1");
    assert_eq!(doc["status"], "contract_defined_not_registered");
    assert_eq!(
        doc["forbidden_fields"],
        json!(FORBIDDEN.split_whitespace().collect::<Vec<_>>())
    );
    assert_eq!(
        doc["event_names"],
        json!({"group":"ipc://group-list-changed","selection":"ipc://selection-state-changed"})
    );
    for kind in ["list", "event"] {
        let entries = doc[format!("{kind}s")].as_object().unwrap();
        assert!(!entries.is_empty());
        for (name, raw) in entries {
            assert_eq!(parse(kind, raw).unwrap(), *raw, "{kind}: {name}");
        }
    }
    check_responses(&doc);
    for raw in rows(&doc, "selection_events") {
        assert_eq!(parse("selection", raw).unwrap(), *raw);
    }
    for raw in rows(&doc, "errors") {
        let error: IpcError = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(json!(error), *raw);
        assert_eq!(
            json!(error),
            json!(IpcError::invalid_argument("caller", "unauthorized_caller"))
        );
    }
}

// 共享失败码不能区分命令。独立指定正例类型，缺少确认字段也必须走激活校验。
fn check_responses(doc: &Value) {
    let replies = doc["responses"].as_object().unwrap();
    let activation = [
        "focus",
        "identity",
        "mismatch",
        "activateMissing",
        "activateAbsent",
    ];
    let removal = [
        "remove",
        "gone",
        "stale",
        "rollback",
        "olderList",
        "olderGroup",
        "equalConflict",
        "removeMissing",
        "removeAbsent",
    ];
    let mut keys = activation.into_iter().chain(removal).collect::<Vec<_>>();
    keys.sort_unstable();
    let mut actual = replies.keys().map(String::as_str).collect::<Vec<_>>();
    actual.sort_unstable();
    assert_eq!(actual, keys);
    for (key, raw) in replies {
        let parsed = response(raw, activation.contains(&key.as_str()))
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        audit(raw, Some(&parsed)).unwrap();
        assert_eq!(parsed, *raw, "{key}");
    }
}

fn request(command: &str, raw: &Value) -> Value {
    match command {
        "activate_list_member" | "remove_list_member" => parse("request", raw).unwrap(),
        "get_group_list" | "get_selection_state" | "get_group_state" => json!({}),
        _ => panic!("unknown command {command}"),
    }
}

fn command_reply(command: &str, req: &Value, raw: &Value) -> Value {
    match command {
        "get_group_list" => {
            let view = list(raw).unwrap();
            assert!(view.groups.len() <= 1);
            json!(view)
        }
        "get_selection_state" => {
            let selection = &raw["selection"];
            json!({"selection": if selection.is_null() {Value::Null} else {parse("selection", selection).unwrap()}})
        }
        "activate_list_member" | "remove_list_member" => {
            let reply = response(raw, command == "activate_list_member").unwrap();
            assert_eq!(reply["list"]["sessionId"], req["sessionId"]);
            if !reply["group"].is_null() {
                assert_eq!(reply["group"]["groupId"], req["groupId"]);
            }
            if reply["result"] == "activated" {
                assert_eq!(reply["confirmedForegroundWindowId"], req["windowId"]);
            }
            reply
        }
        _ => panic!("unknown command {command}"),
    }
}

#[test]
fn command_roundtrips() {
    let doc: Value = serde_json::from_str(SOURCE).unwrap();
    let commands = doc["commands"].as_object().unwrap();
    assert_eq!(commands.len(), 4);
    for (command, row) in commands {
        let req = request(command, &row["request"]);
        let reply = command_reply(command, &req, &row["response"]);
        let parsed = json!({"request":req,"response":reply});
        audit(row, Some(&parsed)).unwrap();
        assert_eq!(parsed, *row, "{command}");
    }
    for row in rows(&doc, "authorization") {
        assert_eq!(
            request(row["command"].as_str().unwrap(), &row["request"]),
            row["request"]
        );
    }
}

#[test]
fn reject_invalid_and_normalize_extensions() {
    let doc: Value = serde_json::from_str(SOURCE).unwrap();
    for section in ["invalid_samples", "compatible_samples"] {
        let mut seen = BTreeSet::new();
        for row in rows(&doc, section) {
            let kind = row["kind"].as_str().unwrap();
            assert!(KINDS.contains(&kind), "unknown kind {kind}");
            seen.insert(kind);
            let raw = row.get("value").unwrap();
            let result = parse(kind, raw);
            if section == "invalid_samples" {
                assert_eq!(row["expect"], "reject");
                assert!(result.is_err(), "accepted invalid {kind}: {raw}");
            } else {
                assert_eq!(result.unwrap(), row["expect"], "{kind}");
            }
        }
        assert_eq!(seen, BTreeSet::from(KINDS));
    }
}
