//! 按轴解整数差分约束。软约束的绝对误差拆成两个单边线性代价。
//! 对偶是最小费用环流：弧的费用是差分上限，软弧容量是误差权重。
//! 消去负环后，残量图的势同时满足硬约束与最优性条件。

use super::LayoutError;

pub(super) const STABLE_ORIGIN: usize = 0;
const SEARCH_BUDGET: usize = 40_000_000;

pub(super) struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(SEARCH_BUDGET)
    }
}

impl Budget {
    pub(super) fn spend(&mut self, amount: usize) -> Result<(), LayoutError> {
        self.0 = self.0.checked_sub(amount).ok_or(LayoutError::SearchLimit)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Edge {
    from: usize,
    to: usize,
    cost: i64,
    /// None 表示硬约束弧的容量无上限。
    capacity: Option<i128>,
}

impl Edge {
    fn residual(self) -> bool {
        self.capacity != Some(0)
    }
}

pub(super) struct Network {
    vertices: usize,
    edges: Vec<Edge>,
}

impl Network {
    pub(super) fn new(vertices: usize) -> Self {
        Self {
            vertices,
            edges: Vec::new(),
        }
    }

    fn arc(&mut self, from: usize, to: usize, limit: i64, capacity: Option<i128>) {
        self.edges.push(Edge {
            from,
            to,
            cost: limit,
            capacity,
        });
        self.edges.push(Edge {
            from: to,
            to: from,
            cost: -limit,
            capacity: Some(0),
        });
    }

    pub(super) fn hard(&mut self, from: usize, to: usize, limit: i64) {
        self.arc(from, to, limit, None);
    }

    pub(super) fn soft(&mut self, from: usize, to: usize, low: i64, high: i64, weight: i128) {
        self.arc(from, to, high, Some(weight));
        self.arc(to, from, -low, Some(weight));
    }

    /// 在加入软目标前，快速排除无解的硬分隔关系。
    pub(super) fn hard_feasible(&self, budget: &mut Budget) -> Result<bool, LayoutError> {
        self.negative_cycle(budget).map(|cycle| cycle.is_none())
    }

    pub(super) fn minimize(mut self, budget: &mut Budget) -> Result<Option<Vec<i64>>, LayoutError> {
        while let Some(cycle) = self.negative_cycle(budget)? {
            let Some(flow) = cycle.iter().filter_map(|&i| self.edges[i].capacity).min() else {
                return Ok(None);
            };
            for index in cycle {
                if let Some(capacity) = &mut self.edges[index].capacity {
                    *capacity -= flow;
                }
                if let Some(reverse) = &mut self.edges[index ^ 1].capacity {
                    *reverse = reverse.checked_add(flow).ok_or(LayoutError::SearchLimit)?;
                }
            }
        }
        self.minimum_potential(budget).map(Some)
    }

    fn negative_cycle(&self, budget: &mut Budget) -> Result<Option<Vec<usize>>, LayoutError> {
        let mut distance = vec![0; self.vertices];
        let mut predecessor = vec![0; self.vertices];
        let mut changed = 0;
        for _ in 0..self.vertices {
            budget.spend(self.edges.len())?;
            let mut any = false;
            for (index, edge) in self
                .edges
                .iter()
                .enumerate()
                .filter(|(_, edge)| edge.residual())
            {
                let next = distance[edge.from] + edge.cost;
                if next < distance[edge.to] {
                    distance[edge.to] = next;
                    predecessor[edge.to] = index;
                    changed = edge.to;
                    any = true;
                }
            }
            if !any {
                return Ok(None);
            }
        }
        // 第 n 轮仍松弛时，沿前驱走 n 步进入负环。
        for _ in 0..self.vertices {
            changed = self.edges[predecessor[changed]].from;
        }
        let first = changed;
        let mut cycle = Vec::new();
        loop {
            let index = predecessor[changed];
            cycle.push(index);
            changed = self.edges[index].from;
            if changed == first {
                return Ok(Some(cycle));
            }
        }
    }

    fn minimum_potential(&self, budget: &mut Budget) -> Result<Vec<i64>, LayoutError> {
        // 到原点的反向最短路取负，给出同时逐点最小的最优势。
        // 每个槽位先比较起点再比较尺寸，因此这也是固定 ID 顺序下的最小几何。
        let mut distance = vec![None; self.vertices];
        distance[STABLE_ORIGIN] = Some(0);
        for _ in 1..self.vertices {
            budget.spend(self.edges.len())?;
            let mut any = false;
            for edge in self.edges.iter().filter(|edge| edge.residual()) {
                if let Some(to_origin) = distance[edge.to] {
                    let next = edge.cost + to_origin;
                    if distance[edge.from].is_none_or(|old| next < old) {
                        distance[edge.from] = Some(next);
                        any = true;
                    }
                }
            }
            if !any {
                break;
            }
        }
        Ok(distance
            .into_iter()
            .map(|value| -value.expect("边界硬弧连接各端点与工作区原点"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_weights_and_canonical_ties_select_the_expected_coordinate() {
        for (first, second, expected) in [(3, 2, 2), (2, 3, 7), (1, 1, 2)] {
            let mut network = Network::new(2);
            network.hard(1, 0, 0);
            network.hard(0, 1, 10);
            network.soft(0, 1, 2, 2, first);
            network.soft(0, 1, 7, 7, second);
            assert_eq!(
                network.minimize(&mut Budget::default()).unwrap(),
                Some(vec![0, expected])
            );
        }
    }

    #[test]
    fn hard_inconsistency_is_distinct_from_exhausting_the_budget() {
        let mut network = Network::new(2);
        network.hard(1, 0, -11);
        network.hard(0, 1, 10);
        assert_eq!(network.minimize(&mut Budget::default()).unwrap(), None);
        let mut limited = Network::new(2);
        limited.hard(0, 1, 10);
        assert_eq!(
            limited.minimize(&mut Budget(0)),
            Err(LayoutError::SearchLimit)
        );
    }
}
