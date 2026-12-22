use crate::frame_geometry::Rect;

use super::network::{Budget, Network, STABLE_ORIGIN};
use super::{end, start, LayoutError, Slot, Target};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Score {
    preference: i128,
    balance: i128,
    movement: i128,
    relative: i128,
}

impl Score {
    pub(super) fn has_ideal_sizes(self) -> bool {
        self.preference == 0 && self.balance == 0
    }
}

struct Goal {
    sizes: Vec<[i64; 2]>,
    starts: Vec<[i64; 2]>,
    anchor: [i64; 2],
}

pub(super) struct Objective {
    goals: Vec<Goal>,
    balanced_sizes: Vec<[i64; 2]>,
    balance_low: [i64; 2],
    balance_high: [i64; 2],
    movement_weight: i128,
    balance_weight: i128,
    preference_weight: i128,
}

fn distance(target: [i64; 2], actual: [i64; 2]) -> i128 {
    i128::from((target[0] - actual[0]).abs()) + i128::from((target[1] - actual[1]).abs())
}

fn relative(from: [i64; 2], to: [i64; 2]) -> [i64; 2] {
    [to[0] - from[0], to[1] - from[1]]
}

impl Objective {
    pub(super) fn new(
        area: Rect,
        slots: &[Slot],
        budget: &mut Budget,
    ) -> Result<Self, LayoutError> {
        // 相对位置弧随槽位数平方增长。按一个稠密网络的尺度预留预算，
        // 在分配网络前拦下过大的输入。
        let count = slots.len();
        let members = slots.iter().map(|slot| slot.members.len()).sum::<usize>();
        budget.spend(
            count
                .saturating_mul(count)
                .saturating_add(members)
                .saturating_mul(count),
        )?;
        let goals: Vec<_> = slots
            .iter()
            .map(|slot| {
                let starts: Vec<_> = slot
                    .members
                    .iter()
                    .map(|member| {
                        [
                            i64::from(member.current.x) - i64::from(area.x),
                            i64::from(member.current.y) - i64::from(area.y),
                        ]
                    })
                    .collect();
                let sizes = slot
                    .members
                    .iter()
                    .filter_map(|member| {
                        member
                            .preferred_size
                            .map(|size| [i64::from(size.width), i64::from(size.height)])
                    })
                    .collect();
                let anchor = std::array::from_fn(|axis| {
                    let mut positions: Vec<_> = starts.iter().map(|point| point[axis]).collect();
                    positions.sort_unstable();
                    positions[(positions.len() - 1) / 2]
                });
                Goal {
                    sizes,
                    starts,
                    anchor,
                }
            })
            .collect();

        // 每层权重大于所有后续层的最大可能代价，搜索不会用次要指标交换主要指标。
        // 两轴合计的每个代价项都以当前坐标差和工作区跨度的上界计。
        let distance_limit = 2 * (i128::from(u32::MAX) + i128::from(i32::MAX));
        let count = slots.len() as i128;
        let members = members as i128;
        let movement_weight = 1 + distance_limit * count * (count - 1) / 2;
        let balance_weight = movement_weight
            .checked_mul(1 + distance_limit * members)
            .ok_or(LayoutError::SearchLimit)?;
        let preference_weight = balance_weight
            .checked_mul(1 + distance_limit * count)
            .ok_or(LayoutError::SearchLimit)?;

        // 无偏好槽位以等分工作区的行列尺寸为目标。余下的像素可向上或向下取整。
        let mut balanced_sizes = Vec::new();
        let count = slots.len() as i64;
        for columns in 1..=count {
            if count % columns != 0 {
                continue;
            }
            let rows = count / columns;
            let width = i64::from(area.width);
            let height = i64::from(area.height);
            for w in [width / columns, (width + columns - 1) / columns] {
                for h in [height / rows, (height + rows - 1) / rows] {
                    balanced_sizes.push([w.max(1), h.max(1)]);
                }
            }
        }
        balanced_sizes.sort_unstable();
        balanced_sizes.dedup();
        let balance_low =
            std::array::from_fn(|axis| balanced_sizes.iter().map(|s| s[axis]).min().unwrap());
        let balance_high =
            std::array::from_fn(|axis| balanced_sizes.iter().map(|s| s[axis]).max().unwrap());
        Ok(Self {
            goals,
            balanced_sizes,
            balance_low,
            balance_high,
            movement_weight,
            balance_weight,
            preference_weight,
        })
    }

    pub(super) fn balanced_sizes(&self) -> &[[i64; 2]] {
        &self.balanced_sizes
    }

    pub(super) fn require_balanced(
        &self,
        network: &mut Network,
        axis: usize,
        size_targets: &[Option<[i64; 2]>],
    ) {
        for (i, goal) in self.goals.iter().enumerate() {
            if let Some(size) = goal.sizes.first().copied().or(size_targets[i]) {
                network.hard(start(i), end(i), size[axis]);
                network.hard(end(i), start(i), -size[axis]);
            } else {
                network.hard(start(i), end(i), self.balance_high[axis]);
                network.hard(end(i), start(i), -self.balance_low[axis]);
            }
        }
    }

