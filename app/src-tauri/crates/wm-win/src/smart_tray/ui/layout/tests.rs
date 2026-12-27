use super::*;

#[test]
fn only_key_page_padding_transfers_focus_to_its_own_editor() {
    let mut v = view();
    assert_eq!(v.padding(SIDE + 300, 341), None);
    v.editing = true;
    assert_eq!(v.padding(SIDE + 300, 341), Some(311));
    assert_eq!(v.padding(SIDE + 300, 350), None);
    assert_eq!(v.padding(SIDE + 300, 381), None);
    let v = View {
        scale: 1.25,
        cut: 80,
        ..v
    };
    for i in 0..3 {
        let [x, y, _, _] = v.content(v.field(i));
        assert_eq!(v.padding(x + 5, y + 8), Some(310 + i));
    }
}

#[test]
fn controls_fit_all_pages_without_covering_their_neighbours() {
    BROAD.set(true);
    ACTIVE.set(true);
    // 可用客户区已扣除工作区边缘和标题栏。覆盖三种行数及非整数缩放。
    for (width, height, dpi) in [
        (1920, 989, 96),
        (1350, 650, 144),
        (780, 511, 120),
        (2540, 1288, 192),
        (1900, 992, 168),
        (1600, 890, 144),
        (1000, 600, 96),
    ] {
        let mut v = View::fit(width, height, dpi);
        let (w, h) = (v.px(WIDTH), v.px(HEIGHT - v.cut));
        assert!(w <= width && h <= height);
        for (section, empty) in [
            (HOME, false),
            (groups::PAGE, false),
            (APPS, true),
            (APPS, false),
            (key_page::OPEN, false),
        ] {
            v.section = section;
            v.editing = section == key_page::OPEN;
            assert_eq!(v.shows(EXCEPTIONS, empty), section == HOME);
            let mut seen = Vec::new();
            if matches!(section, HOME | groups::PAGE) {
                let [x, y, w, h] = v.illustration();
                seen.push((-1, x, y, x + w, y + h));
            }
            for y in v.dividers().into_iter().flatten() {
                let [x, y, w, _] = v.content([32, y, 684, 1]);
                seen.push((-2, x, y, x + w, y + v.px(1)));
            }
            v.controls(|_, id, _, bounds| {
                if !v.shows(id, empty) {
                    return;
                }
                let [x, y, cw, ch] = v.bounds(bounds);
                let ch = if id == LIST {
                    v.px(ROW) * (3 - v.cut / ROW)
                } else {
                    ch
                };
                assert!(
                    x >= 0 && y >= 0 && x + cw <= w && y + ch <= h,
                    "{id} 超出客户区"
                );
                for &(other, left, top, right, bottom) in &seen {
                    assert!(
                        id != other
                            && (x >= right || y >= bottom || left >= x + cw || top >= y + ch),
                        "缩放 {dpi} 时，{id} 与 {other} 重叠"
                    );
                }
                seen.push((id, x, y, x + cw, y + ch));
            });
        }
    }
    ACTIVE.set(false);
    assert!(!view().shows(EXCEPTIONS, false));
    BROAD.set(false);
    ACTIVE.set(true);
    assert!(!view().shows(EXCEPTIONS, false));
    ACTIVE.set(false);
}
