//! 软差分约束的绝对误差拆成两个单边线性代价。对偶是最小费用环流：
//! 弧费用是差分上限，软弧容量是误差权重。最优残量图的势给出整数坐标。

use super::LayoutError;

pub(super) const STABLE_ORIGIN: usize = 0;
const SEARCH_BUDGET: usize = 40_000_000;

pub(in crate::layout) struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(SEARCH_BUDGET)
    }
}

impl Budget {
    #[cfg(test)]
    pub(in crate::layout) const fn limited(units: usize) -> Self {
        Self(units)
    }

    pub(in crate::layout) fn spend(&mut self, amount: usize) -> Result<(), LayoutError> {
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

    fn reduced_cost(self, potential: &[i64]) -> i64 {
        self.cost + potential[self.from] - potential[self.to]
    }
}

pub(super) struct Network {
    adjacency: Vec<Vec<usize>>,
    edges: Vec<Edge>,
}

struct Paths {
    distance: Vec<Option<i64>>,
    previous: Vec<Option<usize>>,
}

impl Network {
    pub(super) fn new(vertices: usize) -> Self {
        Self {
            adjacency: vec![Vec::new(); vertices],
            edges: Vec::new(),
        }
    }

    fn arc(&mut self, from: usize, to: usize, limit: i64, capacity: Option<i128>) {
        self.adjacency[from].push(self.edges.len());
        self.edges.push(Edge {
            from,
            to,
            cost: limit,
            capacity,
        });
        self.adjacency[to].push(self.edges.len());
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

    fn send(&mut self, index: usize, flow: i128) -> Result<(), LayoutError> {
        if let Some(capacity) = &mut self.edges[index].capacity {
            *capacity -= flow;
        }
        if let Some(reverse) = &mut self.edges[index ^ 1].capacity {
            *reverse = reverse.checked_add(flow).ok_or(LayoutError::SearchLimit)?;
        }
        Ok(())
    }

    pub(super) fn minimize(mut self, budget: &mut Budget) -> Result<Option<Vec<i64>>, LayoutError> {
        let Some(mut potential) = self.hard_potential(budget)? else {
            return Ok(None);
        };
        let original_count = self.edges.len();
        let vertices = self.adjacency.len();
        let mut excess = vec![0_i128; vertices];

        // 先饱和负约化费用的软弧，得到费用非负的残量网络。
        // 再从多流节点向少流节点按最短路补流，恢复环流的流量守恒。
        for index in (0..original_count).step_by(2) {
            let edge = self.edges[index];
            if let Some(capacity) = edge.capacity.filter(|_| edge.reduced_cost(&potential) < 0) {
                self.send(index, capacity)?;
                excess[edge.from] = excess[edge.from]
                    .checked_sub(capacity)
                    .ok_or(LayoutError::SearchLimit)?;
                excess[edge.to] = excess[edge.to]
                    .checked_add(capacity)
                    .ok_or(LayoutError::SearchLimit)?;
            }
        }
        if excess.iter().any(|&flow| flow != 0) {
            let source = vertices;
            let sink = vertices + 1;
            self.adjacency.extend([Vec::new(), Vec::new()]);
            potential.extend([0, 0]);
            for (i, flow) in excess.into_iter().enumerate() {
                if flow > 0 {
                    self.arc(source, i, potential[i], Some(flow));
                } else if flow < 0 {
                    self.arc(
                        i,
                        sink,
                        -potential[i],
                        Some(flow.checked_neg().ok_or(LayoutError::SearchLimit)?),
                    );
                }
            }
            while self.adjacency[source]
                .iter()
                .any(|&i| self.edges[i].residual())
            {
                let Paths { distance, previous } =
                    self.shortest_paths(source, &potential, budget)?;
                let mut path = Vec::new();
                let mut current = sink;
                let mut flow = i128::MAX;
                while current != source {
                    let index = previous[current].expect("硬边连接全部原始顶点");
                    let edge = self.edges[index];
                    if let Some(capacity) = edge.capacity {
                        flow = flow.min(capacity);
                    }
                    path.push(index);
                    current = edge.from;
                }
                for index in path {
                    self.send(index, flow)?;
                }
                let furthest = distance.iter().flatten().copied().max().unwrap_or_default();
                for (value, distance) in potential.iter_mut().zip(distance) {
                    *value += distance.unwrap_or(furthest);
                }
            }
        }
        self.minimum_potential(vertices, original_count, budget)
            .map(Some)
    }

    fn hard_potential(&self, budget: &mut Budget) -> Result<Option<Vec<i64>>, LayoutError> {
        let mut distance = vec![0; self.adjacency.len()];
        for _ in 0..distance.len() {
            budget.spend(self.edges.len())?;
            let mut changed = false;
            for edge in self.edges.iter().filter(|edge| edge.capacity.is_none()) {
                let next = distance[edge.from] + edge.cost;
                if next < distance[edge.to] {
                    distance[edge.to] = next;
                    changed = true;
                }
            }
            if !changed {
                return Ok(Some(distance));
            }
        }
        // 第 n 轮仍可松弛，硬约束含负环。
        Ok(None)
    }

    fn shortest_paths(
        &self,
        source: usize,
        potential: &[i64],
        budget: &mut Budget,
    ) -> Result<Paths, LayoutError> {
        let vertices = self.adjacency.len();
        budget.spend(
            vertices
                .saturating_mul(vertices)
                .saturating_add(self.edges.len()),
        )?;
        let mut distance = vec![None; vertices];
        let mut previous = vec![None; vertices];
        let mut visited = vec![false; vertices];
        distance[source] = Some(0);
        for _ in 0..vertices {
            let next = distance
                .iter()
                .enumerate()
                .filter(|(i, _)| !visited[*i])
                .filter_map(|(i, value)| value.map(|value| (value, i)))
                .min();
            let Some((cost, from)) = next else {
                break;
            };
            visited[from] = true;
            for &index in &self.adjacency[from] {
                let edge = self.edges[index];
                if edge.residual() {
                    let candidate = cost + edge.reduced_cost(potential);
                    if distance[edge.to].is_none_or(|old| candidate < old) {
                        distance[edge.to] = Some(candidate);
                        previous[edge.to] = Some(index);
                    }
                }
            }
        }
        Ok(Paths { distance, previous })
    }

    fn minimum_potential(
        &self,
        vertices: usize,
        original_count: usize,
        budget: &mut Budget,
    ) -> Result<Vec<i64>, LayoutError> {
        // 到原点的反向最短路取负，给出同时逐点最小的最优势。
        // 每个槽位先比较起点再比较尺寸，因此这也是固定 ID 顺序下的最小几何。
        let mut distance = vec![None; vertices];
        distance[STABLE_ORIGIN] = Some(0);
        for _ in 1..vertices {
            budget.spend(original_count)?;
            let mut any = false;
            for edge in self.edges[..original_count]
                .iter()
                .filter(|edge| edge.residual())
            {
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
