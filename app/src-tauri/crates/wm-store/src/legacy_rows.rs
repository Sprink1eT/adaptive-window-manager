//! 旧 `profiles`/`envelopes` 行的逐行验证（纯转换，不开连接、不落库）。

use rusqlite::types::ValueRef;
use rusqlite::Row;

use crate::imported::{ImportedEnvelope, ImportedProfile};

/// 旧 `profiles` 表的合法来源值（旧 `ProfileSource`）。
const PROFILE_SOURCES: &[&str] = &["auto", "manual"];
/// 旧 `profiles` 表的合法锚点值（旧 `Anchor`）。
const PROFILE_ANCHORS: &[&str] = &["keep", "center", "left"];
/// 旧 `envelopes` 表的合法高度规则（旧 `HeightRule`）。
const HEIGHT_RULES: &[&str] = &["aspect", "free", "bound", "fixed"];
/// 旧 `envelopes` 表的合法来源值（旧 `EnvelopeSource`）。
const ENVELOPE_SOURCES: &[&str] = &["measured", "preset", "estimated"];

/// 把一行旧 `profiles` 值验证成强类型记录；任一字段非法即整行拒绝。
/// 旧 `_row_to_profile` 对未知枚举/非数值都会抛错，这里逐项显式检查后才放行。
pub(crate) fn row_to_profile(row: &Row<'_>) -> Result<ImportedProfile, ()> {
    // 借用原始值，在文本字段校验时显式处理非法 UTF-8。
    let values: Vec<ValueRef<'_>> = (0..12)
        .map(|i| row.get_ref(i))
        .collect::<Result<_, _>>()
        .map_err(|_| ())?;
    let texts: Vec<String> = values
        .iter()
        .enumerate()
        .filter(|(i, _)| matches!(i, 0 | 1 | 2 | 6 | 9))
        .map(|(_, v)| as_text(v))
        .collect::<Result<_, _>>()?;
    // texts 顺序：process_name, class_name, title_rule, source, anchor。
    let score = match &values[10] {
        ValueRef::Null => None,
        other => Some(as_f64(other)?),
    };
    let updated_at = as_f64(&values[11])?;
    let profile = ImportedProfile {
        process_name: texts[0].clone(),
        class_name: texts[1].clone(),
        title_rule: if texts[2].is_empty() {
            None
        } else {
            Some(texts[2].clone())
        },
        res_w: as_positive_i32(&values[3])?,
        res_h: as_positive_i32(&values[4])?,
        dpi: as_positive_i32(&values[5])?,
        source: texts[3].clone(),
        width: as_positive_i32(&values[7])?,
        height: as_positive_i32(&values[8])?,
        anchor: texts[4].clone(),
        score,
        updated_at,
    };
    if profile.process_name.trim().is_empty()
        || !PROFILE_SOURCES.contains(&profile.source.as_str())
        || !PROFILE_ANCHORS.contains(&profile.anchor.as_str())
        || !updated_at.is_finite()
        || updated_at < 0.0
        || profile.score.is_some_and(|s| !s.is_finite())
    {
        return Err(());
    }
    Ok(profile)
}

/// 把一行旧 `envelopes` 值验证成强类型记录（`tiers_json` 结构一并验证，
/// 因为 M4 的求解器会按旧 `_row_to_envelope` 的方式解析它）。
pub(crate) fn row_to_envelope(row: &Row<'_>) -> Result<ImportedEnvelope, ()> {
    let values: Vec<ValueRef<'_>> = (0..10)
        .map(|i| row.get_ref(i))
        .collect::<Result<_, _>>()
        .map_err(|_| ())?;
    let tiers_json = as_text(&values[1])?;
    validate_tiers_json(&tiers_json)?;
    let saturation_width = match &values[6] {
        ValueRef::Null => None,
        other => Some(as_positive_i32(other)?),
    };
    let aspect_ratio = match &values[7] {
        ValueRef::Null => None,
        other => {
            let ratio = as_f64(other)?;
            if !ratio.is_finite() || ratio <= 0.0 {
                return Err(());
            }
            Some(ratio)
        }
    };
    let updated_at = as_f64(&values[9])?;
    let envelope = ImportedEnvelope {
        app_id: as_text(&values[0])?,
        tiers_json,
        height_rule: as_text(&values[2])?,
        source: as_text(&values[3])?,
        min_width: as_positive_i32(&values[4])?,
        min_height: as_positive_i32(&values[5])?,
        saturation_width,
        aspect_ratio,
        dpi: as_positive_i32(&values[8])?,
        updated_at,
    };
    if envelope.app_id.trim().is_empty()
        || !HEIGHT_RULES.contains(&envelope.height_rule.as_str())
        || !ENVELOPE_SOURCES.contains(&envelope.source.as_str())
        || !updated_at.is_finite()
        || updated_at < 0.0
    {
        return Err(());
    }
    Ok(envelope)
}

/// 验证 `tiers_json` 是数组且每档含正整数宽高（旧解析器必填三键，
/// `label` 缺省空串、`quality` 缺省 1.0——存在时类型不对同样算坏行）。
fn validate_tiers_json(text: &str) -> Result<(), ()> {
    let parsed: serde_json::Value = serde_json::from_str(text).map_err(|_| ())?;
    let tiers = parsed.as_array().ok_or(())?;
    for tier in tiers {
        let obj = tier.as_object().ok_or(())?;
        for key in ["width", "min_height", "max_height"] {
            let value = obj.get(key).and_then(serde_json::Value::as_i64).ok_or(())?;
            if value <= 0 || i32::try_from(value).is_err() {
                return Err(());
            }
        }
        if let Some(label) = obj.get("label") {
            if !label.is_string() {
                return Err(());
            }
        }
        if let Some(quality) = obj.get("quality") {
            let q = quality.as_f64().ok_or(())?;
            if !q.is_finite() {
                return Err(());
            }
        }
    }
    Ok(())
}

/// SQLite 值必须是 TEXT 才算文本字段（整数/NULL 都不接受，
/// 与旧版 `str(row[...])` 之外按枚举取值失败的行语义对齐）。
fn as_text(value: &ValueRef<'_>) -> Result<String, ()> {
    match value {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| ()),
        _ => Err(()),
    }
}

/// SQLite 值取有限浮点（INTEGER 也接受，旧库 REAL 列可能存回整数）。
fn as_f64(value: &ValueRef<'_>) -> Result<f64, ()> {
    match value {
        ValueRef::Integer(i) => Ok(*i as f64),
        ValueRef::Real(r) => Ok(*r),
        _ => Err(()),
    }
}

/// SQLite 值取正的 `i32`（尺寸/DPI 语义要求为正，溢出同样拒绝）。
fn as_positive_i32(value: &ValueRef<'_>) -> Result<i32, ()> {
    let raw = match value {
        ValueRef::Integer(i) => *i,
        _ => return Err(()),
    };
    let narrowed = i32::try_from(raw).map_err(|_| ())?;
    if narrowed <= 0 {
        return Err(());
    }
    Ok(narrowed)
}
