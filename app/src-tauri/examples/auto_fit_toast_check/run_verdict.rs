//! 验收对外退出码。清退协议内部状态不直接暴露给调用者。
pub(crate) const PASS: i32 = 0;
pub(crate) const FAIL: i32 = 1;
pub(crate) const UNVERIFIED: i32 = 2;

pub(crate) fn timeout() -> (&'static str, i32) {
    ("FAIL code=run_timeout", FAIL)
}

#[cfg(test)]
mod tests {
    use super::*;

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
