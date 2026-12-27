//! Windows 11 Task Manager color palettes (Dark & Light) and heatmap shading.

use serde::{Deserialize, Serialize};

/// 0xAARRGGBB color representation (compatible with BGRA little-endian DIB pixels).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    pub const fn r(self) -> u8 {
        ((self.0 >> 16) & 0xFF) as u8
    }

    pub const fn g(self) -> u8 {
        ((self.0 >> 8) & 0xFF) as u8
    }

    pub const fn b(self) -> u8 {
        (self.0 & 0xFF) as u8
    }

    pub const fn a(self) -> u8 {
        ((self.0 >> 24) & 0xFF) as u8
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self((self.0 & 0x00FF_FFFF) | ((a as u32) << 24))
    }

    /// Returns Win32 GDI COLORREF (0x00BBGGRR).
    pub const fn to_colorref(self) -> u32 {
        ((self.b() as u32) << 16) | ((self.g() as u32) << 8) | (self.r() as u32)
    }

    /// Linearly blends `self` towards `other` by `t` in `[0.0, 1.0]`.
    pub fn lerp(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        let r = (self.r() as f32 * inv + other.r() as f32 * t).round() as u8;
        let g = (self.g() as f32 * inv + other.g() as f32 * t).round() as u8;
        let b = (self.b() as f32 * inv + other.b() as f32 * t).round() as u8;
        let a = (self.a() as f32 * inv + other.a() as f32 * t).round() as u8;
        Color::rgba(r, g, b, a)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
    System,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccentPreset {
    Win11Green,
    Win11Blue,
    Cyan,
    Purple,
    Amber,
}

impl AccentPreset {
    pub fn name_pt(self) -> &'static str {
        match self {
            AccentPreset::Win11Green => "Verde Windows 11",
            AccentPreset::Win11Blue => "Azul Windows 11",
            AccentPreset::Cyan => "Ciano",
            AccentPreset::Purple => "Roxo",
            AccentPreset::Amber => "Âmbar",
        }
    }

    pub const ALL: [AccentPreset; 5] = [
        AccentPreset::Win11Green,
        AccentPreset::Win11Blue,
        AccentPreset::Cyan,
        AccentPreset::Purple,
        AccentPreset::Amber,
    ];
}

#[derive(Copy, Clone, Debug)]
pub struct Palette {
    pub is_dark: bool,
    // Window chrome & surfaces (matched closely to Image 2)
    pub chrome_bg: Color,      // Titlebar + left nav rail (#1C1C1C dark / #F3F3F3 light)
    pub surface_bg: Color,     // Main content card (#202020 dark / #FFFFFF light)
    pub surface_alt: Color,    // Elevated cards / dialogs (#2B2B2B dark / #F9F9F9 light)
    pub control_bg: Color,     // Input / button fill (#2B2B2B dark / #FFFFFF light)
    pub control_hover: Color,  // Hover fill (#333333 dark / #EAEAEA light)
    pub control_active: Color, // Pressed / selected fill (#3A3A3A dark / #E0E0E0 light)
    pub row_hover: Color,      // Process table row hover
    pub row_selected: Color,   // Process table row selected
    pub border: Color,         // Subtle card & table borders
    pub divider: Color,        // Thin grid/header dividers
    // Text
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    // Accent & Heatmap
    pub accent: Color,
    pub accent_text: Color,
    pub heat_base: Color,      // Zero/low metric cell tint (Image 2 dark olive)
    pub heat_mid: Color,       // Medium load tint
    pub heat_high: Color,      // High load tint
    // Semantic graph colors (Windows 11 Performance tab colors)
    pub graph_cpu: Color,
    pub graph_mem: Color,
    pub graph_disk: Color,
    pub graph_net: Color,
    pub graph_gpu0: Color,
    pub graph_gpu1: Color,
    pub graph_grid: Color,
    pub graph_bg: Color,
    pub close_hover: Color,
    pub efficiency_leaf: Color,
    pub danger: Color,
}