    pub(super) fn balanced_seed(
        &self,
        area: [i64; 2],
        slots: &[Slot],
    ) -> Option<(Score, Vec<Target>)> {
        let count = slots.len() as i64;
        let mut best = None;
        let unspecified = vec![None; slots.len()];
        for columns in (1..=count).filter(|columns| count % columns == 0) {
            let divisions = [columns, count / columns];
            let targets = slots
                .iter()
                .zip(&self.goals)
                .enumerate()
                .map(|(i, (slot, goal))| {
                    let index = [i as i64 % columns, i as i64 / columns];
                    let minimum = [
                        i64::from(slot.minimum.width),
                        i64::from(slot.minimum.height),
                    ];
                    let low: [i64; 2] =
                        std::array::from_fn(|axis| area[axis] * index[axis] / divisions[axis]);
                    let high: [i64; 2] = std::array::from_fn(|axis| {
                        area[axis] * (index[axis] + 1) / divisions[axis]
                    });
                    let available = relative(low, high);
                    if (0..2).any(|axis| minimum[axis] > available[axis]) {
                        return None;
                    }
                    let size = if slot.fixed.is_some() {
                        minimum
                    } else if let Some(preferred) = goal.sizes.first() {
                        std::array::from_fn(|axis| {
                            preferred[axis].clamp(minimum[axis], available[axis])
                        })
                    } else {
                        available
                    };
                    let start = std::array::from_fn(|axis| {
                        goal.anchor[axis].clamp(low[axis], high[axis] - size[axis])
                    });
                    Some(Target { start, size })
                })
                .collect::<Option<Vec<_>>>();
            if let Some(targets) = targets {
                let (_, score, _) = self.score(&targets, &unspecified);
                if best
                    .as_ref()
                    .is_none_or(|(previous, layout)| (score, &targets) < (*previous, layout))
                {
                    best = Some((score, targets));
                }
            }
        }
        best
    }

    pub(super) fn apply(
        &self,
        network: &mut Network,
        axis: usize,
        size_targets: &[Option<[i64; 2]>],
    ) {
        for (i, goal) in self.goals.iter().enumerate() {
            if goal.sizes.is_empty() {
                let (low, high) = size_targets[i]
                    .map_or((self.balance_low[axis], self.balance_high[axis]), |size| {
                        (size[axis], size[axis])
                    });
                network.soft(start(i), end(i), low, high, self.balance_weight);
            }
            for size in &goal.sizes {
                network.soft(
                    start(i),
                    end(i),
                    size[axis],
                    size[axis],
                    self.preference_weight,
                );
            }
            for current in &goal.starts {
                network.soft(
                    STABLE_ORIGIN,
                    start(i),
                    current[axis],
                    current[axis],
                    self.movement_weight,
                );
            }
            for (j, other) in self.goals.iter().enumerate().skip(i + 1) {
                let offset = other.anchor[axis] - goal.anchor[axis];
                network.soft(start(i), start(j), offset, offset, 1);
            }
        }
    }

    pub(super) fn score(
        &self,
        targets: &[Target],
        size_targets: &[Option<[i64; 2]>],
    ) -> (Score, Score, Option<usize>) {
        let mut bound = Score::default();
        let mut actual_balance = 0;
        let mut refine = None;
        for (i, (goal, target)) in self.goals.iter().zip(targets).enumerate() {
            if goal.sizes.is_empty() {
                let actual = self
                    .balanced_sizes
                    .iter()
                    .map(|&size| distance(size, target.size))
                    .min()
                    .unwrap();
                actual_balance += actual;
                let relaxed = if let Some(size) = size_targets[i] {
                    distance(size, target.size)
                } else {
                    let closest = std::array::from_fn(|axis| {
                        target.size[axis].clamp(self.balance_low[axis], self.balance_high[axis])
                    });
                    let relaxed = distance(closest, target.size);
                    if relaxed < actual && refine.is_none() {
                        refine = Some(i);
                    }
                    relaxed
                };
                bound.balance += relaxed;
            }
            bound.preference += goal
                .sizes
                .iter()
                .map(|&size| distance(size, target.size))
                .sum::<i128>();
            bound.movement += goal
                .starts
                .iter()
                .map(|&start| distance(start, target.start))
                .sum::<i128>();
            for (j, other) in self.goals.iter().enumerate().skip(i + 1) {
                bound.relative += distance(
                    relative(goal.anchor, other.anchor),
                    relative(target.start, targets[j].start),
                );
            }
        }
        (
            bound,
            Score {
                balance: actual_balance,
                ..bound
            },
            refine,
        )
    }
}
