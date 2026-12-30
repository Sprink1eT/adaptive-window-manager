//! #291：根据调用者提供的工作区和已核实的选择快照计算预览。坐标统一为可见框物理像素。

use std::collections::{BTreeMap, BTreeSet};

use crate::auto_fit_policy::WindowId;
use crate::frame_geometry::{self, Rect};

mod candidates;
pub mod content_benefit;
pub mod feedback;
pub mod first_placement;
pub mod overlap;
pub mod region_evidence;
mod search;
pub mod window_comfort;

pub use candidates::{solve_layout_candidates, CandidateSet, LayoutCandidate, LayoutStructure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    fn of(rect: Rect) -> Self {
        Self {
            width: rect.width,
            height: rect.height,
        }
    }

    fn valid(self) -> bool {
        self.width > 0 && self.height > 0
    }

    fn fits(self, available: Self) -> bool {
        self.width <= available.width && self.height <= available.height
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedWindow {
    pub id: WindowId,
    pub current: Rect,
    /// None 时锁定当前宽高，槽位只可平移。
    pub minimum: Option<Size>,
    /// 已转换到当前工作区坐标单位的有效尺寸偏好。
    pub preferred_size: Option<Size>,
}

#[derive(Clone, Copy, Debug)]
pub struct LayoutInput<'a> {
    pub work_area: Rect,
    pub selected: &'a [SelectedWindow],
    /// 已确认的完整组名单，须包含组内未选成员，以便识别半选。
    pub stacks: &'a [&'a [WindowId]],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    InvalidWorkArea,
    EmptySelection,
    DuplicateWindow {
        window: WindowId,
    },
    InvalidWindowGeometry {
        window: WindowId,
    },
    InvalidMinimum {
        window: WindowId,
    },
    InvalidPreference {
        window: WindowId,
    },
    InvalidStack {
        member: WindowId,
    },
    /// 需选齐整组，或先将需要单独排布的窗口移出组。
    PartialStack {
        selected: WindowId,
        missing: WindowId,
    },
    MinimumOutsideWorkArea {
        window: WindowId,
    },
    /// 缺少该窗口的最小尺寸，锁定的原宽高与工作区或同组成员冲突。
    UnknownMinimumSize {
        window: WindowId,
    },
    /// 所有槽位无法同时放下。存在锁定原尺寸的窗口时，附一个稳定的相关窗口标识。
    NoFeasibleLayout {
        unknown_minimum: Option<WindowId>,
    },
    /// 本次搜索未能在确定性预算内证明最优或不可行。
    SearchLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub window: WindowId,
    pub target: Rect,
}

#[derive(Debug, PartialEq, Eq)]
struct Slot {
    members: Vec<SelectedWindow>,
    minimum: Size,
    fixed: Option<Size>,
}

impl Slot {
    fn new(members: Vec<SelectedWindow>, area: Size) -> Result<Self, LayoutError> {
        let mut minimum = Size {
            width: 1,
            height: 1,
        };
        for member in &members {
            if member.minimum.is_some_and(|minimum| !minimum.fits(area)) {
                return Err(LayoutError::MinimumOutsideWorkArea { window: member.id });
            }
            let size = member.minimum.unwrap_or_else(|| Size::of(member.current));
            minimum.width = minimum.width.max(size.width);
            minimum.height = minimum.height.max(size.height);
        }
        let mut slot = Self {
            members,
            minimum,
            fixed: None,
        };
        if let Some(window) = slot.members.iter().find(|window| window.minimum.is_none()) {
            let fixed = Size::of(window.current);
            let conflicting = slot
                .members
                .iter()
                .find(|member| member.minimum.is_none() && Size::of(member.current) != fixed);
            if !slot.minimum.fits(fixed) || !fixed.fits(area) || conflicting.is_some() {
                return Err(LayoutError::UnknownMinimumSize { window: window.id });
            }
            slot.fixed = Some(fixed);
        }
        Ok(slot)
    }
}

/// 验证输入、组选完整性和每个槽位的单独尺寸约束。
pub fn validate_layout(input: LayoutInput<'_>) -> Result<(), LayoutError> {
    prepare(input).map(|_| ())
}

/// 返回唯一一套按窗口 ID 排序的方案。组内成员共享完全相同的目标矩形。
pub fn solve_layout(input: LayoutInput<'_>) -> Result<Vec<Placement>, LayoutError> {
    let slots = prepare(input)?;
    let targets = solve_prepared(input.work_area, &slots, &mut search::Budget::default())?;
    Ok(placements(input.work_area, &slots, targets))
}

fn solve_prepared(
    work: Rect,
    slots: &[Slot],
    budget: &mut search::Budget,
) -> Result<Vec<search::Target>, LayoutError> {
    search::solve(work, slots, budget)?.ok_or_else(|| LayoutError::NoFeasibleLayout {
        unknown_minimum: slots
            .iter()
            .flat_map(|slot| &slot.members)
            .filter(|member| member.minimum.is_none())
            .map(|member| member.id)
            .min(),
    })
}