impl Palette {
    pub fn build(is_dark: bool, preset: AccentPreset) -> Self {
        let accent = match (is_dark, preset) {
            (true, AccentPreset::Win11Green) => Color::rgb(108, 203, 95),  // #6CCB5F (exact Win11 dark green)
            (false, AccentPreset::Win11Green) => Color::rgb(16, 124, 16),  // #107C10
            (true, AccentPreset::Win11Blue) => Color::rgb(96, 205, 255),   // #60CDFF
            (false, AccentPreset::Win11Blue) => Color::rgb(0, 103, 192),   // #0067C0
            (true, AccentPreset::Cyan) => Color::rgb(56, 189, 248),
            (false, AccentPreset::Cyan) => Color::rgb(2, 132, 199),
            (true, AccentPreset::Purple) => Color::rgb(180, 126, 255),
            (false, AccentPreset::Purple) => Color::rgb(124, 58, 237),
            (true, AccentPreset::Amber) => Color::rgb(252, 185, 65),
            (false, AccentPreset::Amber) => Color::rgb(194, 105, 0),
        };

        if is_dark {
            // Tuned directly from Image 2 (Windows 11 Task Manager Dark Mode + Green Accent)
            let surface_bg = Color::rgb(28, 28, 28);     // #1C1C1C (content area)
            let heat_base = surface_bg.lerp(accent, 0.08);
            let heat_mid = surface_bg.lerp(accent, 0.22);
            let heat_high = surface_bg.lerp(accent, 0.42);
            Self {
                is_dark: true,
                chrome_bg: Color::rgb(32, 32, 32),       // #202020 Mica-like dark chrome
                surface_bg,
                surface_alt: Color::rgb(39, 39, 39),     // #272727
                control_bg: Color::rgb(45, 45, 45),      // #2D2D2D search box / controls
                control_hover: Color::rgb(56, 56, 56),   // #383838
                control_active: Color::rgb(66, 66, 66),  // #424242
                row_hover: Color::rgb(46, 46, 46),
                row_selected: Color::rgb(54, 58, 52).lerp(accent, 0.14),
                border: Color::rgb(56, 56, 56),
                divider: Color::rgb(44, 44, 44),
                text_primary: Color::rgb(243, 243, 243),
                text_secondary: Color::rgb(184, 184, 184),
                text_muted: Color::rgb(130, 130, 130),
                accent,
                accent_text: Color::rgb(16, 20, 16),
                heat_base,
                heat_mid,
                heat_high,
                graph_cpu: Color::rgb(76, 194, 255),     // Win11 CPU blue
                graph_mem: Color::rgb(180, 126, 255),    // Win11 Memory purple
                graph_disk: Color::rgb(108, 203, 95),    // Win11 Disk green
                graph_net: Color::rgb(244, 162, 97),     // Win11 Network amber/orange
                graph_gpu0: Color::rgb(56, 189, 248),    // GPU 0 cyan-blue
                graph_gpu1: Color::rgb(118, 214, 92),    // GPU 1 NVIDIA green
                graph_grid: Color::rgb(48, 52, 56),
                graph_bg: Color::rgb(22, 22, 22),
                close_hover: Color::rgb(196, 43, 28),    // Win11 red close hover
                efficiency_leaf: Color::rgb(108, 203, 95),
                danger: Color::rgb(255, 110, 110),
            }
        } else {
            let surface_bg = Color::rgb(252, 252, 252);
            let heat_base = surface_bg.lerp(accent, 0.06);
            let heat_mid = surface_bg.lerp(accent, 0.18);
            let heat_high = surface_bg.lerp(accent, 0.34);
            Self {
                is_dark: false,
                chrome_bg: Color::rgb(243, 243, 243),
                surface_bg,
                surface_alt: Color::rgb(247, 247, 247),
                control_bg: Color::rgb(255, 255, 255),
                control_hover: Color::rgb(236, 236, 236),
                control_active: Color::rgb(224, 224, 224),
                row_hover: Color::rgb(240, 240, 240),
                row_selected: Color::rgb(228, 238, 228).lerp(accent, 0.12),
                border: Color::rgb(218, 218, 218),
                divider: Color::rgb(232, 232, 232),
                text_primary: Color::rgb(24, 24, 24),
                text_secondary: Color::rgb(92, 92, 92),
                text_muted: Color::rgb(138, 138, 138),
                accent,
                accent_text: Color::rgb(255, 255, 255),
                heat_base,
                heat_mid,
                heat_high,
                graph_cpu: Color::rgb(0, 120, 212),
                graph_mem: Color::rgb(136, 68, 204),
                graph_disk: Color::rgb(16, 124, 16),
                graph_net: Color::rgb(198, 95, 12),
                graph_gpu0: Color::rgb(0, 130, 180),
                graph_gpu1: Color::rgb(34, 148, 34),
                graph_grid: Color::rgb(228, 232, 236),
                graph_bg: Color::rgb(255, 255, 255),
                close_hover: Color::rgb(196, 43, 28),
                efficiency_leaf: Color::rgb(16, 124, 16),
                danger: Color::rgb(196, 43, 28),
            }
        }
    }

    /// Computes authentic Windows 11 Task Manager heatmap cell background for normalized intensity `[0.0, 1.0]`.
    pub fn heatmap_cell(&self, normalized: f32) -> Color {
        if !normalized.is_finite() || normalized <= 0.005 {
            self.heat_base
        } else if normalized < 0.35 {
            self.heat_base.lerp(self.heat_mid, normalized / 0.35)
        } else {
            self.heat_mid
                .lerp(self.heat_high, ((normalized - 0.35) / 0.65).clamp(0.0, 1.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_lerp_and_colorref() {
        let c = Color::rgb(10, 20, 30);
        assert_eq!(c.r(), 10);
        assert_eq!(c.g(), 20);
        assert_eq!(c.b(), 30);
        assert_eq!(c.to_colorref(), 0x001E_140A);
        let mid = Color::rgb(0, 0, 0).lerp(Color::rgb(100, 200, 50), 0.5);
        assert_eq!((mid.r(), mid.g(), mid.b()), (50, 100, 25));
    }

    #[test]
    fn test_heatmap_monotonic_dark() {
        let pal = Palette::build(true, AccentPreset::Win11Green);
        let low = pal.heatmap_cell(0.0);
        let mid = pal.heatmap_cell(0.35);
        let high = pal.heatmap_cell(1.0);
        assert!(high.g() > mid.g() && mid.g() > low.g());
        assert_eq!(pal.heatmap_cell(f32::NAN), pal.heat_base);
    }
}
