//! 脱敏日志轮次关联与发现信号格式化（#168 补充诊断）：
//! 只只读解析生产 `FileRuntimeLogger` 已落盘的脱敏日志片段，
//! 以及 `NewWindowAppeared` 已携带的 `InteractionSignals`；
//! 绝不重复探测生产门禁，绝不回显未校验的原始日志文本。

use std::path::{Path, PathBuf};

use wm_win::window_observation::InteractionSignals;

use super::Ctx;

/// 既有脱敏日志路径（与生产 `FileRuntimeLogger` 同口径，不另造路径）。
fn log_path(root: &Path) -> PathBuf {
    wm_core::log_dir(root).join("adaptive-wm.log")
}

/// 文件当前字节长度（防串轮标记）；文件不存在或不可读时记 `0`。
fn log_mark_for(root: &Path) -> u64 {
    std::fs::metadata(log_path(root)).map_or(0, |m| m.len())
}

/// 读取标记之后的新增片段；缺失/不可读/已截短时返回 `None`。
fn read_slice(root: &Path, mark: u64) -> Option<Vec<u8>> {
    let bytes = std::fs::read(log_path(root)).ok()?;
    let start = usize::try_from(mark).ok()?;
    if bytes.len() < start {
        return None;
    }
    Some(bytes[start..].to_vec())
}

/// 严格形状解析一行：`[{digits}] auto_fit probe skipped window={serial} reason={code}`。
/// 时间戳须纯数字、`serial` 须纯数字；`code` 原样交调用方按稳定码规则校验。
fn parse_probe_line(line: &str) -> Option<(u64, String)> {
    let line = line.trim_end_matches(['\r', '\n']);
    let after_bracket = line.strip_prefix('[')?;
    let (stamp, rest) = after_bracket.split_once(']')?;
    if stamp.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let after_window = rest.strip_prefix(" auto_fit probe skipped window=")?;
    let (serial_text, code) = after_window.split_once(" reason=")?;
    if serial_text.is_empty() || !serial_text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((serial_text.parse().ok()?, code.to_owned()))
}

/// 按 `(标记, serial)` 关联本轮日志片段，输出脱敏 `probe_reason` 文本。
/// 缺失、歧义、非法一律显式标「未知」且绝不透传原始行文本。
fn probe_reason_for(root: &Path, mark: u64, serial: u64, outcome_reason: &str) -> String {
    let Some(bytes) = read_slice(root, mark) else {
        return "未知(日志缺失)".to_owned();
    };
    let text = String::from_utf8_lossy(&bytes);
    // `Some(code)` 为合法稳定码命中，`None` 为命中目标序号但原因码非法。
    let mut hits: Vec<Option<String>> = Vec::new();
    for line in text.lines() {
        let Some((line_serial, code)) = parse_probe_line(line) else {
            continue;
        };
        if line_serial != serial {
            continue;
        }
        hits.push(if adaptive_wm::ipc::error::is_stable_code(&code) {
            Some(code)
        } else {
            None
        });
    }
    match hits.len() {
        0 if outcome_reason == "window_identity_unknown" => "未知(日志缺失)".to_owned(),
        0 => "未知(无匹配)".to_owned(),
        1 => match &hits[0] {
            Some(code) => code.clone(),
            None => "未知(原因码非法)".to_owned(),
        },
        count => format!("未知(日志歧义:count={count})"),
    }
}

/// 取字段值：令牌须精确以 `{name}=` 起头，值原样交调用方校验。
fn field_value<'a>(token: &'a str, name: &str) -> Option<&'a str> {
    token.strip_prefix(name)?.strip_prefix('=')
}

/// 布尔字段校验：仅接受 `true`/`false` 字面量。
fn parse_bool_field(token: &str, name: &str) -> Option<bool> {
    match field_value(token, name)? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// 可选布尔字段校验：仅接受 `true`/`false`/`none` 字面量。
fn parse_opt_bool_field(token: &str, name: &str) -> Option<Option<bool>> {
    match field_value(token, name)? {
        "true" => Some(Some(true)),
        "false" => Some(Some(false)),
        "none" => Some(None),
        _ => None,
    }
}

/// 无符号数字段校验：须纯数字且可解析为 `u32`；`none` 仅可选字段接受。
fn parse_u32_field(token: &str, name: &str, allow_none: bool) -> Option<Option<u32>> {
    let value = field_value(token, name)?;
    if allow_none && value == "none" {
        return Some(None);
    }
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Some(value.parse().ok()?))
}

