//! 提示窗高度扩展的线缆形状（77 号契约）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auto_fit_auth::reject_forbidden_fields;
use super::error::IpcError;

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SurfaceEpoch(String);

impl TryFrom<String> for SurfaceEpoch {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value))
        } else {
            Err("invalid surface epoch")
        }
    }
}

impl From<SurfaceEpoch> for String {
    fn from(value: SurfaceEpoch) -> Self {
        value.0
    }
}

/// 缺省表示旧后端，序列化为 null 则不是兼容形状。
pub(crate) fn deserialize_present_epoch<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SurfaceEpoch>, D::Error> {
    SurfaceEpoch::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReportToastSurfaceHeightRequest {
    pub session_id: String,
    pub surface_epoch: SurfaceEpoch,
    pub last_toast_seq: u64,
    pub last_revision: u64,
    pub layout_seq: u64,
    pub content_height: i32,
}

impl ReportToastSurfaceHeightRequest {
    pub(crate) fn parse(value: Value) -> Result<Self, IpcError> {
        let invalid = || IpcError::invalid_argument("request", "invalid_request_shape");
        if !value.is_object() {
            return Err(invalid());
        }
        reject_forbidden_fields(&value).map_err(|_| invalid())?;
        let request: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        if request.session_id.is_empty()
            || request.content_height < 1
            || [
                request.last_toast_seq,
                request.last_revision,
                request.layout_seq,
            ]
            .into_iter()
            .any(|sequence| !(1..=MAX_SAFE_INTEGER).contains(&sequence))
        {
            return Err(invalid());
        }
        Ok(request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastHeightResult {
    Applied,
    Limited,
    StaleState,
    Inactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportToastSurfaceHeightResponse {
    pub result: ToastHeightResult,
}
