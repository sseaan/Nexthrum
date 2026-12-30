//! Semantic palette for the compact desktop inbox design.

use gpui_kit::component::{Theme as ComponentTheme, ThemeMode};
use gpui_kit::*;
use nexthrum_platform::Theme as PrefTheme;

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_soft: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub overlay: Hsla,
    pub shadow_popover: Hsla,
    pub dark: bool,
}

fn rgb_alpha(hex: u32, alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(hex).into();
    color.a = alpha;
    color
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let c = |hex| -> Hsla { rgb(hex).into() };
        if dark {
            Self {
                bg: c(0x111821),
                surface: c(0x1a2330),
                raised: c(0x222d3c),
                hover: c(0x232f40),
                border: c(0x2c394b),
                border_strong: c(0x3c4c62),
                primary: c(0x5c9bff),
                primary_hover: c(0x78acff),
                primary_soft: c(0x1c2f52),
                text: c(0xf1f5fa),
                text_secondary: c(0xb3c0d2),
                text_muted: c(0x8998ad),
                danger: c(0xff7078),
                danger_soft: c(0x3e232a),
                success: c(0x55c894),
                warning: c(0xe7b665),
                overlay: rgb_alpha(0x000000, 0.56),
                shadow_popover: rgb_alpha(0x000000, 0.50),
                dark: true,
            }
        } else {
            Self {
                bg: c(0xf4f6fa),
                surface: c(0xffffff),
                raised: c(0xffffff),
                hover: c(0xf3f7fc),
                border: c(0xdce4ef),
                border_strong: c(0xc5d1e1),
                primary: c(0x315fdd),
                primary_hover: c(0x2852c4),
                primary_soft: c(0xe9f0ff),
                text: c(0x162239),
                text_secondary: c(0x4f6077),
                text_muted: c(0x66758c),
                danger: c(0xc62f3b),
                danger_soft: c(0xfbeaec),
                success: c(0x1f7a4c),
                warning: c(0x91600e),
                overlay: rgb_alpha(0x0c1420, 0.36),
                shadow_popover: rgb_alpha(0x0f172a, 0.16),
                dark: false,
            }
        }
    }

    pub fn white(self) -> Hsla {
        rgb(0xffffff).into()
    }

    /// Foreground color used on primary/accent fills.
    pub fn on_primary(self) -> Hsla {
        if self.dark {
            rgb(0x0b1422).into()
        } else {
            self.white()
        }
    }

    /// Stable source accent pair `(soft background, foreground)` keyed by
    /// `appid`. Consecutive ids fan out across six hues; negatives wrap via
    /// `rem_euclid`. The palette stays fixed across list, detail and filters and
    /// only swaps to the dark values when the theme changes.
    pub fn source_colors(self, appid: i64) -> (Hsla, Hsla) {
        const LIGHT: [(u32, u32); 6] = [
            (0xe9efff, 0x2a52c7),
            (0xe3f4f2, 0x176b62),
            (0xeee9fa, 0x5e3fa6),
            (0xfbf0e1, 0x845215),
            (0xfbe9ef, 0x953453),
            (0xe8f4e9, 0x2d6a3a),
        ];
        const DARK: [(u32, u32); 6] = [
            (0x1d2c52, 0xb3c7ff),
            (0x173a38, 0x93ddd2),
            (0x2b2149, 0xcbb8ff),
            (0x3f2f1a, 0xf0c384),
            (0x41212d, 0xf2abc2),
            (0x1c3828, 0xa0dcae),
        ];
        let index = appid.rem_euclid(6) as usize;
        let (bg, fg) = if self.dark { DARK[index] } else { LIGHT[index] };
        (rgb(bg).into(), rgb(fg).into())
    }
}

