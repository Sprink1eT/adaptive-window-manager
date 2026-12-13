//! 提权窗口检测的纯逻辑：完整性级别与 UIPI 拦截判定。
//!
//! 真实判定依据是完整性级别（SID 末位子权威 RID）与 `TokenUIAccess`，
//! 而非旧版的管理员布尔值：本进程 High 时面对 System 仍被 UIPI 拒绝，
//! 本进程 Low 时面对未提权 Medium 同样被拒，同级下目标带 UIAccess
//! 而本进程不带时也会被拦。本模块只做比较，不碰任何平台 API，
//! 平台读取留在 `wm-win`，这样每个旧版反例都能脱离真实窗口单测。

/// Windows 强制完整性级别 RID（SID 末位子权威值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IntegrityLevel(u32);

impl IntegrityLevel {
    pub const UNTRUSTED: Self = Self(0x0000);
    pub const LOW: Self = Self(0x1000);
    pub const MEDIUM: Self = Self(0x2000);
    pub const MEDIUM_PLUS: Self = Self(0x2100);
    pub const HIGH: Self = Self(0x3000);
    pub const SYSTEM: Self = Self(0x4000);
    pub const PROTECTED_PROCESS: Self = Self(0x5000);

    pub const fn from_rid(rid: u32) -> Self {
        Self(rid)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    /// 稳定短名，未知 RID 归 `custom`，供日志与真机示例打印。
    pub const fn tier_name(self) -> &'static str {
        match self.0 {
            0x0000 => "untrusted",
            0x1000 => "low",
            0x2000 => "medium",
            0x2100 => "medium_plus",
            0x3000 => "high",
            0x4000 => "system",
            0x5000 => "protected_process",
            _ => "custom",
        }
    }
}

/// 一个进程读到的权限快照：完整性级别加 UIAccess 标志。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessPrivilege {
    pub integrity: IntegrityLevel,
    pub ui_access: bool,
}

/// 纯 UIPI 拦截判定：目标完整性级别高于本进程，或同级但目标具 UIAccess 而本进程不具。
pub const fn is_uipi_blocked(
    self_privilege: ProcessPrivilege,
    target_privilege: ProcessPrivilege,
) -> bool {
    // 完整性级别优先：低级带 UIAccess 也不能操作高级窗口；仅同级时才比 UIAccess。
    target_privilege.integrity.0 > self_privilege.integrity.0
        || (target_privilege.integrity.0 == self_privilege.integrity.0
            && target_privilege.ui_access
            && !self_privilege.ui_access)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn privilege(integrity: IntegrityLevel, ui_access: bool) -> ProcessPrivilege {
        ProcessPrivilege {
            integrity,
            ui_access,
        }
    }

    #[test]
    fn 级别短名与编号互转() {
        for (level, name, raw) in [
            (IntegrityLevel::UNTRUSTED, "untrusted", 0x0000),
            (IntegrityLevel::LOW, "low", 0x1000),
            (IntegrityLevel::MEDIUM, "medium", 0x2000),
            (IntegrityLevel::MEDIUM_PLUS, "medium_plus", 0x2100),
            (IntegrityLevel::HIGH, "high", 0x3000),
            (IntegrityLevel::SYSTEM, "system", 0x4000),
            (
                IntegrityLevel::PROTECTED_PROCESS,
                "protected_process",
                0x5000,
            ),
        ] {
            assert_eq!(level.tier_name(), name);
            assert_eq!(level.raw(), raw);
            assert_eq!(IntegrityLevel::from_rid(raw), level);
        }
        assert_eq!(IntegrityLevel::from_rid(0x1234).tier_name(), "custom");
    }

    #[test]
    fn 完整性级别高低决定拦截() {
        let medium = privilege(IntegrityLevel::MEDIUM, false);
        let high = privilege(IntegrityLevel::HIGH, false);
        // Medium 本进程面对 High 目标被拦；同级与低级目标可写。
        assert!(is_uipi_blocked(medium, high));
        assert!(!is_uipi_blocked(high, high));
        assert!(!is_uipi_blocked(high, medium));
        assert!(!is_uipi_blocked(medium, medium));
    }

    #[test]
    fn 旧版反例一_本进程提权仍拦系统级() {
        // 旧版本进程已提权就放行一切，会漏掉 High 面对 System/PPL。
        let high = privilege(IntegrityLevel::HIGH, false);
        assert!(is_uipi_blocked(
            high,
            privilege(IntegrityLevel::SYSTEM, false)
        ));
        assert!(is_uipi_blocked(
            high,
            privilege(IntegrityLevel::PROTECTED_PROCESS, false)
        ));
    }

    #[test]
    fn 旧版反例二_低完整性面对中完整性被拦() {
        // 目标未提权（管理员令牌过滤后为 Medium），本进程 Low 仍被 UIPI 拒绝。
        assert!(is_uipi_blocked(
            privilege(IntegrityLevel::LOW, false),
            privilege(IntegrityLevel::MEDIUM, false)
        ));
    }

    #[test]
    fn 同级界面访问差异决定拦截() {
        let plain = privilege(IntegrityLevel::MEDIUM, false);
        let ui = privilege(IntegrityLevel::MEDIUM, true);
        // 同级下目标带 UIAccess、本进程不带 → 被拦；其余组合可写。
        assert!(is_uipi_blocked(plain, ui));
        assert!(!is_uipi_blocked(ui, ui));
        assert!(!is_uipi_blocked(ui, plain));
    }

    #[test]
    fn 低级带界面访问仍拦高级() {
        // 完整性级别优先于 UIAccess：Low+UIAccess 依然操作不了 Medium。
        assert!(is_uipi_blocked(
            privilege(IntegrityLevel::LOW, true),
            privilege(IntegrityLevel::MEDIUM, false)
        ));
    }
}
