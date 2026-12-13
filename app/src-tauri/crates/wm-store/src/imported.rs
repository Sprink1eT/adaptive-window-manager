//! 从旧库导入的尺寸配置与尺寸包络（字段逐列对齐旧 `store.py` 的两张表）。
//! 单独成文件是因为这两组结构只被导入路径与列表读取使用，与设置枚举无关。

/// 从旧版 `profiles` 表导入的尺寸配置（字段与旧表逐列对齐，供 M3 读取）。
/// `title_rule` 的空串按旧版编码还原为 `None`（旧版用空串存“不按标题细分”）。
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedProfile {
    pub process_name: String,
    pub class_name: String,
    pub title_rule: Option<String>,
    pub res_w: i32,
    pub res_h: i32,
    pub dpi: i32,
    pub source: String,
    pub width: i32,
    pub height: i32,
    pub anchor: String,
    pub score: Option<f64>,
    pub updated_at: f64,
}

/// 从旧版 `envelopes` 表导入的尺寸包络（字段与旧表逐列对齐，供 M4 读取）。
/// `tiers_json` 原样保留旧版文本，避免导入时改写档位语义。
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedEnvelope {
    pub app_id: String,
    pub tiers_json: String,
    pub height_rule: String,
    pub source: String,
    pub min_width: i32,
    pub min_height: i32,
    pub saturation_width: Option<i32>,
    pub aspect_ratio: Option<f64>,
    pub dpi: i32,
    pub updated_at: f64,
}
