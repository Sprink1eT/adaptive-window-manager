//! 隐藏创建的普通业务靶窗样式。
pub(crate) const BUSINESS_EX_STYLE: u32 = 0;
pub(crate) const BUSINESS_STYLE: u32 = 0x00CF_0000;

#[cfg(test)]
#[test]
fn business_target_role_matches_production_admission() {
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    assert_eq!(BUSINESS_EX_STYLE & (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW), 0);
    assert_eq!(BUSINESS_STYLE & (WS_CHILD | WS_VISIBLE), 0);
}
