//! PMv2 判定与清单核验纯逻辑（任务 84a1）。清单已声明 PMv2 与被垫片
//! 锁定返回同码 `0x80070005`，故按回读级别判定，未知按 Fail-Closed。

/// 实际 DPI 感知级别（绑定层查询后喂入）；仅 PMv2 算通过。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DpiAwarenessLevel {
    Unaware,
    SystemAware,
    PerMonitorAware,
    PerMonitorAwareV2,
    UnawareGdiScaled,
    Unknown,
}

impl DpiAwarenessLevel {
    /// 稳定蛇形码，供日志字段使用。
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Unaware => "unaware",
            Self::SystemAware => "system_aware",
            Self::PerMonitorAware => "per_monitor_aware",
            Self::PerMonitorAwareV2 => "per_monitor_aware_v2",
            Self::UnawareGdiScaled => "unaware_gdi_scaled",
            Self::Unknown => "unknown",
        }
    }

    /// 仅 PMv2 返回 true。
    pub const fn is_pm_v2(&self) -> bool {
        matches!(self, Self::PerMonitorAwareV2)
    }
}

/// 一次 PMv2 初始化的结果分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DpiInitOutcome {
    ConfiguredNow,
    AlreadyConfigured,
    Degraded,
    FailedUnknown,
}

impl DpiInitOutcome {
    /// 稳定蛇形码，供日志字段使用。
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ConfiguredNow => "configured_now",
            Self::AlreadyConfigured => "already_configured",
            Self::Degraded => "degraded",
            Self::FailedUnknown => "failed_unknown",
        }
    }
}

/// 一次初始化尝试的核验报告：原始 HRESULT + 回读级别 + 分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpiInitReport {
    pub set_hresult: u32,
    pub actual_level: DpiAwarenessLevel,
    pub outcome: DpiInitOutcome,
}

/// 由设置结果与回读级别推导报告：先看级别，未知失败、非 PMv2 降级。
pub const fn evaluate_dpi_init(set_hresult: u32, actual_level: DpiAwarenessLevel) -> DpiInitReport {
    let outcome = match (actual_level, set_hresult) {
        (DpiAwarenessLevel::Unknown, _) => DpiInitOutcome::FailedUnknown,
        (DpiAwarenessLevel::PerMonitorAwareV2, 0) => DpiInitOutcome::ConfiguredNow,
        (DpiAwarenessLevel::PerMonitorAwareV2, _) => DpiInitOutcome::AlreadyConfigured,
        _ => DpiInitOutcome::Degraded,
    };
    DpiInitReport {
        set_hresult,
        actual_level,
        outcome,
    }
}

impl DpiInitReport {
    /// 已核验 PMv2 当且仅当回读级别就是 PMv2。
    pub const fn is_pm_v2_verified(&self) -> bool {
        self.actual_level.is_pm_v2()
    }

    /// 稳定匿名日志字段，不含路径/标题等隐私信息。
    pub fn format_log_fields(&self) -> String {
        format!(
            "pmv2_verified={} dpi_level={} dpi_outcome={} dpi_hresult=0x{:08x}",
            self.is_pm_v2_verified(),
            self.actual_level.as_str(),
            self.outcome.as_str(),
            self.set_hresult
        )
    }
}

/// 清单是否在闭合的 `dpiAwareness` 元素内精确声明 `PerMonitorV2`
///（纯字符串解析：剥注释、忽略大小写/前缀、按逗号拆分精确比对）。
pub fn manifest_declares_pm_v2(manifest_xml: &str) -> bool {
    let xml = strip_xml_comments(manifest_xml);
    let bytes = xml.as_bytes();
    let mut search_from = 0;
    while let Some(lt) = find_from(&xml, '<', search_from) {
        if matches!(bytes.get(lt + 1), Some(b'/' | b'?' | b'!')) {
            search_from = lt + 1; // 闭标签/声明/指令不是开标签
            continue;
        }
        let name_start = lt + 1;
        let name_end = tag_name_end(bytes, name_start);
        if !local_name_eq(&xml[name_start..name_end], "dpiAwareness") {
            search_from = lt + 1;
            continue;
        }
        let Some(gt) = find_from(&xml, '>', name_end) else {
            return false;
        };
        if bytes[gt - 1] == b'/' {
            search_from = gt + 1; // 自闭合空元素无声明值
            continue;
        }
        let Some((content_end, after)) = find_closing_tag(&xml, gt + 1) else {
            return false;
        };
        let content = &xml[gt + 1..content_end];
        if content
            .split(',')
            .any(|t| t.trim().eq_ignore_ascii_case("PerMonitorV2"))
        {
            return true;
        }
        search_from = after;
    }
    false
}

