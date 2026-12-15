//! 缓存几何到当前显示器的纯换算（#168）：以工作区原点为基准按 DPI 比例缩放。
//!
//! 存储记录的是相对工作区的偏移与可见宽高（不是虚拟桌面绝对坐标），
//! 因此换算只移动原点、不缩放绝对坐标：同 DPI 时结果恒等，防重复缩放。
//! 原屏离线、DPI 不明、溢出或任一边越界一律失败关闭，绝不回退主屏
//! 或强制夹紧。

use crate::frame_geometry::Rect;

/// 一条缓存的相对几何（与 `wm-store` 的手动几何字段同口径）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredGeometry {
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: i32,
    pub height: i32,
    /// 记录时 DPI（逻辑像素）；非正视为不可核实。
    pub record_dpi: i32,
}

/// 当前在线显示器快照（由平台层枚举后喂入，`dpi=None` 表示无法核实）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentMonitor {
    pub monitor_key: String,
    pub work_area: Rect,
    pub dpi: Option<i32>,
}

/// 换算失败原因（稳定码供脱敏日志单列统计）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementSkip {
    /// 记录指向的显示器不在当前在线列表（已拔出或从未见过）。
    MonitorOffline,
    /// 在线列表出现重复的同键显示器，归属不明。
    MonitorAmbiguous,
    /// 当前或记录 DPI 无法核实（缺失、非正或超出合理范围）。
    DpiUnverifiable,
    /// 换算或坐标落点超出 `i32`。
    Overflow,
    /// 记录尺寸非法（宽高非正或相对终点溢出）。
    InvalidGeometry,
    /// 换算后任一边落在工作区之外（含超 1px）。
    OutOfWorkArea,
}

impl PlacementSkip {
    /// 稳定码（`^[a-z0-9_]{1,48}$`）。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MonitorOffline => "monitor_offline",
            Self::MonitorAmbiguous => "monitor_ambiguous",
            Self::DpiUnverifiable => "dpi_unverifiable",
            Self::Overflow => "overflow",
            Self::InvalidGeometry => "invalid_geometry",
            Self::OutOfWorkArea => "out_of_work_area",
        }
    }
}

/// DPI 合理范围（与存储层 `48..=960` 同口径，挡住 0 与荒谬值）。
const MIN_DPI: i32 = 48;
/// DPI 上界（见 `MIN_DPI` 说明）。
const MAX_DPI: i32 = 960;

fn dpi_plausible(dpi: i32) -> bool {
    (MIN_DPI..=MAX_DPI).contains(&dpi)
}

/// 按 `to_dpi / from_dpi` 比例缩放一个整数（四舍五入，负值对称），溢出返回 `None`。
pub fn scale_by_dpi(value: i32, from_dpi: i32, to_dpi: i32) -> Option<i32> {
    if !dpi_plausible(from_dpi) || !dpi_plausible(to_dpi) {
        return None;
    }
    // 同 DPI 恒等：避免往返取整把原值漂移（防重复缩放）。
    if from_dpi == to_dpi {
        return Some(value);
    }
    let scaled = i64::from(value).checked_mul(i64::from(to_dpi))?;
    let divisor = i64::from(from_dpi);
    // 对称四舍五入（半数远离零）：正负偏移同一口径，避免靠边窗口单侧漂移。
    let bias = divisor / 2;
    let rounded = if scaled >= 0 {
        (scaled + bias) / divisor
    } else {
        (scaled - bias) / divisor
    };
    i32::try_from(rounded).ok()
}

/// 把绝对可见矩形编码为相对工作区的存储几何；任一落点溢出返回 `None`。
pub fn absolute_to_stored(rect: Rect, work_area: Rect, dpi: i32) -> Option<StoredGeometry> {
    if rect.width <= 0 || rect.height <= 0 || !dpi_plausible(dpi) {
        return None;
    }
    let offset_x = i32::try_from(i64::from(rect.x) - i64::from(work_area.x)).ok()?;
    let offset_y = i32::try_from(i64::from(rect.y) - i64::from(work_area.y)).ok()?;
    // 相对终点须在 i32 内（与存储层校验同口径）。
    i32::try_from(i64::from(offset_x) + i64::from(rect.width)).ok()?;
    i32::try_from(i64::from(offset_y) + i64::from(rect.height)).ok()?;
    Some(StoredGeometry {
        offset_x,
        offset_y,
        width: rect.width,
        height: rect.height,
        record_dpi: dpi,
    })
}

