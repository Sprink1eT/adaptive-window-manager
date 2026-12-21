use serde::{Deserialize, Serialize};

/// 设置 v1。后续加字段走次版本加法变更。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub window_background: super::types::WindowBackground,
    pub motion_level: super::types::MotionLevel,
    #[serde(default, skip_serializing_if = "is_unseen_onboarding")]
    pub auto_fit_onboarding: AutoFitOnboarding,
}

fn is_unseen_onboarding(value: &AutoFitOnboarding) -> bool {
    *value == AutoFitOnboarding::Unseen
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitOnboarding {
    #[default]
    Unseen,
    KeptOff,
    Enabled,
}