pub fn resolve_dark(preference: PrefTheme, appearance: WindowAppearance) -> bool {
    match preference {
        PrefTheme::Light => false,
        PrefTheme::Dark => true,
        PrefTheme::System => matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

pub fn palette(cx: &App) -> Palette {
    let dark = ComponentTheme::global(cx).is_dark();
    Palette::new(dark)
}

/// Push our semantic palette into gpui-component so Forms and shared controls
/// match the flat desktop design.
pub fn apply_component_theme(cx: &mut App, dark: bool) {
    ComponentTheme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let p = Palette::new(dark);
    let on_primary = p.on_primary();
    let switch_off: Hsla = if dark {
        rgb(0x53657d).into()
    } else {
        rgb(0xa2b0c3).into()
    };
    ComponentTheme::update(cx, move |theme| {
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        theme.shadow = false;
        let colors = &mut theme.colors;
        colors.background = p.bg;
        colors.foreground = p.text;
        colors.border = p.border;
        colors.input = p.border;
        colors.primary = p.primary;
        colors.primary_hover = p.primary_hover;
        colors.primary_active = p.primary_hover;
        colors.primary_foreground = on_primary;
        colors.link = p.primary;
        colors.link_hover = p.primary_hover;
        colors.link_active = p.primary_hover;
        colors.secondary = p.hover;
        colors.secondary_hover = p.hover;
        colors.secondary_active = p.hover;
        colors.secondary_foreground = p.text;
        colors.muted = p.hover;
        colors.muted_foreground = p.text_muted;
        colors.accent = p.hover;
        colors.accent_foreground = p.text;
        colors.danger = p.danger;
        colors.danger_hover = p.danger;
        colors.danger_active = p.danger;
        colors.danger_foreground = on_primary;
        colors.success = p.success;
        colors.success_hover = p.success;
        colors.success_active = p.success;
        colors.success_foreground = on_primary;
        colors.warning = p.warning;
        colors.warning_hover = p.warning;
        colors.warning_active = p.warning;
        colors.warning_foreground = on_primary;
        colors.ring = p.primary;
        colors.selection = p.primary_soft;
        colors.caret = p.primary;
        colors.popover = p.raised;
        colors.popover_foreground = p.text;
        colors.group_box = p.surface;
        colors.group_box_foreground = p.text;
        colors.title_bar = p.bg;
        colors.title_bar_border = p.border;
        colors.status_bar = p.bg;
        colors.status_bar_border = p.border;
        colors.list = p.surface;
        colors.list_hover = p.hover;
        colors.list_even = p.surface;
        colors.list_active = p.hover;
        colors.list_active_border = p.primary;
        colors.button = p.surface;
        colors.button_hover = p.hover;
        colors.button_active = p.hover;
        colors.button_foreground = p.text;
        colors.button_primary = p.primary;
        colors.button_primary_hover = p.primary_hover;
        colors.button_primary_active = p.primary_hover;
        colors.button_primary_foreground = on_primary;
        colors.button_secondary = p.hover;
        colors.button_secondary_hover = p.hover;
        colors.button_secondary_active = p.hover;
        colors.button_secondary_foreground = p.text;
        colors.button_danger = p.danger;
        colors.button_danger_hover = p.danger;
        colors.button_danger_active = p.danger;
        colors.button_danger_foreground = on_primary;
        colors.switch = switch_off;
        colors.switch_thumb = on_primary;
        colors.scrollbar = p.bg;
        colors.scrollbar_thumb = p.border;
        colors.scrollbar_thumb_hover = p.border_strong;
    });
}

pub fn window_options(cx: &mut App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(400.), px(680.)), cx);
    #[cfg(target_os = "macos")]
    let traffic_lights = Some(point(px(12.), px(12.)));
    #[cfg(not(target_os = "macos"))]
    let traffic_lights = None;
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(340.), px(420.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Nexthrum".into()),
            appears_transparent: true,
            traffic_light_position: traffic_lights,
        }),
        app_owns_titlebar_drag: true,
        is_resizable: true,
        is_minimizable: true,
        focus: true,
        show: true,
        ..Default::default()
    }
}
