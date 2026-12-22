//! 每个搜索分支增加一个分隔关系或确定一个均衡尺寸目标。
//! 对固定条件按轴精确优化，通过松弛下界跳过无法改进的分支。

use crate::frame_geometry::Rect;

use super::{LayoutError, Size, Slot};

mod network;
mod score;

use network::{Budget, Network, STABLE_ORIGIN};
use score::{Objective, Score};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    pub(super) start: [i64; 2],
    pub(super) size: [i64; 2],
}

#[derive(Clone, Copy, Debug)]
struct Separation {
    before: usize,
    after: usize,
    axis: usize,
}

#[derive(Clone, Copy)]
struct Rule {
    separation: Separation,
    holds: bool,
}

#[derive(Clone)]
struct Branch {
    orders: Vec<Rule>,
    size_targets: Vec<Option<[i64; 2]>>,
}

fn start(slot: usize) -> usize {
    2 * slot + 1
}

fn end(slot: usize) -> usize {
    start(slot) + 1
}

impl Branch {
    fn minimize(
        &self,
        area: [i64; 2],
        slots: &[Slot],
        objective: &Objective,
        exact_balance: bool,
        budget: &mut Budget,
    ) -> Result<Option<Vec<Target>>, LayoutError> {
        let mut targets = vec![
            Target {
                start: [0; 2],
                size: [0; 2]
            };
            slots.len()
        ];
        for (axis, limit) in area.into_iter().enumerate() {
            let mut network = Network::new(2 * slots.len() + 1);
            for (i, slot) in slots.iter().enumerate() {
                let minimum = i64::from([slot.minimum.width, slot.minimum.height][axis]);
                let maximum = if slot.fixed.is_some() { minimum } else { limit };
                network.hard(start(i), STABLE_ORIGIN, 0);
                network.hard(STABLE_ORIGIN, end(i), limit);
                network.hard(end(i), start(i), -minimum);
                network.hard(start(i), end(i), maximum);
            }
            for rule in self
                .orders
                .iter()
                .filter(|rule| rule.separation.axis == axis)
            {
                let order = rule.separation;
                if rule.holds {
                    network.hard(start(order.after), end(order.before), 0);
                } else {
                    network.hard(end(order.before), start(order.after), -1);
                }
            }
            if exact_balance {
                objective.require_balanced(&mut network, axis, &self.size_targets);
            }
            if !network.hard_feasible(budget)? {
                return Ok(None);
            }
            objective.apply(&mut network, axis, &self.size_targets);
            let Some(potential) = network.minimize(budget)? else {
                return Ok(None);
            };
            for (i, target) in targets.iter_mut().enumerate() {
                target.start[axis] = potential[start(i)];
                target.size[axis] = potential[end(i)] - potential[start(i)];
            }
        }
        Ok(Some(targets))
    }
}

fn collision(targets: &[Target]) -> Option<(usize, usize)> {
    for (a, first) in targets.iter().enumerate() {
        for (b, second) in targets.iter().enumerate().skip(a + 1) {
            if (0..2).all(|axis| {
                first.start[axis] < second.start[axis] + second.size[axis]
                    && second.start[axis] < first.start[axis] + first.size[axis]
            }) {
                return Some((a, b));
            }
        }
    }
    None
}

fn separations(a: usize, b: usize, targets: &[Target]) -> [Separation; 4] {
    let mut alternatives = [
        Separation {
            before: a,
            after: b,
            axis: 0,
        },
        Separation {
            before: b,
            after: a,
            axis: 0,
        },
        Separation {
            before: a,
            after: b,
            axis: 1,
        },
        Separation {
            before: b,
            after: a,
            axis: 1,
        },
    ];
    // 当前解只需少量挪动即可尝试的分隔方向先入选。
    alternatives.sort_by_key(|order| {
        targets[order.before].start[order.axis] + targets[order.before].size[order.axis]
            - targets[order.after].start[order.axis]
    });
    alternatives
}

fn area_of(size: Size) -> i128 {
    i128::from(size.width) * i128::from(size.height)
}

pub(super) fn solve(area: Rect, slots: &[Slot]) -> Result<Option<Vec<Target>>, LayoutError> {
    if slots.iter().map(|slot| area_of(slot.minimum)).sum::<i128>() > area_of(Size::of(area)) {
        return Ok(None);
    }
    let work = [i64::from(area.width), i64::from(area.height)];
    let mut budget = Budget::default();
    let objective = Objective::new(area, slots, &mut budget)?;
    let mut pending = vec![Branch {
        orders: Vec::new(),
        size_targets: vec![None; slots.len()],
    }];
    let mut best: Option<(Score, Vec<Target>)> = objective.balanced_seed(work, slots);
    while let Some(branch) = pending.pop() {
        let exact_balance = best
            .as_ref()
            .is_some_and(|(score, _)| score.has_ideal_sizes());
        let Some(targets) = branch.minimize(work, slots, &objective, exact_balance, &mut budget)?
        else {
            continue;
        };
        let (lower, exact, refine) = objective.score(&targets, &branch.size_targets);
        // 每个已指定的目标仅是本分支的限制；其他尺寸目标由兄弟分支覆盖。
        if best
            .as_ref()
            .is_some_and(|(score, layout)| (lower, &targets) >= (*score, layout))
        {
            continue;
        }
        let overlap = collision(&targets);
        if overlap.is_some() && exact_balance {
            if let Some(index) = refine {
                branch_balance(&mut pending, &branch, &objective, index);
                continue;
            }
        }
        if let Some((a, b)) = overlap {
            let alternatives = separations(a, b, &targets);
            for (index, separation) in alternatives.into_iter().enumerate().rev() {
                let mut child = branch.clone();
                // 每个整数解归属到它满足的第一个方向，避免在斜对角方向重复搜索。
                child
                    .orders
                    .extend(alternatives[..index].iter().map(|&separation| Rule {
                        separation,
                        holds: false,
                    }));
                child.orders.push(Rule {
                    separation,
                    holds: true,
                });
                pending.push(child);
            }
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(score, layout)| (exact, &targets) < (*score, layout))
        {
            best = Some((exact, targets));
        }
        if let Some(index) = refine {
            branch_balance(&mut pending, &branch, &objective, index);
        }
    }
    Ok(best.map(|(_, targets)| targets))
}

fn branch_balance(pending: &mut Vec<Branch>, branch: &Branch, objective: &Objective, index: usize) {
    for &size in objective.balanced_sizes().iter().rev() {
        let mut child = branch.clone();
        child.size_targets[index] = Some(size);
        pending.push(child);
    }
}
