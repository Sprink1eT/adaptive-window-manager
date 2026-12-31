//! Separate executable. Confidence is an evidence policy, not a probability.
//! Input has no trial number, identity, stimulus, label, interval or future features.
//! 0 unknown, 1 width, 2 height, 3 tab strip, 4 editor, 5 document, 6 list, 7 toolbar.
use std::io::{self, BufRead};
#[derive(Default)]
struct Model {
    last: usize,
    run: u32,
    silent: u32,
    edges: [[u16; 8]; 8],
}
fn single(mask: usize) -> usize {
    if (1..=16).contains(&mask) && mask.is_power_of_two() {
        mask.trailing_zeros() as usize + 1
    } else {
        0
    }
}
impl Model {
    fn observe(
        &mut self,
        [focus, selected, uia, native, owner, gate, axes]: [usize; 7],
    ) -> [usize; 10] {
        assert!(
            focus <= 7
                && selected <= 1
                && uia <= 31
                && native <= 3
                && owner <= 7
                && gate <= 2
                && axes <= 3
        );
        // A snapshot has no reliable way to split two axes of the same focused area.
        let snapshot = if focus != 0 {
            focus
        } else if selected == 1 {
            3
        } else {
            0
        };
        let default_axis = if axes & 2 != 0 {
            2
        } else if axes & 1 != 0 {
            1
        } else {
            snapshot
        };
        let ua = single(uia);
        let win = single(native);
        let combined = single(uia | native);
        let now = if gate == 0 { combined } else { 0 };
        let old = self.last;
        if gate != 0 || (combined == 0 && uia | native != 0) {
            *self = Self::default();
        } else if now != 0 {
            if old != 0 && self.silent == 0 {
                self.edges[old][now] = self.edges[old][now].saturating_add(1);
            }
            self.run = if old == now && self.silent == 0 {
                self.run + 1
            } else {
                1
            };
            self.last = now;
            self.silent = 0;
        } else {
            self.silent += 1;
            if self.silent >= 2 {
                self.last = 0;
                self.run = 0;
            }
        }
        let recent = self.last;
        let strict = if self.run >= 2 && self.silent == 0 {
            recent
        } else {
            0
        };
        // Learn only from acknowledged changes of OBSERVABLE STATE.
        // Use the row for the new state to predict the *following* interval.
        let row = &self.edges[recent];
        let best = (1..8).max_by_key(|&i| row[i]).unwrap();
        let support = row[best] as u32;
        let total = row.iter().map(|&x| x as u32).sum::<u32>();
        let transition =
            if recent > 0 && self.silent == 0 && support >= 2 && support * 3 >= total * 2 {
                best
            } else {
                0
            };
        let region = match now {
            1 | 2 => owner,
            k => k,
        };
        [
            snapshot,
            default_axis,
            ua,
            win,
            now,
            region,
            recent,
            strict,
            transition,
            if transition != 0 { transition } else { recent },
        ]
    }
}
fn main() {
    let mut m = Model::default();
    for (i, s) in io::stdin().lock().lines().enumerate() {
        let line = s.unwrap();
        let features = line
            .split_whitespace()
            .map(|n| n.parse::<usize>().unwrap())
            .collect::<Vec<_>>();
        let y = m.observe(features.try_into().expect("seven features"));
        print!("LAB EST {i}");
        for a in y {
            print!(" {a}");
        }
        println!();
    }
}
#[cfg(test)]
mod test {
    use super::*;
    fn event(a: usize) -> [usize; 7] {
        [6, 0, a, a, 6, 0, 3]
    }
    #[test]
    fn focused_list_is_not_an_axis() {
        let r = Model::default().observe(event(0));
        assert_eq!([r[0], r[4], r[6]], [6, 0, 0]);
    }
    #[test]
    fn same_owner_opposite_costs() {
        let mut m = Model::default();
        let x = m.observe(event(1));
        let y = m.observe(event(2));
        assert_eq!(x[0], y[0]);
        assert_eq!(x[5], y[5]);
        assert_ne!(x[4], y[4]);
        assert_eq!(y[7], 0)
    }
    #[test]
    fn resize_does_not_vote() {
        let mut m = Model::default();
        m.observe(event(1));
        let mut e = event(2);
        e[5] = 1;
        let p = m.observe(e);
        assert_eq!(p[2], 2);
        assert_eq!(p[3], 2);
        assert_eq!(&p[4..], &[0; 6])
    }
    #[test]
    fn held_selection_is_not_a_change() {
        let r = Model::default().observe([4, 1, 0, 0, 0, 0, 0]);
        assert_eq!([r[0], r[4]], [4, 0])
    }
    #[test]
    fn cross_channel_conflict_and_multi_action() {
        let mut m = Model::default();
        m.observe(event(1));
        for e in [[4, 0, 1, 2, 4, 0, 3], [4, 1, 12, 0, 0, 0, 0]] {
            assert_eq!(&m.observe(e)[4..], &[0; 6]);
        }
    }
    #[test]
    fn dual_channel_agreement_counts_once() {
        let mut m = Model::default();
        assert_eq!(m.observe(event(1))[7], 0);
        assert_eq!(m.observe(event(1))[7], 1)
    }
    #[test]
    fn late_cut_forgets_the_past() {
        let mut m = Model::default();
        m.observe(event(2));
        let mut x = event(2);
        x[5] = 2;
        assert_eq!(m.observe(x)[6], 0)
    }
    #[test]
    fn quiet_expiry() {
        let mut m = Model::default();
        m.observe(event(1));
        assert_eq!(m.observe(event(0))[6], 1);
        assert_eq!(m.observe(event(0))[6], 0)
    }
    #[test]
    fn learn_alternation_without_labels() {
        let mut m = Model::default();
        for i in [1, 2, 1, 2] {
            assert_eq!(m.observe(event(i))[8], 0)
        }
        assert_eq!(m.observe(event(1))[8], 2);
        assert_eq!(m.observe(event(2))[8], 1);
    }
    #[test]
    fn any_suffix_shares_same_prefix() {
        fn run(s: &[usize]) -> Vec<[usize; 10]> {
            let mut m = Model::default();
            s.iter().map(|&a| m.observe(event(a))).collect()
        }
        assert_eq!(&run(&[1, 1, 2, 1, 1])[..3], &run(&[1, 1, 2, 2, 2])[..3]);
    }
}
