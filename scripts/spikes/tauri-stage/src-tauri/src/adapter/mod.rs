//! Windows 适配层：临时 ID → 已验证窗口、激活、前台确认、DWM 缩略图、只读 UIA。
//! 前端只能传临时 ID（MemberId），句柄只存在于这一层的注册表里。
pub mod activate;
pub mod icon;
pub mod preview;
pub mod registry;
pub mod uia;
pub mod winid;
