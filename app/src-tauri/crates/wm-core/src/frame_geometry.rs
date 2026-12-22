//! 可见边框和窗口外框之间的物理像素几何。

/// 物理像素矩形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 外框与可见框四边的有符号差值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameMargins {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 矩形尺寸或坐标不能表示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryError {
    InvalidSize,
    Overflow,
}

fn checked(value: i64) -> Result<i32, GeometryError> {
    i32::try_from(value).map_err(|_| GeometryError::Overflow)
}

pub(crate) fn validate(rect: Rect) -> Result<(), GeometryError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Err(GeometryError::InvalidSize);
    }
    checked(i64::from(rect.x) + i64::from(rect.width))?;
    checked(i64::from(rect.y) + i64::from(rect.height))?;
    Ok(())
}

/// 根据外框和 DWM 可见框计算边距；DWM 不可用时回退为零。
pub fn invisible_margins(
    outer: Rect,
    visible: Option<Rect>,
) -> Result<FrameMargins, GeometryError> {
    validate(outer)?;
    let Some(visible) = visible else {
        return Ok(FrameMargins {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        });
    };
    validate(visible)?;
    // 用较宽整数计算差值，以保留负边距并避免中间溢出。
    Ok(FrameMargins {
        left: checked(i64::from(visible.x) - i64::from(outer.x))?,
        top: checked(i64::from(visible.y) - i64::from(outer.y))?,
        right: checked(
            i64::from(outer.x) + i64::from(outer.width)
                - i64::from(visible.x)
                - i64::from(visible.width),
        )?,
        bottom: checked(
            i64::from(outer.y) + i64::from(outer.height)
                - i64::from(visible.y)
                - i64::from(visible.height),
        )?,
    })
}

/// 将目标可见框转换为需要设置的外框。
pub fn outer_for_visible(target: Rect, margins: FrameMargins) -> Result<Rect, GeometryError> {
    validate(target)?;
    let result = Rect {
        x: checked(i64::from(target.x) - i64::from(margins.left))?,
        y: checked(i64::from(target.y) - i64::from(margins.top))?,
        width: checked(
            i64::from(target.width) + i64::from(margins.left) + i64::from(margins.right),
        )?,
        height: checked(
            i64::from(target.height) + i64::from(margins.top) + i64::from(margins.bottom),
        )?,
    };
    validate(result)?;
    Ok(result)
}
