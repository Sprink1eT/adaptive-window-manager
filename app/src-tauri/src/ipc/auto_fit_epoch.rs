use crate::ipc::error::IpcError;
use serde::Deserialize;

/// 查询允许旧空请求；新文档必须提交其注入代次，不得由旧文档领取新代。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetAutoFitToastStateRequest {
    #[serde(default, deserialize_with = "super::deserialize_present")]
    pub surface_epoch: Option<String>,
}

impl GetAutoFitToastStateRequest {
    pub fn validate(&self) -> Result<(), IpcError> {
        if self
            .surface_epoch
            .as_ref()
            .is_some_and(|epoch| !valid_surface_epoch(epoch))
        {
            return Err(IpcError::invalid_argument(
                "request",
                "invalid_request_shape",
            ));
        }
        Ok(())
    }
}

pub(super) fn valid_surface_epoch(epoch: &str) -> bool {
    epoch.len() == 32
        && epoch
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
