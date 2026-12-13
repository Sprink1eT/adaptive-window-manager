//! 暂停态图标的运行时按需派生（任务 84c）。
//!
//! 不新增任何 `.ico` 文件：以打包嵌入的默认窗口图标像素为源，
//! 在内存中派生灰阶版本并缓存。配色对齐
//! `docs/design/app-icon/README.md` 第 4 节：靛蓝底板
//! `#6D6BF5 -> #3F37C9` 映射到冷灰底板 `#A3A8B4 -> #5F6573`，
//! 窗口/圆点各层按「白色向底板下端混合」的同比例关系映射到灰阶，
//! 纯白恒保留，alpha 通道逐像素原样保留。

use std::sync::OnceLock;

use tauri::image::Image;
use wm_core::tray::TrayIconKind;

/// 活跃态底板渐变上端（靛蓝 top `#6D6BF5`）。
const ACTIVE_PLATE_TOP: [f32; 3] = [109.0, 107.0, 245.0];
/// 活跃态底板渐变下端（靛蓝 bottom `#3F37C9`），也是窗口层混合的基色。
const ACTIVE_PLATE_BOTTOM: [f32; 3] = [63.0, 55.0, 201.0];
/// 暂停态底板渐变上端（冷灰 top `#A3A8B4`），见设计文档第 4 节。
const PAUSED_PLATE_TOP: [f32; 3] = [163.0, 168.0, 180.0];
/// 暂停态底板渐变下端（冷灰 bottom `#5F6573`），见设计文档第 4 节。
const PAUSED_PLATE_BOTTOM: [f32; 3] = [95.0, 101.0, 115.0];
/// 纯白（窗口最前层与最左圆点）。
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];

/// 把一整幅 RGBA 像素派生成暂停态灰阶版本。
///
/// 长度不是 4 的倍数时按完整像素处理，尾部不足一个像素的字节
/// 原样带过：派生只许降级为「不变」，绝不因图标数据异常而 panic。
pub fn derive_paused_rgba(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    let (pixels, remainder) = rgba.as_chunks::<4>();
    for pixel in pixels {
        out.extend_from_slice(&map_pixel(pixel));
    }
    out.extend_from_slice(remainder);
    out
}

/// 单个像素的派生：透明与纯白原样保留，其余映射到对应冷灰。
fn map_pixel(pixel: &[u8]) -> [u8; 4] {
    let (red, green, blue, alpha) = (pixel[0], pixel[1], pixel[2], pixel[3]);
    if alpha == 0 || (red, green, blue) == (0xFF, 0xFF, 0xFF) {
        return [red, green, blue, alpha];
    }
    let gray = paused_gray([f32::from(red), f32::from(green), f32::from(blue)]);
    [gray[0], gray[1], gray[2], alpha]
}

/// 按设计文档第 4 节的两个颜色家族把像素映射到暂停态灰阶。
///
/// 图形里只有两类颜色：一是底板竖直渐变（top→bottom 的连线），
/// 二是窗口/圆点层「白色向底板下端混合」（白→bottom 的连线，混合
/// 比例越大颜色越深）。先把像素投影到两条线上比距离，归谁管就
/// 用谁的比例在对应灰阶端点间插值——这样底板端点与各级窗口灰
/// 都精确对上设计表，且各层明暗顺序不变（只看单一通道会让窗口
/// 灰比底板上端还深、层级倒置）。线外像素（抗锯齿过渡色）归到
/// 最近的线，颜色仍落在灰阶区间内。
fn paused_gray(pixel: [f32; 3]) -> [u8; 3] {
    let (blend_ratio, blend_dist_sq) = project_onto_line(pixel, WHITE, ACTIVE_PLATE_BOTTOM);
    let (plate_ratio, plate_dist_sq) =
        project_onto_line(pixel, ACTIVE_PLATE_TOP, ACTIVE_PLATE_BOTTOM);
    if blend_dist_sq <= plate_dist_sq {
        blend_rgb(WHITE, PAUSED_PLATE_BOTTOM, blend_ratio)
    } else {
        blend_rgb(PAUSED_PLATE_TOP, PAUSED_PLATE_BOTTOM, plate_ratio)
    }
}

/// 把点投影到线段 `from→to`：返回夹紧到 [0,1] 的比例与距离平方。
fn project_onto_line(point: [f32; 3], from: [f32; 3], to: [f32; 3]) -> (f32, f32) {
    let mut direction = [0.0f32; 3];
    let mut offset = [0.0f32; 3];
    let mut length_sq = 0.0f32;
    for index in 0..3 {
        direction[index] = to[index] - from[index];
        offset[index] = point[index] - from[index];
        length_sq += direction[index] * direction[index];
    }
    let mut ratio = 0.0f32;
    for index in 0..3 {
        ratio += offset[index] * direction[index];
    }
    let ratio = (ratio / length_sq).clamp(0.0, 1.0);
    let mut dist_sq = 0.0f32;
    for index in 0..3 {
        let delta = offset[index] - ratio * direction[index];
        dist_sq += delta * delta;
    }
    (ratio, dist_sq)
}

/// 在两端点间按比例插值并四舍五入到 u8。
fn blend_rgb(from: [f32; 3], to: [f32; 3], ratio: f32) -> [u8; 3] {
    let mut out = [0u8; 3];
    for index in 0..3 {
        let value = from[index] + (to[index] - from[index]) * ratio;
        out[index] = value.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// 托盘图标对：活跃图标原样持有，暂停图标首次需要时派生并缓存。
///
/// 派生发生在主线程展示暂停态时（见 `crate::tray` 线程边界），
/// 缓存避免每次菜单刷新都对整幅图标重算一遍像素。
pub struct TrayIcons {
    active: Image<'static>,
    paused: OnceLock<Image<'static>>,
}

impl TrayIcons {
    /// 以默认窗口图标为源建立图标对（调用方保证图标存在）。
    pub fn from_default_window_icon(icon: &Image<'_>) -> Self {
        Self {
            active: icon.clone().to_owned(),
            paused: OnceLock::new(),
        }
    }

    /// 活跃态图标。
    pub fn active(&self) -> Image<'static> {
        self.active.clone()
    }

    /// 暂停态图标：首次调用时由活跃像素派生并缓存，之后复用缓存。
    pub fn paused(&self) -> Image<'static> {
        self.paused
            .get_or_init(|| {
                let rgba = derive_paused_rgba(self.active.rgba());
                Image::new_owned(rgba, self.active.width(), self.active.height())
            })
            .clone()
    }

    /// 按呈现要求的图标态取图。
    pub fn icon_for(&self, kind: TrayIconKind) -> Image<'static> {
        match kind {
            TrayIconKind::Active => self.active(),
            TrayIconKind::Paused => self.paused(),
        }
    }
}
