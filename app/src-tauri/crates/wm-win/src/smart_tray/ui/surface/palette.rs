//! 不透明客户区分两层。强调色在浅底配白字，深底则用浅色配深字。
use super::{blend, Color};

#[derive(Copy, Clone)]
pub struct Palette {
    pub paper: Color,
    pub base: Color,
    pub ink: Color,
    pub quiet: Color,
    pub edge: Color,
    pub focus: Color,
    pub link: Color,
    pub on: Color,
    pub disabled: Color,
    pub high: bool,
    pub dark: bool,
}

pub const LIGHT: Palette = Palette {
    paper: 0xfdfdfd,
    base: 0xf3f3f3,
    ink: 0x212223,
    quiet: 0x585b5f,
    edge: 0xd5d6d8,
    focus: 0x126960,
    link: 0x06655d,
    on: 0xffffff,
    disabled: 0x747679,
    high: false,
    dark: false,
};

const DARK: Palette = Palette {
    paper: 0x2b2b2b,
    base: 0x202020,
    ink: 0xf5f5f5,
    quiet: 0xc6c8cc,
    edge: 0x56585a,
    focus: 0x75e1d0,
    link: 0x78dece,
    on: 0x102a26,
    disabled: 0x969c9f,
    high: false,
    dark: true,
};

impl Palette {
    pub fn application(light: Option<u32>) -> Self {
        if light == Some(0) {
            DARK
        } else {
            LIGHT
        }
    }

    pub fn tone(self, light: Color, dark: Color) -> Color {
        if self.dark {
            dark
        } else {
            light
        }
    }

    pub fn selected(self) -> Color {
        self.tone(0xe9f2f0, 0x263f3d)
    }

    pub fn navigation(self) -> Color {
        blend(self.base, self.link, if self.dark { 0.14 } else { 0.085 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_dark_preference_changes_the_default() {
        assert!(Palette::application(Some(0)).dark);
        for light in [Some(1), None, Some(2), Some(u32::MAX)] {
            let p = Palette::application(light);
            assert!(!p.dark);
            assert_eq!(p.base, LIGHT.base);
        }
    }
}
