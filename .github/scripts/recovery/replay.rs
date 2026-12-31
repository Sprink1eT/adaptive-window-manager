//! Offline replay accepts only one numeric starting snapshot. Reject future
//! samples, actual destinations, host information, truth and sealed predictions.
#[cfg(test)]
mod after;
mod choice;
use choice::*;
use std::io::{self, BufRead};
fn main() {
    let mut z = Input::default();
    let mut expected = None;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let v = line.split_whitespace().collect::<Vec<_>>();
        assert!(v.len() >= 3 && v[0] == "LAB" && v[2] == "0");
        let t: Vec<i32> = v[3..].iter().map(|s| s.parse().unwrap()).collect();
        assert!(t.iter().all(|n| n.unsigned_abs() <= 10_000_000));
        match v[1] {
            "FAST" if t.len() == 5 && expected.is_none() => {
                z.fast = true;
                z.flow = t.as_slice().try_into().unwrap()
            }
            "LIGHT" if expected.is_none() && t.len() == 3 => z.rail = t[1],
            "OBS" if expected.is_none() && t.len() == 6 => {
                z.size = [t[0], t[1]];
                z.limit = [t[2], t[3]];
                z.incomplete = t[4] != 0;
                assert!(
                    (0..2).all(|i| z.size[i] > 0 && z.size[i] <= z.limit[i] && z.limit[i] <= 8192)
                );
                expected = Some(t[5] as usize);
            }
            "LOCAL" if expected.is_some() && z.local.is_empty() && (18..=66).contains(&t.len()) => {
                z.local = t
            }
            "ITEM" if !z.local.is_empty() && z.items.len() < 1024 => {
                assert_eq!(t[0], z.items.len() as i32);
                z.items.push(t[1..].try_into().unwrap());
            }
            _ => panic!("snapshot only"),
        }
    }
    assert!(expected == Some(z.items.len()) && !z.local.is_empty() && z.points.is_empty());
    for s in report(&z) {
        println!("{s}")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Input {
        Input {
            size: [500, 300],
            limit: [900, 600],
            ..Default::default()
        }
    }
    fn item(id: i32, p: i32, role: i32, x: i32, w: i32) -> Item {
        let mut n = [-1; 27];
        n[..9].copy_from_slice(&[id, p, role, x, 10, w, 30, 0, 1]);
        n
    }
    fn paired() -> Input {
        let mut z = base();
        z.items = vec![
            item(1, 0, 50032, 0, 500),
            item(2, 0, 50030, 10, 480),
            item(3, 1, 50000, 20, 64),
            item(4, 1, 50000, 475, 70),
        ];
        z.items[3][7] = 1;
        z
    }
    #[test]
    fn empty_means_no_basis() {
        let z = base();
        assert_eq!(z.plan()[0].route, 0);
        assert_eq!(z.schedule(z.plan())[2], z.size)
    }
    #[test]
    fn right_peer_and_clip() {
        let mut z = paired();
        assert_eq!(
            z.plan()[0],
            Candidate {
                route: 2,
                size: [555, 300],
                witness: 2,
                target: 4
            }
        );
        z.items[2][0] = 0;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn unrelated_or_below_fold() {
        let mut z = paired();
        z.items[3][4] = 42;
        assert_eq!(z.plan()[0].route, 0);
        z = paired();
        z.items[3][1] = 0;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn incomplete_or_scrolled() {
        let mut z = paired();
        z.incomplete = true;
        assert_eq!(z.plan()[0].route, 0);
        z.incomplete = false;
        z.items[1][20] = 750;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn percent_and_cap() {
        let mut z = paired();
        z.items.truncate(2);
        z.items[1][16] = 1;
        z.items[1][18] = 75_000;
        z.items[1][20] = 0;
        assert_eq!(z.plan()[0].size, [660, 300]);
        z.limit[0] = 659;
        assert_eq!(z.plan()[0].route, 0);
        z.items[1][18] = 1;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn original_includes_enough_rows() {
        let mut z = base();
        z.local = vec![
            2, 1, 400, 190, 11, -1, 400, 10, 450, 11, 18, 0, 0, 1, 1, 17, 17, 0,
        ];
        assert_eq!(z.plan()[0].size, [550, 308]);
        z.local[12] = 1;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn first_complete_column_not_partial() {
        let mut z = base();
        z.local = vec![
            1, 1, 440, 200, 10, 8, 440, 8, 980, 10, -1, 20, 0, 1, 1, 17, 17, 0, 400, 130, 450,
        ];
        assert_eq!(z.plan()[0].size, [590, 300]);
        assert_eq!(z.plan()[0].target, 2);
        z.local[1] = 0;
        assert_eq!(z.plan()[0].route, 0);
    }
    #[test]
    fn independent_bar_samples_both_sides() {
        let mut z = base();
        z.rail = 54;
        let seq = z.schedule(z.plan());
        assert!(
            seq.contains(&[553, 300]) && seq.contains(&[554, 300]) && seq.contains(&[555, 300])
        );
        assert_eq!(seq[2], z.size);
        z.rail = 401;
        assert!(!z.schedule(z.plan()).contains(&[901, 300]))
    }
    #[test]
    fn rail_needs_independent_identity_and_pixel_check() {
        let mut z = base();
        z.rail = 62;
        z.fast = true;
        assert_eq!(z.plan()[0].route, 0);
        z.flow = [557, 495, 1, 495, 557];
        assert_eq!(z.plan()[0].size, [562, 300]);
        z.flow[3] = 494;
        assert_eq!(z.plan()[0].route, 0)
    }
    #[test]
    fn offscreen_false_cannot_hide_a_pixel_or_an_absent_peer() {
        let a = paired();
        let c = a.plan()[0];
        let mut b = paired();
        b.size = c.size;
        b.items[3][7] = 0;
        b.items[1][5] = 534;
        assert_eq!(crate::after::assess(c, &a, &b)[0], 0);
        b.items[1][5] = 535;
        b.points = vec![[4, 7, 0]];
        let v = crate::after::assess(c, &a, &b);
        assert_eq!((v[0], v[6], v[8]), (1, 1, 0));
        b.items[2][0] = 0;
        assert_eq!(crate::after::assess(c, &a, &b)[3], 1);
    }
    #[test]
    fn native_does_not_confirm_a_parent_only_change() {
        let mut a = base();
        a.local = vec![
            2, 1, 400, 190, 11, -1, 400, 10, 450, 11, 18, 0, 0, 1, 1, 17, 17, 0,
        ];
        let c = a.plan()[0];
        let mut b = base();
        b.size = c.size;
        b.local = a.local.clone();
        assert_eq!(crate::after::assess(c, &a, &b)[0], 0);
        b.local[6] = 450;
        b.local[7] = 11;
        assert_eq!(crate::after::assess(c, &a, &b)[0], 1);
        b.local[1] = 0;
        assert_eq!(crate::after::assess(c, &a, &b)[0], -1);
    }
    #[test]
    fn all_targets_bounded() {
        for i in 500..=900 {
            for j in [300, 301, 450, 600] {
                let mut z = paired();
                z.limit = [i, j];
                let p = z.plan();
                let seq = z.schedule(p);
                assert_eq!(seq[..4], [z.size, z.size, p[0].size, z.size]);
                assert_eq!(seq.last(), Some(&z.size));
                assert!(seq
                    .iter()
                    .all(|a| (500..=i).contains(&a[0]) && (300..=j).contains(&a[1])));
            }
        }
    }
}
