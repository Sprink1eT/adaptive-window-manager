//! Second, independent hypothesis from the pilot. Never consume later geometry.
//! Use a scalar control query to estimate pitch, not the full window size.
use crate::predict::{numbers, Input};
fn estimate(n: i32, answer: [i32; 6]) -> i32 {
    let [w1, h1, w2, h2, wn, hn] = answer;
    let d = h2 - h1;
    if (3..=5000).contains(&n)
        && w1 > 0
        && w1 == w2
        && w1 == wn
        && h1 > 0
        && (2..=512).contains(&d)
        && hn - h1 == (n - 1) * d
    {
        d
    } else {
        -1
    }
}
fn visible_rows(f: &Input) -> i32 {
    let mut rows = f.areas.iter().filter(|a| a.kind == 4 && a.cells.len() >= 3);
    let Some(g) = rows.next() else { return -1 };
    if rows.next().is_some() {
        return -1;
    }
    let first = g.cells[0][3];
    if first > 1
        && g.cells
            .windows(2)
            .all(|v| v[0][3] == first && v[1][1] - v[0][1] == first)
        && g.cells.last().is_some_and(|r| r[3] <= first)
    {
        first
    } else {
        -1
    }
}
// Output query pitch, geometry pitch, chosen pitch, raw and adjusted capacities,
// adjusted column count, client w/h, expected horizontal page and available rows.
pub fn fit(f: &Input, goal: [i32; 2], style: [i32; 5], answer: [i32; 6]) -> [i32; 10] {
    let [k, w, h, n, edit, head, px, rx, _, moved, _] = f.scalar;
    let [bar_x, bar_y, wide, tall, indent] = style;
    let (cw, ch) = (w + goal[0] - f.size[0], h + goal[1] - f.size[1]);
    let mut r = [-1; 10];
    if !matches!(k, 1 | 2) || n <= 0 || moved != 0 || cw <= 0 || ch <= 0 {
        return r;
    }
    r[0] = if k == 1 { estimate(n, answer) } else { -1 };
    r[1] = if k == 1 { visible_rows(f) } else { -1 };
    if r[0] > 0 && r[1] > 0 && r[0] != r[1] {
        return r;
    }
    let dy = if k == 1 { r[0].max(r[1]) } else { edit };
    let top = if k == 1 { head } else { 0 };
    if top < 0 || dy <= 0 || wide <= 0 || tall <= 0 {
        return r;
    }
    r[2] = dy;
    r[3] = (ch - top).max(0) / dy;
    // Shrinking can introduce a scrollbar along the other axis. Do not assume
    // an existing scrollbar disappears. A missing range leaves the width unknown.
    let pad = if px > 0 && px < rx {
        (w - px).max(0)
    } else {
        indent.max(0)
    };
    let total = if k == 1 && !f.cols.is_empty() {
        f.cols.iter().sum::<i32>()
    } else {
        rx
    };
    let (mut x, mut y) = (cw, ch);
    for _ in 0..3 {
        if bar_x == 0 && total > 0 && total > x - pad {
            y = ch - tall
        }
        if bar_y == 0 && n > (y - top).max(0) / dy {
            x = cw - wide
        }
    }
    if x <= 0 || y <= 0 {
        return r;
    }
    r[4] = (y - top).max(0) / dy;
    if k == 1 && !f.cols.is_empty() {
        let mut right = 0;
        r[5] = 0;
        for v in &f.cols {
            right += v;
            r[5] += i32::from(*v > 0 && right <= x)
        }
    }
    r[6] = x;
    r[7] = y;
    if rx > 0 {
        r[8] = (x - pad).max(0).min(rx)
    }
    r[9] = n.min(r[4]);
    r
}
pub fn predictions(
    f: &Input,
    targets: &[[i32; 2]],
    style: [i32; 5],
    answers: &[[i32; 6]],
) -> Vec<String> {
    assert_eq!(targets.len(), answers.len());
    let mut out = vec![format!("LAB METRICS {}", numbers(&style))];
    for (i, t) in targets.iter().enumerate() {
        out.push(format!(
            "LAB FIT {i} {}",
            numbers(&fit(f, *t, style, answers[i]))
        ))
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flat_response_is_not_a_pitch() {
        assert_eq!(estimate(9, [80, 40, 80, 40, 80, 40]), -1);
        assert_eq!(estimate(9, [80, 40, 80, 60, 80, 200]), 20);
        assert_eq!(estimate(9, [80, 40, 80, 60, 80, 201]), -1);
    }
    #[test]
    fn truncated_last_row_does_not_poison_prior_rows() {
        let mut a = Input::default();
        a.areas.push(crate::predict::Zone {
            kind: 4,
            bound: [0; 4],
            cells: vec![[2, 11, 40, 19], [2, 30, 40, 19], [2, 49, 40, 5]],
        });
        assert_eq!(visible_rows(&a), 19);
        a.areas[0].cells[1][3] = 18;
        assert_eq!(visible_rows(&a), -1)
    }
    #[test]
    fn edit_has_no_header() {
        let m = Input {
            size: [600, 400],
            scalar: [2, 571, 300, 50, 17, -1, 565, 999, 17, 0, -1],
            ..Input::default()
        };
        assert_eq!(fit(&m, [590, 360], [1, 1, 17, 17, 6], [-1; 6])[4], 15)
    }
    #[test]
    fn scrollbar_can_change_the_other_axis() {
        let m = Input {
            size: [600, 400],
            scalar: [1, 570, 300, 10, 0, 20, 540, 540, 10, 0, -1],
            cols: vec![260, 280],
            ..Input::default()
        };
        let a = fit(
            &m,
            [559, 300],
            [0, 0, 17, 17, 0],
            [540, 56, 540, 76, 540, 236],
        );
        assert_eq!(&a[3..], [9, 8, 1, 512, 183, 512, 8])
    }
}