/// 剥除 XML 注释段，防止注释内假标签被误判；未闭合注释吞掉其后文本。
fn strip_xml_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find("-->") {
            Some(end) => rest = &after[end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn find_closing_tag(xml: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = xml.as_bytes();
    let mut cursor = from;
    while let Some(lt) = find_from(xml, '<', cursor) {
        if bytes.get(lt + 1) != Some(&b'/') {
            cursor = lt + 1;
            continue;
        }
        let name_start = lt + 2;
        let name_end = tag_name_end(bytes, name_start);
        if !local_name_eq(&xml[name_start..name_end], "dpiAwareness") {
            cursor = lt + 1;
            continue;
        }
        return find_from(xml, '>', name_end).map(|gt| (lt, gt + 1));
    }
    None
}

fn tag_name_end(bytes: &[u8], start: usize) -> usize {
    let is_end = |b: &u8| matches!(b, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n');
    bytes[start..]
        .iter()
        .position(is_end)
        .map_or(bytes.len(), |o| start + o)
}

fn local_name_eq(tag_name: &str, local: &str) -> bool {
    let name = tag_name.split(':').next_back().unwrap_or_default();
    name.eq_ignore_ascii_case(local)
}

fn find_from(xml: &str, needle: char, from: usize) -> Option<usize> {
    xml.get(from..)?.find(needle).map(|o| from + o)
}

#[cfg(test)]
mod tests {
    use super::DpiAwarenessLevel::*;
    use super::DpiInitOutcome::*;
    use super::{evaluate_dpi_init, manifest_declares_pm_v2};

    const ACCESS_DENIED: u32 = 0x8007_0005;

    #[test]
    fn 稳定码与标记() {
        let levels = [
            (Unaware, "unaware", false),
            (SystemAware, "system_aware", false),
            (PerMonitorAware, "per_monitor_aware", false),
            (PerMonitorAwareV2, "per_monitor_aware_v2", true),
            (UnawareGdiScaled, "unaware_gdi_scaled", false),
            (Unknown, "unknown", false),
        ];
        for (level, code, is_v2) in levels {
            assert_eq!((level.as_str(), level.is_pm_v2()), (code, is_v2));
        }
        assert_eq!(ConfiguredNow.as_str(), "configured_now");
        assert_eq!(AlreadyConfigured.as_str(), "already_configured");
        assert_eq!(Degraded.as_str(), "degraded");
        assert_eq!(FailedUnknown.as_str(), "failed_unknown");
    }

    #[test]
    fn 同码被拒实际级别决定已配置或降级() {
        let by_manifest = evaluate_dpi_init(ACCESS_DENIED, PerMonitorAwareV2);
        assert_eq!(by_manifest.outcome, AlreadyConfigured);
        assert!(by_manifest.is_pm_v2_verified());
        let by_shim = evaluate_dpi_init(ACCESS_DENIED, SystemAware);
        assert_eq!(by_shim.outcome, Degraded);
        assert!(!by_shim.is_pm_v2_verified());
    }

    #[test]
    fn 成功非_pm_v2_降级且未知一律失败() {
        let cases = [
            (0, PerMonitorAwareV2, ConfiguredNow, true),
            (0, Unaware, Degraded, false),
            (0, PerMonitorAware, Degraded, false),
            (ACCESS_DENIED, UnawareGdiScaled, Degraded, false),
            (0, Unknown, FailedUnknown, false),
            (ACCESS_DENIED, Unknown, FailedUnknown, false),
        ];
        for (hresult, level, outcome, verified) in cases {
            let report = evaluate_dpi_init(hresult, level);
            assert_eq!(report.outcome, outcome);
            assert_eq!(report.is_pm_v2_verified(), verified);
            assert_eq!((report.set_hresult, report.actual_level), (hresult, level));
        }
    }

    #[test]
    fn 日志字段格式稳定() {
        let log = |h, l| evaluate_dpi_init(h, l).format_log_fields();
        assert_eq!(
            log(ACCESS_DENIED, PerMonitorAwareV2),
            "pmv2_verified=true dpi_level=per_monitor_aware_v2 dpi_outcome=already_configured dpi_hresult=0x80070005"
        );
        assert_eq!(
            log(0, Unaware),
            "pmv2_verified=false dpi_level=unaware dpi_outcome=degraded dpi_hresult=0x00000000"
        );
        assert_eq!(
            log(ACCESS_DENIED, Unknown),
            "pmv2_verified=false dpi_level=unknown dpi_outcome=failed_unknown dpi_hresult=0x80070005"
        );
    }

    #[test]
    fn 清单声明正例() {
        let cases = [
            "<dpiAwareness>PerMonitorV2</dpiAwareness>",
            "<dpiAwareness xmlns=\"urn:example\">PerMonitorV2, PerMonitor</dpiAwareness>",
            "<asmv3:dpiAwareness>permonitorv2</asmv3:dpiAwareness>",
            "<DPIAWARENESS> PerMonitorV2 , System </DPIAWARENESS>",
            "<dpiAwareness>\n\tPerMonitorV2\n</dpiAwareness>",
            "<assembly><dpiAwareness>System,PerMonitorV2</dpiAwareness></assembly>",
        ];
        for xml in cases {
            assert!(manifest_declares_pm_v2(xml), "应为声明: {xml}");
        }
    }

    #[test]
    fn 清单非声明反例() {
        let cases = [
            "",
            "<dpiAwareness>PerMonitor</dpiAwareness>",
            "<dpiAwareness>System</dpiAwareness>",
            "<dpiAwareness>NotPerMonitorV2</dpiAwareness>",
            "<dpiAwareness>PerMonitorV2x</dpiAwareness>",
            "PerMonitorV2",
            "<dpiAwareness>PerMonitorV2",
            "<dpiAwareness>PerMonitorV2</dpiAwareness",
            "<dpiAwareness/>",
            "<!-- <dpiAwareness>PerMonitorV2</dpiAwareness> -->",
            "<dpiAwareness><!-- PerMonitorV2 --></dpiAwareness>",
            "<dpiAwareness note=\"PerMonitorV2\">System</dpiAwareness>",
            "<other>PerMonitorV2</other>",
        ];
        for xml in cases {
            assert!(!manifest_declares_pm_v2(xml), "不应为声明: {xml}");
        }
    }
}