/// 矩形四边是否严格落在工作区内（贴边通过，超 1px 失败）。
pub fn rect_fully_inside(rect: Rect, work_area: Rect) -> bool {
    if work_area.width <= 0 || work_area.height <= 0 {
        return false;
    }
    let right = i64::from(work_area.x) + i64::from(work_area.width);
    let bottom = i64::from(work_area.y) + i64::from(work_area.height);
    let rect_right = i64::from(rect.x) + i64::from(rect.width);
    let rect_bottom = i64::from(rect.y) + i64::from(rect.height);
    rect.x >= work_area.x && rect.y >= work_area.y && rect_right <= right && rect_bottom <= bottom
}

/// 把缓存几何换算到目标显示器当前工作区；精确匹配键、现查现算。
///
/// `target_monitor_key` 是记录时存下的不透明键：当前在线列表无此键
/// 即离线跳过（即便坐标落入别的屏幕也绝不回退、绝不夹紧）。
pub fn convert_stored_geometry(
    stored: StoredGeometry,
    target_monitor_key: &str,
    monitors: &[CurrentMonitor],
) -> Result<Rect, PlacementSkip> {
    if stored.width <= 0 || stored.height <= 0 {
        return Err(PlacementSkip::InvalidGeometry);
    }
    if i32::try_from(i64::from(stored.offset_x) + i64::from(stored.width)).is_err()
        || i32::try_from(i64::from(stored.offset_y) + i64::from(stored.height)).is_err()
    {
        return Err(PlacementSkip::InvalidGeometry);
    }
    if !dpi_plausible(stored.record_dpi) {
        return Err(PlacementSkip::DpiUnverifiable);
    }
    let mut matches = monitors
        .iter()
        .filter(|m| m.monitor_key == target_monitor_key);
    let monitor = match (matches.next(), matches.next()) {
        (None, _) => return Err(PlacementSkip::MonitorOffline),
        (Some(_), Some(_)) => return Err(PlacementSkip::MonitorAmbiguous),
        (Some(monitor), None) => monitor,
    };
    let Some(current_dpi) = monitor.dpi.filter(|dpi| dpi_plausible(*dpi)) else {
        return Err(PlacementSkip::DpiUnverifiable);
    };
    if monitor.work_area.width <= 0 || monitor.work_area.height <= 0 {
        return Err(PlacementSkip::InvalidGeometry);
    }
    let offset_x = scale_by_dpi(stored.offset_x, stored.record_dpi, current_dpi)
        .ok_or(PlacementSkip::Overflow)?;
    let offset_y = scale_by_dpi(stored.offset_y, stored.record_dpi, current_dpi)
        .ok_or(PlacementSkip::Overflow)?;
    let width = scale_by_dpi(stored.width, stored.record_dpi, current_dpi)
        .ok_or(PlacementSkip::Overflow)?;
    let height = scale_by_dpi(stored.height, stored.record_dpi, current_dpi)
        .ok_or(PlacementSkip::Overflow)?;
    if width <= 0 || height <= 0 {
        return Err(PlacementSkip::InvalidGeometry);
    }
    let x = i32::try_from(i64::from(monitor.work_area.x) + i64::from(offset_x))
        .map_err(|_| PlacementSkip::Overflow)?;
    let y = i32::try_from(i64::from(monitor.work_area.y) + i64::from(offset_y))
        .map_err(|_| PlacementSkip::Overflow)?;
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    // 终点溢出按越界处理语义合并为溢出码（日志仍可区分）。
    if i32::try_from(i64::from(rect.x) + i64::from(rect.width)).is_err()
        || i32::try_from(i64::from(rect.y) + i64::from(rect.height)).is_err()
    {
        return Err(PlacementSkip::Overflow);
    }
    if !rect_fully_inside(rect, monitor.work_area) {
        return Err(PlacementSkip::OutOfWorkArea);
    }
    Ok(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    fn monitor(key: &str, work: Rect, dpi: Option<i32>) -> CurrentMonitor {
        CurrentMonitor {
            monitor_key: key.to_owned(),
            work_area: work,
            dpi,
        }
    }

    fn stored(ox: i32, oy: i32, w: i32, h: i32, dpi: i32) -> StoredGeometry {
        StoredGeometry {
            offset_x: ox,
            offset_y: oy,
            width: w,
            height: h,
            record_dpi: dpi,
        }
    }

    #[test]
    fn 同dpi不重复缩放且以工作区原点为基准() {
        let monitors = [monitor("mon_a", rect(1920, 0, 2560, 1392), Some(144))];
        let got = convert_stored_geometry(stored(100, 50, 800, 600, 144), "mon_a", &monitors)
            .expect("同 DPI 应通过");
        assert_eq!(got, rect(2020, 50, 800, 600));
    }

    #[test]
    fn 百分百到一百五十双向换算() {
        // 100% 记录 → 150% 当前：偏移与宽高各放大 1.5 倍。
        let up = [monitor("mon_a", rect(0, 0, 3840, 2088), Some(144))];
        assert_eq!(
            convert_stored_geometry(stored(100, 40, 800, 600, 96), "mon_a", &up),
            Ok(rect(150, 60, 1200, 900))
        );
        // 150% 记录 → 100% 当前：各缩小为 2/3。
        let down = [monitor("mon_a", rect(0, 0, 2560, 1392), Some(96))];
        assert_eq!(
            convert_stored_geometry(stored(150, 60, 1200, 900, 144), "mon_a", &down),
            Ok(rect(100, 40, 800, 600))
        );
        // 非整除时四舍五入（半数远离零），负偏移对称。
        assert_eq!(scale_by_dpi(101, 96, 144), Some(152));
        assert_eq!(scale_by_dpi(-101, 96, 144), Some(-152));
        assert_eq!(scale_by_dpi(101, 144, 96), Some(67));
    }

    #[test]
    fn 外接屏拔出后跳过即便坐标落入另一屏() {
        // 记录时在 mon_ext（1920 起），拔出后只剩主屏 mon_main。
        let stored_geo = stored(100, 50, 800, 600, 96);
        let after_unplug = [monitor("mon_main", rect(0, 0, 1920, 1040), Some(96))];
        assert_eq!(
            convert_stored_geometry(stored_geo, "mon_ext", &after_unplug),
            Err(PlacementSkip::MonitorOffline)
        );
        // 即便另一屏工作区覆盖预期坐标（负坐标屏消失后坐标重合），键不匹配仍跳过。
        let overlapping = [monitor("mon_main", rect(1920, 0, 1920, 1040), Some(96))];
        assert_eq!(
            convert_stored_geometry(stored_geo, "mon_ext", &overlapping),
            Err(PlacementSkip::MonitorOffline)
        );
        assert_eq!(PlacementSkip::MonitorOffline.code(), "monitor_offline");
    }

    #[test]
    fn 发现后写前断开同样跳过() {
        // 第一次（发现期）枚举含目标屏，换算可得；第二次（写前）枚举已拔出 → 跳过。
        let at_discovery = [monitor("mon_ext", rect(1920, 0, 1920, 1040), Some(96))];
        assert!(
            convert_stored_geometry(stored(10, 10, 400, 300, 96), "mon_ext", &at_discovery).is_ok()
        );
        let at_prewrite = [monitor("mon_main", rect(0, 0, 1920, 1040), Some(96))];
        assert_eq!(
            convert_stored_geometry(stored(10, 10, 400, 300, 96), "mon_ext", &at_prewrite),
            Err(PlacementSkip::MonitorOffline)
        );
    }

    #[test]
    fn 负坐标工作区与刚好贴边通过() {
        let monitors = [monitor("mon_left", rect(-1920, -200, 1920, 1040), Some(96))];
        // 右下角恰贴工作区右/下边。
        assert_eq!(
            convert_stored_geometry(stored(1120, 440, 800, 600, 96), "mon_left", &monitors),
            Ok(rect(-800, 240, 800, 600))
        );
        assert!(rect_fully_inside(
            rect(-1920, -200, 1920, 1040),
            rect(-1920, -200, 1920, 1040)
        ));
    }

    #[test]
    fn 超一像素越界跳过且不夹紧() {
        let monitors = [monitor("mon_a", rect(0, 0, 1920, 1040), Some(96))];
        // 右边超 1px。
        assert_eq!(
            convert_stored_geometry(stored(1121, 10, 800, 600, 96), "mon_a", &monitors),
            Err(PlacementSkip::OutOfWorkArea)
        );
        // 下边超 1px。
        assert_eq!(
            convert_stored_geometry(stored(10, 441, 800, 600, 96), "mon_a", &monitors),
            Err(PlacementSkip::OutOfWorkArea)
        );
        // 左边越界（负偏移使左缘出工作区）。
        assert_eq!(
            convert_stored_geometry(stored(-1, 10, 800, 600, 96), "mon_a", &monitors),
            Err(PlacementSkip::OutOfWorkArea)
        );
        // 放不下：窗口比工作区还宽。
        assert_eq!(
            convert_stored_geometry(stored(0, 0, 1921, 600, 96), "mon_a", &monitors),
            Err(PlacementSkip::OutOfWorkArea)
        );
    }

    #[test]
    fn dpi无法核实与溢出跳过() {
        let no_dpi = [monitor("mon_a", rect(0, 0, 1920, 1040), None)];
        assert_eq!(
            convert_stored_geometry(stored(10, 10, 400, 300, 96), "mon_a", &no_dpi),
            Err(PlacementSkip::DpiUnverifiable)
        );
        let zero_dpi = [monitor("mon_a", rect(0, 0, 1920, 1040), Some(0))];
        assert_eq!(
            convert_stored_geometry(stored(10, 10, 400, 300, 96), "mon_a", &zero_dpi),
            Err(PlacementSkip::DpiUnverifiable)
        );
        let ok = [monitor("mon_a", rect(0, 0, 3840, 2080), Some(144))];
        // 记录 DPI 非法同样不可核实。
        assert_eq!(
            convert_stored_geometry(stored(10, 10, 400, 300, 0), "mon_a", &ok),
            Err(PlacementSkip::DpiUnverifiable)
        );
        // 巨大偏移在 100→150 放大后落点溢出 i32。
        let huge = stored(i32::MAX - 10, 0, 100, 100, 96);
        assert_eq!(
            convert_stored_geometry(huge, "mon_a", &ok),
            Err(PlacementSkip::InvalidGeometry)
        );
        let far = stored(2_000_000_000, 0, 100, 100, 96);
        assert_eq!(
            convert_stored_geometry(far, "mon_a", &ok),
            Err(PlacementSkip::Overflow)
        );
    }

    #[test]
    fn 重复键归属不明跳过() {
        let dup = [
            monitor("mon_a", rect(0, 0, 1920, 1040), Some(96)),
            monitor("mon_a", rect(1920, 0, 1920, 1040), Some(96)),
        ];
        assert_eq!(
            convert_stored_geometry(stored(10, 10, 400, 300, 96), "mon_a", &dup),
            Err(PlacementSkip::MonitorAmbiguous)
        );
    }

    #[test]
    fn 绝对转相对再回放往返一致() {
        let work = rect(-1920, 40, 2560, 1400);
        let original = rect(-1500, 200, 1000, 700);
        let encoded = absolute_to_stored(original, work, 144).expect("应可编码");
        assert_eq!(
            encoded,
            StoredGeometry {
                offset_x: 420,
                offset_y: 160,
                width: 1000,
                height: 700,
                record_dpi: 144,
            }
        );
        let monitors = [monitor("mon_x", work, Some(144))];
        assert_eq!(
            convert_stored_geometry(encoded, "mon_x", &monitors),
            Ok(original)
        );
        // 非法绝对矩形拒绝编码。
        assert_eq!(absolute_to_stored(rect(0, 0, 0, 10), work, 96), None);
        assert_eq!(absolute_to_stored(original, work, 0), None);
    }

    #[test]
    fn 混合dpi不同原点各自换算() {
        // 主屏 100%@(0,0)，副屏 150%@(2560,0)；同一记录回放到各自记录屏基准。
        let monitors = [
            monitor("mon_main", rect(0, 0, 2560, 1400), Some(96)),
            monitor("mon_ext", rect(2560, 0, 3840, 2088), Some(144)),
        ];
        assert_eq!(
            convert_stored_geometry(stored(200, 100, 1200, 900, 144), "mon_ext", &monitors),
            Ok(rect(2760, 100, 1200, 900))
        );
        // 记录在 150% 屏的几何若目标键指向主屏，同 DPI 不缩放、按主屏原点落位。
        assert_eq!(
            convert_stored_geometry(stored(200, 100, 1200, 900, 96), "mon_main", &monitors),
            Ok(rect(200, 100, 1200, 900))
        );
    }
}
