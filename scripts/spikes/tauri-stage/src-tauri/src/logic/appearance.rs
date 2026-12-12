//! 外观设置：只保存值并校验范围，不碰任何视图。状态只在本次 Demo 会话保留。
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    /// 极简：纯色填充，永远可用
    Minimal,
    /// 云母（窗口级背景材质）
    Mica,
    /// 玻璃（亚克力）
    Glass,
}

/// 坞的吸附位置：屏幕边缘（默认，原行为）/ 分组旁（贴当前分组前台成员窗口旁）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockAnchor {
    #[default]
    ScreenEdge,
    Group,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

pub const SPEED_RANGE: (f64, f64) = (0.5, 2.0);
pub const IDLE_OPACITY_RANGE: (f64, f64) = (0.2, 1.0);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppearanceSettings {
    pub material: Material,
    /// 动画速度倍率，1.0 = 令牌里的时长
    pub speed: f64,
    pub idle_opacity: f64,
    pub hover_preview: bool,
    pub wheel_switch: bool,
    pub theme: Theme,
    /// 减少动态效果：true 时动画时长归零（系统偏好也会在前端叠加）
    pub reduce_motion: bool,
    /// 吸附位置：默认屏幕边缘；其余外观项沿用本原型仅会话保存，该项单独落盘（见 session）
    #[serde(default)]
    pub dock_anchor: DockAnchor,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            material: Material::Minimal,
            speed: 1.0,
            idle_opacity: 0.55,
            hover_preview: true,
            wheel_switch: true,
            theme: Theme::Auto,
            reduce_motion: false,
            dock_anchor: DockAnchor::ScreenEdge,
        }
    }
}

impl AppearanceSettings {
    /// 合并前端发来的局部修改；非法值夹到范围内，未知字段忽略。返回是否有变化。
    pub fn apply_patch(&mut self, patch: &serde_json::Value) -> bool {
        let before = *self;
        let mut merged = serde_json::to_value(*self).unwrap_or_default();
        if let (Some(dst), Some(src)) = (merged.as_object_mut(), patch.as_object()) {
            for (k, v) in src {
                if dst.contains_key(k) {
                    dst.insert(k.clone(), v.clone());
                }
            }
        }
        if let Ok(next) = serde_json::from_value::<AppearanceSettings>(merged) {
            *self = next;
        }
        self.speed = self.speed.clamp(SPEED_RANGE.0, SPEED_RANGE.1);
        self.idle_opacity = self.idle_opacity.clamp(IDLE_OPACITY_RANGE.0, IDLE_OPACITY_RANGE.1);
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_changes_only_given_fields() {
        let mut s = AppearanceSettings::default();
        assert!(s.apply_patch(&json!({ "wheel_switch": false, "material": "mica" })));
        assert!(!s.wheel_switch && s.material == Material::Mica && s.hover_preview);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let mut s = AppearanceSettings::default();
        s.apply_patch(&json!({ "speed": 99.0, "idle_opacity": -1.0 }));
        assert_eq!((s.speed, s.idle_opacity), (SPEED_RANGE.1, IDLE_OPACITY_RANGE.0));
    }

    #[test]
    fn anchor_patch_and_invalid_value() {
        let mut s = AppearanceSettings::default();
        assert!(s.apply_patch(&json!({ "dock_anchor": "group" })));
        assert_eq!(s.dock_anchor, DockAnchor::Group);
        assert!(s.apply_patch(&json!({ "dock_anchor": "screen_edge" })));
        assert_eq!(s.dock_anchor, DockAnchor::ScreenEdge);
        // 非法吸附值整份补丁被忽略，不改默认值（与现有 apply_patch 的口径一致）
        assert!(!s.apply_patch(&json!({ "dock_anchor": "top" })));
        assert_eq!(s.dock_anchor, DockAnchor::ScreenEdge);
    }

    #[test]
    fn invalid_or_unknown_patch_is_ignored() {
        let mut s = AppearanceSettings::default();
        assert!(!s.apply_patch(&json!({ "material": "neon", "nope": 1 })));
        assert_eq!(s, AppearanceSettings::default());
    }
}
