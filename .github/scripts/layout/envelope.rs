//! Conditional predictions from a single row. Never pick a behavior on its behalf.
use crate::predict::{Input, Zone};
fn strip(z: &Zone) -> Option<(i32, i32)> {
    if z.kind != 6 || z.cells.len() < 4 {
        return None;
    }
    let [x, y, w, h] = z.cells[0];
    let step = z.cells[1][0] - x;
    if step < w
        || x < z.bound[0]
        || step <= 0
        || !z
            .cells
            .iter()
            .enumerate()
            .all(|(j, a)| *a == [x + j as i32 * step, y, w, h])
    {
        return None;
    }
    // Equal leading/trailing insets and no extra gap after the last item.
    let loss = 2 * (x - z.bound[0]) - (step - w);
    let critical = step * z.cells.len() as i32 + loss;
    if critical > z.bound[2] {
        return None;
    }
    Some((step, loss))
}
// -1 means unknown. Bounds are under fixed overlap and at most one pixel of skew.
pub fn band(f: &Input, g: usize, t: [i32; 2]) -> [i32; 6] {
    let z = &f.areas[g];
    let mut ans = [-1; 6];
    let n = z.cells.len() as i32;
    if n < 2 || t[0] > f.size[0] {
        return ans;
    }
    let shrink = f.size[0] - t[0];
    if z.kind == 1 {
        let c = &z.cells;
        let y = c[0][1] + c[0][3] / 2;
        let cross = |b: &[i32; 4]| b[1] <= y && b[1] + b[3] > y;
        let min = c.iter().map(|b| b[2]).min().unwrap();
        let overlap = c[0][0] + c[0][2] - c[1][0];
        if !c.iter().all(|b| cross(b) && b[2] <= min + 1)
            || !c
                .windows(2)
                .all(|p| p[1][0] > p[0][0] && (p[0][0] + p[0][2] - p[1][0] - overlap).abs() <= 1)
        {
            return ans;
        }
        let right = c.iter().map(|b| b[0] + b[2]).max().unwrap();
        let end = f
            .areas
            .iter()
            .flat_map(|z| z.cells.iter())
            .filter(|b| cross(b) && b[0] >= right)
            .map(|b| b[0])
            .min()
            .unwrap_or(f.size[0]);
        let gap = (end - right).max(0);
        let sum = c.iter().map(|b| b[2]).sum::<i32>();
        ans[0] = gap;
        ans[1] = (sum - shrink).max(0) / n;
        ans[2] = (sum - (shrink - gap).max(0)).max(0) / n;
    } else if let Some((step, loss)) = strip(z) {
        let capacity = ((z.bound[2] - shrink - loss).max(0) / step).min(n);
        ans[3] = capacity;
        if capacity > 0 {
            ans[4] = (n + capacity - 1) / capacity
        }
        ans[5] = f.size[0] - z.bound[2] + n * step + loss;
    }
    ans
}
pub fn refine(f: &Input, goals: &mut [[i32; 2]; 19]) {
    // Test only the first eligible uniform row and do not enlarge the window.
    let limit = (0..f.areas.len())
        .map(|g| band(f, g, f.size)[5])
        .find(|v| *v >= f.size[0] / 2 && *v < f.size[0]);
    if let Some(k) = limit {
        for (j, w) in [k + 1, k, k - 1, k].into_iter().enumerate() {
            goals[10 + j] = [w, f.size[1]]
        }
    }
}
pub fn forecasts(f: &Input, goals: &[[i32; 2]]) -> Vec<String> {
    let mut v = vec![];
    for (i, t) in goals.iter().enumerate() {
        for g in 0..f.areas.len() {
            v.push(format!(
                "LAB BAND {i} {g} {}",
                crate::predict::numbers(&band(f, g, *t))
            ))
        }
    }
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neighboring_row_limits_slack() {
        let f = Input {
            size: [220, 180],
            areas: vec![
                Zone {
                    kind: 1,
                    bound: [0, 0, 100, 23],
                    cells: vec![[0, 0, 52, 23], [48, 0, 52, 23]],
                },
                Zone {
                    kind: 6,
                    bound: [0, 0, 220, 23],
                    cells: vec![[124, 0, 15, 23], [150, 0, 15, 23]],
                },
            ],
            ..Default::default()
        };
        assert_eq!(band(&f, 0, [180, 180]), [24, 32, 44, -1, -1, -1]);
        assert_eq!(band(&f, 1, [180, 180]), [-1; 6]);
    }
    #[test]
    fn inferred_edge_is_reversible() {
        let f = Input {
            size: [123, 98],
            areas: vec![Zone {
                kind: 6,
                bound: [0, 0, 123, 98],
                cells: (0..4).map(|i| [4 + 20 * i, 2, 18, 22]).collect(),
            }],
            ..Default::default()
        };
        let mut q = [f.size; 19];
        refine(&f, &mut q);
        assert_eq!(&q[10..14], &[[87, 98], [86, 98], [85, 98], [86, 98]]);
        assert_eq!(&band(&f, 0, q[11])[3..], &[4, 1, 86]);
        assert_eq!(&band(&f, 0, q[12])[3..], &[3, 2, 86])
    }
}