/// 严格形状解析一行同次交互诊断：
/// `[{digits}] auto_fit probe interaction window={serial} detail={code} complete={bool} gui_present={bool} in_move_size={bool|none} focused={bool|none} caret_visible={bool|none} last_input_age_ms={u32|none} typing_idle_ms={u32}`。
/// 任一字段不合格式整行作废；摘要由已校验值重组，绝不回显原始行。
fn parse_interaction_line(line: &str) -> Option<(u64, String)> {
    let line = line.trim_end_matches(['\r', '\n']);
    let after_bracket = line.strip_prefix('[')?;
    let (stamp, rest) = after_bracket.split_once(']')?;
    if stamp.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let after_window = rest.strip_prefix(" auto_fit probe interaction window=")?;
    let tokens: Vec<&str> = after_window.split(' ').collect();
    if tokens.len() != 9 || tokens[0].is_empty() || !tokens[0].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let serial: u64 = tokens[0].parse().ok()?;
    let detail = field_value(tokens[1], "detail")?;
    if !adaptive_wm::ipc::error::is_stable_code(detail) {
        return None;
    }
    let complete = parse_bool_field(tokens[2], "complete")?;
    let gui_present = parse_bool_field(tokens[3], "gui_present")?;
    let in_move_size = parse_opt_bool_field(tokens[4], "in_move_size")?;
    let focused = parse_opt_bool_field(tokens[5], "focused")?;
    let caret_visible = parse_opt_bool_field(tokens[6], "caret_visible")?;
    let age = parse_u32_field(tokens[7], "last_input_age_ms", true)?;
    let typing_idle = parse_u32_field(tokens[8], "typing_idle_ms", false)??;
    let opt_bool = |value: Option<bool>| match value {
        Some(flag) => flag.to_string(),
        None => "none".to_owned(),
    };
    let age_text = match age {
        Some(number) => number.to_string(),
        None => "none".to_owned(),
    };
    Some((
        serial,
        format!(
            "detail={detail} complete={complete} gui_present={gui_present} in_move_size={} focused={} caret_visible={} last_input_age_ms={age_text} typing_idle_ms={typing_idle}",
            opt_bool(in_move_size),
            opt_bool(focused),
            opt_bool(caret_visible)
        ),
    ))
}

/// 按 `(标记, serial)` 关联本轮片段内的同次交互诊断行（脱敏摘要）。
/// 缺失、不可读或零匹配统一标无匹配；两条以上标歧义，绝不取首条或末条。
fn probe_interaction_for(root: &Path, mark: u64, serial: u64) -> String {
    let mut hits: Vec<String> = Vec::new();
    if let Some(bytes) = read_slice(root, mark) {
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            let Some((line_serial, summary)) = parse_interaction_line(line) else {
                continue;
            };
            if line_serial == serial {
                hits.push(summary);
            }
        }
    }
    match hits.len() {
        0 => "未知(无匹配)".to_owned(),
        1 => hits.into_iter().next().expect("恰一条已由长度保证"),
        count => format!("未知(日志歧义:count={count})"),
    }
}

/// 发现期交互信号的脱敏格式化（仅布尔与毫秒数，缺失标「未知」）。
pub(super) fn format_signals(signals: &InteractionSignals) -> String {
    let gui = match signals.gui {
        Some(g) => format!(
            "in_move_size={},focused={},caret_visible={}",
            g.in_move_size, g.focused, g.caret_visible
        ),
        None => "未知".to_owned(),
    };
    let age = match signals.last_input_age_ms {
        Some(ms) => ms.to_string(),
        None => "未知".to_owned(),
    };
    format!(
        "complete={};gui={};last_input_age_ms={}",
        signals.signals_complete, gui, age
    )
}

impl Ctx {
    /// 当前日志字节偏移标记：每轮建窗前记录，防重启后序号重计串轮。
    pub(crate) fn log_mark(&self) -> u64 {
        log_mark_for(self.guard.path())
    }

    /// 只读本轮标记之后新增的日志片段，按 `serial` 关联探针跳过原因。
    pub(crate) fn probe_reason(&self, mark: u64, serial: u64, outcome_reason: &str) -> String {
        probe_reason_for(self.guard.path(), mark, serial, outcome_reason)
    }

    /// 只读同一片段内的同次交互诊断行，按 `serial` 关联脱敏摘要。
    pub(crate) fn probe_interaction(&self, mark: u64, serial: u64) -> String {
        probe_interaction_for(self.guard.path(), mark, serial)
    }
}