fn placements(work: Rect, slots: &[Slot], targets: Vec<search::Target>) -> Vec<Placement> {
    let mut result = Vec::with_capacity(slots.iter().map(|slot| slot.members.len()).sum());
    for (slot, target) in slots.iter().zip(targets) {
        let target = Rect {
            // 搜索范围已由 work 的有效区间约束，转换回绝对坐标不会截断。
            x: (i64::from(work.x) + target.start[0]) as i32,
            y: (i64::from(work.y) + target.start[1]) as i32,
            width: target.size[0] as i32,
            height: target.size[1] as i32,
        };
        result.extend(slot.members.iter().map(|member| Placement {
            window: member.id,
            target,
        }));
    }
    result.sort_unstable_by_key(|placement| placement.window);
    result
}

fn prepare(input: LayoutInput<'_>) -> Result<Vec<Slot>, LayoutError> {
    frame_geometry::validate(input.work_area).map_err(|_| LayoutError::InvalidWorkArea)?;
    if input.selected.is_empty() {
        return Err(LayoutError::EmptySelection);
    }
    let mut windows = input.selected.to_vec();
    windows.sort_by_key(|window| window.id);
    for pair in windows.windows(2) {
        if pair[0].id == pair[1].id {
            return Err(LayoutError::DuplicateWindow { window: pair[0].id });
        }
    }
    for window in &windows {
        frame_geometry::validate(window.current)
            .map_err(|_| LayoutError::InvalidWindowGeometry { window: window.id })?;
        if window.minimum.is_some_and(|size| !size.valid()) {
            return Err(LayoutError::InvalidMinimum { window: window.id });
        }
        if window.preferred_size.is_some_and(|size| !size.valid()) {
            return Err(LayoutError::InvalidPreference { window: window.id });
        }
    }
    let selected: BTreeMap<_, _> = windows.iter().map(|window| (window.id, *window)).collect();
    let mut stacks: Vec<_> = input
        .stacks
        .iter()
        .map(|members| {
            let mut sorted = members.to_vec();
            sorted.sort_unstable();
            sorted
        })
        .collect();
    stacks.sort_unstable();

    let area = Size::of(input.work_area);
    let mut assigned = BTreeSet::new();
    let mut slots = Vec::new();
    for stack in stacks {
        let Some(first_selected) = stack.iter().find(|id| selected.contains_key(id)).copied()
        else {
            continue;
        };
        if stack.len() < 2 {
            return Err(LayoutError::InvalidStack {
                member: first_selected,
            });
        }
        let mut members = Vec::new();
        for id in stack {
            let Some(window) = selected.get(&id) else {
                return Err(LayoutError::PartialStack {
                    selected: first_selected,
                    missing: id,
                });
            };
            if !assigned.insert(id) {
                return Err(LayoutError::InvalidStack { member: id });
            }
            members.push(*window);
        }
        slots.push(Slot::new(members, area)?);
    }
    for window in windows {
        if !assigned.contains(&window.id) {
            slots.push(Slot::new(vec![window], area)?);
        }
    }
    slots.sort_by_key(|slot| slot.members[0].id);
    Ok(slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u64) -> WindowId {
        WindowId::new(value).unwrap()
    }

    fn window(value: u64, minimum: Option<Size>) -> SelectedWindow {
        SelectedWindow {
            id: id(value),
            current: Rect {
                x: -10,
                y: 0,
                width: 30,
                height: 40,
            },
            minimum,
            preferred_size: None,
        }
    }

    fn input<'a>(selected: &'a [SelectedWindow], stacks: &'a [&'a [WindowId]]) -> LayoutInput<'a> {
        LayoutInput {
            work_area: Rect {
                x: -50,
                y: 0,
                width: 100,
                height: 80,
            },
            selected,
            stacks,
        }
    }

    #[test]
    fn stack_requires_all_members_and_combines_minima_per_axis() {
        let first = window(
            1,
            Some(Size {
                width: 22,
                height: 16,
            }),
        );
        let second = window(
            2,
            Some(Size {
                width: 18,
                height: 28,
            }),
        );
        let stacks: &[&[WindowId]] = &[&[id(2), id(1)]];
        assert_eq!(
            validate_layout(input(&[first], stacks)),
            Err(LayoutError::PartialStack {
                selected: id(1),
                missing: id(2)
            })
        );
        let slots = prepare(input(&[second, first], stacks)).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(
            slots[0].minimum,
            Size {
                width: 22,
                height: 28
            }
        );
        assert_eq!(slots[0].members, [first, second]);
    }

    #[test]
    fn unknown_minimum_locks_the_whole_stack_or_reports_conflict() {
        let fixed = window(1, None);
        let flexible = window(
            2,
            Some(Size {
                width: 28,
                height: 35,
            }),
        );
        let stacks: &[&[WindowId]] = &[&[id(1), id(2)]];
        let slots = prepare(input(&[flexible, fixed], stacks)).unwrap();
        assert_eq!(
            slots[0].fixed,
            Some(Size {
                width: 30,
                height: 40
            })
        );
        let wide = window(
            2,
            Some(Size {
                width: 31,
                height: 35,
            }),
        );
        assert_eq!(
            validate_layout(input(&[fixed, wide], stacks)),
            Err(LayoutError::UnknownMinimumSize { window: id(1) })
        );
    }
}
