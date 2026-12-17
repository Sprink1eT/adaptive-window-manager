//! 应用身份转键（#232）：商店包应用的安装路径带版本号，按路径成键会在升级后
//! 失配。这里把 `native` 从真实窗口所属进程读到的身份转成不透明 `AppKey`。
//! 本文件是纯函数，不触碰进程、文件系统与日志；原始读数随调用结束丢弃。

use super::{app_key_from_executable_path, hash_normalized_path, AppKey};

/// 系统规定的应用用户模型 ID 上限（`APPLICATION_USER_MODEL_ID_MAX_LENGTH` 为 130，
/// 含结尾 0），即最多 129 个可见字符。
const AUMID_MAX_CHARS: usize = 129;

/// 包应用键的域前缀：规范化路径必含 `\`，而合规 AUMID 不含，二者输入域不相交。
const PACKAGED_DOMAIN: &str = "aumid:";

/// 窗口所属进程的应用身份读数（只活在 `native` 的局部变量里）。
#[derive(Clone, Copy, Debug)]
pub(super) enum ProcessAppReading<'a> {
    /// 进程带包应用身份：`aumid` 为「包族名!应用 ID」，`image_path` 为当下完整路径。
    Packaged { aumid: &'a str, image_path: &'a str },
    /// 未打包，或包内进程没有应用身份：只能按完整路径成键（沿用旧行为）。
    Unpackaged { image_path: &'a str },
}

/// 读数转键；无法核实时返回 `None`（上层按身份不明跳过）。
///
/// 包应用只认系统给出的应用身份：它不含版本号，又带发布者哈希与包内应用 ID，
/// 因此跨版本稳定且不会让异包或同包异应用串用。未脱离身份启动的子进程会
/// 继承父应用 AUMID，所以再混入当下可执行文件名（跨版本不变）区分程序。
/// 身份或当下路径不合规时直接拒绝，绝不退回路径、文件名或去版本路径去猜。
pub(super) fn app_key_from_reading(reading: ProcessAppReading<'_>) -> Option<AppKey> {
    match reading {
        ProcessAppReading::Unpackaged { image_path } => app_key_from_executable_path(image_path),
        ProcessAppReading::Packaged { aumid, image_path } => {
            let normalized = normalize_aumid(aumid)?;
            // 旧路径键只取同一进程当下的完整路径，供上层一次性迁移旧记录。
            let legacy = app_key_from_executable_path(image_path)?;
            let program = image_path
                .rsplit(['\\', '/'])
                .next()
                .filter(|name| !name.is_empty())?
                .to_lowercase();
            let (first, second) =
                hash_normalized_path(&format!("{PACKAGED_DOMAIN}{normalized}|{program}"));
            Some(AppKey {
                text: format!("app_{first:016x}{second:016x}"),
                legacy: Some(legacy.text),
            })
        }
    }
}

/// 校验并小写折叠 AUMID：恰好一个 `!`，族名形如「名称_发布者 ID」，两侧非空，
/// 仅允许包清单可用的可见 ASCII 字符。Windows 比较包族名与应用 ID 不分大小写。
fn normalize_aumid(aumid: &str) -> Option<String> {
    if aumid.is_empty() || aumid.chars().count() > AUMID_MAX_CHARS {
        return None;
    }
    let (family, app) = aumid.split_once('!')?;
    if app.is_empty() || app.contains('!') {
        return None;
    }
    let (name, publisher) = family.rsplit_once('_')?;
    if name.is_empty() || publisher.is_empty() {
        return None;
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    if !family.chars().all(allowed) || !app.chars().all(allowed) {
        return None;
    }
    Some(aumid.to_ascii_lowercase())
}
