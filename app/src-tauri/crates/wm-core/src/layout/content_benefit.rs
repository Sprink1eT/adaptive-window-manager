//! 同一受控视图调整前后的离线实测比较。仅描述计数变化，不能预测、推断用户意图或授权写窗。

use super::Size;
use std::num::NonZeroU64;

/// 两种不同的实测口径。未测行高时不补零，完整露出的按钮也不等同于已核实的点击点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail<T> {
    /// 纵向完整的行数、有可确认点击点的行数。部分露出的行也可能有点击点。
    Rows { full_height: T, clickable_items: T },
    /// 每项含一个必需按钮，统计按钮边界完整可见的项数。
    InlineButtons { visible_buttons: T },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// 调用方核实的对照编号。内容、滚动位置、缩放、视图模式或测量条件改变时必须更换。
    pub view_revision: NonZeroU64,
    /// 可见外框的物理像素尺寸。
    pub frame: Size,
    pub total_items: u32,
    /// 横纵两个方向都完整可见的项目数。
    pub complete_items: u32,
    pub detail: Detail<u32>,
}

impl Sample {
    fn valid(self) -> bool {
        self.frame.valid()
            && match self.detail {
                Detail::Rows {
                    full_height,
                    clickable_items,
                } => {
                    self.complete_items <= full_height
                        && full_height <= self.total_items
                        && clickable_items <= self.total_items
                }
                Detail::InlineButtons { visible_buttons } => {
                    self.complete_items <= visible_buttons && visible_buttons <= self.total_items
                }
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    Missing,
    Stale,
    Conflicting,
    Verified(Sample),
}

/// 只比较已观测的数量。即便数量持平或增加，也无法保证原先的关键项仍在。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// 完整项目增加，其他计数未减少。
    Gain,
    /// 只有部分指标增加，例如纵向多露出两行但横向仍被裁切。
    PartialGain,
    Mixed,
    Loss,
    SameCounts,
}

/// 各项均为调整后减调整前，外框面积单列为占用成本，不抵消内容损失。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub complete_items: i64,
    pub detail: Detail<i64>,
    pub area_px: i64,
    pub effect: Effect,
}

/// 缺乏可靠证据、口径或视图不一致、计数矛盾时拒判。
pub fn compare(before: Evidence, after: Evidence) -> Option<Change> {
    let (Evidence::Verified(a), Evidence::Verified(b)) = (before, after) else {
        return None;
    };
    if !a.valid()
        || !b.valid()
        || a.view_revision != b.view_revision
        || a.total_items != b.total_items
        || (a.frame == b.frame && a != b)
    {
        return None;
    }

    let delta = |old: u32, new: u32| i64::from(new) - i64::from(old);
    let complete_items = delta(a.complete_items, b.complete_items);
    let detail = match (a.detail, b.detail) {
        (
            Detail::Rows {
                full_height: h1,
                clickable_items: c1,
            },
            Detail::Rows {
                full_height: h2,
                clickable_items: c2,
            },
        ) => Detail::Rows {
            full_height: delta(h1, h2),
            clickable_items: delta(c1, c2),
        },
        (
            Detail::InlineButtons {
                visible_buttons: b1,
            },
            Detail::InlineButtons {
                visible_buttons: b2,
            },
        ) => Detail::InlineButtons {
            visible_buttons: delta(b1, b2),
        },
        _ => return None,
    };

    let (low, high) = match detail {
        Detail::Rows {
            full_height,
            clickable_items,
        } => (
            full_height.min(clickable_items),
            full_height.max(clickable_items),
        ),
        Detail::InlineButtons { visible_buttons } => (visible_buttons, visible_buttons),
    };
    let effect = match (low.min(complete_items) < 0, high.max(complete_items) > 0) {
        (true, true) => Effect::Mixed,
        (true, false) => Effect::Loss,
        (false, true) if complete_items > 0 => Effect::Gain,
        (false, true) => Effect::PartialGain,
        (false, false) => Effect::SameCounts,
    };
    let area = |s: Size| i64::from(s.width) * i64::from(s.height);
    Some(Change {
        complete_items,
        detail,
        area_px: area(b.frame) - area(a.frame),
        effect,
    })
}
