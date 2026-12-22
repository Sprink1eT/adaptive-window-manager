//! #292：同一份已核实快照上的离线候选。#291 最优单解始终排首位。

use crate::frame_geometry::Rect;

use super::search::{Budget, Target};
use super::{placements, prepare, solve_prepared, LayoutError, LayoutInput, Placement, Slot};

const MAX_CANDIDATES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LayoutStructure {
    Single,
    Horizontal,
    Vertical,
    MainAndAuxiliaries,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutCandidate {
    pub structure: LayoutStructure,
    pub placements: Vec<Placement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateSet {
    candidates: Vec<LayoutCandidate>,
    search_complete: bool,
}

impl CandidateSet {
    pub fn candidates(&self) -> &[LayoutCandidate] {
        &self.candidates
    }

    /// 达到三套或已尝试所有预定义结构时为 true。预算耗尽为 false。
    pub fn search_complete(&self) -> bool {
        self.search_complete
    }
}

/// 在 #291 硬约束下最多给出三套结构不同的方案。
/// 单解尚未证出时沿用原错误。已有单解后耗尽预算，返回已确认的候选。
pub fn solve_layout_candidates(input: LayoutInput<'_>) -> Result<CandidateSet, LayoutError> {
    solve_with_budget(input, &mut Budget::default())
}

fn solve_with_budget(
    input: LayoutInput<'_>,
    budget: &mut Budget,
) -> Result<CandidateSet, LayoutError> {
    let slots = prepare(input)?;
    let first = solve_prepared(input.work_area, &slots, budget)?;
    Ok(collect(input.work_area, &slots, first, budget))
}

fn collect(work: Rect, slots: &[Slot], first: Vec<Target>, budget: &mut Budget) -> CandidateSet {
    let primary = (slots.len() >= 3).then(|| primary_slot(work, slots));
    let first_structure = structure(&first, primary);
    let mut accepted = vec![(first_structure, first)];
    let mut search_complete = true;
    let region = Target {
        start: [0; 2],
        size: [i64::from(work.width), i64::from(work.height)],
    };
    let all: Vec<_> = (0..slots.len()).collect();
    // 每种结构只有固定数量的尝试。预算与精确单解共用，以槽位对与成员数计费。
    let cost = slots
        .len()
        .saturating_mul(slots.len())
        .saturating_add(slots.iter().map(|slot| slot.members.len()).sum());
    for (kind, required_slots) in [
        (LayoutStructure::MainAndAuxiliaries, 3),
        (LayoutStructure::Horizontal, 2),
        (LayoutStructure::Vertical, 2),
    ] {
        if first_structure == kind || slots.len() < required_slots {
            continue;
        }
        if budget.spend(cost).is_err() {
            search_complete = false;
            break;
        }
        let targets = match kind {
            LayoutStructure::Horizontal => strip(region, 0, all.clone(), slots, None),
            LayoutStructure::Vertical => strip(region, 1, all.clone(), slots, None),
            LayoutStructure::MainAndAuxiliaries => {
                main_and_auxiliaries(region, slots, primary.expect("至少三个槽位"))
            }
            _ => unreachable!("只有可构造的三种结构"),
        };
        if let Some(mut targets) = targets {
            targets.sort_unstable_by_key(|&(index, _)| index);
            let targets = targets
                .into_iter()
                .map(|(_, target)| target)
                .collect::<Vec<_>>();
            if structure(&targets, primary) == kind
                && accepted
                    .iter()
                    .all(|(_, previous)| !same_after_rounding(previous, &targets))
            {
                accepted.push((kind, targets));
            }
        }
        if accepted.len() == MAX_CANDIDATES {
            break;
        }
    }
    CandidateSet {
        candidates: accepted
            .into_iter()
            .map(|(structure, targets)| LayoutCandidate {
                structure,
                placements: placements(work, slots, targets),
            })
            .collect(),
        search_complete,
    }
}

fn end(target: Target, axis: usize) -> i64 {
    target.start[axis] + target.size[axis]
}

fn area(target: Target) -> i64 {
    target.size[0] * target.size[1]
}

fn same_after_rounding(first: &[Target], second: &[Target]) -> bool {
    // 边界取整一像素可能改变相交判定。逐槽的四条边都仅有这一误差时只留前一套。
    first.iter().zip(second).all(|(&a, &b)| {
        (0..2).all(|axis| {
            a.start[axis].abs_diff(b.start[axis]) <= 1 && end(a, axis).abs_diff(end(b, axis)) <= 1
        })
    })
}

fn is_strip(targets: &[Target], axis: usize) -> bool {
    let cross = 1 - axis;
    let Some(latest_start) = targets.iter().map(|target| target.start[cross]).max() else {
        return false;
    };
    if targets
        .iter()
        .any(|&target| end(target, cross) <= latest_start)
    {
        return false;
    }
    let mut sorted = targets.to_vec();
    sorted.sort_unstable_by_key(|target| target.start[axis]);
    sorted
        .windows(2)
        .all(|pair| end(pair[0], axis) <= pair[1].start[axis])
}

fn structure(targets: &[Target], primary: Option<usize>) -> LayoutStructure {
    if targets.len() == 1 {
        return LayoutStructure::Single;
    }
    if is_strip(targets, 0) {
        return LayoutStructure::Horizontal;
    }
    if is_strip(targets, 1) {
        return LayoutStructure::Vertical;
    }
    if let Some(index) = primary {
        let mut auxiliaries = targets.to_vec();
        // #291 首解保留自身目标。只有指定主窗确占大区才归为本次主辅结构。
        let main = auxiliaries.remove(index);
        if auxiliaries.iter().all(|&target| area(target) < area(main))
            && (0..2).any(|axis| {
                is_strip(&auxiliaries, 1 - axis)
                    && (auxiliaries
                        .iter()
                        .all(|target| end(main, axis) <= target.start[axis])
                        || auxiliaries
                            .iter()
                            .all(|&target| end(target, axis) <= main.start[axis]))
            })
        {
            return LayoutStructure::MainAndAuxiliaries;
        }
    }
    LayoutStructure::Other
}

fn minimum(slot: &Slot, axis: usize) -> i64 {
    i64::from([slot.minimum.width, slot.minimum.height][axis])
}

fn fit_size(slot: &Slot, axis: usize, cap: i64) -> i64 {
    let minimum = minimum(slot, axis);
    if slot.fixed.is_some() {
        return minimum;
    }
    let mut preferences: Vec<_> = slot
        .members
        .iter()
        .filter_map(|member| member.preferred_size)
        .map(|size| i64::from([size.width, size.height][axis]))
        .collect();
    if preferences.is_empty() {
        return cap;
    }
    // 组内共用矩形，取能最小化绝对尺寸误差的较小中位数。
    preferences.sort_unstable();
    preferences[(preferences.len() - 1) / 2].clamp(minimum, cap)
}

fn strip(
    region: Target,
    axis: usize,
    mut indices: Vec<usize>,
    slots: &[Slot],
    max_area: Option<i64>,
) -> Option<Vec<(usize, Target)>> {
    let cross = 1 - axis;
    let mut flex = indices
        .iter()
        .filter(|&&index| slots[index].fixed.is_none())
        .count() as i64;
    let mut slack = region.size[axis]
        - indices
            .iter()
            .map(|&index| minimum(&slots[index], axis))
            .sum::<i64>();
    if slack < 0 {
        return None;
    }
    // 优先沿用原来的先后位置，同起点使用已按 ID 排好的槽位序号。
    indices.sort_unstable_by_key(|&index| {
        let rect = slots[index].members[0].current;
        ([rect.x, rect.y][axis], index)
    });
    let mut cursor = region.start[axis];
    let mut targets = Vec::new();
    for index in indices {
        let slot = &slots[index];
        let min_length = minimum(slot, axis);
        let cross_cap = max_area.map_or(region.size[cross], |area| {
            region.size[cross].min(area / min_length)
        });
        if cross_cap < minimum(slot, cross) {
            return None;
        }
        let cross_size = fit_size(slot, cross, cross_cap);
        let mut length = min_length;
        if slot.fixed.is_none() {
            let cap = min_length + slack / flex;
            let cap = max_area.map_or(cap, |area| cap.min(area / cross_size));
            length = fit_size(slot, axis, cap);
            slack -= length - min_length;
            flex -= 1;
        }
        let mut target = region;
        target.start[axis] = cursor;
        target.size[axis] = length;
        target.size[cross] = cross_size;
        targets.push((index, target));
        cursor += length;
    }
    Some(targets)
}

fn visible_area(work: Rect, rect: Rect) -> i64 {
    let intersection = |a: i32, b: i32, a_size: i32, b_size: i32| {
        let (a, b) = (i64::from(a), i64::from(b));
        ((a + i64::from(a_size)).min(b + i64::from(b_size)) - a.max(b)).max(0)
    };
    intersection(work.x, rect.x, work.width, rect.width)
        * intersection(work.y, rect.y, work.height, rect.height)
}

fn primary_slot(work: Rect, slots: &[Slot]) -> usize {
    use std::cmp::Reverse;

    slots
        .iter()
        .enumerate()
        .flat_map(|(index, slot)| slot.members.iter().map(move |member| (index, member)))
        .max_by_key(|&(_, member)| (visible_area(work, member.current), Reverse(member.id)))
        .expect("主辅排布至少含三个非空槽位")
        .0
}

fn main_and_auxiliaries(
    region: Target,
    slots: &[Slot],
    primary: usize,
) -> Option<Vec<(usize, Target)>> {
    let main = &slots[primary];
    let side: Vec<_> = (0..slots.len()).filter(|&index| index != primary).collect();
    // 先试左右，再试上下。副区按硬最小划分，给主区留最大的可行空间。
    (0..2).find_map(|axis| {
        let cross = 1 - axis;
        let side_min = side
            .iter()
            .map(|&index| minimum(&slots[index], axis))
            .max()?;
        let available = region.size[axis] - side_min;
        if available < minimum(main, axis) {
            return None;
        }
        let mut main_target = region;
        main_target.size[axis] = available;
        if main.fixed.is_some() {
            main_target.size = [minimum(main, 0), minimum(main, 1)];
        }
        let mut side_region = region;
        side_region.start[axis] = main_target.size[axis];
        side_region.size[axis] -= main_target.size[axis];
        let mut targets = strip(
            side_region,
            cross,
            side.clone(),
            slots,
            Some(area(main_target) - 1),
        )?;
        targets.push((primary, main_target));
        Some(targets)
    })
}

#[cfg(test)]
mod tests;
