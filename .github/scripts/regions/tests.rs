use crate::{impact::*, model::*, regions::*, scoring::*, units::*};
fn pair(ns: Vec<Node>) -> Pair {
    Pair {
        size: [1200, 500],
        trees: [(); 2].map(|_| Tree {
            nodes: ns.clone(),
            ..Tree::default()
        }),
        children: Default::default(),
    }
}
fn commands() -> Vec<Node> {
    let mut ns = fake(&[50032, 50026, 50026, 50000, 50000, 50000, 50000]);
    for (i, n) in ns.iter_mut().enumerate().skip(3) {
        n.parent = if i <= 4 { 1 } else { 2 };
        n.enabled = 1;
    }
    ns
}
#[test]
fn adjacent_owners() {
    let p = pair(commands());
    let u = inventory(&p);
    let [a, b, c, d] = partitions(&p.trees[0].nodes, &u, &vec![]);
    assert_eq!(a, [0, 0, 0, 0]);
    assert_eq!(b, [0, 0, 2, 2]);
    assert_eq!(b, c);
    assert_eq!(d, c);
}
#[test]
fn motion_needs_two_different_widths() {
    let mut ns = commands();
    for n in &mut ns {
        n.parent = 0;
    }
    let make = |w: i32| {
        let mut p = pair(ns.clone());
        p.size[0] = w;
        for t in &mut p.trees {
            for n in &mut t.nodes[5..] {
                n.pos.x += 64
            }
        }
        p
    };
    for (w, expected) in [(750, 1), (620, 2)] {
        let data = [pair(ns.clone()), pair(ns.clone()), make(750), make(w)];
        let u = inventory(&data[0]);
        let [_, _, cold, cal] = partitions(&ns, &u, &history(&data, &u));
        assert_eq!(groups(&cold).len(), 1);
        assert_eq!(groups(&cal).len(), expected);
    }
}
#[test]
fn returning_path_cannot_train() {
    let mut ns = commands();
    for n in &mut ns {
        n.parent = 0;
    }
    let mut p = (0..12).map(|_| pair(ns.clone())).collect::<Vec<_>>();
    for (i, a) in p.iter_mut().enumerate().skip(7) {
        a.size[0] = 900 - i as i32;
        for t in &mut a.trees {
            t.nodes[6].pos.x += 64;
        }
    }
    let u = inventory(&p[0]);
    assert_eq!(groups(&partitions(&ns, &u, &history(&p, &u))[3]).len(), 1);
}
#[test]
fn table_links_header_through_wrapper() {
    let mut ns = fake(&[
        50032, 50008, 50034, 50035, 50007, 50020, 50000, 50006, 50014, 50000,
    ]);
    for (k, j) in [0, 0, 1, 2, 1, 4, 4, 6, 1, 8].into_iter().enumerate() {
        ns[k].parent = j
    }
    let p = pair(ns.clone());
    let u = inventory(&p);
    assert_eq!(
        u.iter().map(|v| v.kind).collect::<Vec<_>>(),
        [Kind::Column, Kind::Row, Kind::Auxiliary]
    );
    assert_eq!(partitions(&ns, &u, &vec![])[3], [0, 0, 2]);
}
#[test]
fn tab_accessory_is_not_a_tab() {
    let mut ns = fake(&[50032, 50018, 50019, 50000, 50006, 50020, 50037, 50000]);
    for (k, j) in [0, 0, 1, 2, 3, 2, 0, 6].into_iter().enumerate() {
        ns[k].parent = j
    }
    let p = pair(ns);
    assert_eq!(
        inventory(&p).iter().map(|u| u.kind).collect::<Vec<_>>(),
        [Kind::Tab, Kind::Auxiliary]
    );
}
#[test]
fn repeated_id_or_changed_focus_abstains() {
    let mut ns = commands();
    ns[3].id = ns[4].id.clone();
    let mut p = pair(ns);
    p.trees[1].nodes[5].focus = 1;
    assert_eq!(inventory(&p).len(), 1);
}
#[test]
fn hidden_and_miss_are_different() {
    let mut ns = commands();
    ns[6].native = 7;
    let mut b = pair(ns.clone());
    ns.pop();
    let mut q = pair(ns);
    assert_eq!(Scan::new(&q).cell(&b, 6, None, 0).state, GONE);
    q.trees[1].cut = true;
    assert_eq!(Scan::new(&q).cell(&b, 6, None, 0).state, UNKNOWN);
    for h in &mut b.children {
        h.insert(
            7,
            Child {
                tid: 17,
                shown: true,
                ..Child::default()
            },
        );
    }
    for h in &mut q.children {
        h.insert(
            7,
            Child {
                tid: 17,
                shown: false,
                ..Child::default()
            },
        );
    }
    assert_eq!(Scan::new(&q).cell(&b, 6, None, 0).state, HIDDEN);
}
#[test]
fn fold_evidence_follows_ancestor() {
    let mut ns = commands();
    ns[2].exp = 1;
    let p = pair(ns.clone());
    ns[2].exp = 0;
    ns.pop();
    let c = pair(ns);
    let s = Scan::new(&c);
    assert!(s.cell(&p, 2, None, 0).has(CLOSED));
    let m = s.cell(&p, 6, unit(&p.trees[0].nodes, 6).as_ref(), 0);
    assert_eq!(m.state, GONE);
    assert!(m.has(PARENT_CLOSED));
    assert!(!m.has(CLOSED));
}
#[test]
fn role_reused_in_another_container_is_uncertain() {
    let mut ns = commands();
    let p = pair(ns.clone());
    ns[3].parent = 2;
    assert_eq!(
        Scan::new(&pair(ns))
            .cell(&p, 3, Some(&inventory(&p)[0]), 0)
            .state,
        REBOUND
    )
}
#[test]
fn remnant_and_fragment_at_baseline() {
    let mut ns = fake(&[50032, 50008, 50007, 50007, 50007]);
    for n in &mut ns[2..] {
        n.parent = 1;
        n.pos.h = 19;
    }
    ns[4].pos.h = 3;
    let p = pair(ns.clone());
    let u = inventory(&p);
    let refs = reference(&u, &ns, &vec![0, 0, 0]);
    assert_eq!(refs, [19, 19, 19]);
    assert_eq!(Scan::new(&p).cell(&p, 4, None, refs[2]).state, FRAGMENT);
    assert_eq!(row_reference(&[15, 16, 17]), 0)
}
#[test]
fn losses_do_not_add_up_across_correlated_signals() {
    let mut c = Capacity::default();
    let b = Cell {
        flags: ENABLED | SELECTED | FOCUSED,
        ..Cell::default()
    };
    c.observe(
        b,
        Cell {
            state: GONE,
            ..Cell::default()
        },
    );
    assert_eq!(
        (c.direct_lost, c.protected_lost, c.gate(1), c.gate(2)),
        (1, 1, 0, -1)
    );
    c.observe(
        b,
        Cell {
            flags: WIDTH | HEIGHT | HIT | ENABLED,
            ..Cell::default()
        },
    );
    assert_eq!((c.smaller, c.full, c.confirmed, c.gate(1)), (1, 1, 1, 1));
}
#[test]
fn same_area_opposite_requirements() {
    assert_eq!(
        area_loss([800, 600], [400, 600]),
        area_loss([800, 600], [800, 300])
    );
    let g = |n, t| {
        Capacity {
            full: n,
            ..Capacity::default()
        }
        .gate(t)
    };
    assert_eq!([g(9, 8), g(2, 4), g(3, 8), g(5, 4)], [1, -1, -1, 1]);
}
#[test]
fn relationship_only_counts_common_pairs() {
    assert_eq!(
        consistency(
            &vec![0, 0, 2, 2],
            &vec![0, 1, 1, 1],
            &[(0, 0), (1, 1), (2, 2)]
        ),
        [0, 1, 1]
    );
}
