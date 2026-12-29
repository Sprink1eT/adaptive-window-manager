//! 仅处理自有 DIB 上的静态程序资源，绝不从窗口或桌面采样。
pub(super) struct Icon {
    pub side: i32,
    pub accent: u32,
    pub rgba: Vec<u32>,
}

impl Icon {
    // 同一图标覆盖黑、白两底。差值是剩余的透光量，兼容旧式透明掩码和半透明边缘。
    pub fn decode(side: i32, black: &[u32], white: &[u32]) -> Option<Self> {
        if !(1..=112).contains(&side)
            || black.len() != (side * side) as usize
            || white.len() != black.len()
        {
            return None;
        }
        let mut rgba = Vec::with_capacity(black.len());
        let mut colors = [[0u32; 4]; 512];
        for (&dark, &light) in black.iter().zip(white) {
            let b = dark.to_le_bytes();
            let w = light.to_le_bytes();
            let gaps: [i32; 3] = std::array::from_fn(|i| i32::from(w[i]) - i32::from(b[i]));
            // 反色光标等依赖背景的像素并非静态图形。
            if gaps.iter().any(|&n| n < 0 || n.abs_diff(gaps[0]) > 2) {
                return None;
            }
            let alpha = 255 - gaps[0] as u32;
            if alpha == 0 {
                rgba.push(0);
                continue;
            }
            let [blue, green, red]: [u32; 3] =
                std::array::from_fn(|i| ((u32::from(b[i]) * 255 + alpha / 2) / alpha).min(255));
            rgba.push(alpha << 24 | red << 16 | green << 8 | blue);
            if alpha < 128 {
                continue;
            }
            // 取主色簇而非整张求平均，白字与透明留白不会冲淡应用色。
            let bucket = ((red >> 5) << 6 | (green >> 5) << 3 | blue >> 5) as usize;
            let entry = &mut colors[bucket];
            entry[0] += alpha;
            entry[1] += alpha * red;
            entry[2] += alpha * green;
            entry[3] += alpha * blue;
        }
        let &[n, r, g, b] = colors
            .iter()
            .max_by_key(|&&[n, r, g, b]| 48 * n + r.max(g).max(b) - r.min(g).min(b))?;
        if n == 0 {
            return None;
        }
        let mean = |value: u32| (value + n / 2) / n;
        Some(Self {
            side,
            accent: mean(r) << 16 | mean(g) << 8 | mean(b),
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_blue_detail_and_transparent_edges_without_sampling_the_screen() {
        let icon = Icon::decode(
            2,
            &[0, 0x08407f, 0xffffff, 0x1080fe],
            &[0xffffff, 0x87bffe, 0xffffff, 0x1080fe],
        )
        .unwrap();
        assert_eq!(icon.side, 2);
        assert_eq!(icon.rgba, [0, 0x801080fd, 0xffffffff, 0xff1080fe]);
        assert_eq!(icon.accent, 0x1080fe);
        assert!(Icon::decode(1, &[0], &[0xffffff]).is_none());
        assert!(Icon::decode(1, &[0xffffff], &[0]).is_none());
        assert!(Icon::decode(113, &[], &[]).is_none());
    }
}
