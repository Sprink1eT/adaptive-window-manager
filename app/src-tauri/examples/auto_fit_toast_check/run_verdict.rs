//! 验收对外退出码。清退协议内部状态不直接暴露给调用者。
pub(crate) const PASS: i32 = 0;
pub(crate) const FAIL: i32 = 1;
pub(crate) const UNVERIFIED: i32 = 2;
// 缺少业务证据但仍可尝试常规清退。2 在退出协议内表示清退本身没有证据。
pub(crate) const PHASE_UNVERIFIED: i32 = 4;

pub(crate) fn after_cleanup(phase: i32) -> i32 {
    match phase {
        PASS | FAIL => phase,
        _ => UNVERIFIED,
    }
}

pub(crate) fn timeout() -> (&'static str, i32) {
    ("UNVERIFIED reason=run_timeout", UNVERIFIED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 清退后保留三种退出码() {
        assert_eq!(after_cleanup(PASS), 0);
        assert_eq!(after_cleanup(FAIL), 1);
        assert_eq!(after_cleanup(PHASE_UNVERIFIED), 2);
        assert_eq!(after_cleanup(UNVERIFIED), 2);
    }

    #[test]
    fn 总超时属于缺证且退出码可区分() {
        let (message, code) = timeout();
        assert_eq!(
            (message, code),
            ("UNVERIFIED reason=run_timeout", UNVERIFIED)
        );
        assert_ne!(code, PASS);
        assert_ne!(code, FAIL);
    }
}
