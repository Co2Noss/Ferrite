//! Native Windows 11 user interface for Ferrite, built with eframe/egui.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{
    Align, Align2, Color32, CursorIcon, FontFamily, FontId, Label, Layout, Margin, Pos2, Rect,
    RichText, Rounding, ScrollArea, Sense, Stroke, Ui,
};
use egui_extras::{Column, TableBuilder};

use crate::bsod;
use crate::cleaner::{self, CleanCategory, CleanResult, ScanResult};
use crate::diagnostics::{self, DiagEvent, DiagOutcome, DiagnosticKind};
use crate::disk;
use crate::eventlog;
use crate::appcache::{self, AppCache};
use crate::filestools;
use crate::folder_nav;
use crate::hardware_checks::{self, HardwareBadge, HardwareCheck};
use crate::netusage;
use crate::nic;
use crate::overview;
use crate::privacy::{self, PrivacyApp, PrivacyCategory};
use crate::processes::{self, HashEvent, HashState, ProcessInfo, ResourceUsage};
use crate::profile;
use crate::ram::{self, MemoryStatus};
use crate::restore;
use crate::savings;
use crate::secrets;
use crate::security;
use crate::speedtest;
use crate::startup::{self, StartupEntry};
use crate::treemap_cache::{CachedTreemapChunk, TreemapCache};
use crate::tweaks::{self, TweakGroup};
use crate::uninstaller::{self, InstalledApp};
use crate::updates::{self, GpuDriverInfo, UpgradeEntry};
use crate::util::{
    display_timestamp_for_secs, file_timestamp_now, format_bytes, format_duration_short,
    format_elapsed, now_unix_secs, short_timestamp, truncate_chars,
};
use crate::virustotal::{self, VirusTotalReport, VirusTotalStatus};
use crate::winutil;

// ---------------------------------------------------------------------------
// Branding, icons, palette, and fonts
// ---------------------------------------------------------------------------

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_TAGLINE: &str = "The Swiss Army knife for Windows 11.";

const IC_HOME: &str = "\u{E80F}";
const IC_DIAGNOSTICS: &str = "\u{EA18}";
const IC_CLEANER: &str = "\u{E74D}";
const IC_PROCESSES: &str = "\u{E7C4}";
const IC_APPS: &str = "\u{E71D}";
const IC_CHECK: &str = "\u{E73E}";
const IC_WARN: &str = "\u{E7BA}";
const IC_INFO: &str = "\u{E946}";
const IC_ERROR: &str = "\u{E783}";
const IC_DOCUMENT: &str = "\u{E8A5}";
const IC_SHIELD: &str = "\u{EA18}";
const IC_FILES: &str = "\u{E8B7}";
const IC_STARTUP: &str = "\u{E945}";
const IC_RAM: &str = "\u{E950}";
const IC_NETWORK: &str = "\u{E968}";
const IC_DISK: &str = "\u{E88E}";
const IC_RESTORE: &str = "\u{E777}";
const IC_EVENTLOG: &str = "\u{E9D9}";
const IC_COLLAPSE: &str = "\u{E76B}";
const IC_EXPAND: &str = "\u{E76C}";
const IC_SETTINGS: &str = "\u{E713}";
const IC_UPDATES: &str = "\u{E896}";

// Project logo mark embedded as raw RGBA so the binary needs no image decoder.
const LOGO_SIZE: usize = 128;
const LOGO_RGBA: &[u8] = include_bytes!("../assets/ferrite-mark-128.rgba");
const ICON_SIZE: u32 = 64;
const ICON_RGBA: &[u8] = include_bytes!("../assets/ferrite-mark-64.rgba");
// Official GitHub mark, rasterized from the path used on the website. Stored
// as white RGB plus alpha so the app can tint it with the current text color.
const GITHUB_MARK_SIZE: usize = 64;
const GITHUB_MARK_RGBA: &[u8] = include_bytes!("../assets/github-mark-64.rgba");
const GITHUB_URL: &str = "https://github.com/Co2Noss/Ferrite";
const GITHUB_ISSUE_URL: &str = "https://github.com/Co2Noss/Ferrite/issues/new";
const GITHUB_RELEASES_URL: &str = "https://github.com/Co2Noss/Ferrite/releases";
const GITHUB_SITE_URL: &str = "https://co2noss.github.io/Ferrite/";

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    sidebar: Color32,
    card: Color32,
    card_hover: Color32,
    raised: Color32,
    inset: Color32,
    border: Color32,
    border_strong: Color32,
    accent_border: Color32,
    text: Color32,
    text_soft: Color32,
    muted: Color32,
    faint: Color32,
    accent: Color32,
    accent_bright: Color32,
    on_accent: Color32,
    accent_soft: Color32,
    selection: Color32,
    primary: Color32,
    primary_hover: Color32,
    success: Color32,
    success_bg: Color32,
    danger: Color32,
    danger_bg: Color32,
    danger_solid: Color32,
    danger_solid_hover: Color32,
    warning: Color32,
    warning_bg: Color32,
    info: Color32,
    info_bg: Color32,
    dark: bool,
}

#[derive(Clone, Copy)]
struct AccentColors {
    border: u32,
    accent: u32,
    bright: u32,
    on_accent: u32,
    soft: u32,
    selection: u32,
    primary: u32,
    primary_hover: u32,
}

fn accent_colors(dark: bool, accent: profile::AccentSetting) -> AccentColors {
    use profile::AccentSetting::{Blue, Copper, Slate, Teal, Violet};
    match (dark, accent) {
        (true, Copper) => AccentColors {
            border: 0x5A3E2E,
            accent: 0xE86C3A,
            bright: 0xF08A56,
            on_accent: 0x1C1208,
            soft: 0x2A1E1A,
            selection: 0x3A2820,
            primary: 0xE86C3A,
            primary_hover: 0xF07B4B,
        },
        (true, Teal) => AccentColors {
            border: 0x2A4F4A,
            accent: 0x2FB8A6,
            bright: 0x5FD0BF,
            on_accent: 0x061815,
            soft: 0x16302D,
            selection: 0x1E4440,
            primary: 0x2FB8A6,
            primary_hover: 0x43C9B7,
        },
        (true, Blue) => AccentColors {
            border: 0x2D4369,
            accent: 0x5B9DFF,
            bright: 0x82B6FF,
            on_accent: 0x071326,
            soft: 0x182A45,
            selection: 0x203656,
            primary: 0x4F8FEF,
            primary_hover: 0x64A1F7,
        },
        (true, Violet) => AccentColors {
            border: 0x4A3A6B,
            accent: 0xA77BF3,
            bright: 0xC09AF8,
            on_accent: 0x120A24,
            soft: 0x251E3A,
            selection: 0x32274E,
            primary: 0x9A6CEA,
            primary_hover: 0xAB82F2,
        },
        (true, Slate) => AccentColors {
            border: 0x3F4B5E,
            accent: 0x9AA8BD,
            bright: 0xB7C3D4,
            on_accent: 0x0B1018,
            soft: 0x1F2632,
            selection: 0x2B3443,
            primary: 0x8393AA,
            primary_hover: 0x97A6BA,
        },
        (false, Copper) => AccentColors {
            border: 0xEAC7B2,
            accent: 0xC2581B,
            bright: 0xA8460F,
            on_accent: 0x1C1208,
            soft: 0xFAEEE6,
            selection: 0xF4DFD0,
            primary: 0xE56F2D,
            primary_hover: 0xF0803A,
        },
        (false, Teal) => AccentColors {
            border: 0xA9DAD2,
            accent: 0x0E7C6C,
            bright: 0x0A6256,
            on_accent: 0xFFFFFF,
            soft: 0xE3F4F1,
            selection: 0xC9EAE4,
            primary: 0x0E8574,
            primary_hover: 0x0C7062,
        },
        (false, Blue) => AccentColors {
            border: 0xB7CDEE,
            accent: 0x1F63C4,
            bright: 0x174E9C,
            on_accent: 0xFFFFFF,
            soft: 0xE7EFFA,
            selection: 0xD3E2F7,
            primary: 0x2568CC,
            primary_hover: 0x1D57AE,
        },
        (false, Violet) => AccentColors {
            border: 0xD2C1EE,
            accent: 0x6E3FC4,
            bright: 0x573099,
            on_accent: 0xFFFFFF,
            soft: 0xF1EBFB,
            selection: 0xE3D7F6,
            primary: 0x7445C9,
            primary_hover: 0x6236B0,
        },
        (false, Slate) => AccentColors {
            border: 0xC3CBDA,
            accent: 0x4A5A70,
            bright: 0x37455A,
            on_accent: 0xFFFFFF,
            soft: 0xE9EDF3,
            selection: 0xD8DFE9,
            primary: 0x52637B,
            primary_hover: 0x43536A,
        },
    }
}

impl Palette {
    fn for_theme(dark: bool, accent: profile::AccentSetting) -> Self {
        let a = accent_colors(dark, accent);
        if dark {
            Self {
                bg: rgb(0x0F1115),
                sidebar: rgb(0x15181F),
                card: rgb(0x181B21),
                card_hover: rgb(0x1E222A),
                raised: rgb(0x252A34),
                inset: rgb(0x111419),
                border: rgb(0x2A2F3A),
                border_strong: rgb(0x3D4554),
                accent_border: rgb(a.border),
                text: rgb(0xE6EDF3),
                text_soft: rgb(0xC9D1D9),
                muted: rgb(0x9AA6B5),
                faint: rgb(0x7F8A9A),
                accent: rgb(a.accent),
                accent_bright: rgb(a.bright),
                on_accent: rgb(a.on_accent),
                accent_soft: rgb(a.soft),
                selection: rgb(a.selection),
                primary: rgb(a.primary),
                primary_hover: rgb(a.primary_hover),
                success: rgb(0x4ADE80),
                success_bg: rgb(0x163326),
                danger: rgb(0xFF9AA5),
                danger_bg: rgb(0x3D2228),
                danger_solid: rgb(0xC9382B),
                danger_solid_hover: rgb(0xDB4B3D),
                warning: rgb(0xF4C95D),
                warning_bg: rgb(0x3A3118),
                info: rgb(0x3BB2B8),
                info_bg: rgb(0x163236),
                dark: true,
            }
        } else {
            Self {
                bg: rgb(0xF5F6F8),
                sidebar: rgb(0xEEF0F4),
                card: rgb(0xFFFFFF),
                card_hover: rgb(0xF2F4F8),
                raised: rgb(0xE7EBF2),
                inset: rgb(0xF2F4F8),
                border: rgb(0xE3E7EE),
                border_strong: rgb(0xC9D0DA),
                accent_border: rgb(a.border),
                text: rgb(0x10151D),
                text_soft: rgb(0x2D3745),
                muted: rgb(0x566274),
                faint: rgb(0x5F6C7F),
                accent: rgb(a.accent),
                accent_bright: rgb(a.bright),
                on_accent: rgb(a.on_accent),
                accent_soft: rgb(a.soft),
                selection: rgb(a.selection),
                primary: rgb(a.primary),
                primary_hover: rgb(a.primary_hover),
                success: rgb(0x14683A),
                success_bg: rgb(0xE4F4EA),
                danger: rgb(0xB3261E),
                danger_bg: rgb(0xFDE8E6),
                danger_solid: rgb(0xC42B1C),
                danger_solid_hover: rgb(0xA92519),
                warning: rgb(0x7A5200),
                warning_bg: rgb(0xFFF4CE),
                info: rgb(0x176C98),
                info_bg: rgb(0xE5F1F9),
                dark: false,
            }
        }
    }

    fn card_shadow(&self) -> egui::Shadow {
        if self.bg.r() < 128 {
            egui::Shadow {
                offset: egui::vec2(0.0, 6.0),
                blur: 18.0,
                spread: -8.0,
                color: Color32::from_rgba_unmultiplied(0, 0, 0, 34),
            }
        } else {
            egui::Shadow {
                offset: egui::vec2(0.0, 6.0),
                blur: 16.0,
                spread: -8.0,
                color: Color32::from_rgba_unmultiplied(15, 23, 42, 16),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

impl Tone {
    fn colors(self, p: &Palette) -> (Color32, Color32, &'static str) {
        match self {
            Tone::Info => (p.info, p.info_bg, IC_INFO),
            Tone::Success => (p.success, p.success_bg, IC_CHECK),
            Tone::Warning => (p.warning, p.warning_bg, IC_WARN),
            Tone::Error => (p.danger, p.danger_bg, IC_ERROR),
        }
    }
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let font_dir = winutil::windows_dir().join("Fonts");
    let load = |name: &str| std::fs::read(font_dir.join(name)).ok();

    if let Some((name, bytes)) = load("SegUIVar.ttf")
        .map(|bytes| ("segoe_variable", bytes))
        .or_else(|| load("segoeui.ttf").map(|bytes| ("segoe_ui", bytes)))
    {
        fonts
            .font_data
            .insert(name.to_owned(), egui::FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name.to_owned());
    }

    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(bytes) = load("seguisb.ttf").or_else(|| load("segoeuib.ttf")) {
        fonts.font_data.insert(
            "segoe_semibold".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        let mut chain = vec!["segoe_semibold".to_owned()];
        chain.extend(proportional.clone());
        fonts
            .families
            .insert(FontFamily::Name("semibold".into()), chain);
    } else {
        fonts
            .families
            .insert(FontFamily::Name("semibold".into()), proportional.clone());
    }

    if let Some(bytes) = load("segmdl2.ttf") {
        fonts.font_data.insert(
            "segoe_mdl2".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        let mut chain = vec!["segoe_mdl2".to_owned()];
        chain.extend(proportional.clone());
        fonts.families.insert(FontFamily::Name("icons".into()), chain);
    } else {
        fonts
            .families
            .insert(FontFamily::Name("icons".into()), proportional);
    }

    if let Some(bytes) = load("consola.ttf") {
        fonts.font_data.insert(
            "consolas".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn theme_style(ctx: &egui::Context, dark: bool, accent: profile::AccentSetting) -> egui::Style {
    let p = Palette::for_theme(dark, accent);
    let mut style = (*ctx.style()).clone();
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    let (window_shadow_color, popup_shadow_color) = if dark {
        (
            Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            Color32::from_rgba_unmultiplied(0, 0, 0, 90),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(15, 23, 42, 52),
            Color32::from_rgba_unmultiplied(15, 23, 42, 28),
        )
    };

    visuals.panel_fill = p.bg;
    visuals.window_fill = p.card;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.window_rounding = Rounding::same(16.0);
    visuals.window_shadow = egui::Shadow {
        offset: egui::vec2(0.0, 18.0),
        blur: 44.0,
        spread: -4.0,
        color: window_shadow_color,
    };
    visuals.popup_shadow = egui::Shadow {
        offset: egui::vec2(0.0, 10.0),
        blur: 26.0,
        spread: -4.0,
        color: popup_shadow_color,
    };
    visuals.menu_rounding = Rounding::same(12.0);
    visuals.extreme_bg_color = p.inset;
    visuals.faint_bg_color = p.card_hover;
    visuals.code_bg_color = p.inset;
    visuals.hyperlink_color = p.info;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.danger;
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_border);
    visuals.interact_cursor = Some(CursorIcon::PointingHand);
    visuals.override_text_color = None;

    visuals.widgets.noninteractive.bg_fill = p.card;
    visuals.widgets.noninteractive.weak_bg_fill = p.card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.noninteractive.rounding = Rounding::same(10.0);
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = p.raised;
    visuals.widgets.inactive.weak_bg_fill = p.card_hover;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.inactive.rounding = Rounding::same(10.0);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = p.border_strong;
    visuals.widgets.hovered.weak_bg_fill = p.raised;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.hovered.rounding = Rounding::same(10.0);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.active.rounding = Rounding::same(10.0);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.raised;
    visuals.widgets.open.weak_bg_fill = p.raised;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.open.rounding = Rounding::same(10.0);
    visuals.widgets.open.expansion = 0.0;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(40.0, 30.0);
    style.spacing.window_margin = Margin::same(18.0);
    style.interaction.selectable_labels = true;
    style.text_styles = [
        (egui::TextStyle::Body, FontId::proportional(14.0)),
        (
            egui::TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        ),
        (egui::TextStyle::Small, FontId::proportional(12.0)),
        (
            egui::TextStyle::Heading,
            FontId::new(24.0, FontFamily::Name("semibold".into())),
        ),
        (egui::TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into_iter()
    .collect();
    style
}

fn apply_theme(ctx: &egui::Context, accent: profile::AccentSetting) {
    let dark_style = theme_style(ctx, true, accent);
    let light_style = theme_style(ctx, false, accent);
    ctx.set_style_of(egui::Theme::Dark, dark_style);
    ctx.set_style_of(egui::Theme::Light, light_style);
}

fn theme_preference(setting: profile::ThemeSetting) -> egui::ThemePreference {
    match setting {
        profile::ThemeSetting::System => egui::ThemePreference::System,
        profile::ThemeSetting::Light => egui::ThemePreference::Light,
        profile::ThemeSetting::Dark => egui::ThemePreference::Dark,
    }
}

fn next_recorded_section(
    remember_last_page: bool,
    startup_task_page: bool,
    recorded: Section,
    current: Section,
) -> Option<Section> {
    if remember_last_page && !startup_task_page && recorded != current {
        Some(current)
    } else {
        None
    }
}

fn theme_is_dark(ctx: &egui::Context, setting: profile::ThemeSetting) -> bool {
    match setting {
        profile::ThemeSetting::Light => false,
        profile::ThemeSetting::Dark => true,
        profile::ThemeSetting::System => ctx
            .system_theme()
            .map(|theme| theme == egui::Theme::Dark)
            .unwrap_or_else(|| ctx.style().visuals.dark_mode),
    }
}

// Project logo mark stored in assets/; embedded so the binary needs no
// external image decoder or file at runtime.
fn build_icon() -> egui::IconData {
    egui::IconData {
        rgba: ICON_RGBA.to_vec(),
        width: ICON_SIZE,
        height: ICON_SIZE,
    }
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([LOGO_SIZE, LOGO_SIZE], LOGO_RGBA);
    ctx.load_texture("ferrite_logo", image, egui::TextureOptions::LINEAR)
}

fn load_github_mark(ctx: &egui::Context) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_unmultiplied([GITHUB_MARK_SIZE, GITHUB_MARK_SIZE], GITHUB_MARK_RGBA);
    ctx.load_texture("github_mark", image, egui::TextureOptions::LINEAR)
}

// ---------------------------------------------------------------------------
// Shared widgets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum ButtonKind {
    Primary,
    Secondary,
    Tonal,
    Danger,
    Ghost,
}

fn action_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    let (fill, hover, fg, hover_fg, stroke, hover_stroke) = if enabled {
        match kind {
            ButtonKind::Primary => (
                p.primary,
                p.primary_hover,
                p.on_accent,
                p.on_accent,
                p.primary,
                p.primary_hover,
            ),
            ButtonKind::Secondary => (
                p.card_hover,
                p.raised,
                p.text,
                p.text,
                p.border_strong,
                p.accent,
            ),
            ButtonKind::Tonal => (
                p.accent_soft,
                p.selection,
                p.accent_bright,
                p.accent_bright,
                p.accent_border,
                p.accent,
            ),
            ButtonKind::Danger => (
                p.danger_solid,
                p.danger_solid_hover,
                Color32::WHITE,
                Color32::WHITE,
                p.danger_solid,
                p.danger_solid_hover,
            ),
            ButtonKind::Ghost => (
                Color32::TRANSPARENT,
                p.card_hover,
                p.text_soft,
                p.text,
                Color32::TRANSPARENT,
                p.border_strong,
            ),
        }
    } else {
        (
            p.card_hover,
            p.card_hover,
            p.faint,
            p.faint,
            p.border,
            p.border,
        )
    };

    ui.scope(|ui| {
        let widgets = &mut ui.style_mut().visuals.widgets;
        widgets.noninteractive.weak_bg_fill = fill;
        widgets.noninteractive.bg_fill = fill;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, stroke);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, fg);
        widgets.inactive.weak_bg_fill = fill;
        widgets.inactive.bg_fill = fill;
        widgets.inactive.bg_stroke = Stroke::new(1.0_f32, stroke);
        widgets.inactive.fg_stroke = Stroke::new(1.0_f32, fg);

        widgets.hovered.weak_bg_fill = hover;
        widgets.hovered.bg_fill = hover;
        widgets.hovered.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.hovered.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        widgets.active.weak_bg_fill = hover;
        widgets.active.bg_fill = hover;
        widgets.active.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.active.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        widgets.open.weak_bg_fill = hover;
        widgets.open.bg_fill = hover;
        widgets.open.bg_stroke = Stroke::new(1.0_f32, hover_stroke);
        widgets.open.fg_stroke = Stroke::new(1.0_f32, hover_fg);

        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(label).font(semibold(13.0)))
                .rounding(Rounding::same(10.0))
                .min_size(egui::vec2(0.0, 33.0)),
        )
    })
    .inner
}

fn pill(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<&str>,
    text: &str,
    fg: Color32,
    bg: Color32,
) {
    let _ = p;
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, with_alpha(fg, 80)))
        .rounding(Rounding::same(20.0))
        .inner_margin(Margin::symmetric(9.0, 3.5))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.horizontal(|ui| {
                if let Some(icon) = icon {
                    ui.add(
                        Label::new(RichText::new(icon).font(icon_font(11.0)).color(fg))
                            .selectable(false),
                    );
                }
                ui.add(
                    Label::new(RichText::new(text).font(semibold(11.0)).color(fg))
                        .selectable(false),
                );
            });
        });
}

fn banner(ui: &mut Ui, p: &Palette, tone: Tone, text: &str) {
    let (fg, bg, icon) = tone.colors(p);
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, with_alpha(fg, 80)))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add(
                    Label::new(RichText::new(icon).font(icon_font(14.0)).color(fg))
                        .selectable(false),
                );
                ui.add(Label::new(RichText::new(text).size(12.5).color(fg)).wrap());
            });
        });
}

fn card<R>(
    ui: &mut Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::same(16.0))
        .shadow(p.card_shadow())
        .show(ui, add_contents)
}

fn inset_frame<R>(
    ui: &mut Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::none()
        .fill(p.inset)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(11.0, 8.0))
        .show(ui, add_contents)
}

fn copper_checkbox(
    ui: &mut Ui,
    p: &Palette,
    checked: &mut bool,
    enabled: bool,
    label: &str,
) -> egui::Response {
    copper_checkbox_named(ui, p, checked, enabled, label, label)
}

fn copper_checkbox_named(
    ui: &mut Ui,
    p: &Palette,
    checked: &mut bool,
    enabled: bool,
    label: &str,
    accessible_label: &str,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let box_size = 20.0_f32;
    let label_color = if enabled { p.text } else { p.faint };
    let galley = (!label.is_empty()).then(|| {
        ui.painter().layout_no_wrap(
            label.to_owned(),
            FontId::proportional(13.5),
            label_color,
        )
    });
    let width = match &galley {
        Some(galley) => box_size + 8.0 + galley.size().x,
        None => 24.0,
    };
    let height = ui.spacing().interact_size.y.max(box_size);
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    if enabled && response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            enabled,
            *checked,
            accessible_label,
        )
    });
    if ui.is_rect_visible(rect) {
        let box_rect = if galley.is_some() {
            Rect::from_min_size(
                Pos2::new(rect.left(), rect.center().y - box_size * 0.5),
                egui::vec2(box_size, box_size),
            )
        } else {
            Rect::from_center_size(rect.center(), egui::vec2(box_size, box_size))
        };
        let rounding = Rounding::same(6.0);
        let (fill, stroke) = if *checked {
            if !enabled {
                (p.border_strong, Stroke::new(1.5_f32, p.border_strong))
            } else if response.hovered() {
                (p.accent, Stroke::new(1.5_f32, p.accent_bright))
            } else {
                (p.accent, Stroke::new(1.5_f32, p.accent))
            }
        } else if !enabled {
            (p.inset, Stroke::new(1.5_f32, p.border))
        } else if response.hovered() {
            (p.raised, Stroke::new(1.5_f32, p.accent))
        } else {
            (p.card_hover, Stroke::new(1.5_f32, p.border_strong))
        };
        ui.painter().rect_filled(box_rect, rounding, fill);
        ui.painter().rect_stroke(box_rect, rounding, stroke);
        if response.has_focus() {
            ui.painter().rect_stroke(
                box_rect.expand(2.0),
                Rounding::same(8.0),
                Stroke::new(2.0_f32, p.accent_bright),
            );
        }
        if *checked {
            let color = if enabled { p.on_accent } else { p.muted };
            let stroke = Stroke::new(2.0_f32, color);
            let center = box_rect.center();
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 4.0, center.y + 0.2),
                    Pos2::new(center.x - 1.0, center.y + 3.2),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 1.0, center.y + 3.2),
                    Pos2::new(center.x + 4.4, center.y - 3.0),
                ],
                stroke,
            );
        }
        if let Some(galley) = galley {
            let pos = Pos2::new(
                rect.left() + box_size + 8.0,
                rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(pos, galley, label_color);
        }
    }
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn icon_tile(ui: &mut Ui, p: &Palette, icon: &str, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let rounding = Rounding::same(size * 0.28);
    ui.painter().rect_filled(rect, rounding, p.accent_soft);
    ui.painter()
        .rect_stroke(rect, rounding, Stroke::new(1.0_f32, p.accent_border));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        icon_font(size * 0.46),
        p.accent_bright,
    );
    response
}

/// Warning-toned tile used for the access shield in the sidebar footer, matching
/// the website preview's elevation card.
fn warning_icon_tile(ui: &mut Ui, p: &Palette, icon: &str, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let rounding = Rounding::same(size * 0.28);
    ui.painter().rect_filled(rect, rounding, p.warning_bg);
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0_f32, with_alpha(p.warning, 80)),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        icon_font(size * 0.46),
        p.warning,
    );
    response
}

fn warning_shield_button(ui: &mut Ui, p: &Palette, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let rounding = Rounding::same(8.4);
        ui.painter().rect_filled(rect, rounding, p.warning_bg);
        let stroke = if response.hovered() {
            Stroke::new(1.0_f32, p.warning)
        } else {
            Stroke::new(1.0_f32, with_alpha(p.warning, 80))
        };
        ui.painter().rect_stroke(rect, rounding, stroke);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            IC_SHIELD,
            icon_font(13.8),
            p.warning,
        );
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn brand_mark(ui: &mut Ui, logo: &egui::TextureHandle, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().image(
            logo.id(),
            rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    response
}

fn settings_choice_button(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(90.0, 33.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let rounding = Rounding::same(10.0);
        let fill = if selected {
            p.primary
        } else if response.hovered() {
            p.raised
        } else {
            p.card_hover
        };
        let stroke = if selected {
            p.primary
        } else if response.hovered() {
            p.accent
        } else {
            p.border_strong
        };
        ui.painter().rect_filled(rect, rounding, fill);
        ui.painter()
            .rect_stroke(rect, rounding, Stroke::new(1.0_f32, stroke));
        let fg = if selected {
            p.on_accent
        } else if response.hovered() {
            p.text
        } else {
            p.text_soft
        };
        let label_pos = rect.center() - egui::vec2(if selected { 6.0 } else { 0.0 }, 0.0);
        ui.painter().text(
            label_pos,
            Align2::CENTER_CENTER,
            label,
            semibold(13.0),
            fg,
        );
        if selected {
            ui.painter().text(
                Pos2::new(rect.right() - 15.0, rect.center().y),
                Align2::CENTER_CENTER,
                IC_CHECK,
                icon_font(10.0),
                fg,
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label)
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn accent_swatch_button(
    ui: &mut Ui,
    p: &Palette,
    dark: bool,
    accent: profile::AccentSetting,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(94.0, 34.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let rounding = Rounding::same(10.0);
        let fill = if selected {
            p.accent_soft
        } else if response.hovered() {
            p.card_hover
        } else {
            p.card
        };
        ui.painter().rect_filled(rect, rounding, fill);
        let stroke = if selected {
            p.accent_bright
        } else if response.hovered() {
            p.accent
        } else {
            p.border_strong
        };
        ui.painter()
            .rect_stroke(rect, rounding, Stroke::new(1.0_f32, stroke));
        let dot = Pos2::new(rect.left() + 17.0, rect.center().y);
        let swatch = rgb(accent_colors(dark, accent).accent);
        ui.painter().circle_filled(dot, 6.0, swatch);
        ui.painter().circle_stroke(
            dot,
            6.0,
            Stroke::new(1.0_f32, with_alpha(p.text, 60)),
        );
        let text_color = if selected {
            p.accent_bright
        } else if response.hovered() {
            p.text
        } else {
            p.text_soft
        };
        ui.painter().text(
            Pos2::new(rect.left() + 29.0, rect.center().y),
            Align2::LEFT_CENTER,
            accent.label(),
            FontId::proportional(12.0),
            text_color,
        );
        if selected {
            ui.painter().text(
                Pos2::new(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                IC_CHECK,
                icon_font(10.0),
                p.accent_bright,
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            true,
            selected,
            accent.label(),
        )
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("Use the {} accent color.", accent.label()))
}

fn settings_github_mark(
    ui: &mut Ui,
    p: &Palette,
    texture: &egui::TextureHandle,
    size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            p.text,
        );
    }
    response
}

fn open_data_folder() -> Result<(), String> {
    let base = winutil::local_app_data_dir()
        .ok_or_else(|| "Could not find the local app data folder.".to_string())?;
    let dir = base.join("Ferrite");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    winutil::open_path(&dir)
}

fn open_reports_folder() -> Result<(), String> {
    let dir = winutil::reports_dir()?;
    winutil::open_path(&dir)
}

fn nav_toggle_button(ui: &mut Ui, p: &Palette, icon: &str, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let rounding = Rounding::same(9.0);
        if response.hovered() {
            ui.painter().rect_filled(rect, rounding, p.card_hover);
            ui.painter()
                .rect_stroke(rect, rounding, Stroke::new(1.0_f32, p.border_strong));
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            icon_font(13.0),
            if response.hovered() { p.text } else { p.text_soft },
        );
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn menu_item(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(RichText::new(label).size(12.5)));
    if response.clicked() {
        ui.close_menu();
    }
    response
}

/// Register a right-click menu on the free space of a page. The interaction is
/// added before the page widgets, so buttons, rows, and tables on top keep
/// their own clicks.
fn page_context_menu(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    add_contents: impl FnOnce(&mut Ui),
) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.interact(rect, ui.id().with(("page_menu", id_salt)), Sense::click());
    let _ = response.context_menu(add_contents);
}

fn detail_caption(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(Label::new(RichText::new(text).font(semibold(10.5)).color(p.faint)).wrap());
    ui.add_space(2.0);
}

fn detail_value(ui: &mut Ui, p: &Palette, value: &str) {
    ui.add(Label::new(RichText::new(value).size(12.5).color(p.text)).wrap());
}

fn info_row(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [92.0, 18.0],
            Label::new(RichText::new(label).size(12.0).color(p.muted)),
        );
        ui.add(Label::new(RichText::new(value).size(12.5).color(p.text)).wrap());
    });
}

fn notice_text(ui: &mut Ui, p: &Palette, notice: &Notice) {
    let fg = match notice.tone {
        Tone::Info => p.info,
        Tone::Success => p.success,
        Tone::Warning => p.warning,
        Tone::Error => p.danger,
    };
    ui.add(Label::new(RichText::new(&notice.text).size(12.0).color(fg)).wrap());
}

fn priority_pill(ui: &mut Ui, p: &Palette, priority: eventlog::EventPriority) {
    use eventlog::EventPriority::{NeedsAttention, Untranslated, UsuallyHarmless, WorthChecking};
    let (fg, bg, icon) = match priority {
        NeedsAttention => (p.danger, p.danger_bg, Some(IC_WARN)),
        WorthChecking => (p.info, p.info_bg, Some(IC_INFO)),
        UsuallyHarmless => (p.muted, p.inset, None),
        Untranslated => (p.warning, p.warning_bg, None),
    };
    pill(ui, p, icon, priority.label(), fg, bg);
}

fn event_copy_text(event: &eventlog::LogEvent, explanation: &eventlog::EventExplanation) -> String {
    let mut text = String::new();
    text.push_str(&format!("{}\n", explanation.title));
    text.push_str(&format!("Priority: {}\n", explanation.priority.label()));
    text.push_str(&format!("What happened: {}\n", explanation.what));
    text.push_str(&format!("Why it matters: {}\n", explanation.matters));
    text.push_str(&format!("What to try: {}\n", explanation.next_step));
    let when = event
        .time_secs
        .map(short_timestamp)
        .unwrap_or_else(|| event.time_utc.clone());
    text.push_str(&format!(
        "\nSource: {} · Event ID {} · {} · {} · {}\n",
        event.provider,
        event.event_id,
        event.level_label(),
        event.log,
        when
    ));
    if !event.data.is_empty() {
        text.push_str("Details:\n");
        for (name, value) in &event.data {
            text.push_str(&format!("  {name}: {value}\n"));
        }
    }
    text
}

fn reliability_copy_text(
    record: &eventlog::ReliabilityRecord,
    explanation: &eventlog::EventExplanation,
) -> String {
    format!(
        "{}\nPriority: {}\nWhat happened: {}\nWhy it matters: {}\nWhat to try: {}\n\nSource: {} · Event ID {} · {}\nWindows record: {}\n",
        explanation.title,
        explanation.priority.label(),
        explanation.what,
        explanation.matters,
        explanation.next_step,
        record.source,
        record.event_id,
        record.time_utc,
        record.message
    )
}

fn eventlog_copy_summary(
    report: &eventlog::EventReport,
    filter: Option<eventlog::EventPriority>,
) -> String {
    let counts = eventlog::priority_counts(&report.events);
    let mut text = format!(
        "Ferrite event log summary\n{} need attention, {} worth checking, {} usually harmless, {} not translated yet.\n\n",
        counts[0], counts[1], counts[2], counts[3]
    );
    for event in &report.events {
        let explanation = event.explanation();
        if filter.is_some_and(|filter| explanation.priority != filter) {
            continue;
        }
        text.push_str(&event_copy_text(event, &explanation));
        text.push('\n');
    }
    text
}

fn reliability_copy_summary(report: &eventlog::EventReport) -> String {
    let mut text = String::from("Ferrite reliability history\n\n");
    for record in &report.reliability {
        let explanation = record.explanation();
        text.push_str(&reliability_copy_text(record, &explanation));
        text.push('\n');
    }
    text
}

fn restore_copy_text(points: &[restore::RestorePoint]) -> String {
    let mut text = String::from("Ferrite restore points\n");
    for point in points {
        text.push_str(&format!(
            "#{} · {} · {} · {}\n",
            point.sequence,
            point.date_text(),
            point.type_label(),
            point.description
        ));
    }
    text
}

fn stability_chart(ui: &mut Ui, p: &Palette, points: &[eventlog::StabilityPoint]) {
    let width = ui.available_width().max(320.0);
    let height = 150.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, Rounding::same(10.0), p.inset);
    painter.rect_stroke(
        rect,
        Rounding::same(10.0),
        Stroke::new(1.0_f32, p.border),
    );
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 34.0, rect.top() + 10.0),
        Pos2::new(rect.right() - 10.0, rect.bottom() - 20.0),
    );
    if plot.width() <= 1.0 || plot.height() <= 1.0 {
        return;
    }
    for (value, label) in [(10.0_f32, "10"), (5.0, "5"), (0.0, "0")] {
        let y = plot.bottom() - (value / 10.0) * plot.height();
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, p.border),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            label,
            FontId::proportional(10.0),
            p.faint,
        );
    }
    let Some(first_point) = points.first() else {
        return;
    };
    let first = first_point.time_secs;
    let last = points.last().map(|point| point.time_secs).unwrap_or(first);
    let span = last.saturating_sub(first).max(1) as f32;
    let coords: Vec<Pos2> = points
        .iter()
        .map(|point| {
            let x = (point.time_secs.saturating_sub(first) as f32 / span) * plot.width();
            let y = (1.0 - point.index.clamp(0.0, 10.0) / 10.0) * plot.height();
            Pos2::new(plot.left() + x, plot.top() + y)
        })
        .collect();
    if coords.len() >= 2 {
        painter.add(egui::Shape::line(
            coords.clone(),
            Stroke::new(1.8_f32, p.accent),
        ));
    }
    for (point, position) in points.iter().zip(coords.iter()) {
        if point.index < 5.0 {
            painter.circle_filled(*position, 2.4, p.danger);
        }
    }
    if let Some(position) = coords.last() {
        painter.circle_filled(*position, 3.4, p.accent);
    }
    let start_label: String = short_timestamp(first).chars().take(10).collect();
    let end_label: String = short_timestamp(last).chars().take(10).collect();
    painter.text(
        Pos2::new(plot.left(), rect.bottom() - 5.0),
        Align2::LEFT_BOTTOM,
        start_label,
        FontId::proportional(10.0),
        p.faint,
    );
    painter.text(
        Pos2::new(plot.right(), rect.bottom() - 5.0),
        Align2::RIGHT_BOTTOM,
        end_label,
        FontId::proportional(10.0),
        p.faint,
    );
}

// ---------------------------------------------------------------------------
// Application state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Overview,
    Diagnostics,
    Security,
    Bsod,
    Restore,
    EventLog,
    HardwareChecks,
    Disks,
    Cleaner,
    Files,
    Processes,
    Uninstaller,
    Startup,
    Ram,
    Network,
    Tweaks,
    Updates,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Overview => "System overview",
            Section::Diagnostics => "Repair & diagnostics",
            Section::Security => "Security checks",
            Section::Bsod => "BSOD analyzer",
            Section::Restore => "System Restore",
            Section::EventLog => "Event log & reliability",
            Section::HardwareChecks => "Hardware checks",
            Section::Disks => "Disk tools",
            Section::Cleaner => "Cleanup",
            Section::Files => "Files, caches & privacy",
            Section::Processes => "Processes & VirusTotal",
            Section::Uninstaller => "Installed applications",
            Section::Startup => "Startup apps",
            Section::Ram => "RAM booster",
            Section::Network => "Network optimizer",
            Section::Tweaks => "Tweaks & tuning",
            Section::Updates => "Updates",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::Overview => "Live telemetry, repairs, and cleanup controls",
            Section::Diagnostics => "Run DISM, SFC, dxdiag, and Windows Memory Diagnostic and watch the output as it comes in.",
            Section::Security => "Check selected Windows security settings and manage one user-selected Game Folder Defender exclusion.",
            Section::Bsod => "Look through Windows bug checks and crash dump files on this PC. Nothing gets uploaded.",
            Section::Restore => "See your restore points, create one before a change, or go back to an earlier point.",
            Section::EventLog => "Read recent Windows errors and warnings in plain English. See what happened, what matters, and what to try.",
            Section::HardwareChecks => "Read-only checks for Resizable BAR, RAM speed, monitor refresh rate, and anti-cheat readiness.",
            Section::Disks => "Check drive health, temperature, and S.M.A.R.T. or NVMe data on this PC. Nothing gets uploaded.",
            Section::Cleaner => "Measure temp files and caches first. Then delete only what you picked.",
            Section::Files => "Map folder sizes on a drive, find duplicates, clear app caches, and clean browser and app data.",
            Section::Processes => "See what is running and check executable hashes with VirusTotal when you ask.",
            Section::Uninstaller => "Look through installed apps and start their official uninstallers.",
            Section::Startup => "See what starts with Windows and switch entries on or off without deleting anything.",
            Section::Ram => "Trim cached RAM when you click, or let the booster do it when free memory runs low.",
            Section::Network => "Check adapters, run a speed test, and change TCP settings.",
            Section::Tweaks => "Apply safe, reversible Windows tweaks. Ferrite backs up the original state first and logs every change.",
            Section::Updates => "Update apps with winget and check GPU driver age from official vendor pages.",
        }
    }

    fn nav_label(self) -> &'static str {
        match self {
            Section::Overview => "Overview",
            Section::Diagnostics => "Diagnostics",
            Section::Security => "Security",
            Section::Bsod => "BSOD analyzer",
            Section::Restore => "System Restore",
            Section::EventLog => "Event log",
            Section::HardwareChecks => "Hardware checks",
            Section::Disks => "Disk tools",
            Section::Cleaner => "Cleaner",
            Section::Files => "Files",
            Section::Processes => "Processes",
            Section::Uninstaller => "Uninstaller",
            Section::Startup => "Startup",
            Section::Ram => "RAM booster",
            Section::Network => "Network",
            Section::Tweaks => "Tweaks & tuning",
            Section::Updates => "Updates",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Diagnostics => "diagnostics",
            Section::Security => "security",
            Section::Bsod => "bsod",
            Section::Restore => "restore",
            Section::EventLog => "eventlog",
            Section::HardwareChecks => "hardware-checks",
            Section::Disks => "disks",
            Section::Cleaner => "cleaner",
            Section::Files => "files",
            Section::Processes => "processes",
            Section::Uninstaller => "uninstaller",
            Section::Startup => "startup",
            Section::Ram => "ram",
            Section::Network => "network",
            Section::Tweaks => "tweaks",
            Section::Updates => "updates",
        }
    }

    fn from_id(id: &str) -> Option<Section> {
        match id {
            "overview" => Some(Section::Overview),
            "diagnostics" => Some(Section::Diagnostics),
            "security" => Some(Section::Security),
            "bsod" => Some(Section::Bsod),
            "restore" => Some(Section::Restore),
            "eventlog" => Some(Section::EventLog),
            "hardware-checks" => Some(Section::HardwareChecks),
            "disks" => Some(Section::Disks),
            "cleaner" => Some(Section::Cleaner),
            "files" => Some(Section::Files),
            "processes" => Some(Section::Processes),
            "uninstaller" => Some(Section::Uninstaller),
            "startup" => Some(Section::Startup),
            "ram" => Some(Section::Ram),
            "network" => Some(Section::Network),
            "tweaks" => Some(Section::Tweaks),
            "updates" => Some(Section::Updates),
            _ => None,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Overview => IC_HOME,
            Section::Diagnostics => IC_DIAGNOSTICS,
            Section::Security => IC_SHIELD,
            Section::Bsod => IC_WARN,
            Section::Restore => IC_RESTORE,
            Section::EventLog => IC_EVENTLOG,
            Section::HardwareChecks => IC_RAM,
            Section::Disks => IC_DISK,
            Section::Cleaner => IC_CLEANER,
            Section::Files => IC_FILES,
            Section::Processes => IC_PROCESSES,
            Section::Uninstaller => IC_APPS,
            Section::Startup => IC_STARTUP,
            Section::Ram => IC_RAM,
            Section::Network => IC_NETWORK,
            Section::Tweaks => IC_SETTINGS,
            Section::Updates => IC_UPDATES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectionGroup {
    Home,
    DiagnosticsRepair,
    DiskCleanup,
    SecurityMonitoring,
    PerformanceNetwork,
}

impl SectionGroup {
    const ALL: [SectionGroup; 5] = [
        SectionGroup::Home,
        SectionGroup::DiagnosticsRepair,
        SectionGroup::DiskCleanup,
        SectionGroup::SecurityMonitoring,
        SectionGroup::PerformanceNetwork,
    ];

    fn label(self) -> &'static str {
        match self {
            SectionGroup::Home => "HOME",
            SectionGroup::DiagnosticsRepair => "DIAGNOSTICS & REPAIR",
            SectionGroup::DiskCleanup => "DISK & CLEANUP",
            SectionGroup::SecurityMonitoring => "SECURITY & MONITORING",
            SectionGroup::PerformanceNetwork => "PERFORMANCE & NETWORK",
        }
    }

    fn sections(self) -> &'static [Section] {
        match self {
            SectionGroup::Home => &[Section::Overview],
            SectionGroup::DiagnosticsRepair => &[
                Section::Diagnostics,
                Section::Bsod,
                Section::Restore,
                Section::EventLog,
                Section::HardwareChecks,
            ],
            SectionGroup::DiskCleanup => &[
                Section::Cleaner,
                Section::Disks,
                Section::Files,
                Section::Uninstaller,
            ],
            SectionGroup::SecurityMonitoring => &[Section::Security, Section::Processes],
            SectionGroup::PerformanceNetwork => &[
                Section::Startup,
                Section::Ram,
                Section::Network,
                Section::Tweaks,
                Section::Updates,
            ],
        }
    }
}

fn open_windows_target(target: &str) -> Result<(), String> {
    winutil::open_path(Path::new(target))
}

fn open_display_settings_advanced() -> Result<(), String> {
    match open_windows_target(hardware_checks::DISPLAY_SETTINGS_ADVANCED_URL) {
        Ok(()) => Ok(()),
        Err(_) => open_windows_target(hardware_checks::DISPLAY_SETTINGS_FALLBACK_URL)
            .map_err(|error| format!("Could not open Windows display settings: {error}")),
    }
}

fn hardware_badge_style(
    badge: HardwareBadge,
    p: &Palette,
) -> (Color32, Color32, &'static str) {
    match badge {
        HardwareBadge::Optimal => (p.success, p.success_bg, IC_CHECK),
        HardwareBadge::ActionRecommended => (p.warning, p.warning_bg, IC_WARN),
        HardwareBadge::Info => (p.info, p.info_bg, IC_INFO),
        HardwareBadge::UnableToVerify => (p.muted, p.inset, IC_INFO),
    }
}

fn restore_point_confirm() -> TweakConfirm {
    TweakConfirm {
        action: TweakAction::CreateRestorePoint,
        title: "Create a restore point?".to_string(),
        body: "Ferrite will run Windows PowerShell's Checkpoint-Computer with the description \"Ferrite Pre-Tweak\" and type MODIFY_SETTINGS. This needs Administrator rights. Windows may limit how often restore points can be created.".to_string(),
        warning: Some(
            "If System Protection is off, the command fails and makes no change. Turn it on from System Restore first."
                .to_string(),
        ),
        confirm_label: "Create restore point",
        danger: false,
    }
}

fn restart_explorer_confirm() -> TweakConfirm {
    TweakConfirm {
        action: TweakAction::RestartExplorer,
        title: "Restart Windows Explorer?".to_string(),
        body: "Ferrite will stop explorer.exe and start it again so the classic context menu or other Explorer changes appear. Open File Explorer windows close, and the taskbar disappears for a moment.".to_string(),
        warning: Some("Save open work first. This does not restart Windows or close other apps.".to_string()),
        confirm_label: "Restart Explorer",
        danger: true,
    }
}

fn set_power_plan_confirm(plan: &tweaks::PowerPlan) -> TweakConfirm {
    TweakConfirm {
        action: TweakAction::SetPowerPlan {
            guid: plan.guid.clone(),
            name: plan.name.clone(),
        },
        title: "Switch power plan?".to_string(),
        body: format!(
            "Ferrite will make \"{}\" the active Windows power plan with powercfg /setactive. You can switch back at any time. This action is logged to the activity log.",
            plan.name
        ),
        warning: None,
        confirm_label: "Switch plan",
        danger: false,
    }
}

fn unlock_ultimate_confirm() -> TweakConfirm {
    TweakConfirm {
        action: TweakAction::UnlockUltimate,
        title: "Unlock Ultimate Performance?".to_string(),
        body: "Ferrite will run powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61 to create the hidden Ultimate Performance power plan. This needs Administrator rights. The plan then appears in the list so you can choose when to use it.".to_string(),
        warning: Some("Ultimate Performance keeps hardware at higher power states and is intended for desktops. On laptops it can reduce battery life.".to_string()),
        confirm_label: "Unlock plan",
        danger: false,
    }
}

fn tweak_apply_confirm(def: &tweaks::TweakDefinition) -> TweakConfirm {
    let mut body = format!("Ferrite will apply \"{}\". {}", def.name, def.description);
    if let Some(note) = def.note {
        body.push(' ');
        body.push_str(note);
    }
    body.push_str("\n\nFerrite saves the original state to %APPDATA%\\Ferrite\\backups before changing anything, so you can revert with one click. This action is logged to the activity log.");
    let mut warnings: Vec<&str> = Vec::new();
    if def.badges.admin {
        warnings.push("Requires Administrator rights.");
    }
    if def.badges.reboot {
        warnings.push("A Windows restart is required to finish.");
    }
    if def.badges.explorer_restart {
        warnings.push("Restarting Explorer may be needed to see the change.");
    }
    if def.badges.desktop_only {
        warnings.push("Desktop PCs only; not intended for laptops or battery-powered systems.");
    }
    TweakConfirm {
        action: TweakAction::Apply(def.id.to_string()),
        title: format!("Apply {}?", def.name),
        body,
        warning: if warnings.is_empty() {
            None
        } else {
            Some(warnings.join(" "))
        },
        confirm_label: "Apply tweak",
        danger: false,
    }
}

#[derive(Clone)]
struct Notice {
    text: String,
    tone: Tone,
}

impl Notice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Info,
        }
    }
    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Success,
        }
    }
    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Warning,
        }
    }
    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Error,
        }
    }
}

// --- Diagnostics state ---

struct ActiveDiag {
    kind: DiagnosticKind,
    rx: Receiver<DiagEvent>,
    cancel: Arc<AtomicBool>,
    log: Vec<String>,
    status: String,
    started: Instant,
    finished_at: Option<Instant>,
    outcome: Option<DiagOutcome>,
    note: Option<Notice>,
}

impl ActiveDiag {
    fn is_running(&self) -> bool {
        self.outcome.is_none()
    }

    fn elapsed(&self) -> Duration {
        self.finished_at
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.started)
    }

    /// Append a log line, or redraw the last line when the tool used a
    /// carriage return for in-place progress output.
    fn push_log_line(&mut self, line: String, overwrite: bool) {
        if overwrite {
            if let Some(last) = self.log.last_mut() {
                *last = line;
                return;
            }
        }
        if self.log.len() >= 6000 {
            self.log.remove(0);
        }
        self.log.push(line);
    }
}

// --- Cleaner state ---

enum CleanerEvent {
    Scanned {
        category: CleanCategory,
        result: ScanResult,
    },
    ScanDone,
    Cleaning {
        category: CleanCategory,
    },
    Cleaned {
        category: CleanCategory,
        result: CleanResult,
    },
    CleanDone,
}

struct CleanerRow {
    category: CleanCategory,
    selected: bool,
    scan: Option<ScanResult>,
    scanning: bool,
    cleaning: bool,
    clean_result: Option<CleanResult>,
}

struct CleanerState {
    rows: Vec<CleanerRow>,
    /// Saved checkbox preferences, including administrator-only picks that are
    /// locked while Ferrite runs as a standard user.
    preferred: HashSet<String>,
    scanning: bool,
    cleaning: bool,
    rx: Option<Receiver<CleanerEvent>>,
    confirm_open: bool,
    notice: Option<Notice>,
}

impl CleanerState {
    fn new(is_admin: bool) -> Self {
        let rows = CleanCategory::ALL
            .into_iter()
            .map(|category| CleanerRow {
                category,
                selected: match category {
                    CleanCategory::UserTemp => true,
                    CleanCategory::WindowsTemp => is_admin,
                    CleanCategory::WindowsUpdateCache
                    | CleanCategory::Prefetch
                    | CleanCategory::ShaderCache => false,
                },
                scan: None,
                scanning: false,
                cleaning: false,
                clean_result: None,
            })
            .collect();
        Self {
            rows,
            preferred: ["user-temp", "windows-temp"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            scanning: false,
            cleaning: false,
            rx: None,
            confirm_open: false,
            notice: None,
        }
    }

    /// Apply saved Cleaner picks. Admin-only picks stay in `preferred` even
    /// while the matching checkbox is locked for a standard user.
    fn apply_picks(&mut self, ids: &[String], is_admin: bool) {
        self.preferred = ids.iter().cloned().collect();
        for row in &mut self.rows {
            let unlocked = is_admin || !row.category.requires_admin();
            row.selected = unlocked && self.preferred.contains(row.category.id());
        }
    }

    fn preferred_categories(&self) -> Vec<CleanCategory> {
        CleanCategory::ALL
            .into_iter()
            .filter(|category| self.preferred.contains(category.id()))
            .collect()
    }

    fn busy(&self) -> bool {
        self.scanning || self.cleaning
    }

    fn selected_categories(&self, is_admin: bool) -> Vec<CleanCategory> {
        self.rows
            .iter()
            .filter(|row| row.selected && (is_admin || !row.category.requires_admin()))
            .map(|row| row.category)
            .collect()
    }

    fn all_selected_scanned(&self, is_admin: bool) -> bool {
        let selected = self.selected_categories(is_admin);
        !selected.is_empty()
            && selected.iter().all(|category| {
                self.rows
                    .iter()
                    .find(|row| row.category == *category)
                    .and_then(|row| row.scan.as_ref())
                    .is_some()
            })
    }

    fn selected_bytes(&self, is_admin: bool) -> u64 {
        let selected = self.selected_categories(is_admin);
        self.rows
            .iter()
            .filter(|row| selected.contains(&row.category))
            .filter_map(|row| row.scan.as_ref().map(|scan| scan.bytes))
            .sum()
    }
}

// --- Process & VirusTotal state ---

enum ProcessEvent {
    Live {
        list: Vec<ProcessInfo>,
        usage: HashMap<u32, ResourceUsage>,
        network_note: Option<String>,
    },
    Hashing(bool),
    Hash(HashEvent),
    Failed(String),
}

enum VtEvent {
    Started(String),
    Result {
        hash: String,
        report: VirusTotalReport,
    },
    Done {
        checked: usize,
        clean: usize,
        flagged: usize,
        other: usize,
        stop: Option<(VirusTotalStatus, String)>,
        cancelled: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcessSortKey {
    Name,
    Cpu,
    Memory,
    Disk,
    Network,
    VirusTotal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcessView {
    Apps,
    Tree,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcessConfirmKind {
    EndTask,
    Restart,
}

#[derive(Clone)]
struct ProcessConfirm {
    kind: ProcessConfirmKind,
    name: String,
    pids: Vec<u32>,
    path: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcessRowAction {
    EndTask,
    Restart,
    CheckVirusTotal,
    CopyPath,
    CopyHash,
}

/// One row of the process table. In Apps view it holds all processes that
/// share an executable path. In Tree view it holds one process, with its
/// indentation depth and direct child count.
#[derive(Clone)]
struct ProcessGroup {
    key: String,
    name: String,
    pids: Vec<u32>,
    path: Option<PathBuf>,
    hash: HashState,
    cpu_percent: Option<f32>,
    memory_percent: Option<f32>,
    disk_bytes_per_sec: Option<f64>,
    network_bytes_per_sec: Option<f64>,
    vt_rank: Option<u8>,
    depth: usize,
    child_count: usize,
    pid: Option<u32>,
    parent_pid: Option<u32>,
}

type HashCache = Arc<Mutex<HashMap<String, Result<String, String>>>>;

struct ProcessState {
    processes: Vec<ProcessInfo>,
    rx: Option<Receiver<ProcessEvent>>,
    loading: bool,
    hashing: bool,
    search: String,
    selected_key: Option<String>,
    sort_key: ProcessSortKey,
    sort_desc: bool,
    view: ProcessView,
    collapsed: HashSet<u32>,
    key: Option<String>,
    key_error: Option<String>,
    key_input: String,
    key_notice: Option<Notice>,
    show_key_settings: bool,
    checking_hash: Option<String>,
    vt_rx: Option<Receiver<VtEvent>>,
    vt_results: HashMap<String, VirusTotalReport>,
    vt_queue: HashSet<String>,
    vt_total: usize,
    vt_done: usize,
    vt_stop: Option<Arc<AtomicBool>>,
    usage: HashMap<u32, ResourceUsage>,
    network_note: Option<String>,
    network_note_shown: bool,
    hash_cache: HashCache,
    monitor_stop: Option<Arc<AtomicBool>>,
    monitor_full: bool,
    monitor_failed: bool,
    confirm: Option<ProcessConfirm>,
    notice: Option<Notice>,
}

/// Background worker for the Processes page. It re-lists processes about once
/// per second and samples live CPU, memory, and disk usage. In full mode,
/// used by Processes, it also samples per-process network use and hashes each
/// distinct executable path once per session (results stay in `hash_cache`).
/// Overview uses the lighter mode so opening it does not hash every
/// executable or start network sampling. It stops when `stop` is set or when
/// the UI drops the receiver.
fn run_process_monitor(
    tx: mpsc::Sender<ProcessEvent>,
    stop: Arc<AtomicBool>,
    hash_cache: HashCache,
    full: bool,
) {
    let mut sampler = processes::ResourceSampler::new();
    let mut network = full.then(netusage::NetworkUsage::start);
    let network_note = network
        .as_ref()
        .and_then(|network| network.unavailable_reason().map(|reason| reason.to_string()));
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut list = match processes::enumerate_processes() {
            Ok(list) => list,
            Err(message) => {
                let _ = tx.send(ProcessEvent::Failed(message));
                return;
            }
        };

        let mut missing: Vec<(String, PathBuf, Vec<u32>)> = Vec::new();
        {
            let cache = hash_cache.lock().ok();
            for process in &mut list {
                let Some(path) = &process.path else {
                    continue;
                };
                let key = path.to_string_lossy().to_lowercase();
                let cached = cache.as_ref().and_then(|cache| cache.get(&key).cloned());
                if let Some(result) = cached {
                    process.hash = match result {
                        Ok(hash) => HashState::Ready(hash),
                        Err(message) => HashState::Unavailable(message),
                    };
                } else if full {
                    process.hash = HashState::Pending;
                    match missing.iter_mut().find(|(cache_key, _, _)| cache_key == &key) {
                        Some((_, _, pids)) => pids.push(process.pid),
                        None => missing.push((key, path.clone(), vec![process.pid])),
                    }
                } else {
                    process.hash = HashState::Unavailable(
                        "Not hashed in Overview. Open Processes to hash executables for VirusTotal checks."
                            .to_string(),
                    );
                }
            }
        }

        let pids: Vec<u32> = list.iter().map(|process| process.pid).collect();
        let mut usage = sampler.sample(&pids);
        if let Some(network) = network.as_mut() {
            if network.is_active() {
                let rates = network.sample(&pids);
                for pid in &pids {
                    let rate = rates.get(pid).copied().unwrap_or(0.0);
                    if let Some(entry) = usage.get_mut(pid) {
                        entry.network_bytes_per_sec = Some(rate);
                    }
                }
            }
        }
        if tx
            .send(ProcessEvent::Live {
                list,
                usage,
                network_note: network_note.clone(),
            })
            .is_err()
        {
            return;
        }

        if full && !missing.is_empty() {
            if tx.send(ProcessEvent::Hashing(true)).is_err() {
                return;
            }
            for (key, path, pids) in missing {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let result = processes::sha256_file(&path);
                if let Ok(mut cache) = hash_cache.lock() {
                    cache.insert(key, result.clone());
                }
                for pid in pids {
                    if tx
                        .send(ProcessEvent::Hash(HashEvent::Hashed {
                            pid,
                            path: path.clone(),
                            result: result.clone(),
                        }))
                        .is_err()
                    {
                        return;
                    }
                }
            }
            if tx.send(ProcessEvent::Hashing(false)).is_err() {
                return;
            }
        }

        // About one second between samples, waking up quickly when stopped.
        for _ in 0..10 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn process_group_key(process: &ProcessInfo) -> String {
    match &process.path {
        Some(path) => format!("path:{}", path.to_string_lossy().to_lowercase()),
        None => format!("name:{}", process.name.to_lowercase()),
    }
}

fn process_key_pid(key: &str) -> Option<u32> {
    key.strip_prefix("pid:")?.parse::<u32>().ok()
}

fn process_group_name(process: &ProcessInfo) -> String {
    match &process.path {
        Some(path) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| process.name.clone()),
        None => process.name.clone(),
    }
}

/// Group the processes that match `query` by executable and sum their usage.
fn build_process_groups(state: &ProcessState, query: &str) -> Vec<ProcessGroup> {
    let mut groups: Vec<ProcessGroup> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for process in &state.processes {
        if !process_matches(process, query) {
            continue;
        }
        let key = process_group_key(process);
        let position = match index.get(&key) {
            Some(position) => *position,
            None => {
                let position = groups.len();
                index.insert(key.clone(), position);
                groups.push(ProcessGroup {
                    key,
                    name: process_group_name(process),
                    pids: Vec::new(),
                    path: process.path.clone(),
                    hash: process.hash.clone(),
                    cpu_percent: None,
                    memory_percent: None,
                    disk_bytes_per_sec: None,
                    network_bytes_per_sec: None,
                    vt_rank: None,
                    depth: 0,
                    child_count: 0,
                    pid: None,
                    parent_pid: None,
                });
                position
            }
        };
        let group = &mut groups[position];
        group.pids.push(process.pid);
        if !matches!(group.hash, HashState::Ready(_)) && matches!(process.hash, HashState::Ready(_))
        {
            group.hash = process.hash.clone();
        }
        if let Some(usage) = state.usage.get(&process.pid) {
            if let Some(value) = usage.cpu_percent {
                group.cpu_percent = Some(group.cpu_percent.unwrap_or(0.0) + value);
            }
            if let Some(value) = usage.memory_percent {
                group.memory_percent = Some(group.memory_percent.unwrap_or(0.0) + value);
            }
            if let Some(value) = usage.disk_bytes_per_sec {
                group.disk_bytes_per_sec = Some(group.disk_bytes_per_sec.unwrap_or(0.0) + value);
            }
            if let Some(value) = usage.network_bytes_per_sec {
                group.network_bytes_per_sec =
                    Some(group.network_bytes_per_sec.unwrap_or(0.0) + value);
            }
        }
    }
    for group in &mut groups {
        group.vt_rank = vt_rank_for_hash(&group.hash, state);
    }
    groups
}

fn compare_optional<T: PartialOrd>(a: Option<T>, b: Option<T>, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(left), Some(right)) => {
            let ordering = left.partial_cmp(&right).unwrap_or(Ordering::Equal);
            if desc {
                ordering.reverse()
            } else {
                ordering
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn sort_process_groups(groups: &mut [ProcessGroup], state: &ProcessState) {
    let key = state.sort_key;
    let desc = state.sort_desc;
    groups.sort_by(|a, b| {
        let primary = match key {
            ProcessSortKey::Name => {
                let ordering = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                if desc {
                    ordering.reverse()
                } else {
                    ordering
                }
            }
            ProcessSortKey::Cpu => compare_optional(a.cpu_percent, b.cpu_percent, desc),
            ProcessSortKey::Memory => compare_optional(a.memory_percent, b.memory_percent, desc),
            ProcessSortKey::Disk => {
                compare_optional(a.disk_bytes_per_sec, b.disk_bytes_per_sec, desc)
            }
            ProcessSortKey::Network => compare_optional(
                a.network_bytes_per_sec,
                b.network_bytes_per_sec,
                desc,
            ),
            ProcessSortKey::VirusTotal => compare_optional(a.vt_rank, b.vt_rank, desc),
        };
        primary
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.key.cmp(&b.key))
    });
}

/// Build one table row per process, ordered as a parent-before-child tree.
/// Siblings follow the active table sort. Collapsed rows hide descendants.
fn build_process_tree_groups(state: &ProcessState, query: &str) -> Vec<ProcessGroup> {
    let matching: Vec<ProcessInfo> = state
        .processes
        .iter()
        .filter(|process| process_matches(process, query))
        .cloned()
        .collect();
    let mut singles: Vec<ProcessGroup> = matching
        .iter()
        .map(|process| {
            let mut group = ProcessGroup {
                key: format!("pid:{}", process.pid),
                name: process_group_name(process),
                pids: vec![process.pid],
                path: process.path.clone(),
                hash: process.hash.clone(),
                cpu_percent: None,
                memory_percent: None,
                disk_bytes_per_sec: None,
                network_bytes_per_sec: None,
                vt_rank: None,
                depth: 0,
                child_count: 0,
                pid: Some(process.pid),
                parent_pid: Some(process.parent_pid),
            };
            if let Some(usage) = state.usage.get(&process.pid) {
                group.cpu_percent = usage.cpu_percent;
                group.memory_percent = usage.memory_percent;
                group.disk_bytes_per_sec = usage.disk_bytes_per_sec;
                group.network_bytes_per_sec = usage.network_bytes_per_sec;
            }
            group.vt_rank = vt_rank_for_hash(&group.hash, state);
            group
        })
        .collect();
    sort_process_groups(&mut singles, state);
    let rank: HashMap<u32, usize> = singles
        .iter()
        .enumerate()
        .filter_map(|(index, group)| group.pid.map(|pid| (pid, index)))
        .collect();
    let rows = processes::build_process_tree(&matching, &state.collapsed, |a, b| {
        rank.get(&a.pid)
            .copied()
            .unwrap_or(usize::MAX)
            .cmp(&rank.get(&b.pid).copied().unwrap_or(usize::MAX))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    let mut by_pid: HashMap<u32, ProcessGroup> = singles
        .into_iter()
        .filter_map(|group| group.pid.map(|pid| (pid, group)))
        .collect();
    rows.into_iter()
        .filter_map(|row| {
            let mut group = by_pid.remove(&row.pid)?;
            group.depth = row.depth;
            group.child_count = row.child_count;
            Some(group)
        })
        .collect()
}

// --- Uninstaller state ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppSortKey {
    Name,
    Publisher,
    Version,
    Installed,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppConfirmAction {
    Uninstall,
    ChangeRepair,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppRowAction {
    Uninstall,
    ChangeRepair,
    Refresh,
}

/// Background refresh that runs after an uninstaller is started, until the app
/// disappears from the list or the time limit passes.
struct PendingAppRefresh {
    identity: String,
    name: String,
    next_check: Instant,
    until: Instant,
}

struct UninstallerState {
    apps: Vec<InstalledApp>,
    rx: Option<Receiver<Result<Vec<InstalledApp>, String>>>,
    loading: bool,
    search: String,
    show_hidden: bool,
    sort_key: AppSortKey,
    sort_desc: bool,
    selected_key: Option<String>,
    confirm_key: Option<String>,
    confirm_action: AppConfirmAction,
    pending_refresh: Option<PendingAppRefresh>,
    notice: Option<Notice>,
}

// --- Files page state ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilesTab {
    LargeFiles,
    Duplicates,
    Caches,
    Privacy,
}

enum FilesEvent {
    MapDone(filestools::FolderMapScan),
    DuplicatesDone(filestools::DuplicateScan),
    CachesDone(Vec<(AppCache, ScanResult)>),
    DeleteDone(filestools::DeleteOutcome),
    FolderDeleted {
        path: PathBuf,
        outcome: filestools::DeleteOutcome,
    },
    CachesCleaned(Vec<(AppCache, CleanResult)>),
}

#[derive(Clone, PartialEq, Eq)]
enum FilesConfirm {
    DeleteDuplicates,
    ClearCaches,
    DeleteFolder { path: PathBuf, size: u64, files: u64 },
}

struct CacheRow {
    cache: AppCache,
    selected: bool,
    scan: Option<ScanResult>,
}

const DEFAULT_MAP_FRACTION: f32 = 0.42;
/// Space kept inside the map panel for the breadcrumb, summary and action row,
/// hint, and spacing. The split fraction applies to the drawing space left
/// after this chrome so the default map area matches the old layout.
const MAP_PANEL_CHROME: f32 = 112.0;
/// Smallest map drawing area the splitter leaves inside the panel.
const MIN_MAP_DRAW_HEIGHT: f32 = 72.0;
const MIN_TREE_HEIGHT: f32 = 72.0;
const MIN_TREEMAP_HEIGHT: f32 = 40.0;

#[derive(Default)]
struct UsageSearchState {
    query: String,
    matches: Vec<PathBuf>,
    total: usize,
    index: usize,
    synced: Option<(String, u64)>,
}

impl UsageSearchState {
    fn sync(&mut self, roots: &[filestools::UsageNode], revision: u64) {
        let key = (self.query.trim().to_string(), revision);
        if self.synced.as_ref() == Some(&key) {
            return;
        }
        let result = folder_nav::search_folders(
            roots,
            &self.query,
            folder_nav::FOLDER_SEARCH_LIMIT,
        );
        self.matches = result.matches;
        self.total = result.total;
        self.index = 0;
        self.synced = Some(key);
    }
}

struct FilesState {
    tab: FilesTab,
    drives: Vec<PathBuf>,
    /// Cached drive labels so the map does not query Windows volume names on
    /// every UI frame.
    drive_labels: HashMap<PathBuf, String>,
    selected_drive: Option<PathBuf>,
    scan_options_open: bool,
    busy: bool,
    rx: Option<Receiver<FilesEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    watch_stop: Option<Arc<AtomicBool>>,
    watch_rx: Option<Receiver<crate::fswatch::WatchEvent>>,
    large_roots: Vec<PathBuf>,
    usage: Option<filestools::UsageScan>,
    usage_expanded: HashSet<PathBuf>,
    usage_selected: Option<PathBuf>,
    usage_revision: u64,
    usage_search: UsageSearchState,
    map_fraction: f32,
    map_maximized: bool,
    map_key_target: Option<PathBuf>,
    treemap_cache: TreemapCache,
    tree_scroll_selected: bool,
    dups: Option<filestools::DuplicateScan>,
    dup_checked: HashSet<PathBuf>,
    dup_roots: Vec<PathBuf>,
    caches: Vec<CacheRow>,
    confirm: Option<FilesConfirm>,
    notice: Option<Notice>,
}

impl FilesState {
    fn new(drives: Vec<PathBuf>) -> Self {
        let drive_labels = drives
            .iter()
            .map(|drive| (drive.clone(), filestools::drive_label(drive)))
            .collect();
        let caches = AppCache::ALL
            .into_iter()
            .map(|cache| CacheRow {
                cache,
                selected: true,
                scan: None,
            })
            .collect();
        Self {
            tab: FilesTab::LargeFiles,
            drives,
            drive_labels,
            selected_drive: None,
            scan_options_open: true,
            busy: false,
            rx: None,
            cancel: None,
            watch_stop: None,
            watch_rx: None,
            large_roots: Vec::new(),
            usage: None,
            usage_expanded: HashSet::new(),
            usage_selected: None,
            usage_revision: 0,
            usage_search: UsageSearchState::default(),
            map_fraction: DEFAULT_MAP_FRACTION,
            map_maximized: false,
            map_key_target: None,
            treemap_cache: TreemapCache::new(),
            tree_scroll_selected: false,
            dups: None,
            dup_checked: HashSet::new(),
            dup_roots: Vec::new(),
            caches,
            confirm: None,
            notice: None,
        }
    }

    fn selected_roots(&self) -> Vec<PathBuf> {
        filestools::normalize_roots(self.selected_drive.iter().cloned().collect())
    }

    fn drive_label(&self, drive: &Path) -> String {
        self.drive_labels
            .get(drive)
            .cloned()
            .unwrap_or_else(|| filestools::drive_label(drive))
    }

    fn stop_watch(&mut self) {
        if let Some(stop) = self.watch_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.watch_rx = None;
    }

    fn start_watch(&mut self) {
        self.stop_watch();
        let roots = self.large_roots.clone();
        if roots.is_empty()
            || !self
                .usage
                .as_ref()
                .is_some_and(|usage| !usage.roots.is_empty())
        {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.watch_stop = Some(stop.clone());
        self.watch_rx = Some(rx);
        crate::fswatch::spawn_watch(roots, stop, tx);
    }

    fn reset_usage_view(&mut self) {
        self.usage_search = UsageSearchState::default();
        self.map_key_target = None;
        self.tree_scroll_selected = false;
        self.usage_revision = self.usage_revision.wrapping_add(1);
        self.treemap_cache.clear();
    }
}

// --- Privacy cleaner state ---

enum PrivacyEvent {
    Scanned {
        index: usize,
        category: PrivacyCategory,
        result: ScanResult,
    },
    ScanDone {
        cancelled: bool,
    },
    CleanDone {
        freed: u64,
        files: u64,
        skipped: u64,
        errors: Vec<String>,
    },
}

#[derive(Clone)]
struct PrivacyRow {
    app: PrivacyApp,
    selected: bool,
    scans: [Option<ScanResult>; 3],
}

struct PrivacyState {
    rows: Vec<PrivacyRow>,
    detected: bool,
    cache: bool,
    cookies: bool,
    history: bool,
    scanning: bool,
    cleaning: bool,
    rx: Option<Receiver<PrivacyEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    confirm_open: bool,
    notice: Option<Notice>,
}

impl PrivacyState {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            detected: false,
            cache: true,
            cookies: false,
            history: false,
            scanning: false,
            cleaning: false,
            rx: None,
            cancel: None,
            confirm_open: false,
            notice: None,
        }
    }

    fn busy(&self) -> bool {
        self.scanning || self.cleaning
    }

    fn enabled_categories(&self) -> Vec<PrivacyCategory> {
        let mut categories = Vec::new();
        if self.cache {
            categories.push(PrivacyCategory::Cache);
        }
        if self.cookies {
            categories.push(PrivacyCategory::Cookies);
        }
        if self.history {
            categories.push(PrivacyCategory::History);
        }
        categories
    }

    /// Find catalog apps whose data folders exist on this PC. Runs on the UI
    /// thread because it only checks a handful of fixed folder paths.
    fn detect(&mut self) {
        self.rows = privacy::installed_apps()
            .into_iter()
            .map(|app| PrivacyRow {
                app,
                selected: true,
                scans: [None, None, None],
            })
            .collect();
        self.detected = true;
    }

    fn reset_scans(&mut self) {
        for row in &mut self.rows {
            row.scans = [None, None, None];
        }
        self.notice = None;
    }

    /// Forget the detected app list so the next frame checks the catalog
    /// folders again.
    fn reset_all(&mut self) {
        self.rows.clear();
        self.detected = false;
        self.notice = None;
        self.confirm_open = false;
    }

    fn any_selected(&self) -> bool {
        let categories = self.enabled_categories();
        !categories.is_empty()
            && self.rows.iter().any(|row| {
                row.selected
                    && categories
                        .iter()
                        .any(|category| row.app.supports(*category))
            })
    }

    fn scan_targets(&self) -> Vec<(usize, PrivacyApp, PrivacyCategory)> {
        let categories = self.enabled_categories();
        let mut targets = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if !row.selected {
                continue;
            }
            for category in &categories {
                if row.app.supports(*category) {
                    targets.push((index, row.app, *category));
                }
            }
        }
        targets
    }

    fn clean_targets(&self) -> Vec<(usize, PrivacyApp, PrivacyCategory)> {
        let categories = self.enabled_categories();
        let mut targets = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if !row.selected {
                continue;
            }
            for category in &categories {
                if !row.app.supports(*category) {
                    continue;
                }
                if row.scans[category.index()]
                    .as_ref()
                    .is_some_and(|scan| scan.bytes > 0)
                {
                    targets.push((index, row.app, *category));
                }
            }
        }
        targets
    }

    /// Clearing is enabled only after every selected app and enabled category
    /// has a current scan, and at least one item has bytes to clear.
    fn clean_ready(&self) -> bool {
        let categories = self.enabled_categories();
        if categories.is_empty() {
            return false;
        }
        let mut any_bytes = false;
        let mut any_selected = false;
        for row in self.rows.iter().filter(|row| row.selected) {
            let relevant: Vec<PrivacyCategory> = categories
                .iter()
                .copied()
                .filter(|category| row.app.supports(*category))
                .collect();
            if relevant.is_empty() {
                continue;
            }
            any_selected = true;
            for category in relevant {
                match &row.scans[category.index()] {
                    Some(scan) => {
                        if scan.bytes > 0 {
                            any_bytes = true;
                        }
                    }
                    None => return false,
                }
            }
        }
        any_selected && any_bytes
    }
}

// --- Startup page state ---

type StartupLoad = (
    Result<Vec<StartupEntry>, String>,
    Result<Vec<startup::StartupImpactRecord>, String>,
);

struct StartupState {
    entries: Vec<StartupEntry>,
    impact: Vec<startup::StartupImpactRecord>,
    impact_failed: bool,
    rx: Option<Receiver<StartupLoad>>,
    loading: bool,
    loaded: bool,
    selected_id: Option<String>,
    sort_key: startup::StartupSortKey,
    sort_desc: bool,
    notice: Option<Notice>,
}

// --- BSOD analyzer state ---

struct BsodState {
    report: Option<bsod::BsodReport>,
    rx: Option<Receiver<bsod::BsodReport>>,
    loading: bool,
    loaded: bool,
    selected: Option<usize>,
    error: Option<String>,
    analyzing: Option<PathBuf>,
    analyze_rx: Option<Receiver<Result<bsod::WindbgAnalysis, String>>>,
    analyze_cancel: Option<Arc<AtomicBool>>,
    analysis: Option<(PathBuf, Result<bsod::WindbgAnalysis, String>)>,
}

// --- System Restore page state ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreActionKind {
    Create,
    Restore,
    Enable,
}

#[derive(Clone)]
struct RestoreConfirm {
    kind: RestoreActionKind,
    sequence: Option<u32>,
    /// Creation text for Create, or a short point summary for Restore.
    description: String,
}

struct RestoreState {
    points: Vec<restore::RestorePoint>,
    rx: Option<Receiver<Result<Vec<restore::RestorePoint>, String>>>,
    loading: bool,
    loaded: bool,
    error: Option<String>,
    description: String,
    action_running: Option<RestoreActionKind>,
    action_rx: Option<Receiver<Result<String, String>>>,
    confirm: Option<RestoreConfirm>,
    notice: Option<Notice>,
}

impl RestoreState {
    fn new() -> Self {
        Self {
            points: Vec::new(),
            rx: None,
            loading: false,
            loaded: false,
            error: None,
            description: String::new(),
            action_running: None,
            action_rx: None,
            confirm: None,
            notice: None,
        }
    }
}

// --- Event log and reliability page state ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EventLogTab {
    Events,
    Reliability,
}

struct EventLogState {
    report: Option<eventlog::EventReport>,
    rx: Option<Receiver<eventlog::EventReport>>,
    loading: bool,
    loaded: bool,
    tab: EventLogTab,
    filter: Option<eventlog::EventPriority>,
    notice: Option<Notice>,
}

impl EventLogState {
    fn new() -> Self {
        Self {
            report: None,
            rx: None,
            loading: false,
            loaded: false,
            tab: EventLogTab::Events,
            filter: None,
            notice: None,
        }
    }
}

// --- Disk tools page state ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiskTool {
    DiskManagement,
    OptimizeDrives,
}

impl DiskTool {
    fn label(self) -> &'static str {
        match self {
            DiskTool::DiskManagement => "Disk Management",
            DiskTool::OptimizeDrives => "Optimize Drives",
        }
    }

    fn launch(self) -> Result<(), String> {
        let system32 = winutil::system32_dir();
        let (program, args) = match self {
            DiskTool::DiskManagement => (
                system32.join("mmc.exe"),
                Some(system32.join("diskmgmt.msc").to_string_lossy().into_owned()),
            ),
            DiskTool::OptimizeDrives => (system32.join("dfrgui.exe"), None),
        };
        let program_text = program.to_string_lossy().into_owned();
        winutil::shell_execute("open", &program_text, args.as_deref(), None)
            .map_err(|message| format!("Could not open {}: {message}", self.label()))
    }
}

#[derive(Clone)]
struct DiskMaintenanceConfirm {
    disk_number: u32,
    model: String,
    media: disk::MediaKind,
    letter: String,
    action: disk::VolumeAction,
}

impl DiskMaintenanceConfirm {
    fn from_disk(disk: &disk::DiskInfo, letter: String, action: disk::VolumeAction) -> Self {
        Self {
            disk_number: disk.number,
            model: disk.model.clone(),
            media: disk.media,
            letter,
            action,
        }
    }
}

const DISK_MAINT_ADMIN_HINT: &str =
    "Needs Administrator rights. Run as administrator from the sidebar.";
const DISK_MAINT_BUSY_HINT: &str =
    "A drive operation is already running. Stop it or wait for it to finish.";

struct DiskMaintUi<'a> {
    is_admin: bool,
    running: bool,
    request: &'a mut Option<DiskMaintenanceConfirm>,
}

struct DiskMaintenanceJob {
    letter: String,
    action: disk::VolumeAction,
    running: bool,
    stopping: bool,
    log: Vec<String>,
}

impl DiskMaintenanceJob {
    fn push_line(&mut self, text: String, overwrite: bool) {
        if overwrite {
            if let Some(last) = self.log.last_mut() {
                *last = text;
                return;
            }
        }
        if self.log.len() >= 300 {
            self.log.remove(0);
        }
        self.log.push(text);
    }
}

struct DiskMaintenanceState {
    confirm: Option<DiskMaintenanceConfirm>,
    job: Option<DiskMaintenanceJob>,
    rx: Option<Receiver<disk::DiskMaintenanceEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    pid: Arc<AtomicU32>,
}

impl Default for DiskMaintenanceState {
    fn default() -> Self {
        Self {
            confirm: None,
            job: None,
            rx: None,
            cancel: None,
            pid: Arc::new(AtomicU32::new(0)),
        }
    }
}

struct DiskState {
    disks: Vec<disk::DiskInfo>,
    history: Vec<disk::DiskHistoryEntry>,
    history_loaded: bool,
    history_metric: disk::DiskHistoryMetric,
    rx: Option<Receiver<Vec<disk::DiskInfo>>>,
    loading: bool,
    loaded: bool,
    selected: Option<u32>,
    maintenance: DiskMaintenanceState,
    notice: Option<Notice>,
}

impl DiskState {
    fn new() -> Self {
        Self {
            disks: Vec::new(),
            history: Vec::new(),
            history_loaded: false,
            history_metric: disk::DiskHistoryMetric::Temperature,
            rx: None,
            loading: false,
            loaded: false,
            selected: None,
            maintenance: DiskMaintenanceState::default(),
            notice: None,
        }
    }
}

// --- Security checks page state ---

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExclusionConfirm {
    Add(String),
    Remove(String),
}

struct SecurityState {
    checks: Vec<security::SecurityCheck>,
    rx: Option<Receiver<Vec<security::SecurityCheck>>>,
    loading: bool,
    loaded: bool,
    quick_scan_rx: Option<Receiver<security::QuickScanOutcome>>,
    quick_scan_cancel: Option<Arc<AtomicBool>>,
    quick_scan_running: bool,
    quick_scan_stopping: bool,
    notice: Option<Notice>,
    exclusion_input: String,
    exclusions: Vec<String>,
    exclusion_loaded: bool,
    exclusion_loading: bool,
    exclusion_busy: bool,
    exclusion_rx: Option<Receiver<Result<Vec<String>, String>>>,
    exclusion_action_rx: Option<Receiver<Result<String, String>>>,
    exclusion_pick_rx: Option<Receiver<Result<Option<PathBuf>, String>>>,
    exclusion_confirm: Option<ExclusionConfirm>,
    exclusion_notice: Option<Notice>,
}

impl SecurityState {
    fn new() -> Self {
        Self {
            checks: Vec::new(),
            rx: None,
            loading: false,
            loaded: false,
            quick_scan_rx: None,
            quick_scan_cancel: None,
            quick_scan_running: false,
            quick_scan_stopping: false,
            notice: None,
            exclusion_input: String::new(),
            exclusions: Vec::new(),
            exclusion_loaded: false,
            exclusion_loading: false,
            exclusion_busy: false,
            exclusion_rx: None,
            exclusion_action_rx: None,
            exclusion_pick_rx: None,
            exclusion_confirm: None,
            exclusion_notice: None,
        }
    }
}

// --- Hardware checks page state ---

struct HardwareState {
    checks: Vec<HardwareCheck>,
    rx: Option<Receiver<Vec<HardwareCheck>>>,
    loading: bool,
    loaded: bool,
    notice: Option<Notice>,
}

impl HardwareState {
    fn new() -> Self {
        Self {
            checks: Vec::new(),
            rx: None,
            loading: false,
            loaded: false,
            notice: None,
        }
    }
}

// --- Tweaks & tuning page state ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum TweaksTab {
    Gaming,
    SlowPrivacy,
    Enthusiast,
}

impl TweaksTab {
    const ALL: [TweaksTab; 3] = [
        TweaksTab::Gaming,
        TweaksTab::SlowPrivacy,
        TweaksTab::Enthusiast,
    ];

    fn label(self) -> &'static str {
        match self {
            TweaksTab::Gaming => "Gaming",
            TweaksTab::SlowPrivacy => "Slow PCs & Privacy",
            TweaksTab::Enthusiast => "Enthusiast",
        }
    }

    fn group(self) -> TweakGroup {
        match self {
            TweaksTab::Gaming => TweakGroup::Gaming,
            TweaksTab::SlowPrivacy => TweakGroup::SlowPrivacy,
            TweaksTab::Enthusiast => TweakGroup::Enthusiast,
        }
    }

    fn intro(self) -> &'static str {
        match self {
            TweaksTab::Gaming => "Safe gaming options. Ferrite backs up the original state before each change and never disables Defender, Windows Update, or Microsoft Store.",
            TweaksTab::SlowPrivacy => "Reduce optional noise and visual effects. Windows security features and required updates stay on.",
            TweaksTab::Enthusiast => "Power-user options. Restarting Explorer or Windows may be needed after a change.",
        }
    }
}

#[derive(Clone, Debug)]
enum TweakAction {
    Apply(String),
    Revert(String),
    CreateRestorePoint,
    RestartExplorer,
    SetPowerPlan { guid: String, name: String },
    UnlockUltimate,
}

impl TweakAction {
    fn busy_label(&self) -> String {
        match self {
            TweakAction::Apply(id) => format!(
                "Applying {}…",
                tweak_definition(id).map(|def| def.name).unwrap_or(id.as_str())
            ),
            TweakAction::Revert(id) => format!(
                "Reverting {}…",
                tweak_definition(id).map(|def| def.name).unwrap_or(id.as_str())
            ),
            TweakAction::CreateRestorePoint => "Creating restore point…".to_string(),
            TweakAction::RestartExplorer => "Restarting Explorer…".to_string(),
            TweakAction::SetPowerPlan { name, .. } => format!("Switching to {name}…"),
            TweakAction::UnlockUltimate => "Unlocking Ultimate Performance…".to_string(),
        }
    }
}

fn tweak_definition(id: &str) -> Option<&'static tweaks::TweakDefinition> {
    tweaks::definitions().iter().find(|def| def.id == id)
}

#[derive(Clone)]
struct TweakConfirm {
    action: TweakAction,
    title: String,
    body: String,
    warning: Option<String>,
    confirm_label: &'static str,
    danger: bool,
}

struct TweaksLoad {
    states: Vec<tweaks::TweakState>,
    protection: tweaks::ProtectionStatus,
    laptop: bool,
    activity: Vec<String>,
    plans: Result<Vec<tweaks::PowerPlan>, String>,
}

struct TweaksState {
    states: Vec<tweaks::TweakState>,
    protection: Option<tweaks::ProtectionStatus>,
    laptop: bool,
    loaded: bool,
    loading: bool,
    rx: Option<Receiver<TweaksLoad>>,
    busy_action: Option<String>,
    action_rx: Option<Receiver<(TweakAction, Result<tweaks::TweakOutcome, String>)>>,
    activity: Vec<String>,
    tab: TweaksTab,
    plans: Vec<tweaks::PowerPlan>,
    plans_error: Option<String>,
    confirm: Option<TweakConfirm>,
    explorer_restart_needed: bool,
    notice: Option<Notice>,
}

impl TweaksState {
    fn new() -> Self {
        Self {
            states: Vec::new(),
            protection: None,
            laptop: false,
            loaded: false,
            loading: false,
            rx: None,
            busy_action: None,
            action_rx: None,
            activity: Vec::new(),
            tab: TweaksTab::Gaming,
            plans: Vec::new(),
            plans_error: None,
            confirm: None,
            explorer_restart_needed: false,
            notice: None,
        }
    }

    fn busy(&self) -> bool {
        self.loading || self.busy_action.is_some()
    }
}

// --- Updates page state ---

enum UpgradesEvent {
    Listed {
        winget_found: bool,
        result: Result<Vec<UpgradeEntry>, String>,
    },
}

enum UpdateRunEvent {
    Output(String),
    Finished(updates::UpdateOutcome),
}

struct UpdatesState {
    upgrades: Vec<UpgradeEntry>,
    upgrades_loading: bool,
    upgrades_loaded: bool,
    winget_found: Option<bool>,
    upgrades_error: Option<String>,
    selected: HashSet<String>,
    upgrades_rx: Option<Receiver<UpgradesEvent>>,
    drivers: Vec<GpuDriverInfo>,
    drivers_loading: bool,
    drivers_loaded: bool,
    drivers_error: Option<String>,
    drivers_rx: Option<Receiver<Result<Vec<GpuDriverInfo>, String>>>,
    update_running: bool,
    update_cancel: Option<Arc<AtomicBool>>,
    update_rx: Option<Receiver<UpdateRunEvent>>,
    output: Vec<String>,
    update_notice: Option<Notice>,
    confirm_ids: Option<Vec<String>>,
}

impl UpdatesState {
    fn new() -> Self {
        Self {
            upgrades: Vec::new(),
            upgrades_loading: false,
            upgrades_loaded: false,
            winget_found: None,
            upgrades_error: None,
            selected: HashSet::new(),
            upgrades_rx: None,
            drivers: Vec::new(),
            drivers_loading: false,
            drivers_loaded: false,
            drivers_error: None,
            drivers_rx: None,
            update_running: false,
            update_cancel: None,
            update_rx: None,
            output: Vec::new(),
            update_notice: None,
            confirm_ids: None,
        }
    }
}

// --- RAM page state ---

enum BoosterEvent {
    Trimmed(ram::TrimResult),
}

struct RamState {
    status: Option<MemoryStatus>,
    trimming: bool,
    trim_rx: Option<Receiver<ram::TrimResult>>,
    cancel: Option<Arc<AtomicBool>>,
    notice: Option<Notice>,
    booster_enabled: bool,
    threshold_percent: u32,
    interval_secs: u64,
    settings_dirty: bool,
    booster_stop: Option<Arc<AtomicBool>>,
    booster_rx: Option<Receiver<BoosterEvent>>,
    boosts: u32,
    last_boost: Option<Instant>,
}

// --- Network page state ---

#[derive(Clone, Copy, PartialEq, Eq)]
enum NicAction {
    ApplyLowLatency,
    RestoreLowLatency,
    ResetAutotuning,
    FlushDns,
    ResetWinsock,
}

impl NicAction {
    fn title(self) -> &'static str {
        match self {
            NicAction::ApplyLowLatency => "Apply low-latency TCP tweak",
            NicAction::RestoreLowLatency => "Restore default TCP values",
            NicAction::ResetAutotuning => "Reset TCP autotuning to normal",
            NicAction::FlushDns => "Flush DNS cache",
            NicAction::ResetWinsock => "Reset Winsock catalog",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            NicAction::ApplyLowLatency => "Adds TcpAckFrequency=1, TCPNoDelay=1, and TcpDelAckTicks=0 to the selected adapters. Some games and apps respond faster; CPU use can rise slightly. A restart or adapter reset may be needed.",
            NicAction::RestoreLowLatency => "Removes TcpAckFrequency, TCPNoDelay, and TcpDelAckTicks from the selected adapters so Windows uses its default behavior.",
            NicAction::ResetAutotuning => "Runs netsh to set the Windows TCP receive-window autotuning level to normal. This applies to all adapters.",
            NicAction::FlushDns => "Runs ipconfig /flushdns to clear the Windows DNS resolver cache. Safe to run at any time.",
            NicAction::ResetWinsock => "Runs netsh winsock reset to restore the Windows network socket catalog. This can fix some connection problems, but you must restart Windows afterward. Third-party firewall or network filter software may need reinstalling. Requires Administrator rights.",
        }
    }

    fn needs_confirm(self) -> bool {
        !matches!(self, NicAction::FlushDns)
    }
}

enum NicEvent {
    Output(String),
    Finished(Result<String, String>),
}

struct NicState {
    interfaces: Vec<nic::NicInterface>,
    selected: HashSet<String>,
    loaded: bool,
    busy: bool,
    rx: Option<Receiver<NicEvent>>,
    action: Option<NicAction>,
    confirm: Option<NicAction>,
    log: Vec<String>,
    notice: Option<Notice>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpeedTestAction {
    Start,
    Stop,
    DiscoverLocations,
    SearchLocations,
    FavoriteChanged,
    ExportCsv,
}

struct SpeedTestState {
    running: bool,
    stopping: bool,
    phase: Option<speedtest::SpeedPhase>,
    live_mbps: Option<f64>,
    transferred_bytes: u64,
    result: Option<speedtest::SpeedTestResult>,
    notice: Option<Notice>,
    cancel: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<speedtest::SpeedTestEvent>>,
    locations: Vec<speedtest::SpeedLocation>,
    favorites: Vec<speedtest::SpeedLocation>,
    history: Vec<speedtest::SpeedTestHistoryEntry>,
    selected_id: Option<String>,
    location_scanning: bool,
    location_rx: Option<Receiver<Result<Vec<speedtest::SpeedLocation>, String>>>,
    location_query: String,
    location_scan_query: Option<String>,
}

impl SpeedTestState {
    fn new() -> Self {
        Self {
            running: false,
            stopping: false,
            phase: None,
            live_mbps: None,
            transferred_bytes: 0,
            result: None,
            notice: None,
            cancel: None,
            rx: None,
            locations: Vec::new(),
            favorites: Vec::new(),
            history: Vec::new(),
            selected_id: None,
            location_scanning: false,
            location_rx: None,
            location_query: String::new(),
            location_scan_query: None,
        }
    }

    fn selected_location(&self) -> Option<speedtest::SpeedLocation> {
        let id = self.selected_id.as_deref()?;
        self.favorites
            .iter()
            .find(|location| location.id == id)
            .or_else(|| self.locations.iter().find(|location| location.id == id))
            .cloned()
    }

    fn is_favorite(&self, location: &speedtest::SpeedLocation) -> bool {
        self.favorites
            .iter()
            .any(|favorite| favorite.host == location.host || favorite.id == location.id)
    }

    /// Add or remove the selected server from saved favorites.
    fn toggle_selected_favorite(&mut self) {
        let Some(location) = self.selected_location() else {
            return;
        };
        if let Some(position) = self
            .favorites
            .iter()
            .position(|favorite| favorite.host == location.host || favorite.id == location.id)
        {
            self.favorites.remove(position);
            let still_loaded = self
                .selected_id
                .as_deref()
                .is_some_and(|id| self.locations.iter().any(|server| server.id == id));
            if !still_loaded {
                self.selected_id = None;
            }
            self.notice = Some(Notice::info(format!(
                "Removed {} from saved favorites.",
                location.label()
            )));
            return;
        }
        if self.favorites.len() >= speedtest::MAX_FAVORITE_SERVERS {
            self.notice = Some(Notice::warning(format!(
                "Saved favorites are full ({} servers). Remove one first.",
                speedtest::MAX_FAVORITE_SERVERS
            )));
            return;
        }
        let mut next = self.favorites.clone();
        next.push(location.clone());
        let before = next.len();
        self.favorites = speedtest::sanitize_favorite_servers(next);
        if self.favorites.len() < before || !self.is_favorite(&location) {
            self.notice = Some(Notice::warning("That server could not be saved as a favorite."));
        } else {
            self.notice = Some(Notice::info(format!(
                "Saved {} to favorites.",
                location.label()
            )));
        }
    }

    fn location_label(&self) -> String {
        self.selected_location()
            .map(|location| location.label())
            .unwrap_or_else(|| speedtest::AUTO_LOCATION_LABEL.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverviewDiagState {
    Passed,
    NeedsAttention,
    Failed,
    Cancelled,
    Launched,
}

/// Overview page state: live samples arrive from a background telemetry
/// thread, the junk scan runs in its own worker, and diagnostic results are
/// copied here so the health ring only counts real outcomes from this session.
struct OverviewState {
    sample: Option<overview::OverviewSample>,
    cpu_history: VecDeque<f32>,
    telemetry_rx: Option<Receiver<overview::OverviewSample>>,
    telemetry_stop: Option<Arc<AtomicBool>>,
    telemetry_live: bool,
    telemetry_error: Option<String>,
    junk: Option<overview::JunkScan>,
    drive_health: Option<overview::DriveHealth>,
    junk_rx: Option<Receiver<overview::JunkReport>>,
    junk_loading: bool,
    junk_loaded: bool,
    junk_error: Option<String>,
    junk_rescan: bool,
    diag_results: HashMap<DiagnosticKind, OverviewDiagState>,
    diag_order: Vec<DiagnosticKind>,
}

impl OverviewState {
    fn new() -> Self {
        Self {
            sample: None,
            cpu_history: VecDeque::new(),
            telemetry_rx: None,
            telemetry_stop: None,
            telemetry_live: false,
            telemetry_error: None,
            junk: None,
            drive_health: None,
            junk_rx: None,
            junk_loading: false,
            junk_loaded: false,
            junk_error: None,
            junk_rescan: false,
            diag_results: HashMap::new(),
            diag_order: Vec::new(),
        }
    }
}

struct FerriteApp {
    section: Section,
    nav_collapsed: bool,
    start_sidebar_collapsed: bool,
    remember_last_page: bool,
    last_recorded_section: Section,
    startup_task_page: bool,
    theme_setting: profile::ThemeSetting,
    accent: profile::AccentSetting,
    applied_theme: Option<profile::ThemeSetting>,
    applied_accent: Option<profile::AccentSetting>,
    settings_open: bool,
    settings_notice: Option<Notice>,
    is_admin: bool,
    system: winutil::SystemSummary,
    logo: egui::TextureHandle,
    github_mark: egui::TextureHandle,
    savings: savings::Savings,
    savings_error: Option<String>,
    overview: OverviewState,
    pending_startup_task: Option<DiagnosticKind>,
    global_notice: Option<(Notice, Instant)>,
    profile_path: Option<PathBuf>,
    active_diag: Option<ActiveDiag>,
    cleaner: CleanerState,
    files: FilesState,
    privacy: PrivacyState,
    processes: ProcessState,
    apps: UninstallerState,
    startup: StartupState,
    bsod: BsodState,
    restore: RestoreState,
    eventlog: EventLogState,
    hardware: HardwareState,
    disks: DiskState,
    security: SecurityState,
    ram: RamState,
    nic: NicState,
    tweaks: TweaksState,
    updates: UpdatesState,
    speedtest: SpeedTestState,
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Run the native Ferrite window.
pub fn run() -> eframe::Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let startup_task = diagnostics::parse_cli_task(args.iter());
    let elevation_attempt = winutil::has_elevation_attempt_arg(args.iter());
    let mut startup_notice = None;
    let instance_guard = if elevation_attempt {
        winutil::acquire_single_instance_after_elevation()
    } else {
        winutil::acquire_single_instance()
    };
    let instance_guard = match instance_guard {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => return Ok(()),
        Err(message) => {
            startup_notice = Some(Notice::warning(message));
            None
        }
    };
    if !winutil::is_elevated() {
        if elevation_attempt {
            startup_notice = Some(Notice::warning(
                "Ferrite is running as a standard user. Administrator rights were not granted.",
            ));
        } else {
            let task = startup_task.map(|kind| kind.cli_id());
            // The elevated copy waits for this process to exit, then claims the lock.
            match winutil::request_elevation(task) {
                Ok(()) => return Ok(()),
                Err(message) => {
                    startup_notice = Some(Notice::warning(format!(
                        "Ferrite is running as a standard user. {message}"
                    )));
                }
            }
        }
    }
    let _instance_guard = instance_guard;
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Ferrite · {}", APP_TAGLINE.trim_end_matches('.')))
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_icon(Arc::new(build_icon())),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Ferrite",
        native_options,
        Box::new(move |cc| Ok(Box::new(FerriteApp::new(cc, startup_task, startup_notice)))),
    )
}

impl FerriteApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        startup_task: Option<DiagnosticKind>,
        mut startup_notice: Option<Notice>,
    ) -> Self {
        configure_fonts(&cc.egui_ctx);
        let logo = load_logo(&cc.egui_ctx);
        let github_mark = load_github_mark(&cc.egui_ctx);
        let is_admin = winutil::is_elevated();
        let system = winutil::system_summary();
        let (savings_total, savings_error) =
            match savings::default_path().and_then(|path| savings::load(&path)) {
                Ok(total) => (total, None),
                Err(message) => (savings::Savings::default(), Some(message)),
            };
        let (profile_path, profile, profile_error) = match profile::default_path() {
            Ok(path) => match profile::load(&path) {
                Ok(profile) => (Some(path), profile, None),
                Err(message) => (Some(path), profile::Profile::default(), Some(message)),
            },
            Err(message) => (None, profile::Profile::default(), Some(message)),
        };
        let (speed_history, speed_history_error) =
            match speedtest::default_history_path().and_then(|path| speedtest::load_history(&path)) {
                Ok(history) => (history, None),
                Err(message) => (Vec::new(), Some(message)),
            };
        let (disk_history, disk_history_error) =
            match disk::default_history_path().and_then(|path| disk::load_disk_history(&path)) {
                Ok(history) => (history, None),
                Err(message) => (Vec::new(), Some(message)),
            };
        let storage_warnings: Vec<String> = [profile_error, speed_history_error, disk_history_error]
            .into_iter()
            .flatten()
            .collect();
        if !storage_warnings.is_empty() {
            let text = storage_warnings.join(" ");
            match &mut startup_notice {
                Some(notice) => notice.text = format!("{} {text}", notice.text),
                None => startup_notice = Some(Notice::warning(text)),
            }
        }

        let (key, key_error) = match secrets::load_vt_api_key() {
            Ok(key) => (key, None),
            Err(error) => (None, Some(error)),
        };
        let show_key_settings = key_error.is_some();
        let mut cleaner = CleanerState::new(is_admin);
        if let Some(ids) = &profile.cleaner_categories {
            cleaner.apply_picks(ids, is_admin);
        }
        let mut disks = DiskState::new();
        disks.history = disk_history;
        disks.history_loaded = true;
        let mut speedtest_state = SpeedTestState::new();
        speedtest_state.favorites = profile.speedtest_favorites.clone();
        speedtest_state.history = speed_history;
        let booster_enabled = profile.booster_enabled;
        let theme_setting = profile.theme;
        let accent = profile.accent;
        let remember_last_page = profile.remember_last_page;
        let start_sidebar_collapsed = profile.start_sidebar_collapsed;
        let startup_task_page = startup_task.is_some();
        let restored_section = Section::from_id(&profile.last_page).unwrap_or(Section::Overview);
        let initial_section = if startup_task_page {
            Section::Diagnostics
        } else if remember_last_page {
            restored_section
        } else {
            Section::Overview
        };
        let initial_recorded_section = if startup_task_page {
            restored_section
        } else {
            initial_section
        };

        let mut app = Self {
            section: initial_section,
            nav_collapsed: start_sidebar_collapsed,
            start_sidebar_collapsed,
            remember_last_page,
            last_recorded_section: initial_recorded_section,
            startup_task_page,
            theme_setting,
            accent,
            applied_theme: None,
            applied_accent: None,
            settings_open: false,
            settings_notice: None,
            is_admin,
            system,
            logo,
            github_mark,
            savings: savings_total,
            savings_error,
            overview: OverviewState::new(),
            pending_startup_task: startup_task,
            global_notice: startup_notice.map(|notice| (notice, Instant::now())),
            profile_path,
            active_diag: None,
            cleaner,
            files: FilesState::new(filestools::fixed_drive_roots()),
            privacy: PrivacyState::new(),
            startup: StartupState {
                entries: Vec::new(),
                impact: Vec::new(),
                impact_failed: false,
                rx: None,
                loading: false,
                loaded: false,
                selected_id: None,
                sort_key: startup::StartupSortKey::Name,
                sort_desc: false,
                notice: None,
            },
            bsod: BsodState {
                report: None,
                rx: None,
                loading: false,
                loaded: false,
                selected: None,
                error: None,
                analyzing: None,
                analyze_rx: None,
                analyze_cancel: None,
                analysis: None,
            },
            restore: RestoreState::new(),
            eventlog: EventLogState::new(),
            hardware: HardwareState::new(),
            disks,
            security: SecurityState::new(),
            ram: RamState {
                status: None,
                trimming: false,
                trim_rx: None,
                cancel: None,
                notice: None,
                booster_enabled,
                threshold_percent: profile.booster_threshold_percent,
                interval_secs: profile.booster_interval_secs,
                settings_dirty: false,
                booster_stop: None,
                booster_rx: None,
                boosts: 0,
                last_boost: None,
            },
            nic: NicState {
                interfaces: Vec::new(),
                selected: HashSet::new(),
                loaded: false,
                busy: false,
                rx: None,
                action: None,
                confirm: None,
                log: Vec::new(),
                notice: None,
            },
            tweaks: TweaksState::new(),
            updates: UpdatesState::new(),
            speedtest: speedtest_state,
            processes: ProcessState {
                processes: Vec::new(),
                rx: None,
                loading: false,
                hashing: false,
                search: String::new(),
                selected_key: None,
                sort_key: ProcessSortKey::Name,
                sort_desc: false,
                view: ProcessView::Apps,
                collapsed: HashSet::new(),
                key,
                key_error,
                key_input: String::new(),
                key_notice: None,
                show_key_settings,
                checking_hash: None,
                vt_rx: None,
                vt_results: HashMap::new(),
                vt_queue: HashSet::new(),
                vt_total: 0,
                vt_done: 0,
                vt_stop: None,
                usage: HashMap::new(),
                network_note: None,
                network_note_shown: false,
                hash_cache: Arc::new(Mutex::new(HashMap::new())),
                monitor_stop: None,
                monitor_full: false,
                monitor_failed: false,
                confirm: None,
                notice: None,
            },
            apps: UninstallerState {
                apps: Vec::new(),
                rx: None,
                loading: false,
                search: String::new(),
                show_hidden: false,
                sort_key: AppSortKey::Name,
                sort_desc: false,
                selected_key: None,
                confirm_key: None,
                confirm_action: AppConfirmAction::Uninstall,
                pending_refresh: None,
                notice: None,
            },
        };

        // The application list loads in the background so the first frame is
        // immediate. Processes start sampling when the Processes page opens.
        if app.ram.booster_enabled {
            app.start_ram_booster();
        }
        app.refresh_apps();
        app
    }

    /// Save appearance, startup, Cleaner, booster, and Speedtest preferences.
    fn save_profile(&mut self) {
        let Some(path) = self.profile_path.clone() else {
            return;
        };
        let mut profile = profile::Profile {
            theme: self.theme_setting,
            accent: self.accent,
            remember_last_page: self.remember_last_page,
            last_page: self.last_recorded_section.id().to_string(),
            start_sidebar_collapsed: self.start_sidebar_collapsed,
            cleaner_categories: Some(
                self.cleaner
                    .preferred_categories()
                    .into_iter()
                    .map(|category| category.id().to_string())
                    .collect(),
            ),
            booster_enabled: self.ram.booster_enabled,
            booster_threshold_percent: self.ram.threshold_percent,
            booster_interval_secs: self.ram.interval_secs,
            speedtest_favorites: self.speedtest.favorites.clone(),
        };
        profile.sanitize();
        if let Err(message) = profile::save(&path, &profile) {
            self.set_global_notice(Notice::error(message));
        }
    }

    fn save_speedtest_history(&mut self) {
        let result = speedtest::default_history_path()
            .and_then(|path| speedtest::save_history(&path, &self.speedtest.history));
        if let Err(message) = result {
            self.speedtest.notice = Some(Notice::warning(message));
        }
    }

    fn export_speedtest_history_csv(&mut self) {
        if self.speedtest.history.is_empty() {
            self.speedtest.notice = Some(Notice::warning("No saved speed tests to export yet."));
            return;
        }
        let dir = match winutil::reports_dir() {
            Ok(dir) => dir,
            Err(message) => {
                self.speedtest.notice = Some(Notice::error(message));
                return;
            }
        };
        let path = dir.join(format!(
            "Speedtest-History-{}.csv",
            file_timestamp_now()
        ));
        let csv = speedtest::history_csv(&self.speedtest.history);
        self.speedtest.notice = Some(match processes::write_text_file(&path, &csv) {
            Ok(()) => Notice::info(format!(
                "Speedtest history exported to {} ({} tests).",
                path.display(),
                self.speedtest.history.len()
            )),
            Err(message) => Notice::error(message),
        });
    }

    fn start_quick_scan(&mut self) {
        if self.security.quick_scan_rx.is_some() || !self.is_admin {
            return;
        }
        self.security.quick_scan_running = true;
        self.security.quick_scan_stopping = false;
        self.security.notice = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.security.quick_scan_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.security.quick_scan_rx = Some(rx);
        thread::spawn(move || {
            let outcome = security::run_quick_scan(&cancel);
            let _ = tx.send(outcome);
        });
    }

    fn stop_quick_scan(&mut self) {
        if let Some(cancel) = &self.security.quick_scan_cancel {
            cancel.store(true, Ordering::Relaxed);
            self.security.quick_scan_stopping = true;
        }
    }

    fn record_disk_history(&mut self, disks: &[disk::DiskInfo]) {
        if disks.is_empty() {
            return;
        }
        disk::record_disk_snapshot(&mut self.disks.history, disks, now_unix_secs());
        let result = disk::default_history_path()
            .and_then(|path| disk::save_disk_history(&path, &self.disks.history));
        if let Err(message) = result {
            self.disks.notice = Some(Notice::warning(message));
        }
    }

    fn set_global_notice(&mut self, notice: Notice) {
        self.global_notice = Some((notice, Instant::now()));
    }

    fn record_savings(&mut self, freed_bytes: u64) {
        if freed_bytes == 0 {
            return;
        }
        let path = match savings::default_path() {
            Ok(path) => path,
            Err(message) => {
                self.savings.record(freed_bytes);
                self.savings_error = Some(message);
                return;
            }
        };
        let mut total = savings::load(&path).unwrap_or(self.savings);
        total.record(freed_bytes);
        self.savings = total;
        match savings::save(&path, total) {
            Ok(()) => self.savings_error = None,
            Err(message) => self.savings_error = Some(message),
        }
    }

    fn savings_total_note(&self) -> String {
        if self.savings_error.is_some() {
            "The running total could not be saved. See Overview for details.".to_string()
        } else {
            format!(
                "Total saved with Ferrite: {}.",
                format_bytes(self.savings.bytes_freed)
            )
        }
    }

    fn request_elevation_ui(&mut self, task: Option<&str>, ctx: &egui::Context) {
        self.global_notice = None;
        match winutil::request_elevation(task) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(message) => self.set_global_notice(Notice::error(message)),
        }
    }

    fn needs_repaint(&self) -> bool {
        self.active_diag
            .as_ref()
            .is_some_and(ActiveDiag::is_running)
            || self.cleaner.scanning
            || self.cleaner.cleaning
            || self.processes.loading
            || self.processes.hashing
            || self.processes.vt_rx.is_some()
            || self.apps.loading
            || self.files.busy
            || self.privacy.busy()
            || self.startup.loading
            || self.bsod.loading
            || self.bsod.analyzing.is_some()
            || self.disks.loading
            || self.disks.maintenance.rx.is_some()
            || self.security.loading
            || self.security.quick_scan_rx.is_some()
            || self.ram.trimming
            || self.nic.busy
            || self.speedtest.running
            || self.speedtest.location_scanning
            || self.restore.loading
            || self.restore.action_rx.is_some()
            || self.eventlog.loading
            || self.security.exclusion_loading
            || self.security.exclusion_busy
            || self.security.exclusion_rx.is_some()
            || self.security.exclusion_action_rx.is_some()
            || self.security.exclusion_pick_rx.is_some()
            || self.hardware.rx.is_some()
            || self.tweaks.rx.is_some()
            || self.tweaks.action_rx.is_some()
            || self.updates.upgrades_rx.is_some()
            || self.updates.drivers_rx.is_some()
            || self.updates.update_rx.is_some()
    }

    // --- Worker starts ---

    fn start_overview_telemetry(&mut self) {
        if self.overview.telemetry_rx.is_some() {
            return;
        }
        self.overview.telemetry_error = None;
        self.overview.telemetry_live = false;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.overview.telemetry_rx = Some(rx);
        self.overview.telemetry_stop = Some(stop.clone());
        thread::spawn(move || overview::run_telemetry_loop(tx, stop));
    }

    fn stop_overview_telemetry(&mut self) {
        if let Some(stop) = self.overview.telemetry_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.overview.telemetry_rx = None;
        self.overview.telemetry_live = false;
        self.overview.cpu_history.clear();
        self.overview.sample = None;
    }

    fn start_overview_junk_scan(&mut self) {
        if self.overview.junk_rx.is_some() {
            return;
        }
        self.overview.junk_loading = true;
        self.overview.junk_error = None;
        let is_admin = self.is_admin;
        let (tx, rx) = mpsc::channel();
        self.overview.junk_rx = Some(rx);
        thread::spawn(move || {
            let report = overview::scan_junk_report(is_admin);
            let _ = tx.send(report);
        });
    }

    fn refresh_overview_data(&mut self) {
        self.stop_overview_telemetry();
        self.start_overview_telemetry();
        if self.overview.junk_rx.is_some() {
            self.overview.junk_rescan = true;
        } else {
            self.start_overview_junk_scan();
        }
    }

    fn poll_overview(&mut self) {
        let mut latest_sample = None;
        let mut telemetry_disconnected = false;
        if let Some(rx) = &self.overview.telemetry_rx {
            loop {
                match rx.try_recv() {
                    Ok(sample) => latest_sample = Some(sample),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        telemetry_disconnected = true;
                        break;
                    }
                }
            }
        }
        if let Some(sample) = latest_sample {
            if let Some(usage) = sample.cpu.usage_percent {
                self.overview.cpu_history.push_back(usage.clamp(0.0, 100.0));
                while self.overview.cpu_history.len() > overview::CPU_HISTORY_LIMIT {
                    self.overview.cpu_history.pop_front();
                }
            }
            self.overview.sample = Some(sample);
            self.overview.telemetry_live = true;
        }
        if telemetry_disconnected && self.overview.telemetry_rx.is_some() {
            self.overview.telemetry_rx = None;
            self.overview.telemetry_stop = None;
            self.overview.telemetry_live = false;
            self.overview.telemetry_error = Some(
                "Live telemetry stopped unexpectedly. Use Refresh to start it again.".to_string(),
            );
        }

        let junk_result = match &self.overview.junk_rx {
            Some(rx) => match rx.try_recv() {
                Ok(report) => Some(Ok(report)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "The junk scan worker stopped unexpectedly. Use Refresh to try again."
                        .to_string(),
                )),
            },
            None => None,
        };
        if let Some(result) = junk_result {
            self.overview.junk_rx = None;
            self.overview.junk_loading = false;
            self.overview.junk_loaded = true;
            match result {
                Ok(report) => {
                    self.overview.junk = Some(report.junk);
                    self.overview.drive_health = report.drive_health;
                }
                Err(message) => {
                    self.overview.junk_error = Some(message);
                }
            }
        }
        if self.overview.junk_rescan && self.overview.junk_rx.is_none() {
            self.overview.junk_rescan = false;
            self.start_overview_junk_scan();
        }
    }

    fn start_diag(&mut self, kind: DiagnosticKind, ctx: &egui::Context) {
        if self
            .active_diag
            .as_ref()
            .is_some_and(ActiveDiag::is_running)
        {
            return;
        }
        if kind.requires_admin() && !self.is_admin {
            self.section = Section::Diagnostics;
            self.request_elevation_ui(Some(kind.cli_id()), ctx);
            return;
        }

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        thread::spawn(move || {
            diagnostics::run(kind, &tx, &worker_cancel);
        });

        self.active_diag = Some(ActiveDiag {
            kind,
            rx,
            cancel,
            log: Vec::new(),
            status: "Starting…".to_string(),
            started: Instant::now(),
            finished_at: None,
            outcome: None,
            note: None,
        });
        self.section = Section::Diagnostics;
    }

    fn start_cleaner_scan(&mut self) {
        if self.cleaner.busy() {
            return;
        }
        let categories = self.cleaner.selected_categories(self.is_admin);
        if categories.is_empty() {
            self.cleaner.notice =
                Some(Notice::warning("Select at least one cleanup location first."));
            return;
        }

        self.cleaner.scanning = true;
        self.cleaner.confirm_open = false;
        self.cleaner.notice = None;
        self.cleaner.rx = None;
        for row in &mut self.cleaner.rows {
            if categories.contains(&row.category) {
                row.scan = None;
                row.clean_result = None;
                row.scanning = true;
            }
        }

        let (tx, rx) = mpsc::channel();
        self.cleaner.rx = Some(rx);
        thread::spawn(move || {
            for category in categories {
                let result = cleaner::scan_category(category);
                if tx
                    .send(CleanerEvent::Scanned { category, result })
                    .is_err()
                {
                    return;
                }
            }
            let _ = tx.send(CleanerEvent::ScanDone);
        });
    }

    fn start_cleaner_clean(&mut self) {
        if self.cleaner.busy() || !self.cleaner.all_selected_scanned(self.is_admin) {
            return;
        }
        let categories = self.cleaner.selected_categories(self.is_admin);
        if categories.is_empty() || self.cleaner.selected_bytes(self.is_admin) == 0 {
            self.cleaner.confirm_open = false;
            return;
        }

        self.cleaner.cleaning = true;
        self.cleaner.confirm_open = false;
        self.cleaner.notice = None;
        self.cleaner.rx = None;
        for row in &mut self.cleaner.rows {
            row.clean_result = None;
            if categories.contains(&row.category) {
                row.cleaning = true;
            }
        }

        let (tx, rx) = mpsc::channel();
        self.cleaner.rx = Some(rx);
        thread::spawn(move || {
            for category in categories {
                if tx.send(CleanerEvent::Cleaning { category }).is_err() {
                    return;
                }
                let result = cleaner::clean_category(category);
                if tx
                    .send(CleanerEvent::Cleaned { category, result })
                    .is_err()
                {
                    return;
                }
            }
            let _ = tx.send(CleanerEvent::CleanDone);
        });
    }

    fn start_process_monitor(&mut self) {
        self.start_process_monitor_mode(true);
    }

    fn start_overview_process_monitor(&mut self) {
        self.start_process_monitor_mode(false);
    }

    fn start_process_monitor_mode(&mut self, full: bool) {
        self.stop_process_monitor();
        self.processes.loading = true;
        self.processes.hashing = false;
        self.processes.monitor_full = full;
        self.processes.notice = None;
        let (tx, rx) = mpsc::channel();
        self.processes.rx = Some(rx);
        let stop = Arc::new(AtomicBool::new(false));
        self.processes.monitor_stop = Some(stop.clone());
        let hash_cache = Arc::clone(&self.processes.hash_cache);
        thread::spawn(move || run_process_monitor(tx, stop, hash_cache, full));
    }

    fn rehash_processes(&mut self) {
        if self.processes.loading || self.processes.hashing {
            return;
        }
        if let Ok(mut cache) = self.processes.hash_cache.lock() {
            cache.clear();
        }
        for process in &mut self.processes.processes {
            if process.path.is_some() {
                process.hash = HashState::Pending;
            }
        }
        self.processes.monitor_failed = false;
        self.start_process_monitor();
    }

    fn stop_vt_run(&mut self) {
        if let Some(flag) = &self.processes.vt_stop {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn stop_process_monitor(&mut self) {
        if let Some(stop) = self.processes.monitor_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.processes.rx = None;
        self.processes.loading = false;
        self.processes.hashing = false;
        self.processes.monitor_full = false;
    }

    fn check_vt(&mut self, sha256: &str) {
        self.start_vt_run(vec![sha256.to_ascii_lowercase()]);
    }

    fn check_all_vt(&mut self) {
        if self.processes.vt_rx.is_some() {
            return;
        }
        let mut seen = HashSet::new();
        let mut hashes = Vec::new();
        for process in &self.processes.processes {
            let HashState::Ready(hash) = &process.hash else {
                continue;
            };
            let hash = hash.to_ascii_lowercase();
            if !seen.insert(hash.clone()) {
                continue;
            }
            let already_answered = self
                .processes
                .vt_results
                .get(&hash)
                .is_some_and(|report| report.status.is_conclusive());
            if !already_answered {
                hashes.push(hash);
            }
        }
        if hashes.is_empty() {
            self.processes.notice = Some(Notice::info(
                "Every hashed process already has a VirusTotal result.",
            ));
            return;
        }
        self.start_vt_run(hashes);
    }

    fn start_vt_run(&mut self, hashes: Vec<String>) {
        if self.processes.vt_rx.is_some() {
            return;
        }
        let Some(key) = self.processes.key.clone() else {
            self.processes.show_key_settings = true;
            self.processes.key_error =
                Some("Enter a VirusTotal API key before checking a hash.".to_string());
            return;
        };
        let total = hashes.len();
        if total == 0 {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.processes.vt_rx = Some(rx);
        self.processes.vt_total = total;
        self.processes.vt_done = 0;
        self.processes.vt_queue = hashes.iter().cloned().collect();
        self.processes.checking_hash = None;
        self.processes.notice = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.processes.vt_stop = Some(cancel.clone());
        thread::spawn(move || {
            let mut checked = 0usize;
            let mut clean = 0usize;
            let mut flagged = 0usize;
            let mut other = 0usize;
            let mut stop: Option<(VirusTotalStatus, String)> = None;
            let mut cancelled = false;
            for hash in hashes {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                if tx.send(VtEvent::Started(hash.clone())).is_err() {
                    return;
                }
                let report = virustotal::lookup_hash(&key, &hash);
                checked += 1;
                match report.status {
                    VirusTotalStatus::Clean => clean += 1,
                    VirusTotalStatus::Flagged => flagged += 1,
                    _ => other += 1,
                }
                let status = report.status;
                let message = report.message.clone();
                if tx
                    .send(VtEvent::Result { hash, report })
                    .is_err()
                {
                    return;
                }
                if virustotal::stops_run(status) {
                    stop = Some((status, message));
                    break;
                }
            }
            let _ = tx.send(VtEvent::Done {
                checked,
                clean,
                flagged,
                other,
                stop,
                cancelled,
            });
        });
    }

    fn refresh_apps(&mut self) {
        self.refresh_apps_inner(true);
    }

    fn refresh_apps_inner(&mut self, clear_notice: bool) {
        self.apps.rx = None;
        self.apps.loading = true;
        if clear_notice {
            self.apps.notice = None;
        }

        let (tx, rx) = mpsc::channel();
        self.apps.rx = Some(rx);
        thread::spawn(move || {
            let result = uninstaller::enumerate_installed_apps();
            let _ = tx.send(result);
        });
    }

    // --- Files workers ---

    fn start_large_scan(&mut self) {
        if self.files.busy {
            return;
        }
        let roots = self.files.selected_roots();
        if roots.is_empty() {
            self.files.notice = Some(Notice::warning("Pick a whole drive to scan first."));
            return;
        }
        self.files.stop_watch();
        self.files.large_roots = roots.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.files.cancel = Some(cancel.clone());
        self.files.busy = true;
        self.files.notice = None;
        self.files.usage = None;
        self.files.usage_expanded.clear();
        self.files.usage_selected = None;
        self.files.reset_usage_view();
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let result = filestools::scan_folder_map(&roots, &cancel);
            let _ = tx.send(FilesEvent::MapDone(result));
        });
    }

    fn start_duplicate_scan(&mut self) {
        if self.files.busy {
            return;
        }
        let roots = self.files.selected_roots();
        if roots.is_empty() {
            self.files.notice = Some(Notice::warning("Pick a whole drive to scan first."));
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.files.cancel = Some(cancel.clone());
        self.files.busy = true;
        self.files.notice = None;
        self.files.dups = None;
        self.files.dup_checked.clear();
        self.files.dup_roots = roots.clone();
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let result = filestools::find_duplicates(&roots, &cancel);
            let _ = tx.send(FilesEvent::DuplicatesDone(result));
        });
    }

    fn start_cache_scan(&mut self) {
        if self.files.busy {
            return;
        }
        self.files.busy = true;
        self.files.notice = None;
        self.files.cancel = None;
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let results: Vec<(AppCache, ScanResult)> = AppCache::ALL
                .into_iter()
                .map(|cache| (cache, appcache::scan_cache(cache)))
                .collect();
            let _ = tx.send(FilesEvent::CachesDone(results));
        });
    }

    fn start_duplicate_delete(&mut self) {
        if self.files.busy {
            return;
        }
        let paths: Vec<PathBuf> = {
            let Some(scan) = &self.files.dups else {
                self.files.confirm = None;
                return;
            };
            let known: HashSet<&PathBuf> = scan
                .groups
                .iter()
                .flat_map(|group| group.files.iter().map(|file| &file.path))
                .collect();
            self.files
                .dup_checked
                .iter()
                .filter(|path| known.contains(path))
                .cloned()
                .collect()
        };
        if paths.is_empty() {
            self.files.confirm = None;
            return;
        }
        let roots = self.files.dup_roots.clone();
        self.files.busy = true;
        self.files.confirm = None;
        self.files.notice = None;
        self.files.cancel = None;
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let outcome = filestools::delete_files_in_roots(&paths, &roots);
            let _ = tx.send(FilesEvent::DeleteDone(outcome));
        });
    }

    fn start_folder_delete(&mut self, path: PathBuf) {
        if self.files.busy {
            self.files.confirm = None;
            return;
        }
        let roots: Vec<PathBuf> = self
            .files
            .usage
            .as_ref()
            .map(|usage| usage.roots.iter().map(|root| root.path.clone()).collect())
            .unwrap_or_default();
        if roots.is_empty() {
            self.files.confirm = None;
            self.files.notice = Some(Notice::warning("Scan again before deleting folders."));
            return;
        }
        self.files.stop_watch();
        self.files.busy = true;
        self.files.confirm = None;
        self.files.notice = None;
        self.files.cancel = None;
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let outcome = filestools::delete_folder_in_roots(&path, &roots);
            let _ = tx.send(FilesEvent::FolderDeleted { path, outcome });
        });
    }

    fn start_cache_clean(&mut self) {
        if self.files.busy {
            return;
        }
        let targets: Vec<AppCache> = self
            .files
            .caches
            .iter()
            .filter(|row| {
                row.selected
                    && !(row.cache.requires_admin() && !self.is_admin)
                    && row.scan.as_ref().is_some_and(|scan| scan.bytes > 0)
            })
            .map(|row| row.cache)
            .collect();
        if targets.is_empty() {
            self.files.confirm = None;
            return;
        }
        self.files.busy = true;
        self.files.confirm = None;
        self.files.notice = None;
        self.files.cancel = None;
        self.files.rx = None;
        let (tx, rx) = mpsc::channel();
        self.files.rx = Some(rx);
        thread::spawn(move || {
            let results: Vec<(AppCache, CleanResult)> = targets
                .into_iter()
                .map(|cache| (cache, appcache::clean_cache(cache)))
                .collect();
            let _ = tx.send(FilesEvent::CachesCleaned(results));
        });
    }

    // --- Startup workers ---

    fn refresh_startup(&mut self) {
        if self.startup.loading {
            return;
        }
        self.startup.loading = true;
        self.startup.rx = None;
        self.startup.notice = None;
        let (tx, rx) = mpsc::channel();
        self.startup.rx = Some(rx);
        thread::spawn(move || {
            let entries = startup::list_startup_entries();
            let impact = startup::query_startup_impact();
            let _ = tx.send((entries, impact));
        });
    }

    // --- RAM workers ---

    fn start_ram_trim(&mut self) {
        if self.ram.trimming {
            return;
        }
        self.ram.trimming = true;
        self.ram.notice = None;
        self.ram.trim_rx = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.ram.cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.ram.trim_rx = Some(rx);
        thread::spawn(move || {
            let result = ram::trim_working_sets(&cancel);
            let _ = tx.send(result);
        });
    }

    fn start_ram_booster(&mut self) {
        if self.ram.booster_stop.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.ram.booster_stop = Some(stop.clone());
        let (tx, rx) = mpsc::channel();
        self.ram.booster_rx = Some(rx);
        let threshold = self.ram.threshold_percent;
        let interval = Duration::from_secs(self.ram.interval_secs.max(15));
        thread::spawn(move || {
            let mut elapsed = Duration::ZERO;
            let tick = Duration::from_secs(1);
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(tick);
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                elapsed += tick;
                if elapsed < interval {
                    continue;
                }
                elapsed = Duration::ZERO;
                if let Some(status) = ram::memory_status() {
                    if status.available_percent <= threshold as f32 {
                        let result = ram::trim_working_sets(&stop);
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        if tx.send(BoosterEvent::Trimmed(result)).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }

    fn stop_ram_booster(&mut self) {
        if let Some(stop) = self.ram.booster_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.ram.booster_rx = None;
    }

    // --- Network workers ---

    fn reload_nic_interfaces(&mut self) {
        self.nic.interfaces = nic::list_interfaces();
        self.nic.loaded = true;
        let known: HashSet<String> = self
            .nic
            .interfaces
            .iter()
            .map(|interface| interface.guid.clone())
            .collect();
        self.nic.selected.retain(|guid| known.contains(guid));
    }

    fn start_nic_action(&mut self, action: NicAction) {
        if self.nic.busy {
            return;
        }
        self.nic.confirm = None;
        self.nic.notice = None;
        let guids: Vec<String> = self
            .nic
            .interfaces
            .iter()
            .filter(|interface| self.nic.selected.contains(&interface.guid))
            .map(|interface| interface.guid.clone())
            .collect();
        if matches!(
            action,
            NicAction::ApplyLowLatency | NicAction::RestoreLowLatency
        ) && guids.is_empty()
        {
            self.nic.notice = Some(Notice::warning("Select at least one network adapter first."));
            return;
        }
        self.nic.busy = true;
        self.nic.action = Some(action);
        self.nic.rx = None;
        self.nic.log.clear();
        let (tx, rx) = mpsc::channel();
        self.nic.rx = Some(rx);
        thread::spawn(move || {
            let result = match action {
                NicAction::ApplyLowLatency => apply_nic_tweak(&guids, true),
                NicAction::RestoreLowLatency => apply_nic_tweak(&guids, false),
                NicAction::ResetAutotuning => nic::reset_autotuning(),
                NicAction::FlushDns => {
                    let stream_tx = tx.clone();
                    let mut on_output = |line: String| {
                        let _ = stream_tx.send(NicEvent::Output(line));
                    };
                    nic::flush_dns_streaming(&mut on_output)
                }
                NicAction::ResetWinsock => {
                    let stream_tx = tx.clone();
                    let mut on_output = |line: String| {
                        let _ = stream_tx.send(NicEvent::Output(line));
                    };
                    nic::reset_winsock_streaming(&mut on_output)
                }
            };
            let _ = tx.send(NicEvent::Finished(result));
        });
    }

    // --- Speed test workers ---

    fn start_speedtest(&mut self) {
        if self.speedtest.running || self.speedtest.location_scanning {
            return;
        }
        let target = self.speedtest.selected_location();
        self.speedtest.running = true;
        self.speedtest.stopping = false;
        self.speedtest.phase = Some(speedtest::SpeedPhase::Latency);
        self.speedtest.live_mbps = None;
        self.speedtest.transferred_bytes = 0;
        self.speedtest.notice = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.speedtest.cancel = Some(cancel.clone());
        self.speedtest.rx = None;
        let (tx, rx) = mpsc::channel();
        self.speedtest.rx = Some(rx);
        thread::spawn(move || {
            speedtest::run_with_location(target.as_ref(), &cancel, &tx);
        });
    }

    fn start_location_scan(&mut self, query: Option<String>) {
        if self.speedtest.location_scanning || self.speedtest.running {
            return;
        }
        if query.is_none() {
            self.speedtest.location_query.clear();
        }
        let query = match query {
            Some(query) => {
                let bounded: String = query
                    .trim()
                    .chars()
                    .take(speedtest::MAX_SEARCH_CHARS)
                    .collect();
                let bounded = bounded.trim().to_string();
                if bounded.is_empty() {
                    self.speedtest.notice = Some(Notice::warning("Type a city or country to search."));
                    return;
                }
                Some(bounded)
            }
            None => None,
        };
        self.speedtest.location_scanning = true;
        self.speedtest.location_scan_query = query.clone();
        self.speedtest.notice = None;
        let (tx, rx) = mpsc::channel();
        self.speedtest.location_rx = Some(rx);
        thread::spawn(move || {
            let result = match query.as_deref() {
                Some(query) => speedtest::search_locations(query),
                None => speedtest::discover_locations(),
            };
            let _ = tx.send(result);
        });
    }

    fn start_location_search(&mut self) {
        let query = self.speedtest.location_query.clone();
        self.start_location_scan(Some(query));
    }

    fn stop_speedtest(&mut self) {
        if let Some(cancel) = &self.speedtest.cancel {
            cancel.store(true, Ordering::Relaxed);
            self.speedtest.stopping = true;
        }
    }

    // --- Disk maintenance workers (defrag and TRIM) ---

    fn start_disk_maintenance(&mut self, confirm: DiskMaintenanceConfirm) {
        if self.disks.maintenance.rx.is_some() {
            return;
        }
        self.disks.maintenance.confirm = None;
        if !self.is_admin {
            self.disks.notice = Some(Notice::error(
                "Defragment and Trim need Administrator rights. Use Run as administrator in the sidebar.",
            ));
            return;
        }
        let Some(letter) = disk::normalize_drive_letter(&confirm.letter) else {
            self.disks.notice = Some(Notice::error(
                "The drive letter is not valid. Refresh the drive list and try again.",
            ));
            return;
        };
        let action = confirm.action;
        let disk_number = confirm.disk_number;
        self.disks.notice = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        self.disks.maintenance.rx = Some(rx);
        self.disks.maintenance.cancel = Some(cancel.clone());
        self.disks.maintenance.pid = pid.clone();
        self.disks.maintenance.job = Some(DiskMaintenanceJob {
            letter: letter.clone(),
            action,
            running: true,
            stopping: false,
            log: Vec::new(),
        });
        thread::spawn(move || {
            disk::run_volume_maintenance(&letter, disk_number, action, &tx, &cancel, &pid);
        });
    }

    fn stop_disk_maintenance(&mut self) {
        if let Some(cancel) = &self.disks.maintenance.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(job) = &mut self.disks.maintenance.job {
            if job.running {
                job.stopping = true;
            }
        }
    }

    fn poll_disk_maintenance(&mut self) {
        if self.disks.maintenance.rx.is_none() {
            return;
        }
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.disks.maintenance.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut finished = None;
        for event in events {
            match event {
                disk::DiskMaintenanceEvent::Output { text, overwrite } => {
                    if let Some(job) = &mut self.disks.maintenance.job {
                        job.push_line(text, overwrite);
                    }
                }
                disk::DiskMaintenanceEvent::Finished(outcome) => finished = Some(outcome),
            }
        }
        if let Some(outcome) = finished {
            self.disks.maintenance.rx = None;
            self.disks.maintenance.cancel = None;
            self.disks.maintenance.pid.store(0, Ordering::Relaxed);
            if let Some(job) = &mut self.disks.maintenance.job {
                job.running = false;
                job.stopping = false;
            }
            if !self.disks.loading {
                self.start_disk_scan();
            }
            self.disks.notice = Some(if outcome.cancelled {
                Notice::warning(outcome.summary)
            } else if outcome.success {
                Notice::success(outcome.summary)
            } else {
                Notice::error(outcome.summary)
            });
            return;
        }
        if disconnected {
            self.disks.maintenance.rx = None;
            self.disks.maintenance.cancel = None;
            self.disks.maintenance.pid.store(0, Ordering::Relaxed);
            if let Some(job) = &mut self.disks.maintenance.job {
                job.running = false;
                job.stopping = false;
            }
            self.disks.notice = Some(Notice::error(
                "The drive maintenance worker stopped unexpectedly. Try again.",
            ));
        }
    }

    // --- Privacy cleaner workers ---

    fn start_privacy_scan(&mut self) {
        if self.privacy.busy() {
            return;
        }
        let targets = self.privacy.scan_targets();
        if targets.is_empty() {
            self.privacy.notice = Some(Notice::warning(
                "Select at least one app and one data type to scan.",
            ));
            return;
        }
        self.privacy.scanning = true;
        self.privacy.notice = None;
        self.privacy.confirm_open = false;
        self.privacy.reset_scans();
        let cancel = Arc::new(AtomicBool::new(false));
        self.privacy.cancel = Some(cancel.clone());
        self.privacy.rx = None;
        let (tx, rx) = mpsc::channel();
        self.privacy.rx = Some(rx);
        thread::spawn(move || {
            let mut cancelled = false;
            for (index, app, category) in targets {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let result = privacy::scan(app, category);
                if tx
                    .send(PrivacyEvent::Scanned {
                        index,
                        category,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = tx.send(PrivacyEvent::ScanDone { cancelled });
        });
    }

    fn start_privacy_clean(&mut self) {
        if self.privacy.busy() {
            return;
        }
        let targets = self.privacy.clean_targets();
        if targets.is_empty() {
            self.privacy.confirm_open = false;
            return;
        }
        self.privacy.cleaning = true;
        self.privacy.confirm_open = false;
        self.privacy.notice = None;
        self.privacy.cancel = None;
        self.privacy.rx = None;
        let (tx, rx) = mpsc::channel();
        self.privacy.rx = Some(rx);
        thread::spawn(move || {
            let mut freed = 0u64;
            let mut files = 0u64;
            let mut skipped = 0u64;
            let mut errors = Vec::new();
            for (_index, app, category) in targets {
                let result = privacy::clean(app, category);
                freed = freed.saturating_add(result.bytes_freed);
                files = files.saturating_add(result.files_deleted);
                skipped = skipped.saturating_add(result.skipped);
                for error in &result.errors {
                    if errors.len() < 3 {
                        errors.push(error.clone());
                    }
                }
            }
            let _ = tx.send(PrivacyEvent::CleanDone {
                freed,
                files,
                skipped,
                errors,
            });
        });
    }

    // --- Polling ---

    fn poll_diag(&mut self) {
        let mut overview_update: Option<(DiagnosticKind, OverviewDiagState)> = None;
        {
            let Some(active) = self.active_diag.as_mut() else {
                return;
            };
            if active.outcome.is_some() {
                return;
            }
            loop {
                match active.rx.try_recv() {
                    Ok(DiagEvent::Status(status)) => active.status = status,
                    Ok(DiagEvent::Output(line)) => active.push_log_line(line, false),
                    Ok(DiagEvent::OutputUpdate(line)) => active.push_log_line(line, true),
                    Ok(DiagEvent::Finished(outcome)) => {
                        let kind = outcome.kind;
                        let state = if outcome.cancelled {
                            OverviewDiagState::Cancelled
                        } else if kind == DiagnosticKind::MemoryDiagnostic && outcome.success {
                            OverviewDiagState::Launched
                        } else if outcome.success && outcome.attention {
                            OverviewDiagState::NeedsAttention
                        } else if outcome.success {
                            OverviewDiagState::Passed
                        } else {
                            OverviewDiagState::Failed
                        };
                        overview_update = Some((kind, state));
                        active.finished_at = Some(Instant::now());
                        active.status = outcome.summary.clone();
                        active.outcome = Some(outcome);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        let kind = active.kind;
                        active.finished_at = Some(Instant::now());
                        active.status = "The diagnostic worker stopped unexpectedly.".to_string();
                        active.outcome = Some(DiagOutcome {
                            kind,
                            success: false,
                            cancelled: false,
                            attention: false,
                            exit_code: None,
                            summary: active.status.clone(),
                            report_path: None,
                        });
                        overview_update = Some((kind, OverviewDiagState::Failed));
                        break;
                    }
                }
            }
        }
        if let Some((kind, state)) = overview_update {
            if state != OverviewDiagState::Cancelled
                || !self.overview.diag_results.contains_key(&kind)
            {
                self.overview.diag_results.insert(kind, state);
            }
            if state != OverviewDiagState::Cancelled {
                self.overview.diag_order.retain(|item| *item != kind);
                self.overview.diag_order.push(kind);
            }
        }
    }

    fn poll_cleaner(&mut self) {
        let mut events = Vec::new();
        let mut terminal = false;
        let mut disconnected = false;
        if let Some(rx) = &self.cleaner.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        let is_terminal =
                            matches!(event, CleanerEvent::ScanDone | CleanerEvent::CleanDone);
                        events.push(event);
                        if is_terminal {
                            terminal = true;
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        terminal = true;
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return;
        }

        for event in events {
            match event {
                CleanerEvent::Scanned { category, result } => {
                    if let Some(row) = self
                        .cleaner
                        .rows
                        .iter_mut()
                        .find(|row| row.category == category)
                    {
                        row.scan = Some(result);
                        row.scanning = false;
                    }
                }
                CleanerEvent::ScanDone => {}
                CleanerEvent::Cleaning { category } => {
                    if let Some(row) = self
                        .cleaner
                        .rows
                        .iter_mut()
                        .find(|row| row.category == category)
                    {
                        row.cleaning = true;
                    }
                }
                CleanerEvent::Cleaned { category, result } => {
                    if let Some(row) = self
                        .cleaner
                        .rows
                        .iter_mut()
                        .find(|row| row.category == category)
                    {
                        row.scan = None;
                        row.cleaning = false;
                        row.clean_result = Some(result);
                    }
                }
                CleanerEvent::CleanDone => {
                    let mut freed = 0u64;
                    let mut files = 0u64;
                    let mut skipped = 0u64;
                    for row in &self.cleaner.rows {
                        if let Some(result) = &row.clean_result {
                            freed = freed.saturating_add(result.bytes_freed);
                            files = files.saturating_add(result.files_deleted);
                            skipped = skipped.saturating_add(result.skipped);
                        }
                    }
                    self.record_savings(freed);
                    let total_note = self.savings_total_note();
                    self.cleaner.notice = Some(if skipped > 0 {
                        Notice::warning(format!(
                            "Freed {} ({} files). {} items were skipped because they are locked or inaccessible. {}",
                            format_bytes(freed),
                            files,
                            skipped,
                            total_note
                        ))
                    } else {
                        Notice::success(format!(
                            "Freed {} ({} files deleted). Scan again to see the remaining size. {}",
                            format_bytes(freed),
                            files,
                            total_note
                        ))
                    });
                }
            }
        }

        if terminal {
            self.cleaner.rx = None;
            self.cleaner.scanning = false;
            self.cleaner.cleaning = false;
            for row in &mut self.cleaner.rows {
                row.scanning = false;
                row.cleaning = false;
            }
        }
        if disconnected {
            self.cleaner.notice = Some(Notice::error(
                "The cleanup worker stopped unexpectedly. Press Scan selected to try again.",
            ));
        }
    }

    fn poll_processes(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.processes.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return;
        }

        for event in events {
            match event {
                ProcessEvent::Live {
                    list,
                    usage,
                    network_note,
                } => {
                    self.processes.loading = false;
                    self.processes.usage = usage;
                    if let Some(key) = &self.processes.selected_key {
                        if let Some(pid) = process_key_pid(key) {
                            if !list.iter().any(|process| process.pid == pid) {
                                self.processes.selected_key = None;
                            }
                        } else if !list
                            .iter()
                            .any(|process| process_group_key(process) == *key)
                        {
                            self.processes.selected_key = None;
                        }
                    }
                    self.processes.processes = list;
                    match network_note {
                        Some(note) => {
                            self.processes.network_note = Some(note.clone());
                            if !self.processes.network_note_shown {
                                self.processes.network_note_shown = true;
                                self.processes.notice = Some(Notice::info(note));
                            }
                        }
                        None => self.processes.network_note = None,
                    }
                }
                ProcessEvent::Hashing(active) => {
                    self.processes.hashing = active;
                }
                ProcessEvent::Hash(event) => match event {
                    HashEvent::Hashing { pid, path } => {
                        set_process_hash(
                            &mut self.processes.processes,
                            pid,
                            &path,
                            HashState::Hashing,
                        );
                    }
                    HashEvent::Hashed { pid, path, result } => {
                        let state = match result {
                            Ok(hash) => HashState::Ready(hash),
                            Err(message) => HashState::Unavailable(message),
                        };
                        set_process_hash(&mut self.processes.processes, pid, &path, state);
                    }
                },
                ProcessEvent::Failed(message) => {
                    self.processes.rx = None;
                    self.processes.monitor_stop = None;
                    self.processes.monitor_failed = true;
                    self.processes.loading = false;
                    self.processes.hashing = false;
                    self.processes.notice =
                        Some(Notice::error(format!("Could not list processes: {message}")));
                }
            }
        }

        if disconnected && self.processes.rx.is_some() {
            self.processes.rx = None;
            self.processes.monitor_stop = None;
            self.processes.monitor_failed = true;
            self.processes.loading = false;
            self.processes.hashing = false;
            self.processes.notice = Some(Notice::error(
                "The process worker stopped unexpectedly. Press Refresh to try again.",
            ));
        }
    }

    fn poll_vt(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        match &self.processes.vt_rx {
            Some(rx) => loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            },
            None => return,
        }

        for event in events {
            match event {
                VtEvent::Started(hash) => {
                    self.processes.vt_queue.remove(&hash);
                    self.processes.checking_hash = Some(hash);
                }
                VtEvent::Result { hash, report } => {
                    self.processes.checking_hash = None;
                    self.processes.vt_done += 1;
                    if matches!(
                        report.status,
                        VirusTotalStatus::InvalidApiKey | VirusTotalStatus::MissingApiKey
                    ) {
                        self.processes.key_error = Some(report.message.clone());
                        self.processes.show_key_settings = true;
                    }
                    self.processes.vt_results.insert(hash, report);
                }
                VtEvent::Done {
                    checked,
                    clean,
                    flagged,
                    other,
                    stop,
                    cancelled,
                } => {
                    self.processes.vt_rx = None;
                    self.processes.vt_stop = None;
                    self.processes.checking_hash = None;
                    self.processes.vt_queue.clear();
                    let total = self.processes.vt_total;
                    if cancelled && total > 1 {
                        self.processes.notice = Some(Notice::info(format!(
                            "Stopped after {checked} of {total} hashes. Press Check all to continue where it left off."
                        )));
                    } else if total > 1 {
                        let notice = match stop {
                            Some((status, message)) => {
                                let text =
                                    format!("Stopped after {checked} of {total} hashes. {message}");
                                if matches!(
                                    status,
                                    VirusTotalStatus::InvalidApiKey
                                        | VirusTotalStatus::MissingApiKey
                                        | VirusTotalStatus::Forbidden
                                ) {
                                    Notice::error(text)
                                } else {
                                    Notice::warning(text)
                                }
                            }
                            None if flagged > 0 => Notice::warning(format!(
                                "Checked {checked} hashes: {flagged} flagged, {clean} clean, {other} with no verdict or no report. Select a flagged row for details."
                            )),
                            None => Notice::success(format!(
                                "Checked {checked} hashes: {clean} clean, {other} with no verdict or no report."
                            )),
                        };
                        self.processes.notice = Some(notice);
                    }
                }
            }
        }

        if disconnected && self.processes.vt_rx.is_some() {
            self.processes.vt_rx = None;
            self.processes.vt_stop = None;
            self.processes.checking_hash = None;
            self.processes.vt_queue.clear();
            self.processes.notice = Some(Notice::error(
                "The VirusTotal lookup stopped unexpectedly. Try again.",
            ));
        }
    }

    fn poll_apps(&mut self) {
        let Some(rx) = &self.apps.rx else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.apps.rx = None;
                self.apps.loading = false;
                self.apps.notice = Some(Notice::error(
                    "The application list worker stopped unexpectedly. Press Refresh to try again.",
                ));
                return;
            }
        };

        self.apps.rx = None;
        self.apps.loading = false;
        match result {
            Ok(apps) => {
                if let Some(key) = &self.apps.selected_key {
                    if !apps.iter().any(|app| &app.identity() == key) {
                        self.apps.selected_key = None;
                    }
                }
                if let Some(pending) = &self.apps.pending_refresh {
                    if !apps.iter().any(|app| app.identity() == pending.identity) {
                        let name = pending.name.clone();
                        self.apps.pending_refresh = None;
                        self.apps.notice = Some(Notice::success(format!(
                            "{name} was removed. The list refreshed automatically."
                        )));
                    } else if Instant::now() >= pending.until {
                        self.apps.pending_refresh = None;
                    }
                }
                self.apps.apps = apps;
            }
            Err(message) => {
                self.apps.notice = Some(Notice::error(format!(
                    "Could not read installed applications: {message}"
                )));
            }
        }
    }

    fn poll_files(&mut self) {
        let Some(rx) = &self.files.rx else {
            return;
        };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.files.rx = None;
                self.files.busy = false;
                self.files.cancel = None;
                self.files.notice = Some(Notice::error(
                    "The file scan worker stopped unexpectedly. Try again.",
                ));
                return;
            }
        };
        self.files.rx = None;
        self.files.busy = false;
        self.files.cancel = None;
        match event {
            FilesEvent::MapDone(result) => {
                let filestools::FolderMapScan { usage, mft_error } = result;
                let ntfs_drive = !self.files.large_roots.is_empty()
                    && self
                        .files
                        .large_roots
                        .iter()
                        .all(|root| crate::mft::is_ntfs_drive_root(root));
                let skipped_note = if usage.skipped > 0 {
                    format!(
                        " {} items were skipped (unreadable or over the scan limit), so totals may be incomplete.",
                        usage.skipped
                    )
                } else {
                    String::new()
                };
                self.files.notice = Some(if usage.cancelled {
                    Notice::warning("Scan stopped; results are partial.")
                } else if usage.total_files == 0 {
                    Notice::info(format!(
                        "No files were found on this drive.{skipped_note}"
                    ))
                } else {
                    let file_word = if usage.total_files == 1 {
                        "file"
                    } else {
                        "files"
                    };
                    let mut text = format!(
                        "Scanned {} {} ({} total).",
                        usage.total_files,
                        file_word,
                        format_bytes(usage.total_bytes)
                    );
                    if usage.mft {
                        text.push_str(" The drive was read from the NTFS Master File Table (MFT).");
                    } else if !ntfs_drive {
                        text.push_str(" This drive is not NTFS, so folders were read one by one.");
                    } else if self.is_admin {
                        let reason = mft_error
                            .as_deref()
                            .map(|reason| reason.trim_end_matches('.'))
                            .filter(|reason| !reason.is_empty());
                        match reason {
                            Some(reason) => text.push_str(&format!(
                                " The Master File Table scan was not available ({reason}), so folders were read one by one."
                            )),
                            None => text.push_str(" The Master File Table scan was not available for this drive, so folders were read one by one."),
                        }
                    } else {
                        text.push_str(" Folders were read one by one. For the fastest whole-drive scan on NTFS, run Ferrite as administrator.");
                    }
                    text.push_str(&skipped_note);
                    Notice::info(text)
                });
                self.files.reset_usage_view();
                self.files.usage_expanded = usage
                    .roots
                    .iter()
                    .map(|root| root.path.clone())
                    .collect();
                let has_results = !usage.roots.is_empty();
                self.files.usage_selected = usage.roots.first().map(|root| root.path.clone());
                self.files.usage = Some(usage);
                self.files.scan_options_open = !has_results;
                self.files.start_watch();
            }
            FilesEvent::DuplicatesDone(scan) => {
                let mut checked = HashSet::new();
                for group in &scan.groups {
                    for file in group.files.iter().skip(1) {
                        checked.insert(file.path.clone());
                    }
                }
                self.files.notice = Some(if scan.cancelled {
                    Notice::warning("Duplicate scan stopped; results are partial.")
                } else if scan.groups.is_empty() {
                    Notice::info("No duplicate files were found.")
                } else {
                    Notice::info(format!(
                        "Found {} duplicate groups that waste {}. One copy in each group is kept by default.",
                        scan.groups.len(),
                        format_bytes(scan.wasted_bytes)
                    ))
                });
                self.files.dup_checked = checked;
                self.files.dups = Some(scan);
            }
            FilesEvent::CachesDone(results) => {
                for (cache, scan) in results {
                    if let Some(row) = self.files.caches.iter_mut().find(|row| row.cache == cache)
                    {
                        row.scan = Some(scan);
                    }
                }
            }
            FilesEvent::DeleteDone(outcome) => {
                self.files.dups = None;
                self.files.dup_checked.clear();
                self.record_savings(outcome.freed_bytes);
                let total_note = self.savings_total_note();
                self.files.notice = Some(if outcome.skipped > 0 || !outcome.errors.is_empty() {
                    Notice::warning(format!(
                        "Deleted {} duplicate files and freed {}. {} items were skipped. {} Scan again to refresh the results.{}",
                        outcome.deleted,
                        format_bytes(outcome.freed_bytes),
                        outcome.skipped,
                        total_note,
                        error_suffix(&outcome.errors)
                    ))
                } else {
                    Notice::success(format!(
                        "Deleted {} duplicate files and freed {}. Scan again to refresh the results. {}",
                        outcome.deleted,
                        format_bytes(outcome.freed_bytes),
                        total_note
                    ))
                });
            }
            FilesEvent::FolderDeleted { path, outcome } => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned());
                let folder_removed =
                    outcome.skipped == 0 && outcome.errors.is_empty() && !path.exists();
                let partial = !folder_removed && outcome.skipped > 0 && outcome.deleted > 0;
                let mut updated = false;
                if outcome.deleted > 0 || folder_removed {
                    self.record_savings(outcome.freed_bytes);
                }
                if folder_removed {
                    let parent = self
                        .files
                        .usage
                        .as_ref()
                        .and_then(|usage| usage_parent(&usage.roots, &path))
                        .map(|node| node.path.clone());
                    if let Some(usage) = self.files.usage.as_mut() {
                        filestools::usage_remove_node(usage, &path);
                        if self
                            .files
                            .usage_selected
                            .as_deref()
                            .is_some_and(|selected| selected.starts_with(&path))
                        {
                            self.files.usage_selected = parent
                                .filter(|parent| usage_find(&usage.roots, parent).is_some())
                                .or_else(|| usage.roots.first().map(|root| root.path.clone()));
                        }
                    }
                    self.files
                        .usage_expanded
                        .retain(|expanded| !expanded.starts_with(&path));
                    self.files.reset_usage_view();
                    updated = true;
                }
                if partial {
                    self.files.stop_watch();
                    self.files.usage = None;
                    self.files.usage_selected = None;
                    self.files.usage_expanded.clear();
                    self.files.reset_usage_view();
                    self.files.scan_options_open = true;
                } else {
                    self.files.start_watch();
                }
                let action = if outcome.deleted == 0 {
                    format!("Deleted empty folder {name}")
                } else {
                    format!("Deleted {} files from {name}", outcome.deleted)
                };
                let refresh_note = if updated {
                    " The folder map was updated."
                } else if partial {
                    " Scan again to refresh the results."
                } else {
                    ""
                };
                let freed = format_bytes(outcome.freed_bytes);
                let result_text = if outcome.freed_bytes > 0 {
                    format!("{action} and freed {freed}.")
                } else {
                    format!("{action}.")
                };
                let total_note = self.savings_total_note();
                self.files.notice = Some(if outcome.deleted == 0 && !folder_removed {
                    Notice::warning(format!(
                        "Could not delete {name}. {} items were skipped.{}",
                        outcome.skipped,
                        error_suffix(&outcome.errors)
                    ))
                } else if outcome.skipped > 0 || !outcome.errors.is_empty() {
                    Notice::warning(format!(
                        "{result_text} {} items were skipped. {total_note}{refresh_note}{}",
                        outcome.skipped,
                        error_suffix(&outcome.errors)
                    ))
                } else {
                    Notice::success(format!("{result_text} {total_note}{refresh_note}"))
                });
            }
            FilesEvent::CachesCleaned(results) => {
                let mut freed = 0u64;
                let mut files = 0u64;
                let mut skipped = 0u64;
                let mut errors = Vec::new();
                for (cache, result) in results {
                    freed = freed.saturating_add(result.bytes_freed);
                    files = files.saturating_add(result.files_deleted);
                    skipped = skipped.saturating_add(result.skipped);
                    if let Some(error) = result.errors.first() {
                        if errors.len() < 3 {
                            errors.push(error.clone());
                        }
                    }
                    if let Some(row) = self.files.caches.iter_mut().find(|row| row.cache == cache)
                    {
                        row.scan = None;
                    }
                }
                self.record_savings(freed);
                let total_note = self.savings_total_note();
                self.files.notice = Some(if skipped > 0 || !errors.is_empty() {
                    Notice::warning(format!(
                        "Cleared {} files and freed {}. {} items were skipped. {} Scan again before the next clean.{}",
                        files,
                        format_bytes(freed),
                        skipped,
                        total_note,
                        error_suffix(&errors)
                    ))
                } else {
                    Notice::success(format!(
                        "Cleared {} files and freed {}. Scan again before the next clean. {}",
                        files,
                        format_bytes(freed),
                        total_note
                    ))
                });
            }
        }
    }

    fn poll_watch(&mut self) {
        let (deleted, overflow, failed, disconnected) = {
            let Some(rx) = &self.files.watch_rx else {
                return;
            };
            let mut deleted = Vec::new();
            let mut overflow = false;
            let mut failed = false;
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        deleted.extend(event.deleted);
                        overflow |= event.overflow;
                        failed |= event.failed;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            (deleted, overflow, failed, disconnected)
        };
        let mut marked = 0u64;
        for path in &deleted {
            if let Some(usage) = self.files.usage.as_mut() {
                if filestools::usage_mark_deleted(usage, path) {
                    marked = marked.saturating_add(1);
                }
            }
        }
        if marked > 0 {
            self.files.usage_revision = self.files.usage_revision.wrapping_add(1);
        }
        if self.files.tab == FilesTab::LargeFiles {
            if failed {
                self.files.notice = Some(Notice::warning(
                    "Ferrite could not watch this location for changes. Scan again to refresh.",
                ));
            } else if overflow {
                self.files.notice = Some(Notice::warning(
                    "Changes on disk came too fast to track. Scan again to refresh.",
                ));
            } else if marked > 0 {
                self.files.notice = Some(if marked == 1 {
                    Notice::info(
                        "1 deleted item was found on disk since the scan. Red blocks on the folder map show where.",
                    )
                } else {
                    Notice::info(format!(
                        "{marked} deleted items were found on disk since the scan. Red blocks on the folder map show where."
                    ))
                });
            }
        }
        if failed || disconnected {
            self.files.watch_rx = None;
            if let Some(stop) = self.files.watch_stop.take() {
                stop.store(true, Ordering::Relaxed);
            }
        }
    }

    fn poll_privacy(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        let Some(rx) = &self.privacy.rx else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        let mut terminal = false;
        for event in events {
            match event {
                PrivacyEvent::Scanned {
                    index,
                    category,
                    result,
                } => {
                    if let Some(row) = self.privacy.rows.get_mut(index) {
                        row.scans[category.index()] = Some(result);
                    }
                }
                PrivacyEvent::ScanDone { cancelled } => {
                    terminal = true;
                    self.privacy.scanning = false;
                    self.privacy.cancel = None;
                    let bytes: u64 = self
                        .privacy
                        .rows
                        .iter()
                        .filter(|row| row.selected)
                        .flat_map(|row| row.scans.iter().flatten().map(|scan| scan.bytes))
                        .sum();
                    self.privacy.notice = Some(if cancelled {
                        Notice::warning(
                            "Privacy scan stopped; results are partial. Scan again before clearing.",
                        )
                    } else if bytes == 0 {
                        Notice::info(
                            "Nothing to clear was found for the selected apps and data types.",
                        )
                    } else {
                        Notice::info(format!(
                            "Found {} across the selected apps. Review the selection, then select Clear selected data.",
                            format_bytes(bytes)
                        ))
                    });
                }
                PrivacyEvent::CleanDone {
                    freed,
                    files,
                    skipped,
                    errors,
                } => {
                    terminal = true;
                    self.privacy.cleaning = false;
                    self.privacy.reset_scans();
                    self.record_savings(freed);
                    let total_note = self.savings_total_note();
                    self.privacy.notice = Some(if skipped > 0 || !errors.is_empty() {
                        Notice::warning(format!(
                            "Cleared {} files and freed {}. {} items were skipped (close browsers and apps, then scan again to retry). {} Scan again before the next clean.{}",
                            files,
                            format_bytes(freed),
                            skipped,
                            total_note,
                            error_suffix(&errors)
                        ))
                    } else {
                        Notice::success(format!(
                            "Cleared {} files and freed {}. Scan again before the next clean. {}",
                            files,
                            format_bytes(freed),
                            total_note
                        ))
                    });
                }
            }
        }
        if disconnected {
            if self.privacy.scanning || self.privacy.cleaning {
                self.privacy.notice = Some(Notice::error(
                    "The privacy cleaner worker stopped unexpectedly. Try again.",
                ));
            }
            self.privacy.scanning = false;
            self.privacy.cleaning = false;
            self.privacy.rx = None;
            self.privacy.cancel = None;
        } else if terminal {
            self.privacy.rx = None;
        }
    }

    fn poll_startup(&mut self) {
        let Some(rx) = &self.startup.rx else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.startup.rx = None;
                self.startup.loading = false;
                self.startup.notice = Some(Notice::error(
                    "The startup list worker stopped unexpectedly. Press Refresh to try again.",
                ));
                return;
            }
        };
        self.startup.rx = None;
        self.startup.loading = false;
        match result {
            (Ok(entries), impact) => {
                if let Some(id) = &self.startup.selected_id {
                    if !entries.iter().any(|entry| &entry.id == id) {
                        self.startup.selected_id = None;
                    }
                }
                self.startup.entries = entries;
                match impact {
                    Ok(records) => {
                        self.startup.impact = records;
                        self.startup.impact_failed = false;
                        self.startup.notice = None;
                    }
                    Err(message) => {
                        self.startup.impact = Vec::new();
                        self.startup.impact_failed = true;
                        let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
                        let hint = if self.is_admin {
                            ""
                        } else {
                            " Run Ferrite as administrator to read the startup performance log."
                        };
                        self.startup.notice = Some(Notice::warning(format!(
                            "Startup impact could not be read: {message} Startup entries are still listed.{hint}"
                        )));
                    }
                }
            }
            (Err(message), _) => {
                self.startup.impact = Vec::new();
                self.startup.impact_failed = false;
                self.startup.notice = Some(Notice::error(format!(
                    "Could not read startup entries: {message}"
                )));
            }
        }
    }

    fn start_bsod_load(&mut self) {
        if self.bsod.loading {
            return;
        }
        self.bsod.loading = true;
        self.bsod.error = None;
        self.bsod.rx = None;
        let (tx, rx) = mpsc::channel();
        self.bsod.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(bsod::load_report());
        });
    }

    fn start_bsod_analysis(&mut self, path: PathBuf) {
        if self.bsod.analyzing.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.bsod.analyze_cancel = Some(cancel.clone());
        self.bsod.analyzing = Some(path.clone());
        self.bsod.analysis = None;
        self.bsod.analyze_rx = None;
        let (tx, rx) = mpsc::channel();
        self.bsod.analyze_rx = Some(rx);
        thread::spawn(move || {
            let result = bsod::analyze_dump(&path, &cancel);
            let _ = tx.send(result);
        });
    }

    fn poll_bsod(&mut self) {
        if self.bsod.rx.is_some() {
            let received = self.bsod.rx.as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Ok(report)) => {
                    self.bsod.rx = None;
                    self.bsod.loading = false;
                    if self
                        .bsod
                        .selected
                        .map_or(true, |index| index >= report.events.len())
                    {
                        self.bsod.selected =
                            if report.events.is_empty() { None } else { Some(0) };
                    }
                    self.bsod.report = Some(report);
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.bsod.rx = None;
                    self.bsod.loading = false;
                    self.bsod.error = Some(
                        "The BSOD analyzer worker stopped unexpectedly. Press Refresh to try again."
                            .to_string(),
                    );
                }
            }
        }
        if self.bsod.analyze_rx.is_some() {
            let received = self.bsod.analyze_rx.as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Ok(result)) => {
                    self.bsod.analyze_rx = None;
                    self.bsod.analyze_cancel = None;
                    if let Some(path) = self.bsod.analyzing.take() {
                        self.bsod.analysis = Some((path, result));
                    }
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.bsod.analyze_rx = None;
                    self.bsod.analyze_cancel = None;
                    if let Some(path) = self.bsod.analyzing.take() {
                        self.bsod.analysis = Some((
                            path,
                            Err("The WinDbg analysis worker stopped unexpectedly.".to_string()),
                        ));
                    }
                }
            }
        }
    }

    fn start_restore_load(&mut self) {
        if self.restore.loading {
            return;
        }
        self.restore.loading = true;
        self.restore.error = None;
        self.restore.rx = None;
        let (tx, rx) = mpsc::channel();
        self.restore.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(restore::list_restore_points());
        });
    }

    fn start_restore_action(
        &mut self,
        kind: RestoreActionKind,
        sequence: Option<u32>,
        description: String,
    ) {
        if self.restore.action_running.is_some() {
            return;
        }
        self.restore.confirm = None;
        self.restore.notice = None;
        self.restore.action_running = Some(kind);
        self.restore.action_rx = None;
        let (tx, rx) = mpsc::channel();
        self.restore.action_rx = Some(rx);
        thread::spawn(move || {
            let result = match kind {
                RestoreActionKind::Create => match restore::create_restore_point(&description) {
                    Ok(sequence) => Ok(format!(
                        "Restore point #{sequence} created. It is in the list below."
                    )),
                    Err(message) => Err(message),
                },
                RestoreActionKind::Restore => {
                    match restore::restore_to_point(sequence.unwrap_or(0)) {
                        Ok(()) => Ok("Windows accepted the restore request. Save your work now. Your PC will restart to finish the restore. If nothing happens within a few minutes, restart Ferrite before you try again.".to_string()),
                        Err(message) => Err(message),
                    }
                }
                RestoreActionKind::Enable => match restore::enable_system_protection() {
                    Ok(()) => Ok("System Protection is now on for the system drive.".to_string()),
                    Err(message) => Err(message),
                },
            };
            let _ = tx.send(result);
        });
    }

    fn poll_restore(&mut self) {
        if self.restore.rx.is_some() {
            let received = self.restore.rx.as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Ok(result)) => {
                    self.restore.rx = None;
                    self.restore.loading = false;
                    match result {
                        Ok(points) => {
                            self.restore.points = points;
                            self.restore.error = None;
                        }
                        Err(message) => {
                            self.restore.error = Some(message);
                        }
                    }
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.restore.rx = None;
                    self.restore.loading = false;
                    self.restore.error = Some(
                        "The System Restore worker stopped unexpectedly. Press Refresh to try again."
                            .to_string(),
                    );
                }
            }
        }
        if self.restore.action_rx.is_some() {
            let received = self.restore.action_rx.as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Ok(result)) => {
                    self.restore.action_rx = None;
                    let kind = self.restore.action_running.take();
                    match result {
                        Ok(message) => {
                            self.restore.notice = Some(Notice::success(message));
                            if kind != Some(RestoreActionKind::Restore) {
                                self.start_restore_load();
                            }
                        }
                        Err(message) => {
                            self.restore.notice = Some(Notice::error(message));
                        }
                    }
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.restore.action_rx = None;
                    self.restore.action_running = None;
                    self.restore.notice = Some(Notice::error(
                        "The System Restore worker stopped unexpectedly. Try again, or check System Protection in Windows."
                            .to_string(),
                    ));
                }
            }
        }
    }

    fn start_eventlog_load(&mut self) {
        if self.eventlog.loading {
            return;
        }
        self.eventlog.loading = true;
        self.eventlog.notice = None;
        self.eventlog.rx = None;
        let (tx, rx) = mpsc::channel();
        self.eventlog.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(eventlog::load_report());
        });
    }

    fn poll_eventlog(&mut self) {
        if self.eventlog.rx.is_none() {
            return;
        }
        let received = self.eventlog.rx.as_ref().map(|rx| rx.try_recv());
        match received {
            Some(Ok(report)) => {
                self.eventlog.rx = None;
                self.eventlog.loading = false;
                self.eventlog.report = Some(report);
            }
            Some(Err(TryRecvError::Empty)) => {}
            Some(Err(TryRecvError::Disconnected)) | None => {
                self.eventlog.rx = None;
                self.eventlog.loading = false;
                self.eventlog.notice = Some(Notice::error(
                    "The event log worker stopped unexpectedly. Press Refresh to try again."
                        .to_string(),
                ));
            }
        }
    }

    // --- Hardware checks workers ---

    fn start_hardware_scan(&mut self) {
        if self.hardware.loading {
            return;
        }
        self.hardware.loading = true;
        self.hardware.notice = None;
        self.hardware.rx = None;
        let (tx, rx) = mpsc::channel();
        self.hardware.rx = Some(rx);
        thread::spawn(move || {
            let checks = hardware_checks::scan_hardware_checks();
            let _ = tx.send(checks);
        });
    }

    fn poll_hardware(&mut self) {
        let received = match &self.hardware.rx {
            Some(rx) => match rx.try_recv() {
                Ok(checks) => Some(Ok(checks)),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Some(Err(())),
            },
            None => return,
        };
        self.hardware.rx = None;
        self.hardware.loading = false;
        self.hardware.loaded = true;
        match received {
            Some(Ok(checks)) => {
                self.hardware.checks = checks;
            }
            _ => {
                self.hardware.notice = Some(Notice::error(
                    "The hardware check worker stopped unexpectedly. Press Refresh to try again.",
                ));
            }
        }
    }

    // --- Tweaks workers ---

    fn start_tweaks_load(&mut self) {
        self.tweaks.loading = true;
        self.tweaks.rx = None;
        let (tx, rx) = mpsc::channel();
        self.tweaks.rx = Some(rx);
        thread::spawn(move || {
            let load = TweaksLoad {
                states: tweaks::read_states(),
                protection: tweaks::system_protection_status(),
                laptop: tweaks::is_laptop_or_battery(),
                activity: tweaks::read_activity(20),
                plans: tweaks::list_power_plans(),
            };
            let _ = tx.send(load);
        });
    }

    fn start_tweak_action(&mut self, action: TweakAction) {
        if self.tweaks.busy() {
            return;
        }
        self.tweaks.busy_action = Some(action.busy_label());
        self.tweaks.action_rx = None;
        let (tx, rx) = mpsc::channel();
        self.tweaks.action_rx = Some(rx);
        thread::spawn(move || {
            let outcome: Result<tweaks::TweakOutcome, String> = match &action {
                TweakAction::Apply(id) => tweaks::apply_tweak(id),
                TweakAction::Revert(id) => tweaks::revert_tweak(id),
                TweakAction::CreateRestorePoint => tweaks::create_restore_point().map(|message| {
                    tweaks::TweakOutcome {
                        message,
                        ..Default::default()
                    }
                }),
                TweakAction::RestartExplorer => tweaks::restart_explorer().map(|_| {
                    tweaks::TweakOutcome {
                        message: "Windows Explorer restarted.".to_string(),
                        ..Default::default()
                    }
                }),
                TweakAction::SetPowerPlan { guid, .. } => tweaks::set_power_plan(guid).map(
                    |message| tweaks::TweakOutcome {
                        message,
                        ..Default::default()
                    },
                ),
                TweakAction::UnlockUltimate => tweaks::unlock_ultimate_performance().map(
                    |message| tweaks::TweakOutcome {
                        message,
                        ..Default::default()
                    },
                ),
            };
            let _ = tx.send((action, outcome));
        });
    }

    fn poll_tweaks(&mut self) {
        let action_received = match &self.tweaks.action_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(Ok(result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        if let Some(received) = action_received {
            self.tweaks.action_rx = None;
            self.tweaks.busy_action = None;
            match received {
                Ok((action, result)) => match result {
                    Ok(outcome) => {
                        if outcome.needs_explorer_restart {
                            self.tweaks.explorer_restart_needed = true;
                        }
                        if matches!(action, TweakAction::RestartExplorer) {
                            self.tweaks.explorer_restart_needed = false;
                        }
                        if outcome.needs_reboot {
                            self.tweaks.notice = Some(Notice::warning(format!(
                                "{} Restart Windows to finish.",
                                outcome.message
                            )));
                        } else {
                            self.tweaks.notice = Some(Notice::success(outcome.message));
                        }
                    }
                    Err(message) => {
                        self.tweaks.notice = Some(Notice::error(message));
                    }
                },
                Err(()) => {
                    self.tweaks.notice = Some(Notice::error(
                        "The tweak worker stopped unexpectedly. Refresh and try again.",
                    ));
                }
            }
            self.start_tweaks_load();
        }

        let load_received = match &self.tweaks.rx {
            Some(rx) => match rx.try_recv() {
                Ok(load) => Some(Ok(load)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        if let Some(received) = load_received {
            self.tweaks.rx = None;
            self.tweaks.loading = false;
            self.tweaks.loaded = true;
            match received {
                Ok(load) => {
                    self.tweaks.states = load.states;
                    self.tweaks.protection = Some(load.protection);
                    self.tweaks.laptop = load.laptop;
                    self.tweaks.activity = load.activity;
                    match load.plans {
                        Ok(plans) => {
                            self.tweaks.plans = plans;
                            self.tweaks.plans_error = None;
                        }
                        Err(message) => {
                            self.tweaks.plans.clear();
                            self.tweaks.plans_error = Some(message);
                        }
                    }
                }
                Err(()) => {
                    self.tweaks.notice = Some(Notice::error(
                        "The tweak state reader stopped unexpectedly. Press Refresh to try again.",
                    ));
                }
            }
        }
    }

    // --- Updates workers ---

    fn start_upgrades_list(&mut self) {
        if self.updates.upgrades_loading || self.updates.update_running {
            return;
        }
        self.updates.upgrades_loading = true;
        self.updates.upgrades_rx = None;
        let (tx, rx) = mpsc::channel();
        self.updates.upgrades_rx = Some(rx);
        thread::spawn(move || {
            let winget_found = updates::find_winget().is_some();
            let result = if winget_found {
                updates::list_upgrades()
            } else {
                Err("winget was not found on this PC. Install or update App Installer from Microsoft Store, then press Refresh.".to_string())
            };
            let _ = tx.send(UpgradesEvent::Listed {
                winget_found,
                result,
            });
        });
    }

    fn start_gpu_scan(&mut self) {
        if self.updates.drivers_loading {
            return;
        }
        self.updates.drivers_loading = true;
        self.updates.drivers_rx = None;
        let (tx, rx) = mpsc::channel();
        self.updates.drivers_rx = Some(rx);
        thread::spawn(move || {
            let result = updates::scan_gpu_drivers();
            let _ = tx.send(result);
        });
    }

    fn start_app_updates(&mut self, ids: Vec<String>) {
        if ids.is_empty() || self.updates.update_running {
            return;
        }
        self.updates.update_running = true;
        self.updates.confirm_ids = None;
        self.updates.update_notice = None;
        self.updates.output.clear();
        self.updates.update_rx = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.updates.update_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.updates.update_rx = Some(rx);
        thread::spawn(move || {
            let outcome = {
                let mut on_output = |line: String| {
                    let _ = tx.send(UpdateRunEvent::Output(line));
                };
                updates::upgrade_apps(&ids, &cancel, &mut on_output)
            };
            let _ = tx.send(UpdateRunEvent::Finished(outcome));
        });
    }

    fn poll_updates(&mut self) {
        let upgrades_received = match &self.updates.upgrades_rx {
            Some(rx) => match rx.try_recv() {
                Ok(UpgradesEvent::Listed {
                    winget_found,
                    result,
                }) => Some(Ok((winget_found, result))),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        if let Some(received) = upgrades_received {
            self.updates.upgrades_rx = None;
            self.updates.upgrades_loading = false;
            self.updates.upgrades_loaded = true;
            match received {
                Ok((winget_found, result)) => {
                    self.updates.winget_found = Some(winget_found);
                    match result {
                        Ok(entries) => {
                            let known: HashSet<String> =
                                entries.iter().map(|entry| entry.id.clone()).collect();
                            self.updates.selected.retain(|id| known.contains(id));
                            self.updates.upgrades = entries;
                            self.updates.upgrades_error = None;
                        }
                        Err(message) => {
                            self.updates.upgrades.clear();
                            self.updates.selected.clear();
                            self.updates.upgrades_error = Some(message);
                        }
                    }
                }
                Err(()) => {
                    self.updates.upgrades_error = Some(
                        "The winget list worker stopped unexpectedly. Press Refresh to try again."
                            .to_string(),
                    );
                }
            }
        }

        let drivers_received = match &self.updates.drivers_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "The GPU driver check worker stopped unexpectedly. Press Refresh to try again."
                        .to_string(),
                )),
            },
            None => None,
        };
        if let Some(result) = drivers_received {
            self.updates.drivers_rx = None;
            self.updates.drivers_loading = false;
            self.updates.drivers_loaded = true;
            match result {
                Ok(drivers) => {
                    self.updates.drivers = drivers;
                    self.updates.drivers_error = None;
                }
                Err(message) => {
                    self.updates.drivers.clear();
                    self.updates.drivers_error = Some(message);
                }
            }
        }

        let mut run_events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.updates.update_rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => run_events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return;
        }
        let mut finished: Option<updates::UpdateOutcome> = None;
        for event in run_events {
            match event {
                UpdateRunEvent::Output(line) => {
                    if self.updates.output.len() >= 3000 {
                        self.updates.output.remove(0);
                    }
                    self.updates.output.push(line);
                }
                UpdateRunEvent::Finished(outcome) => {
                    finished = Some(outcome);
                }
            }
        }
        if finished.is_none() && !disconnected {
            return;
        }
        self.updates.update_rx = None;
        self.updates.update_running = false;
        self.updates.update_cancel = None;
        match finished {
            Some(outcome) => {
                self.updates.output.push(format!(
                    "--- winget finished: {} updated, {} failed{} ---",
                    outcome.updated.len(),
                    outcome.failed.len(),
                    if outcome.cancelled { ", stopped" } else { "" }
                ));
                self.updates.update_notice = Some(if outcome.cancelled {
                    Notice::warning(format!(
                        "Stopped the update run. Updated {} app(s); {} did not finish.",
                        outcome.updated.len(),
                        outcome.failed.len()
                    ))
                } else if outcome.success {
                    Notice::success(format!(
                        "Updated {} app(s) with winget.",
                        outcome.updated.len()
                    ))
                } else {
                    let message = outcome.error.clone().unwrap_or_else(|| {
                        format!(
                            "winget finished with errors. Updated {} app(s); {} failed.",
                            outcome.updated.len(),
                            outcome.failed.len()
                        )
                    });
                    if outcome.updated.is_empty() {
                        Notice::error(message)
                    } else {
                        Notice::warning(message)
                    }
                });
                self.start_upgrades_list();
            }
            None => {
                self.updates.update_notice = Some(Notice::error(
                    "The winget update worker stopped unexpectedly. Check the output and try again.",
                ));
            }
        }
    }

    // --- Defender exclusion workers ---

    fn start_exclusions_load(&mut self) {
        if self.security.exclusion_loading || self.security.exclusion_busy {
            return;
        }
        self.security.exclusion_loading = true;
        self.security.exclusion_rx = None;
        let (tx, rx) = mpsc::channel();
        self.security.exclusion_rx = Some(rx);
        thread::spawn(move || {
            let result = security::list_defender_exclusions();
            let _ = tx.send(result);
        });
    }

    fn start_exclusion_pick(&mut self) {
        if self.security.exclusion_pick_rx.is_some() || self.security.exclusion_busy {
            return;
        }
        let initial = {
            let text = self.security.exclusion_input.trim();
            if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            }
        };
        let (tx, rx) = mpsc::channel();
        self.security.exclusion_pick_rx = Some(rx);
        thread::spawn(move || {
            let result = security::pick_folder_dialog(initial.as_deref());
            let _ = tx.send(result);
        });
    }

    fn start_exclusion_action(&mut self, confirm: ExclusionConfirm) {
        if self.security.exclusion_busy {
            return;
        }
        self.security.exclusion_busy = true;
        self.security.exclusion_notice = None;
        self.security.exclusion_action_rx = None;
        let (tx, rx) = mpsc::channel();
        self.security.exclusion_action_rx = Some(rx);
        thread::spawn(move || {
            let result = match confirm {
                ExclusionConfirm::Add(path) => security::add_defender_exclusion(&path),
                ExclusionConfirm::Remove(path) => security::remove_defender_exclusion(&path),
            };
            let _ = tx.send(result);
        });
    }

    fn poll_security_exclusions(&mut self) {
        let pick_received = match &self.security.exclusion_pick_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "The folder picker worker stopped unexpectedly.".to_string(),
                )),
            },
            None => None,
        };
        if let Some(result) = pick_received {
            self.security.exclusion_pick_rx = None;
            match result {
                Ok(Some(path)) => {
                    self.security.exclusion_input = path.to_string_lossy().into_owned();
                    self.security.exclusion_notice = None;
                }
                Ok(None) => {}
                Err(message) => {
                    self.security.exclusion_notice = Some(Notice::error(message));
                }
            }
        }

        let action_received = match &self.security.exclusion_action_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "The Defender exclusion worker stopped unexpectedly.".to_string(),
                )),
            },
            None => None,
        };
        if let Some(result) = action_received {
            self.security.exclusion_action_rx = None;
            self.security.exclusion_busy = false;
            self.security.exclusion_notice = Some(match result {
                Ok(message) => Notice::success(message),
                Err(message) => Notice::error(message),
            });
            if self.is_admin {
                self.start_exclusions_load();
            }
        }

        let load_received = match &self.security.exclusion_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "The Defender exclusion list worker stopped unexpectedly.".to_string(),
                )),
            },
            None => None,
        };
        if let Some(result) = load_received {
            self.security.exclusion_rx = None;
            self.security.exclusion_loading = false;
            self.security.exclusion_loaded = true;
            match result {
                Ok(paths) => {
                    self.security.exclusions = paths;
                }
                Err(message) => {
                    self.security.exclusion_notice = Some(Notice::error(message));
                }
            }
        }
    }

    fn start_disk_scan(&mut self) {
        if self.disks.loading {
            return;
        }
        self.disks.loading = true;
        self.disks.notice = None;
        self.disks.rx = None;
        let (tx, rx) = mpsc::channel();
        self.disks.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(disk::scan_disks());
        });
    }

    fn poll_disks(&mut self) {
        let Some(rx) = &self.disks.rx else {
            return;
        };
        let received = rx.try_recv();
        match received {
            Ok(disks) => {
                self.disks.rx = None;
                self.disks.loading = false;
                let keep = self
                    .disks
                    .selected
                    .filter(|number| disks.iter().any(|disk| disk.number == *number));
                self.disks.selected = keep.or_else(|| disks.first().map(|disk| disk.number));
                self.disks.disks = disks;
                let scanned = self.disks.disks.clone();
                self.record_disk_history(&scanned);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.disks.rx = None;
                self.disks.loading = false;
                self.disks.notice = Some(Notice::error(
                    "The disk scan worker stopped unexpectedly. Press Refresh to try again.",
                ));
            }
        }
    }

    fn start_security_scan(&mut self) {
        if self.security.loading {
            return;
        }
        self.security.loading = true;
        self.security.notice = None;
        self.security.rx = None;
        let (tx, rx) = mpsc::channel();
        self.security.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(security::scan());
        });
    }

    fn poll_security(&mut self) {
        if let Some(rx) = &self.security.quick_scan_rx {
            match rx.try_recv() {
                Ok(outcome) => {
                    self.security.quick_scan_rx = None;
                    self.security.quick_scan_cancel = None;
                    self.security.quick_scan_running = false;
                    self.security.quick_scan_stopping = false;
                    match outcome {
                        security::QuickScanOutcome::Completed => {
                            self.security.notice = Some(Notice::success(
                                "Microsoft Defender finished the quick scan. The checks below were refreshed.",
                            ));
                            self.start_security_scan();
                        }
                        security::QuickScanOutcome::Cancelled => {
                            self.security.notice = Some(Notice::info(
                                "Stopped waiting for the quick scan. Microsoft Defender may still finish it in the background.",
                            ));
                        }
                        security::QuickScanOutcome::TimedOut => {
                            self.security.notice = Some(Notice::warning(
                                "The quick scan did not finish within 30 minutes. It may still be running in the background; check Windows Security.",
                            ));
                        }
                        security::QuickScanOutcome::Failed(message) => {
                            self.security.notice = Some(Notice::error(message));
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.security.quick_scan_rx = None;
                    self.security.quick_scan_cancel = None;
                    self.security.quick_scan_running = false;
                    self.security.quick_scan_stopping = false;
                    self.security.notice = Some(Notice::error(
                        "The quick scan worker stopped unexpectedly. Try again or use Windows Security.",
                    ));
                }
            }
        }
        let Some(rx) = &self.security.rx else {
            return;
        };
        let received = rx.try_recv();
        match received {
            Ok(checks) => {
                self.security.rx = None;
                self.security.loading = false;
                self.security.checks = checks;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.security.rx = None;
                self.security.loading = false;
                self.security.notice = Some(Notice::error(
                    "The security check worker stopped unexpectedly. Press Refresh to try again.",
                ));
            }
        }
    }

    fn poll_ram(&mut self) {
        if self.ram.trim_rx.is_some() {
            let received = self.ram.trim_rx.as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Ok(result)) => {
                    self.ram.trim_rx = None;
                    self.ram.cancel = None;
                    self.ram.trimming = false;
                    self.ram.status = ram::memory_status();
                    self.ram.notice = Some(ram_trim_notice(&result));
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    self.ram.trim_rx = None;
                    self.ram.cancel = None;
                    self.ram.trimming = false;
                    self.ram.notice = Some(Notice::error(
                        "The RAM worker stopped unexpectedly. Try again.",
                    ));
                }
            }
        }
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.ram.booster_rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for BoosterEvent::Trimmed(result) in events {
            self.ram.boosts = self.ram.boosts.saturating_add(1);
            self.ram.last_boost = Some(Instant::now());
            self.ram.status = ram::memory_status();
            self.ram.notice = Some(Notice::info(format!(
                "Background booster trimmed {} processes and freed {} of RAM.",
                result.processes_trimmed,
                format_bytes(result.freed_bytes)
            )));
        }
        if disconnected && self.ram.booster_stop.is_none() {
            self.ram.booster_rx = None;
        }
    }

    fn poll_nic(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.nic.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return;
        }
        let mut finished: Option<Result<String, String>> = None;
        for event in events {
            match event {
                NicEvent::Output(line) => {
                    if self.nic.log.len() >= 3000 {
                        self.nic.log.remove(0);
                    }
                    self.nic.log.push(line);
                }
                NicEvent::Finished(result) => {
                    finished = Some(result);
                }
            }
        }
        if finished.is_none() && !disconnected {
            return;
        }
        self.nic.rx = None;
        self.nic.busy = false;
        let action = self.nic.action.take();
        self.nic.notice = Some(match finished {
            Some(Ok(message)) => Notice::success(message),
            Some(Err(message)) => Notice::error(message),
            None => Notice::error(
                "The network action worker stopped unexpectedly. Try again.".to_string(),
            ),
        });
        if matches!(
            action,
            Some(NicAction::ApplyLowLatency) | Some(NicAction::RestoreLowLatency)
        ) {
            self.reload_nic_interfaces();
        }
    }

    fn poll_location_scan(&mut self) {
        let result = match &self.speedtest.location_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            },
            None => return,
        };
        self.speedtest.location_rx = None;
        self.speedtest.location_scanning = false;
        let query = self.speedtest.location_scan_query.take();
        match result {
            Some(Ok(locations)) => {
                let count = locations.len();
                self.speedtest.locations = locations;
                if let Some(selected) = &self.speedtest.selected_id {
                    if !self
                        .speedtest
                        .locations
                        .iter()
                        .any(|location| &location.id == selected)
                        && !self
                            .speedtest
                            .favorites
                            .iter()
                            .any(|location| &location.id == selected)
                    {
                        self.speedtest.selected_id = None;
                    }
                }
                let noun = if count == 1 { "server" } else { "servers" };
                let notice = match query {
                    Some(query) => format!(
                        "Found {count} Speedtest.net {noun} for \"{query}\". Open the Location list to choose one."
                    ),
                    None => format!(
                        "Found {count} Speedtest.net {noun}. Keep Auto (nearest) or choose one."
                    ),
                };
                self.speedtest.notice = Some(Notice::info(notice));
            }
            Some(Err(message)) => {
                self.speedtest.notice = Some(Notice::warning(message));
            }
            None => {
                self.speedtest.notice = Some(Notice::error(
                    "The location scan stopped unexpectedly. Try again.",
                ));
            }
        }
    }

    fn poll_speedtest(&mut self) {
        self.poll_location_scan();
        let mut progress_events = Vec::new();
        let mut finished = None;
        let mut disconnected = false;
        if let Some(rx) = &self.speedtest.rx {
            loop {
                match rx.try_recv() {
                    Ok(speedtest::SpeedTestEvent::Progress(progress)) => {
                        progress_events.push(progress);
                    }
                    Ok(speedtest::SpeedTestEvent::Finished(outcome)) => {
                        finished = Some(outcome);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return;
        }
        for progress in progress_events {
            self.speedtest.phase = Some(progress.phase);
            self.speedtest.live_mbps = progress.current_mbps;
            self.speedtest.transferred_bytes = progress.transferred_bytes;
        }
        if finished.is_none() && !disconnected {
            return;
        }
        let outcome = match finished {
            Some(outcome) => outcome,
            None => speedtest::SpeedOutcome::Failed(
                "The speed test worker stopped unexpectedly. Try again.".to_string(),
            ),
        };
        self.speedtest.rx = None;
        self.speedtest.cancel = None;
        self.speedtest.running = false;
        self.speedtest.stopping = false;
        self.speedtest.phase = None;
        self.speedtest.live_mbps = None;
        self.speedtest.transferred_bytes = 0;
        match outcome {
            speedtest::SpeedOutcome::Completed(result) => {
                let entry = speedtest::SpeedTestHistoryEntry::from_result(
                    now_unix_secs(),
                    &result,
                );
                self.speedtest.history.insert(0, entry);
                self.speedtest.history.truncate(speedtest::MAX_HISTORY_ENTRIES);
                self.speedtest.result = Some(result);
                self.speedtest.notice = None;
                self.save_speedtest_history();
            }
            speedtest::SpeedOutcome::Cancelled => {
                self.speedtest.notice = Some(Notice::info("Speed test stopped."));
            }
            speedtest::SpeedOutcome::Failed(message) => {
                self.speedtest.notice = Some(Notice::error(message));
            }
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut select: Option<Section> = None;
        let mut elevate = false;
        let mut toggle_nav = false;
        let mut open_settings = false;
        let collapsed = self.nav_collapsed;

        egui::SidePanel::left("ferrite_sidebar")
            .resizable(false)
            .exact_width(if collapsed { 64.0 } else { 220.0 })
            .frame(
                egui::Frame::none()
                    .fill(p.sidebar)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::symmetric(
                        if collapsed { 8.0 } else { 12.0 },
                        16.0,
                    )),
            )
            .show(ctx, |ui| {
                if collapsed {
                    ui.vertical_centered(|ui| {
                        brand_mark(ui, &self.logo, 34.0);
                        ui.add_space(10.0);
                        if nav_toggle_button(ui, p, IC_EXPAND, "Expand sidebar").clicked() {
                            toggle_nav = true;
                        }
                    });
                    ui.add_space(16.0);
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        brand_mark(ui, &self.logo, 34.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(112.0, 36.0),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                ui.add(Label::new(
                                    RichText::new("Ferrite")
                                        .font(semibold(20.0))
                                        .color(p.text),
                                ));
                                ui.add(Label::new(
                                    RichText::new("Swiss Army knife")
                                        .size(11.0)
                                        .color(p.muted),
                                ));
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if nav_toggle_button(ui, p, IC_COLLAPSE, "Collapse sidebar").clicked()
                            {
                                toggle_nav = true;
                            }
                        });
                    });
                    ui.add_space(14.0);
                }

                let nav_spacing = ui.spacing().item_spacing.y;
                let footer_reserve = if collapsed {
                    90.0
                } else if self.is_admin {
                    136.0
                } else {
                    176.0
                };
                let nav_max_height = (ui.available_height() - footer_reserve).max(120.0);
                let nav_short = nav_max_height < 570.0;
                let saved_scroll_style = ui.spacing().scroll;
                if nav_short {
                    ui.spacing_mut().scroll.dormant_handle_opacity = 0.45;
                    ui.spacing_mut().scroll.foreground_color = true;
                }
                ScrollArea::vertical()
                    .id_salt("sidebar_nav_scroll")
                    .max_height(nav_max_height)
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(if nav_short {
                        egui::scroll_area::ScrollBarVisibility::AlwaysVisible
                    } else {
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                    })
                    .show(ui, |ui| {
                        let mut first_group = true;
                        ui.spacing_mut().item_spacing.y = 1.0;
                        for group in SectionGroup::ALL {
                            if collapsed {
                                if !first_group {
                                    ui.add_space(4.0);
                                    let (divider, _) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), 1.0),
                                        Sense::hover(),
                                    );
                                    let line = Rect::from_min_max(
                                        Pos2::new(divider.left() + 10.0, divider.top()),
                                        Pos2::new(divider.right() - 10.0, divider.bottom()),
                                    );
                                    ui.painter().rect_filled(line, 0.0, p.border);
                                    ui.add_space(4.0);
                                }
                            } else {
                                if !first_group {
                                    ui.add_space(9.0);
                                }
                                ui.add(
                                    Label::new(
                                        RichText::new(group.label())
                                            .font(semibold(10.0))
                                            .color(p.faint),
                                    )
                                    .selectable(false),
                                );
                                ui.add_space(3.0);
                            }
                            for section in group.sections() {
                                if nav_item(
                                    ui,
                                    p,
                                    self.section == *section,
                                    section.icon(),
                                    section.nav_label(),
                                    collapsed,
                                )
                                .clicked()
                                {
                                    select = Some(*section);
                                }
                            }
                            first_group = false;
                        }
                    });
                ui.spacing_mut().scroll = saved_scroll_style;
                ui.spacing_mut().item_spacing.y = nav_spacing;

                if collapsed {
                    ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                        if self.is_admin {
                            warning_icon_tile(ui, p, IC_SHIELD, 30.0)
                                .on_hover_text("Administrator · Elevated session");
                        } else if warning_shield_button(
                            ui,
                            p,
                            "Standard user · Click to run as administrator",
                        )
                        .clicked()
                        {
                            elevate = true;
                        }
                        ui.add_space(4.0);
                        if nav_item(ui, p, false, IC_SETTINGS, "Settings", true).clicked() {
                            open_settings = true;
                        }
                    });
                } else {
                    ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                        ui.add(Label::new(
                            RichText::new(format!("Ferrite {APP_VERSION} · GPL-3.0"))
                                .size(10.5)
                                .color(p.faint),
                        ));
                        ui.add_space(8.0);
                        ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                            ui.set_min_width(ui.available_width());
                            if nav_item(ui, p, false, IC_SETTINGS, "Settings", false).clicked() {
                                open_settings = true;
                            }
                            ui.add_space(8.0);
                            egui::Frame::none()
                                .fill(p.card)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .rounding(Rounding::same(12.0))
                                .inner_margin(Margin::same(10.0))
                                .show(ui, |ui| {
                                    ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            warning_icon_tile(ui, p, IC_SHIELD, 28.0);
                                            ui.vertical(|ui| {
                                                ui.add(Label::new(
                                                    RichText::new(if self.is_admin {
                                                        "Administrator"
                                                    } else {
                                                        "Standard user"
                                                    })
                                                    .font(semibold(12.5))
                                                    .color(p.text),
                                                ));
                                                ui.add(Label::new(
                                                    RichText::new(if self.is_admin {
                                                        "Elevated session"
                                                    } else {
                                                        "Limited access"
                                                    })
                                                    .size(11.0)
                                                    .color(p.muted),
                                                ));
                                            });
                                        });
                                        if !self.is_admin {
                                            ui.add_space(6.0);
                                            if action_button(
                                                ui,
                                                p,
                                                "Run as administrator",
                                                ButtonKind::Secondary,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                elevate = true;
                                            }
                                        }
                                    });
                                });
                        });
                    });
                }
            });

        if toggle_nav {
            self.nav_collapsed = !self.nav_collapsed;
        }
        if let Some(section) = select {
            if self.section != section {
                if section != Section::Processes && section != Section::Overview {
                    self.stop_process_monitor();
                }
                if section == Section::Processes || section == Section::Overview {
                    self.processes.monitor_failed = false;
                }
                self.section = section;
                self.global_notice = None;
            }
        }
        if open_settings {
            self.settings_open = true;
            self.settings_notice = None;
        }
        if elevate {
            self.request_elevation_ui(None, ctx);
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.settings_open {
            return;
        }
        let dark = theme_is_dark(ctx, self.theme_setting);
        let mut window_open = true;
        let mut close_clicked = false;
        let mut notice = self.settings_notice.take();
        let mut theme_setting = self.theme_setting;
        let mut accent = self.accent;
        let mut remember_last_page = self.remember_last_page;
        let mut start_sidebar_collapsed = self.start_sidebar_collapsed;
        let mut open_url: Option<&'static str> = None;
        let mut open_data = false;
        let mut open_reports = false;
        let github_texture = self.github_mark.clone();

        egui::Window::new("Settings")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut window_open)
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.set_max_width(600.0);
                if let Some(notice) = &notice {
                    banner(ui, p, notice.tone, &notice.text);
                    ui.add_space(8.0);
                }
                ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .max_height(430.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        detail_caption(ui, p, "APPEARANCE");
                        ui.add_space(2.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(Label::new(
                                RichText::new("Theme")
                                    .font(semibold(12.5))
                                    .color(p.text),
                            ));
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "Follow Windows, or choose Light or Dark for Ferrite.",
                                    )
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                for setting in profile::ThemeSetting::ALL {
                                    let tooltip = match setting {
                                        profile::ThemeSetting::System => {
                                            "Follow the Windows app theme."
                                        }
                                        profile::ThemeSetting::Light => {
                                            "Always use the light colors."
                                        }
                                        profile::ThemeSetting::Dark => {
                                            "Always use the dark colors."
                                        }
                                    };
                                    if settings_choice_button(
                                        ui,
                                        p,
                                        setting.label(),
                                        theme_setting == setting,
                                        tooltip,
                                    )
                                    .clicked()
                                    {
                                        theme_setting = setting;
                                    }
                                }
                            });
                            ui.add_space(12.0);
                            ui.add(Label::new(
                                RichText::new("Accent color")
                                    .font(semibold(12.5))
                                    .color(p.text),
                            ));
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "Changes buttons, highlights, and focus rings in both themes.",
                                    )
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                                for option in profile::AccentSetting::ALL {
                                    if accent_swatch_button(
                                        ui,
                                        p,
                                        dark,
                                        option,
                                        accent == option,
                                    )
                                    .clicked()
                                    {
                                        accent = option;
                                    }
                                }
                            });
                            ui.add_space(12.0);
                            if action_button(
                                ui,
                                p,
                                "Reset appearance",
                                ButtonKind::Secondary,
                                true,
                            )
                            .on_hover_text("Return to the System theme and the Copper accent.")
                            .clicked()
                            {
                                theme_setting = profile::ThemeSetting::System;
                                accent = profile::AccentSetting::Copper;
                            }
                        });

                        ui.add_space(12.0);
                        detail_caption(ui, p, "STARTUP");
                        ui.add_space(2.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            copper_checkbox(
                                ui,
                                p,
                                &mut remember_last_page,
                                true,
                                "Start on the last page I used",
                            )
                            .on_hover_text(
                                "Ferrite reopens the page you were viewing when you closed it. A startup task still opens Diagnostics.",
                            );
                            ui.add_space(2.0);
                            copper_checkbox(
                                ui,
                                p,
                                &mut start_sidebar_collapsed,
                                true,
                                "Start with the sidebar collapsed",
                            )
                            .on_hover_text(
                                "Open Ferrite with the narrow icon rail. Use the chevron to expand it at any time.",
                            );
                        });

                        ui.add_space(12.0);
                        detail_caption(ui, p, "LOCAL DATA");
                        ui.add_space(2.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "Settings, cleanup totals, histories, and reports stay in your local Ferrite folder. Ferrite has no telemetry or cloud sync.",
                                    )
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if action_button(
                                    ui,
                                    p,
                                    "Open data folder",
                                    ButtonKind::Secondary,
                                    true,
                                )
                                .on_hover_text(
                                    "Open the local Ferrite folder with saved settings, totals, and histories.",
                                )
                                .clicked()
                                {
                                    open_data = true;
                                }
                                if action_button(
                                    ui,
                                    p,
                                    "Open reports folder",
                                    ButtonKind::Secondary,
                                    true,
                                )
                                .on_hover_text("Open the folder with saved diagnostic logs and reports.")
                                .clicked()
                                {
                                    open_reports = true;
                                }
                            });
                        });

                        ui.add_space(12.0);
                        detail_caption(ui, p, "SUPPORT & ABOUT");
                        ui.add_space(2.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                settings_github_mark(ui, p, &github_texture, 26.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(Label::new(
                                        RichText::new("Ferrite on GitHub")
                                            .font(semibold(13.0))
                                            .color(p.text),
                                    ));
                                    ui.add(
                                        Label::new(
                                            RichText::new(
                                                "Source code, releases, and the issue tracker.",
                                            )
                                            .size(11.5)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_button(
                                        ui,
                                        p,
                                        "Open GitHub",
                                        ButtonKind::Primary,
                                        true,
                                    )
                                    .on_hover_text(GITHUB_URL)
                                    .clicked()
                                    {
                                        open_url = Some(GITHUB_URL);
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if action_button(
                                    ui,
                                    p,
                                    "Report an issue",
                                    ButtonKind::Secondary,
                                    true,
                                )
                                .on_hover_text("Open a new issue on GitHub in your browser.")
                                .clicked()
                                {
                                    open_url = Some(GITHUB_ISSUE_URL);
                                }
                                if action_button(
                                    ui,
                                    p,
                                    "Releases",
                                    ButtonKind::Secondary,
                                    true,
                                )
                                .on_hover_text("See Ferrite releases and downloads on GitHub.")
                                .clicked()
                                {
                                    open_url = Some(GITHUB_RELEASES_URL);
                                }
                                if action_button(
                                    ui,
                                    p,
                                    "Website",
                                    ButtonKind::Secondary,
                                    true,
                                )
                                .on_hover_text("Open the Ferrite website in your browser.")
                                .clicked()
                                {
                                    open_url = Some(GITHUB_SITE_URL);
                                }
                            });
                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add(Label::new(
                                    RichText::new(format!("Ferrite {APP_VERSION}"))
                                        .font(semibold(12.5))
                                        .color(p.text),
                                ));
                                pill(ui, p, None, "GPL-3.0", p.muted, p.card_hover);
                            });
                            ui.add_space(3.0);
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "The Swiss Army knife for Windows 11. Free and open source, with no account and no telemetry.",
                                    )
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                        });
                    });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Close", ButtonKind::Secondary, true).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if let Some(url) = open_url {
            notice = match winutil::shell_execute("open", url, None, None) {
                Ok(()) => None,
                Err(message) => Some(Notice::error(format!(
                    "Could not open the link: {message}"
                ))),
            };
        }
        if open_data {
            notice = match open_data_folder() {
                Ok(()) => None,
                Err(message) => Some(Notice::error(message)),
            };
        }
        if open_reports {
            notice = match open_reports_folder() {
                Ok(()) => None,
                Err(message) => Some(Notice::error(message)),
            };
        }

        let theme_changed = theme_setting != self.theme_setting;
        let accent_changed = accent != self.accent;
        let remember_changed = remember_last_page != self.remember_last_page;
        let sidebar_changed = start_sidebar_collapsed != self.start_sidebar_collapsed;
        self.theme_setting = theme_setting;
        self.accent = accent;
        self.remember_last_page = remember_last_page;
        self.start_sidebar_collapsed = start_sidebar_collapsed;
        if sidebar_changed {
            self.nav_collapsed = start_sidebar_collapsed;
        }
        if theme_changed || accent_changed || remember_changed || sidebar_changed {
            if remember_changed && !self.startup_task_page {
                self.last_recorded_section = self.section;
            }
            self.save_profile();
        }
        if !window_open || close_clicked {
            self.settings_open = false;
            self.settings_notice = None;
        } else {
            self.settings_notice = notice;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        let section = self.section;
        let is_overview = section == Section::Overview;
        let overview_mode = is_overview.then(|| {
            if self.overview.telemetry_error.is_some() {
                ("Offline", p.warning, p.warning_bg)
            } else if self.overview.telemetry_rx.is_some() && self.overview.telemetry_live {
                ("Live", p.success, p.success_bg)
            } else {
                ("Connecting…", p.muted, p.raised)
            }
        });
        let mut elevate = false;
        let mut refresh_overview = false;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(16.0))
            .inner_margin(Margin::symmetric(16.0, 10.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let right_reserve = if is_overview { 420.0 } else { 330.0 };
                    let left_width = (ui.available_width() - right_reserve).max(240.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(left_width);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.add(Label::new(
                            RichText::new(section.title())
                                .font(semibold(23.0))
                                .color(p.text),
                        ));
                        ui.add(
                            Label::new(
                                RichText::new(section.subtitle())
                                    .size(12.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        pill(
                            ui,
                            p,
                            Some(IC_SHIELD),
                            if self.is_admin {
                                "Administrator"
                            } else {
                                "Standard user"
                            },
                            if self.is_admin { p.success } else { p.warning },
                            if self.is_admin {
                                p.success_bg
                            } else {
                                p.warning_bg
                            },
                        );
                        if !self.is_admin
                            && action_button(
                                ui,
                                p,
                                "Run as administrator",
                                ButtonKind::Secondary,
                                true,
                            )
                            .clicked()
                        {
                            elevate = true;
                        }
                        if is_overview {
                            if action_button(ui, p, "Refresh", ButtonKind::Secondary, true)
                                .on_hover_text(
                                    "Refresh live telemetry and scan temp files and caches again.",
                                )
                                .clicked()
                            {
                                refresh_overview = true;
                            }
                            if let Some((label, fg, bg)) = overview_mode {
                                overview_badge(ui, fg, bg, label);
                            }
                        }
                    });
                });
            });

        if refresh_overview {
            self.refresh_overview_data();
            self.global_notice = Some((
                Notice::info("Refreshing live telemetry and junk scan."),
                Instant::now(),
            ));
        }

        if let Some((notice, _)) = &self.global_notice {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        if elevate {
            self.request_elevation_ui(None, ctx);
        }
    }

    fn central(&mut self, ctx: &egui::Context, p: &Palette) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.inset)
                    .inner_margin(Margin::symmetric(24.0, 16.0)),
            )
            .show(ctx, |ui| {
                self.top_bar(ui, ctx, p);
                match self.section {
                    Section::Overview => self.page_overview(ui, ctx, p),
                    Section::Diagnostics => self.page_diagnostics(ui, ctx, p),
                    Section::Security => self.page_security(ui, p),
                    Section::Bsod => self.page_bsod(ui, ctx, p),
                    Section::Restore => self.page_restore(ui, p),
                    Section::EventLog => self.page_eventlog(ui, p),
                    Section::HardwareChecks => self.page_hardware(ui, p),
                    Section::Disks => self.page_disks(ui, p),
                    Section::Cleaner => self.page_cleaner(ui, ctx, p),
                    Section::Files => self.page_files(ui, p),
                    Section::Processes => self.page_processes(ui, ctx, p),
                    Section::Uninstaller => self.page_uninstaller(ui, ctx, p),
                    Section::Startup => self.page_startup(ui, p),
                    Section::Ram => self.page_ram(ui, p),
                    Section::Network => self.page_network(ui, p),
                    Section::Tweaks => self.page_tweaks(ui, p),
                    Section::Updates => self.page_updates(ui, p),
                }
            });
    }

    fn page_overview(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        if self.overview.telemetry_rx.is_none() {
            self.start_overview_telemetry();
        }
        if !self.overview.junk_loaded && self.overview.junk_rx.is_none() {
            self.start_overview_junk_scan();
        }
        if self.processes.rx.is_none() && !self.processes.monitor_failed {
            self.start_overview_process_monitor();
        }

        let mut refresh_system = false;
        let mut refresh_overview = false;
        let mut go: Option<Section> = None;
        let mut start_kind: Option<DiagnosticKind> = None;
        let mut open_process: Option<String> = None;

        let system = self.system.clone();
        let savings_total = self.savings;
        let savings_error = self.savings_error.clone();
        let sample = self.overview.sample.clone();
        let cpu_history = self.overview.cpu_history.clone();
        let telemetry_error = self.overview.telemetry_error.clone();
        let junk = self.overview.junk.clone().filter(|junk| junk.scanned);
        let junk_loading = self.overview.junk_loading;
        let junk_error = self.overview.junk_error.clone();
        let drive_health = self.overview.drive_health;
        let diag_results = self.overview.diag_results.clone();
        let diag_order = self.overview.diag_order.clone();
        let monitor_failed = self.processes.monitor_failed;
        let running_kind = self
            .active_diag
            .as_ref()
            .filter(|active| active.is_running())
            .map(|active| active.kind);
        let is_admin = self.is_admin;

        let summary_text = format!(
            "{} · {} · {} {} (build {}) · uptime {}",
            system.computer_name,
            system.user_name,
            system.product_name,
            system.display_version,
            system.build,
            format_duration_short(system.uptime_secs)
        );
        let total_ram_bytes = sample
            .as_ref()
            .map(|sample| sample.ram.total_bytes)
            .unwrap_or(0);
        let process_rows = overview_process_rows(&self.processes, total_ram_bytes, 6);

        page_context_menu(ui, "overview_page", |ui| {
            if menu_item(ui, "Refresh telemetry and junk scan", true).clicked() {
                refresh_overview = true;
            }
            if menu_item(ui, "Refresh system info", true).clicked() {
                refresh_system = true;
            }
            if menu_item(ui, "Copy system summary", true).clicked() {
                ui.ctx().copy_text(summary_text.clone());
            }
        });

        let integrity = overview_integrity_outcomes(&diag_results, &diag_order);
        let health = overview::system_health(&integrity, drive_health);

        ScrollArea::vertical()
            .id_salt("overview_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::none()
                    .fill(overview_surface_color(p))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(Margin::symmetric(12.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());

                        if let Some(error) = &telemetry_error {
                            banner(ui, p, Tone::Warning, error);
                            ui.add_space(8.0);
                        }
                        if let Some(error) = &junk_error {
                            banner(ui, p, Tone::Warning, error);
                            ui.add_space(8.0);
                        }
                        ui.add_space(4.0);

                        // Row 1: four KPI cards.
                        ui.columns(4, |cols| {
                            overview_card(&mut cols[0], p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(98.0);
                                ui.horizontal(|ui| {
                                    overview_ring_gauge(ui, p, health.map(|value| value.percent));
                                    ui.add_space(4.0);
                                    ui.vertical(|ui| {
                                        ui.add(Label::new(
                                            RichText::new("System health")
                                                .size(10.5)
                                                .color(p.muted),
                                        ));
                                        let (status, color) = match health {
                                            Some(value) => match value.rating {
                                                overview::SystemHealthRating::Healthy => {
                                                    (value.rating.label(), p.success)
                                                }
                                                overview::SystemHealthRating::NeedsAttention => {
                                                    (value.rating.label(), p.warning)
                                                }
                                                overview::SystemHealthRating::AtRisk => {
                                                    (value.rating.label(), p.danger)
                                                }
                                            },
                                            None => ("Not run", p.muted),
                                        };
                                        ui.add(Label::new(
                                            RichText::new(status)
                                                .font(semibold(12.5))
                                                .color(color),
                                        ));
                                        ui.add_space(2.0);
                                        ui.add(
                                            Label::new(
                                                RichText::new(overview_health_subtext(
                                                    &integrity,
                                                    drive_health,
                                                    junk_loading,
                                                ))
                                                .size(9.5)
                                                .color(p.faint),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                            });

                            overview_card(&mut cols[1], p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(98.0);
                                ui.add(Label::new(
                                    RichText::new("CPU usage").size(10.5).color(p.muted),
                                ));
                                let usage = sample
                                    .as_ref()
                                    .and_then(|sample| sample.cpu.usage_percent);
                                let ghz = sample.as_ref().and_then(|sample| sample.cpu.ghz);
                                ui.horizontal(|ui| {
                                    ui.add(Label::new(
                                        RichText::new(match usage {
                                            Some(value) => format!("{value:.0}%"),
                                            None => "—".to_string(),
                                        })
                                        .font(semibold(21.0))
                                        .color(p.text),
                                    ));
                                    ui.add(Label::new(
                                        RichText::new(match ghz {
                                            Some(value) => format!("{value:.1} GHz"),
                                            None => "— GHz".to_string(),
                                        })
                                        .size(10.5)
                                        .color(p.muted),
                                    ));
                                });
                                overview_sparkline(
                                    ui,
                                    p,
                                    &cpu_history,
                                    telemetry_error.is_some(),
                                );
                                ui.add_space(2.0);
                                let cpu = sample.as_ref().map(|sample| &sample.cpu);
                                let temp = cpu
                                    .and_then(|cpu| cpu.temperature_c)
                                    .map(|value| format!("{value} °C"))
                                    .unwrap_or_else(|| "Temp n/a".to_string());
                                let threads = cpu
                                    .and_then(|cpu| cpu.logical_threads)
                                    .map(|value| format!("{value} threads"))
                                    .unwrap_or_else(|| "Threads —".to_string());
                                ui.add(
                                    Label::new(
                                        RichText::new(format!("{temp} · {threads}"))
                                            .size(9.8)
                                            .color(p.faint),
                                    )
                                    .wrap(),
                                );
                            });

                            overview_card(&mut cols[2], p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(98.0);
                                ui.add(Label::new(
                                    RichText::new("Memory (RAM)").size(10.5).color(p.muted),
                                ));
                                let ram = sample.as_ref().map(|sample| &sample.ram);
                                let used_percent = ram
                                    .filter(|ram| ram.total_bytes > 0)
                                    .map(|ram| ram.used_percent);
                                ui.horizontal(|ui| {
                                    ui.add(Label::new(
                                        RichText::new(match used_percent {
                                            Some(value) => format!("{value:.0}%"),
                                            None => "—".to_string(),
                                        })
                                        .font(semibold(21.0))
                                        .color(p.text),
                                    ));
                                    ui.add(Label::new(
                                        RichText::new(overview_ram_amount(ram))
                                            .size(10.0)
                                            .color(p.muted),
                                    ));
                                });
                                ui.add_space(6.0);
                                overview_progress_bar(
                                    ui,
                                    p,
                                    used_percent.map(|value| value / 100.0).unwrap_or(0.0),
                                    overview_warm_start(p),
                                    rgb(0xF5A623),
                                );
                                ui.add_space(6.0);
                                let footer = ram.map(overview_ram_footer).unwrap_or_else(|| {
                                    if telemetry_error.is_some() {
                                        "Memory details unavailable".to_string()
                                    } else {
                                        "Reading memory details…".to_string()
                                    }
                                });
                                ui.add(
                                    Label::new(RichText::new(footer).size(9.8).color(p.faint))
                                        .wrap(),
                                );
                            });

                            overview_card(&mut cols[3], p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(98.0);
                                let storage = sample.as_ref().map(|sample| &sample.storage);
                                let drive = storage
                                    .map(|storage| storage.drive_letter.as_str())
                                    .unwrap_or("C:");
                                ui.horizontal(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("System storage")
                                            .size(10.5)
                                            .color(p.muted),
                                    ));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        overview_badge(ui, p.muted, p.raised, drive);
                                    });
                                });
                                let free = storage.and_then(overview::StorageStats::free_percent);
                                ui.horizontal(|ui| {
                                    ui.add(Label::new(
                                        RichText::new(match free {
                                            Some(value) => format!("{value:.0}%"),
                                            None => "—".to_string(),
                                        })
                                        .font(semibold(21.0))
                                        .color(p.text),
                                    ));
                                    ui.add(Label::new(
                                        RichText::new("Free").size(10.0).color(p.muted),
                                    ));
                                });
                                ui.add_space(6.0);
                                overview_progress_bar(
                                    ui,
                                    p,
                                    storage
                                        .and_then(overview::StorageStats::used_fraction)
                                        .unwrap_or(0.0),
                                    overview_cyan_color(p),
                                    lerp_color(overview_cyan_color(p), Color32::WHITE, 0.25),
                                );
                                ui.add_space(6.0);
                                let footer = storage
                                    .filter(|storage| storage.total_bytes > 0)
                                    .map(|storage| {
                                        format!(
                                            "{} used / {} · {}",
                                            format_bytes(storage.used_bytes()),
                                            format_bytes(storage.total_bytes),
                                            overview_drive_status(drive_health, junk_loading)
                                        )
                                    })
                                    .unwrap_or_else(|| {
                                        if telemetry_error.is_some() {
                                            "Drive usage unavailable".to_string()
                                        } else {
                                            "Checking drive usage…".to_string()
                                        }
                                    });
                                ui.add(
                                    Label::new(RichText::new(footer).size(9.8).color(p.faint))
                                        .wrap(),
                                );
                            });
                        });

                        ui.add_space(12.0);

                        // Row 2: asymmetric 60/40 split.
                        let gap = 12.0;
                        let available = ui.available_width();
                        let left_width = ((available - gap) * 0.60).max(280.0);
                        let right_width = (available - gap - left_width).max(220.0);
                        let row_item_spacing = ui.spacing().item_spacing;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(left_width, 0.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.spacing_mut().item_spacing = row_item_spacing;
                                    ui.set_min_width(left_width);
                                    ui.set_max_width(left_width);
                                    overview_card(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height(204.0);
                                        ui.horizontal(|ui| {
                                            overview_section_header(
                                                ui,
                                                p,
                                                IC_DIAGNOSTICS,
                                                "Quick maintenance & repairs",
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    overview_badge(
                                                        ui,
                                                        p.muted,
                                                        p.raised,
                                                        "Local tools",
                                                    );
                                                },
                                            );
                                        });
                                        ui.add_space(8.0);
                                        let tasks = [
                                            DiagnosticKind::DismRestoreHealth,
                                            DiagnosticKind::SfcScannow,
                                            DiagnosticKind::DxDiagExport,
                                            DiagnosticKind::MemoryDiagnostic,
                                        ];
                                        for (row_index, pair) in tasks.chunks(2).enumerate() {
                                            ui.columns(2, |cols| {
                                                for (index, kind) in pair.iter().enumerate() {
                                                    let kind = *kind;
                                                    let (title, desc, icon) =
                                                        overview_diag_tile_spec(kind);
                                                    let (icon_fg, icon_bg) =
                                                        overview_diag_icon_colors(kind, p);
                                                    let (badge, badge_fg, badge_bg) =
                                                        overview_diag_badge(
                                                            kind,
                                                            running_kind,
                                                            diag_results.get(&kind),
                                                            is_admin,
                                                            p,
                                                        );
                                                    let enabled = running_kind.is_none();
                                                    let hover = overview_diag_hover(
                                                        kind,
                                                        running_kind,
                                                        diag_results.get(&kind),
                                                        is_admin,
                                                    );
                                                    let response = overview_task_tile(
                                                        &mut cols[index],
                                                        p,
                                                        title,
                                                        desc,
                                                        icon,
                                                        icon_fg,
                                                        icon_bg,
                                                        &badge,
                                                        badge_fg,
                                                        badge_bg,
                                                        enabled,
                                                        &hover,
                                                    );
                                                    if response.clicked() {
                                                        start_kind = Some(kind);
                                                    }
                                                }
                                            });
                                            if row_index == 0 {
                                                ui.add_space(8.0);
                                            }
                                        }
                                        ui.add_space(6.0);
                                        ui.add(
                                            Label::new(
                                                RichText::new(
                                                    "Tiles run the real local task on Diagnostics and stream live output.",
                                                )
                                                .size(10.2)
                                                .color(p.faint),
                                            )
                                            .wrap(),
                                        );
                                    });
                                },
                            );
                            ui.add_space(gap);
                            ui.allocate_ui_with_layout(
                                egui::vec2(right_width, 0.0),
                                Layout::top_down(Align::LEFT),
                                |ui| {
                                    ui.spacing_mut().item_spacing = row_item_spacing;
                                    ui.set_min_width(right_width);
                                    ui.set_max_width(right_width);
                                    overview_card(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height(204.0);
                                        ui.horizontal(|ui| {
                                            overview_section_header(
                                                ui,
                                                p,
                                                IC_CLEANER,
                                                "Disk clutter & junk",
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if junk_loading {
                                                        ui.add(
                                                            egui::Spinner::new()
                                                                .size(12.0)
                                                                .color(p.accent),
                                                        );
                                                        ui.add(Label::new(
                                                            RichText::new("Scanning…")
                                                                .size(9.5)
                                                                .color(p.muted),
                                                        ));
                                                    } else if junk.is_some() {
                                                        overview_badge(
                                                            ui,
                                                            p.info,
                                                            p.info_bg,
                                                            "Measured",
                                                        );
                                                    } else if junk_error.is_some() {
                                                        overview_badge(
                                                            ui,
                                                            p.warning,
                                                            p.warning_bg,
                                                            "Scan failed",
                                                        );
                                                    } else {
                                                        overview_badge(
                                                            ui,
                                                            p.muted,
                                                            p.inset,
                                                            "Not measured",
                                                        );
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(8.0);
                                        let recoverable =
                                            junk.as_ref().map(|junk| junk.total_bytes());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(Label::new(
                                                RichText::new(format_bytes(
                                                    savings_total.bytes_freed,
                                                ))
                                                .font(semibold(18.0))
                                                .color(p.text),
                                            ));
                                            ui.add(Label::new(
                                                RichText::new("freed total")
                                                    .size(10.5)
                                                    .color(p.muted),
                                            ));
                                            ui.add(Label::new(
                                                RichText::new("·").size(12.0).color(p.faint),
                                            ));
                                            ui.add(Label::new(
                                                RichText::new(match recoverable {
                                                    Some(bytes) => format_bytes(bytes),
                                                    None => "—".to_string(),
                                                })
                                                .font(semibold(18.0))
                                                .color(overview_accent_color(p)),
                                            ));
                                            ui.add(Label::new(
                                                RichText::new("recoverable")
                                                    .size(10.5)
                                                    .color(p.muted),
                                            ));
                                        });
                                        ui.add_space(8.0);
                                        let temp_bytes =
                                            junk.as_ref().map(|junk| junk.temp_bytes);
                                        let shader_bytes =
                                            junk.as_ref().map(|junk| junk.shader_bytes);
                                        let log_bytes =
                                            junk.as_ref().map(|junk| junk.log_cache_bytes);
                                        overview_stacked_bar(
                                            ui,
                                            p,
                                            &[
                                                (
                                                    temp_bytes.unwrap_or(0),
                                                    overview_accent_color(p),
                                                ),
                                                (shader_bytes.unwrap_or(0), rgb(0xF5A623)),
                                                (
                                                    log_bytes.unwrap_or(0),
                                                    overview_cyan_color(p),
                                                ),
                                            ],
                                        );
                                        ui.add_space(5.0);
                                        ui.horizontal_wrapped(|ui| {
                                            overview_legend(
                                                ui,
                                                p,
                                                overview_accent_color(p),
                                                &overview_junk_legend_text("Temp", temp_bytes),
                                            );
                                            overview_legend(
                                                ui,
                                                p,
                                                rgb(0xF5A623),
                                                &overview_junk_legend_text(
                                                    "Shader",
                                                    shader_bytes,
                                                ),
                                            );
                                            overview_legend(
                                                ui,
                                                p,
                                                overview_cyan_color(p),
                                                &overview_junk_legend_text(
                                                    "Logs/Cache",
                                                    log_bytes,
                                                ),
                                            );
                                        });
                                        ui.add_space(10.0);
                                        if overview_primary_cta(
                                            ui,
                                            p,
                                            "Open Cleaner to clean",
                                        )
                                        .on_hover_text(
                                            "Opens Cleaner with your saved picks. Cleaner measures first and asks before deleting.",
                                        )
                                        .clicked()
                                        {
                                            go = Some(Section::Cleaner);
                                        }
                                        ui.add_space(6.0);
                                        let foot = overview_junk_footnote(junk.as_ref(), junk_loading);
                                        ui.add(
                                            Label::new(
                                                RichText::new(foot).size(9.8).color(p.faint),
                                            )
                                            .wrap(),
                                        );
                                        if let Some(error) = &savings_error {
                                            ui.add_space(4.0);
                                            ui.add(
                                                Label::new(
                                                    RichText::new(error)
                                                        .size(9.8)
                                                        .color(p.warning),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                },
                            );
                        });

                        ui.add_space(12.0);

                        // Row 3: process and security table.
                        overview_card(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                overview_section_header(
                                    ui,
                                    p,
                                    IC_PROCESSES,
                                    "Processes & security",
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if action_button(
                                        ui,
                                        p,
                                        "Open Processes",
                                        ButtonKind::Secondary,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        go = Some(Section::Processes);
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            if monitor_failed && !process_rows.is_empty() {
                                banner(
                                    ui,
                                    p,
                                    Tone::Warning,
                                    "The process monitor stopped. Showing the last sample; open Processes and press Refresh to try again.",
                                );
                                ui.add_space(8.0);
                            }
                            if process_rows.is_empty() {
                                if monitor_failed {
                                    inset_frame(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.add(
                                            Label::new(
                                                RichText::new(
                                                    "The process list is unavailable right now. Open Processes and press Refresh to try again.",
                                                )
                                                .size(11.5)
                                                .color(p.muted),
                                            )
                                            .wrap(),
                                        );
                                    });
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                                        ui.add(Label::new(
                                            RichText::new("Reading running processes…")
                                                .size(11.5)
                                                .color(p.muted),
                                        ));
                                    });
                                }
                            } else {
                                let table = TableBuilder::new(ui)
                                    .id_salt("overview_process_table")
                                    .striped(false)
                                    .sense(Sense::click())
                                    .cell_layout(Layout::left_to_right(Align::Center))
                                    .column(Column::remainder().at_least(140.0).clip(true))
                                    .column(Column::initial(64.0).at_least(52.0).clip(true))
                                    .column(Column::initial(68.0).at_least(52.0).clip(true))
                                    .column(Column::initial(86.0).at_least(68.0).clip(true))
                                    .column(Column::initial(176.0).at_least(140.0).clip(true))
                                    .auto_shrink([false, true]);
                                let table = table.header(26.0, |mut header| {
                                    for title in
                                        ["PROCESS", "PID", "CPU", "RAM", "VIRUSTOTAL STATUS"]
                                    {
                                        header.col(|ui| {
                                            ui.add(Label::new(
                                                RichText::new(title)
                                                    .font(semibold(10.0))
                                                    .color(p.muted),
                                            ));
                                        });
                                    }
                                });
                                table.body(|body| {
                                    body.rows(30.0, process_rows.len(), |mut row| {
                                        let item = &process_rows[row.index()];
                                        row.col(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&item.name)
                                                        .size(12.0)
                                                        .color(p.text),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            );
                                        });
                                        row.col(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(item.pid.to_string())
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(p.muted),
                                                )
                                                .selectable(false),
                                            );
                                        });
                                        row.col(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(match item.cpu_percent {
                                                        Some(value) => format!("{value:.1}%"),
                                                        None => "—".to_string(),
                                                    })
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text_soft),
                                                )
                                                .selectable(false),
                                            );
                                        });
                                        row.col(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(match item.ram_bytes {
                                                        Some(bytes) => format_bytes(bytes),
                                                        None => "—".to_string(),
                                                    })
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text_soft),
                                                )
                                                .selectable(false),
                                            );
                                        });
                                        row.col(|ui| {
                                            let response = overview_vt_pill(
                                                ui,
                                                p,
                                                &item.vt_text,
                                                item.vt_tone,
                                            );
                                            if let Some(hover) = &item.vt_hover {
                                                response.on_hover_text(hover.as_str());
                                            }
                                        });
                                        let response = row.response();
                                        if response.clicked() {
                                            open_process = Some(item.key.clone());
                                        }
                                    });
                                });
                            }
                            ui.add_space(8.0);
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "VirusTotal lookups send only a SHA-256 hash, with your own API key, and only when you ask for a check on the Processes page. A status stays Not checked until then.",
                                    )
                                    .size(10.2)
                                    .color(p.faint),
                                )
                                .wrap(),
                            );
                        });
                    });
            });

        if refresh_system {
            self.system = winutil::system_summary();
            self.global_notice = Some((
                Notice::info("System summary refreshed."),
                Instant::now(),
            ));
        }
        if refresh_overview {
            self.refresh_overview_data();
            self.global_notice = Some((
                Notice::info("Refreshing live telemetry and junk scan."),
                Instant::now(),
            ));
        }
        if let Some(kind) = start_kind {
            self.start_diag(kind, ctx);
        }
        if let Some(key) = open_process {
            self.processes.selected_key = Some(key);
            go = Some(Section::Processes);
        }
        if let Some(section) = go {
            self.section = section;
            self.global_notice = None;
        }
    }

    fn page_diagnostics(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        let running_any = self
            .active_diag
            .as_ref()
            .is_some_and(ActiveDiag::is_running);
        let mut start_kind: Option<DiagnosticKind> = None;
        let mut cancel_clicked = false;
        let mut copy_clicked = false;
        let mut save_clicked = false;
        let mut close_log = false;
        let mut open_report: Option<PathBuf> = None;
        let mut open_reports_dir = false;
        let has_active_log = self.active_diag.is_some();
        let has_log = self
            .active_diag
            .as_ref()
            .is_some_and(|active| !active.log.is_empty());
        let can_close_log = has_active_log && !running_any;
        page_context_menu(ui, "diagnostics_page", |ui| {
            if menu_item(ui, "Open reports folder", true).clicked() {
                open_reports_dir = true;
            }
            ui.separator();
            if menu_item(ui, "Copy log", has_log).clicked() {
                copy_clicked = true;
            }
            if menu_item(ui, "Save log", has_log).clicked() {
                save_clicked = true;
            }
            if menu_item(ui, "Close log", can_close_log).clicked() {
                close_log = true;
            }
        });

        ScrollArea::vertical()
            .id_salt("diagnostics_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !self.is_admin {
                    banner(
                        ui,
                        p,
                        Tone::Info,
                        "DISM and SFC need Administrator rights. Press Run as administrator on a task or use the button in the top bar. Windows shows a UAC prompt, then Ferrite restarts elevated and starts that task.",
                    );
                    ui.add_space(10.0);
                }

                if let Some(active) = &self.active_diag {
                    let (status_label, fg, bg, icon, tone) = match &active.outcome {
                        None => ("Running", p.info, p.info_bg, IC_INFO, Tone::Info),
                        Some(outcome) if outcome.cancelled => {
                            ("Cancelled", p.warning, p.warning_bg, IC_WARN, Tone::Warning)
                        }
                        Some(outcome) if outcome.success && outcome.attention => (
                            "Needs attention",
                            p.warning,
                            p.warning_bg,
                            IC_WARN,
                            Tone::Warning,
                        ),
                        Some(outcome) if outcome.success => {
                            ("Completed", p.success, p.success_bg, IC_CHECK, Tone::Success)
                        }
                        Some(_) => ("Failed", p.danger, p.danger_bg, IC_ERROR, Tone::Error),
                    };

                    card(ui, p, |ui| {
                        ui.horizontal(|ui| {
                            if active.is_running() {
                                ui.add(egui::Spinner::new().size(18.0).color(p.accent));
                            } else {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(22.0, 22.0),
                                    Sense::hover(),
                                );
                                ui.painter().circle_filled(rect.center(), 11.0, bg);
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    icon,
                                    icon_font(12.0),
                                    fg,
                                );
                            }
                            ui.vertical(|ui| {
                                ui.add(Label::new(
                                    RichText::new(active.kind.title())
                                        .font(semibold(16.0))
                                        .color(p.text),
                                ));
                                ui.add(Label::new(
                                    RichText::new(active.kind.command_preview())
                                        .monospace()
                                        .size(10.5)
                                        .color(p.faint),
                                ));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(Label::new(
                                    RichText::new(format_elapsed(active.elapsed()))
                                        .monospace()
                                        .size(12.0)
                                        .color(p.muted),
                                ));
                                pill(ui, p, None, status_label, fg, bg);
                            });
                        });

                        ui.add_space(8.0);
                        if let Some(outcome) = &active.outcome {
                            banner(ui, p, tone, &outcome.summary);
                        } else {
                            ui.add(
                                Label::new(
                                    RichText::new(&active.status).size(12.5).color(p.muted),
                                )
                                .wrap(),
                            );
                        }

                        ui.add_space(8.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt(("diag_log", active.kind.cli_id()))
                                .max_height(210.0)
                                .auto_shrink([false, false])
                                .stick_to_bottom(active.is_running())
                                .show(ui, |ui| {
                                    if active.log.is_empty() {
                                        ui.add(Label::new(
                                            RichText::new(if active.is_running() {
                                                "Waiting for output…"
                                            } else {
                                                "No command output was produced."
                                            })
                                            .size(12.0)
                                            .color(p.faint),
                                        ));
                                    }
                                    for line in &active.log {
                                        ui.add(
                                            Label::new(
                                                RichText::new(line)
                                                    .monospace()
                                                    .size(12.0)
                                                    .color(p.text),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                        });

                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            if active.is_running() && active.kind.supports_cancel() {
                                let stopping = active.cancel.load(Ordering::Relaxed);
                                if action_button(
                                    ui,
                                    p,
                                    if stopping { "Stopping…" } else { "Stop" },
                                    ButtonKind::Secondary,
                                    !stopping,
                                )
                                .clicked()
                                {
                                    cancel_clicked = true;
                                }
                            }
                            if action_button(
                                ui,
                                p,
                                "Copy log",
                                ButtonKind::Secondary,
                                !active.log.is_empty(),
                            )
                            .clicked()
                            {
                                copy_clicked = true;
                            }
                            if action_button(
                                ui,
                                p,
                                "Save log",
                                ButtonKind::Secondary,
                                !active.log.is_empty(),
                            )
                            .clicked()
                            {
                                save_clicked = true;
                            }
                            if let Some(path) = active
                                .outcome
                                .as_ref()
                                .and_then(|outcome| outcome.report_path.as_ref())
                            {
                                if action_button(ui, p, "Open report", ButtonKind::Primary, true)
                                    .clicked()
                                {
                                    open_report = Some(path.clone());
                                }
                            }
                            if matches!(
                                active.kind,
                                DiagnosticKind::DxDiagExport | DiagnosticKind::DxDiagLaunch
                            ) && action_button(
                                ui,
                                p,
                                "Reports folder",
                                ButtonKind::Secondary,
                                true,
                            )
                            .clicked()
                            {
                                open_reports_dir = true;
                            }
                            if !active.is_running()
                                && action_button(ui, p, "Close log", ButtonKind::Ghost, true)
                                    .clicked()
                            {
                                close_log = true;
                            }
                        });
                        if let Some(note) = &active.note {
                            ui.add_space(6.0);
                            notice_text(ui, p, note);
                        }
                    });
                    ui.add_space(14.0);
                }

                let mut clicked_a = false;
                let mut clicked_b = false;
                ui.columns(2, |cols| {
                    clicked_a = diag_task_card(
                        &mut cols[0],
                        p,
                        DiagnosticKind::DismCheckHealth,
                        running_any,
                        self.is_admin,
                    );
                    clicked_b = diag_task_card(
                        &mut cols[1],
                        p,
                        DiagnosticKind::DismRestoreHealth,
                        running_any,
                        self.is_admin,
                    );
                });
                if clicked_a {
                    start_kind = Some(DiagnosticKind::DismCheckHealth);
                }
                if clicked_b {
                    start_kind = Some(DiagnosticKind::DismRestoreHealth);
                }
                ui.add_space(14.0);

                clicked_a = false;
                clicked_b = false;
                ui.columns(2, |cols| {
                    clicked_a = diag_task_card(
                        &mut cols[0],
                        p,
                        DiagnosticKind::SfcScannow,
                        running_any,
                        self.is_admin,
                    );
                    clicked_b = diag_task_card(
                        &mut cols[1],
                        p,
                        DiagnosticKind::MemoryDiagnostic,
                        running_any,
                        self.is_admin,
                    );
                });
                if clicked_a {
                    start_kind = Some(DiagnosticKind::SfcScannow);
                }
                if clicked_b {
                    start_kind = Some(DiagnosticKind::MemoryDiagnostic);
                }
                ui.add_space(14.0);

                let (export_clicked, launch_clicked) = diag_dxdiag_card(ui, p, running_any);
                if export_clicked {
                    start_kind = Some(DiagnosticKind::DxDiagExport);
                }
                if launch_clicked {
                    start_kind = Some(DiagnosticKind::DxDiagLaunch);
                }
                ui.add_space(8.0);
            });

        if cancel_clicked {
            if let Some(active) = &self.active_diag {
                active.cancel.store(true, Ordering::Relaxed);
            }
        }
        if copy_clicked {
            if let Some(active) = &mut self.active_diag {
                ui.ctx().copy_text(active.log.join("\r\n"));
                active.note = Some(Notice::success("Log copied to the clipboard."));
            }
        }
        if save_clicked {
            if let Some(active) = &mut self.active_diag {
                save_diag_log(active);
            }
        }
        if let Some(path) = open_report {
            let result = winutil::open_path(&path);
            if let Some(active) = &mut self.active_diag {
                active.note = Some(match result {
                    Ok(()) => Notice::info(format!("Opened {}", path.display())),
                    Err(message) => Notice::error(message),
                });
            }
        }
        if open_reports_dir {
            let result = winutil::reports_dir().and_then(|dir| winutil::open_path(&dir));
            match result {
                Ok(()) => {
                    if let Some(active) = &mut self.active_diag {
                        active.note = Some(Notice::info("Opened the reports folder."));
                    }
                }
                Err(message) => {
                    if let Some(active) = &mut self.active_diag {
                        active.note = Some(Notice::error(message));
                    } else {
                        self.set_global_notice(Notice::error(message));
                    }
                }
            }
        }
        if close_log {
            self.active_diag = None;
        }
        if let Some(kind) = start_kind {
            self.start_diag(kind, ctx);
        }
    }

    fn page_cleaner(&mut self, ui: &mut Ui, _ctx: &egui::Context, p: &Palette) {
        let is_admin = self.is_admin;
        let mut scan_clicked = false;
        let mut clean_clicked = false;
        let mut picks_changed = false;
        let menu_selected = self.cleaner.selected_categories(is_admin);
        let menu_all_scanned = self.cleaner.all_selected_scanned(is_admin);
        let menu_bytes = self.cleaner.selected_bytes(is_admin);
        let menu_busy = self.cleaner.busy();
        let menu_can_scan = !menu_busy && !menu_selected.is_empty();
        let menu_can_clean = !menu_busy && menu_all_scanned && menu_bytes > 0;
        page_context_menu(ui, "cleaner_page", |ui| {
            if menu_item(ui, "Scan selected locations", menu_can_scan).clicked() {
                scan_clicked = true;
            }
            if menu_item(ui, "Clean selected locations…", menu_can_clean).clicked() {
                clean_clicked = true;
            }
        });

        ScrollArea::vertical()
            .id_salt("cleaner_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let selected = self.cleaner.selected_categories(is_admin);
                let all_scanned = self.cleaner.all_selected_scanned(is_admin);
                let bytes = self.cleaner.selected_bytes(is_admin);
                let busy = self.cleaner.busy();
                let can_scan = !busy && !selected.is_empty();
                let can_clean = !busy && all_scanned && bytes > 0;
                let measured = if all_scanned {
                    format_bytes(bytes)
                } else {
                    "not measured yet".to_string()
                };

                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.add(Label::new(
                                RichText::new("Measure first, clean second")
                                    .font(semibold(15.0))
                                    .color(p.text),
                            ));
                            ui.add(Label::new(
                                RichText::new(format!(
                                    "{} selected · {}",
                                    selected.len(),
                                    measured
                                ))
                                .size(12.0)
                                .color(p.muted),
                            ));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action_button(
                                ui,
                                p,
                                "Clean selected",
                                ButtonKind::Danger,
                                can_clean,
                            )
                            .clicked()
                            {
                                clean_clicked = true;
                            }
                            if action_button(
                                ui,
                                p,
                                "Scan selected",
                                ButtonKind::Primary,
                                can_scan,
                            )
                            .clicked()
                            {
                                scan_clicked = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.add(
                        Label::new(
                            RichText::new("Scanning only measures the folders you picked. Cleaning asks first and permanently deletes only their contents. Files in use are skipped.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    if busy {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new(if self.cleaner.cleaning {
                                    "Cleaning selected locations… locked files are skipped."
                                } else {
                                    "Scanning selected locations…"
                                })
                                .size(12.0)
                                .color(p.muted),
                            ));
                        });
                    }
                    if !is_admin {
                        ui.add_space(6.0);
                        ui.add(
                            Label::new(
                                RichText::new("Windows Temp, Windows Update Cache, and Prefetch unlock after you restart as administrator using the button at the top right.")
                                    .size(11.5)
                                    .color(p.faint),
                            )
                            .wrap(),
                        );
                    }
                });

                if let Some(notice) = &self.cleaner.notice {
                    ui.add_space(10.0);
                    banner(ui, p, notice.tone, &notice.text);
                }

                ui.add_space(12.0);
                for row in &mut self.cleaner.rows {
                    if cleaner_card(
                        ui,
                        p,
                        row,
                        is_admin,
                        !busy,
                        &mut self.cleaner.preferred,
                    ) {
                        picks_changed = true;
                    }
                    ui.add_space(10.0);
                }
                ui.add_space(4.0);
            });

        if picks_changed {
            self.save_profile();
        }
        if scan_clicked {
            self.start_cleaner_scan();
        }
        if clean_clicked {
            self.cleaner.confirm_open = true;
        }
    }

    fn cleaner_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.cleaner.confirm_open {
            return;
        }
        let categories = self.cleaner.selected_categories(self.is_admin);
        let bytes = self.cleaner.selected_bytes(self.is_admin);
        if categories.is_empty() || bytes == 0 {
            self.cleaner.confirm_open = false;
            return;
        }

        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Confirm cleanup")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.add(Label::new(
                    RichText::new("Delete cached files?")
                        .font(semibold(18.0))
                        .color(p.text),
                ));
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "Ferrite will permanently delete about {} from the selected locations. Files in use are skipped.",
                            format_bytes(bytes)
                        ))
                        .size(13.0)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    for category in &categories {
                        let size = self
                            .cleaner
                            .rows
                            .iter()
                            .find(|row| row.category == *category)
                            .and_then(|row| row.scan.as_ref())
                            .map(|scan| scan.bytes)
                            .unwrap_or(0);
                        ui.vertical(|ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.add(Label::new(
                                    RichText::new(category.name()).size(12.5).color(p.text),
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.add(Label::new(
                                        RichText::new(format_bytes(size))
                                            .monospace()
                                            .size(12.0)
                                            .color(p.muted),
                                    ));
                                });
                            });
                            if let Some(root) = category.root() {
                                ui.add(
                                    Label::new(
                                        RichText::new(root.to_string_lossy())
                                            .monospace()
                                            .size(10.5)
                                            .color(p.faint),
                                    )
                                    .selectable(false)
                                    .wrap(),
                                );
                            }
                        });
                    }
                });
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("This cannot be undone. Windows rebuilds these caches as needed.")
                            .size(12.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Clean now", ButtonKind::Danger, true).clicked() {
                        confirm = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if confirm {
            self.start_cleaner_clean();
        } else if cancel || !open {
            self.cleaner.confirm_open = false;
        }
    }

    fn export_process_report(&mut self, groups: &[ProcessGroup]) {
        let dir = match winutil::reports_dir() {
            Ok(dir) => dir,
            Err(message) => {
                self.processes.notice = Some(Notice::error(message));
                return;
            }
        };
        let path = dir.join(format!("Processes-{}.txt", file_timestamp_now()));
        let text = process_report_text(&self.processes, groups);
        self.processes.notice = Some(match processes::write_text_file(&path, &text) {
            Ok(()) => Notice::info(format!(
                "Process report saved to {}. It includes executable paths and SHA-256 hashes.",
                path.display()
            )),
            Err(message) => Notice::error(message),
        });
    }

    fn page_processes(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        let needs_monitor = (self.processes.rx.is_none() && !self.processes.monitor_failed)
            || (self.processes.rx.is_some() && !self.processes.monitor_full);
        if needs_monitor {
            self.start_process_monitor();
        }
        let ready_count = self
            .processes
            .processes
            .iter()
            .filter(|process| matches!(process.hash, HashState::Ready(_)))
            .count();
        let path_count = self
            .processes
            .processes
            .iter()
            .filter(|process| process.path.is_some())
            .count();
        let status_text = if self.processes.loading && self.processes.processes.is_empty() {
            "Listing processes…".to_string()
        } else if self.processes.hashing {
            format!("Hashing executables {ready_count}/{path_count}…")
        } else if self.processes.vt_rx.is_some() {
            format!(
                "Checking {}/{}…",
                self.processes.vt_done, self.processes.vt_total
            )
        } else if self.processes.rx.is_some() {
            format!("{} processes · live", self.processes.processes.len())
        } else {
            format!("{} processes", self.processes.processes.len())
        };

        let mut refresh_clicked = false;
        let mut toggle_key = false;
        let mut view_changed = false;
        let mut expand_all = false;
        let mut collapse_all = false;
        let mut check_all_clicked = false;
        let mut stop_vt_clicked = false;
        let mut rehash_clicked = false;
        let mut export_clicked = false;
        let has_hashes = self
            .processes
            .processes
            .iter()
            .any(|process| matches!(process.hash, HashState::Ready(_)));
        let vt_running = self.processes.vt_rx.is_some();
        let can_check_all = self.processes.key.is_some()
            && !self.processes.loading
            && !self.processes.hashing
            && has_hashes;
        let can_rehash = !self.processes.loading
            && !self.processes.hashing
            && !self.processes.processes.is_empty();
        let can_export = !self.processes.processes.is_empty();
        let key_menu_label = if self.processes.key.is_some() {
            "Change VirusTotal key"
        } else {
            "Set VirusTotal key"
        };
        page_context_menu(ui, "processes_page", |ui| {
            if menu_item(ui, "Refresh list", true).clicked() {
                refresh_clicked = true;
            }
            ui.separator();
            if menu_item(ui, "Show apps grouped", true).clicked() && self.processes.view != ProcessView::Apps {
                view_changed = true;
            }
            if menu_item(ui, "Show process tree", true).clicked() && self.processes.view != ProcessView::Tree {
                view_changed = true;
            }
            if menu_item(ui, "Expand all", !self.processes.collapsed.is_empty()).clicked() {
                expand_all = true;
            }
            if menu_item(ui, "Collapse all", self.processes.view == ProcessView::Tree).clicked() {
                collapse_all = true;
            }
            ui.separator();
            if menu_item(ui, key_menu_label, true).clicked() {
                toggle_key = true;
            }
            if vt_running {
                if menu_item(ui, "Stop VirusTotal check", true).clicked() {
                    stop_vt_clicked = true;
                }
            } else if menu_item(ui, "Check all with VirusTotal", can_check_all).clicked() {
                check_all_clicked = true;
            }
            if menu_item(ui, "Re-hash executables", can_rehash).clicked() {
                rehash_clicked = true;
            }
            if menu_item(ui, "Export process report", can_export).clicked() {
                export_clicked = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.processes.search)
                    .hint_text("Search name, PID, path, or hash")
                    .desired_width(200.0),
            );
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, true).clicked() {
                refresh_clicked = true;
            }
            let tree_view = self.processes.view == ProcessView::Tree;
            if action_button(ui, p, "Apps", if tree_view { ButtonKind::Secondary } else { ButtonKind::Tonal }, true)
                .on_hover_text("Group processes that share the same executable.")
                .clicked()
                && tree_view
            {
                view_changed = true;
            }
            if action_button(ui, p, "Tree", if tree_view { ButtonKind::Tonal } else { ButtonKind::Secondary }, true)
                .on_hover_text("Show parent and child processes. Right-click a row to collapse or expand its children.")
                .clicked()
                && !tree_view
            {
                view_changed = true;
            }
            if tree_view {
                if action_button(ui, p, "Expand all", ButtonKind::Ghost, !self.processes.collapsed.is_empty())
                    .clicked()
                {
                    expand_all = true;
                }
                if action_button(ui, p, "Collapse all", ButtonKind::Ghost, true)
                    .on_hover_text("Collapse every process that has children. Expand all restores the tree.")
                    .clicked()
                {
                    collapse_all = true;
                }
            }
            let key_label = if self.processes.key.is_some() {
                "VirusTotal key: saved"
            } else {
                "Set VirusTotal key"
            };
            if action_button(ui, p, key_label, ButtonKind::Secondary, true).clicked() {
                toggle_key = true;
            }
            if vt_running {
                if action_button(ui, p, "Stop", ButtonKind::Secondary, true)
                    .on_hover_text("Stop checking after the current hash finishes.")
                    .clicked()
                {
                    stop_vt_clicked = true;
                }
            } else if action_button(ui, p, "Check all", ButtonKind::Secondary, can_check_all)
                .on_hover_text("Check every running app's hash with VirusTotal. One lookup per distinct hash.")
                .clicked()
            {
                check_all_clicked = true;
            }
            if action_button(ui, p, "Re-hash", ButtonKind::Secondary, can_rehash)
                .on_hover_text("Forget cached hashes and hash every executable again.")
                .clicked()
            {
                rehash_clicked = true;
            }
            if action_button(ui, p, "Export", ButtonKind::Secondary, can_export)
                .on_hover_text("Save the current view to a text report. It includes paths and hashes.")
                .clicked()
            {
                export_clicked = true;
            }
            if self.processes.loading
                || self.processes.hashing
                || self.processes.vt_rx.is_some()
            {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
            }
            ui.add(Label::new(
                RichText::new(&status_text).size(12.0).color(p.muted),
            ));
        });

        if view_changed {
            let next = if self.processes.view == ProcessView::Apps {
                ProcessView::Tree
            } else {
                ProcessView::Apps
            };
            self.processes.view = next;
            self.processes.selected_key = None;
        }
        if expand_all {
            self.processes.collapsed.clear();
        }
        if collapse_all {
            self.processes.collapsed = self
                .processes
                .processes
                .iter()
                .filter(|process| {
                    self.processes
                        .processes
                        .iter()
                        .any(|child| child.parent_pid == process.pid && child.pid != process.pid)
                })
                .map(|process| process.pid)
                .collect();
        }

        let query = self.processes.search.trim().to_lowercase();
        let groups = if self.processes.view == ProcessView::Tree {
            build_process_tree_groups(&self.processes, &query)
        } else {
            let mut groups = build_process_groups(&self.processes, &query);
            sort_process_groups(&mut groups, &self.processes);
            groups
        };

        if refresh_clicked {
            self.processes.monitor_failed = false;
            self.start_process_monitor();
        }
        if check_all_clicked {
            self.check_all_vt();
        }
        if stop_vt_clicked {
            self.stop_vt_run();
        }
        if rehash_clicked {
            self.rehash_processes();
        }
        if export_clicked {
            self.export_process_report(&groups);
        }
        if toggle_key {
            self.processes.show_key_settings = !self.processes.show_key_settings;
        }
        if self.processes.show_key_settings {
            ui.add_space(10.0);
            self.vt_key_settings_ui(ui, p);
        }
        if let Some(notice) = self.processes.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        let mut detail_actions = ProcessDetailActions::default();
        let mut clicked_key: Option<String> = None;
        let mut row_action: Option<(ProcessRowAction, String)> = None;

        egui::SidePanel::right("process_detail_panel")
            .resizable(false)
            .exact_width(336.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(14.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                self.process_detail_panel(ui, p, &mut detail_actions, &groups);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(12.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                let (clicked, action) = self.process_table_ui(ui, p, &groups);
                clicked_key = clicked;
                row_action = action;
            });

        if let Some(key) = clicked_key {
            self.processes.selected_key = Some(key);
        }
        if let Some((action, key)) = row_action {
            self.processes.selected_key = Some(key.clone());
            let target = groups
                .iter()
                .find(|group| group.key == key)
                .map(|group| {
                    (
                        group.name.clone(),
                        group.pids.clone(),
                        group.path.clone(),
                        group.hash.clone(),
                    )
                });
            if let Some((name, pids, path, hash)) = target {
                match action {
                    ProcessRowAction::EndTask => {
                        self.processes.confirm = Some(ProcessConfirm {
                            kind: ProcessConfirmKind::EndTask,
                            name,
                            pids,
                            path,
                        });
                    }
                    ProcessRowAction::Restart => {
                        if path.is_none() {
                            self.processes.notice = Some(Notice::warning(
                                "Restart is unavailable because Windows did not provide the executable path for this process.",
                            ));
                        } else {
                            self.processes.confirm = Some(ProcessConfirm {
                                kind: ProcessConfirmKind::Restart,
                                name,
                                pids,
                                path,
                            });
                        }
                    }
                    ProcessRowAction::CheckVirusTotal => {
                        if self.processes.vt_rx.is_some()
                            || self.processes.checking_hash.is_some()
                        {
                            self.processes.notice = Some(Notice::info(
                                "A VirusTotal check is already running. Wait for it to finish or press Stop.",
                            ));
                        } else {
                            match &hash {
                                HashState::Ready(digest) => self.check_vt(digest),
                                _ => {
                                    self.processes.notice = Some(Notice::warning(
                                        "The SHA-256 hash for this executable is not ready yet. Wait until hashing finishes.",
                                    ));
                                }
                            }
                        }
                    }
                    ProcessRowAction::CopyPath => {
                        if let Some(path) = &path {
                            ctx.copy_text(path.to_string_lossy().into_owned());
                            self.processes.notice = Some(Notice::info(
                                "Executable path copied to the clipboard.",
                            ));
                        }
                    }
                    ProcessRowAction::CopyHash => {
                        if let HashState::Ready(digest) = &hash {
                            ctx.copy_text(digest.clone());
                            self.processes.notice = Some(Notice::info(
                                "SHA-256 hash copied to the clipboard.",
                            ));
                        }
                    }
                }
            }
        }
        if detail_actions.toggle_key_settings {
            self.processes.show_key_settings = !self.processes.show_key_settings;
        }
        if let Some(hash) = detail_actions.check_hash {
            self.check_vt(&hash);
        }
        if let Some(url) = detail_actions.open_url {
            if let Err(message) = winutil::shell_execute("open", &url, None, None) {
                self.processes.notice = Some(Notice::error(format!(
                    "Could not open the VirusTotal report: {message}"
                )));
            }
        }
    }

    fn vt_key_settings_ui(&mut self, ui: &mut Ui, p: &Palette) {
        let mut save_requested = false;
        let mut remove_requested = false;
        let mut close_requested = false;
        let mut open_key_page = false;

        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border))
            .rounding(Rounding::same(12.0))
            .inner_margin(Margin::same(14.0))
            .shadow(p.card_shadow())
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(Label::new(
                        RichText::new("VirusTotal API key")
                            .font(semibold(14.0))
                            .color(p.text),
                    ));
                    if self.processes.key.is_some() {
                        pill(ui, p, Some(IC_SHIELD), "Saved securely", p.success, p.success_bg);
                    } else {
                        pill(ui, p, None, "Not configured", p.warning, p.warning_bg);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if action_button(ui, p, "Close", ButtonKind::Ghost, true).clicked() {
                            close_requested = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new("The key is stored in Windows Credential Manager for your Windows account, never in project files or logs. Only SHA-256 hashes are sent to VirusTotal.")
                            .size(12.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let hint = if self.processes.key.is_some() {
                        "Paste a new key to replace the saved one"
                    } else {
                        "Paste your VirusTotal API key"
                    };
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.processes.key_input)
                            .password(true)
                            .hint_text(hint)
                            .desired_width(340.0),
                    );
                    let enter_pressed = response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if action_button(
                        ui,
                        p,
                        "Save key",
                        ButtonKind::Primary,
                        !self.processes.key_input.trim().is_empty(),
                    )
                    .clicked()
                        || enter_pressed
                    {
                        save_requested = true;
                    }
                    if self.processes.key.is_some()
                        && action_button(ui, p, "Remove key", ButtonKind::Secondary, true)
                            .clicked()
                    {
                        remove_requested = true;
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(egui::Link::new(
                            RichText::new("Get a VirusTotal API key ↗")
                                .size(12.0)
                                .color(p.accent),
                        ))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        open_key_page = true;
                    }
                    ui.add(Label::new(
                        RichText::new("A free VirusTotal account is required. Free API keys have low lookup quotas.")
                            .size(11.5)
                            .color(p.faint),
                    ));
                });
                if let Some(error) = &self.processes.key_error {
                    ui.add_space(6.0);
                    notice_text(ui, p, &Notice::error(error.clone()));
                }
                if let Some(notice) = &self.processes.key_notice {
                    ui.add_space(6.0);
                    notice_text(ui, p, notice);
                }
            });

        if save_requested {
            let candidate = self.processes.key_input.trim().to_string();
            match secrets::save_vt_api_key(&candidate) {
                Ok(()) => {
                    self.processes.key = Some(candidate);
                    self.processes.key_input.clear();
                    self.processes.key_error = None;
                    self.processes.key_notice = Some(Notice::success(
                        "API key saved in Windows Credential Manager.",
                    ));
                }
                Err(message) => {
                    self.processes.key_error = Some(message);
                    self.processes.key_notice = None;
                }
            }
        }
        if remove_requested {
            match secrets::delete_vt_api_key() {
                Ok(()) => {
                    self.processes.key = None;
                    self.processes.key_input.clear();
                    self.processes.key_error = None;
                    self.processes.key_notice = Some(Notice::info("Saved VirusTotal API key removed."));
                }
                Err(message) => {
                    self.processes.key_error = Some(message);
                    self.processes.key_notice = None;
                }
            }
        }
        if open_key_page {
            if let Err(message) = winutil::shell_execute("open", virustotal::VT_API_KEY_PAGE, None, None) {
                self.processes.key_error = Some(format!(
                    "Could not open the VirusTotal API key page: {message}"
                ));
            }
        }
        if close_requested {
            self.processes.show_key_settings = false;
        }
    }

    fn process_table_ui(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        groups: &[ProcessGroup],
    ) -> (Option<String>, Option<(ProcessRowAction, String)>) {
        if self.processes.processes.is_empty() {
            if self.processes.loading {
                spinner_message(ui, p, "Listing running processes…");
            } else {
                centered_message(
                    ui,
                    p,
                    IC_PROCESSES,
                    "No processes to show",
                    "Press Refresh to list running processes.",
                );
            }
            return (None, None);
        }
        if groups.is_empty() {
            centered_message(
                ui,
                p,
                IC_PROCESSES,
                "No matching processes",
                "Try a different name, PID, path, or hash.",
            );
            return (None, None);
        }

        let body_height = (ui.available_height() - 30.0).max(100.0);
        let mut clicked: Option<String> = None;
        let mut sort_click: Option<ProcessSortKey> = None;
        let mut row_action: Option<(ProcessRowAction, String)> = None;
        let mut collapse_toggle: Option<u32> = None;
        let tree_view = self.processes.view == ProcessView::Tree;
        let vt_busy = self.processes.vt_rx.is_some() || self.processes.checking_hash.is_some();
        let network_hover = self
            .processes
            .network_note
            .clone()
            .unwrap_or_else(|| "No network data for this process".to_string());
        let table = TableBuilder::new(ui)
            .striped(false)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(70.0).at_least(54.0).clip(true))
            .column(Column::initial(38.0).at_least(34.0).clip(true))
            .column(Column::initial(42.0).at_least(36.0).clip(true))
            .column(Column::initial(46.0).at_least(40.0).clip(true))
            .column(Column::initial(54.0).at_least(48.0).clip(true))
            .column(Column::initial(74.0).at_least(66.0).clip(true))
            .column(Column::remainder().at_least(68.0).clip(true))
            .auto_shrink([false, false])
            .max_scroll_height(body_height)
            .header(28.0, |mut header| {
                header.col(|ui| {
                    if table_sort_header(ui, p, "Name", ProcessSortKey::Name, &self.processes) {
                        sort_click = Some(ProcessSortKey::Name);
                    }
                });
                header.col(|ui| {
                    if table_sort_header(ui, p, "CPU %", ProcessSortKey::Cpu, &self.processes) {
                        sort_click = Some(ProcessSortKey::Cpu);
                    }
                });
                header.col(|ui| {
                    if table_sort_header(ui, p, "Mem %", ProcessSortKey::Memory, &self.processes) {
                        sort_click = Some(ProcessSortKey::Memory);
                    }
                });
                header.col(|ui| {
                    if table_sort_header(ui, p, "Disk", ProcessSortKey::Disk, &self.processes) {
                        sort_click = Some(ProcessSortKey::Disk);
                    }
                });
                header.col(|ui| {
                    if table_sort_header(ui, p, "Network", ProcessSortKey::Network, &self.processes) {
                        sort_click = Some(ProcessSortKey::Network);
                    }
                });
                header.col(|ui| {
                    if table_sort_header(ui, p, "VirusTotal", ProcessSortKey::VirusTotal, &self.processes) {
                        sort_click = Some(ProcessSortKey::VirusTotal);
                    }
                });
                header.col(|ui| table_header(ui, p, "SHA-256"));
            });

        table.body(|body| {
            body.rows(31.0, groups.len(), |mut row| {
                let group = &groups[row.index()];
                let selected = self.processes.selected_key.as_deref() == Some(group.key.as_str());
                row.set_selected(selected);
                row.col(|ui| {
                    let hover = if let Some(pid) = group.pid {
                        format!(
                            "{} · PID {}{}",
                            group.name,
                            pid,
                            if group.child_count > 0 {
                                format!(
                                    " · {} child process{}",
                                    group.child_count,
                                    if group.child_count == 1 { "" } else { "es" }
                                )
                            } else {
                                String::new()
                            }
                        )
                    } else {
                        format!(
                            "{} · {} process{}",
                            group.name,
                            group.pids.len(),
                            if group.pids.len() == 1 { "" } else { "es" }
                        )
                    };
                    if tree_view {
                        if group.depth > 0 {
                            ui.add_space((group.depth as f32 * 14.0).min(140.0));
                        }
                        if let Some(pid) = group.pid {
                            let collapsed = self.processes.collapsed.contains(&pid);
                            let (marker, marker_hover) = if group.child_count == 0 {
                                ("  ", String::new())
                            } else if collapsed {
                                (
                                    "▸",
                                    format!(
                                        "{} child process{} hidden. Right-click the row to expand.",
                                        group.child_count,
                                        if group.child_count == 1 { "" } else { "es" }
                                    ),
                                )
                            } else {
                                (
                                    "▾",
                                    format!(
                                        "{} child process{}. Right-click the row to collapse.",
                                        group.child_count,
                                        if group.child_count == 1 { "" } else { "es" }
                                    ),
                                )
                            };
                            let marker_label = ui.add(
                                Label::new(RichText::new(marker).size(12.0).color(p.muted))
                                    .selectable(false),
                            );
                            if !marker_hover.is_empty() {
                                marker_label.on_hover_text(marker_hover);
                            }
                        }
                    }
                    ui.add(
                        Label::new(RichText::new(&group.name).size(12.5).color(p.text))
                            .truncate()
                            .selectable(false),
                    )
                    .on_hover_text(hover);
                });
                row.col(|ui| {
                    usage_value_cell(
                        ui,
                        p,
                        group.cpu_percent.map(|value| format!("{value:.1}%")),
                        "Unavailable (protected process or access denied)",
                    );
                });
                row.col(|ui| {
                    usage_value_cell(
                        ui,
                        p,
                        group.memory_percent.map(|value| format!("{value:.1}%")),
                        "Unavailable (protected process or access denied)",
                    );
                });
                row.col(|ui| {
                    usage_value_cell(
                        ui,
                        p,
                        group.disk_bytes_per_sec.map(processes::format_io_rate),
                        "Unavailable (protected process or access denied)",
                    );
                });
                row.col(|ui| {
                    usage_value_cell(
                        ui,
                        p,
                        group.network_bytes_per_sec.map(processes::format_io_rate),
                        &network_hover,
                    );
                });
                row.col(|ui| {
                    vt_hash_cell(ui, p, &group.hash, &self.processes);
                });
                row.col(|ui| match &group.hash {
                    HashState::Ready(hash) => {
                        ui.add(
                            Label::new(
                                RichText::new(processes::hash_display(&group.hash))
                                    .monospace()
                                    .size(11.5)
                                    .color(p.text),
                            )
                            .truncate()
                            .selectable(false),
                        )
                        .on_hover_text(hash.as_str());
                    }
                    HashState::Unavailable(reason) => {
                        ui.add(
                            Label::new(RichText::new("Unavailable").size(12.0).color(p.faint))
                                .truncate()
                                .selectable(false),
                        )
                        .on_hover_text(reason.as_str());
                    }
                    state => {
                        ui.add(
                            Label::new(
                                RichText::new(processes::hash_display(state))
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                });
                let key = group.key.clone();
                let path_available = group.path.is_some();
                let hash_ready = matches!(group.hash, HashState::Ready(_));
                let response = row.response();
                if response.clicked() || response.secondary_clicked() {
                    clicked = Some(key.clone());
                }
                let _ = response.context_menu(|ui| {
                    if tree_view {
                        if let Some(pid) = group.pid {
                            if group.child_count > 0 {
                                let collapsed = self.processes.collapsed.contains(&pid);
                                let label = if collapsed {
                                    format!("Expand children ({})", group.child_count)
                                } else {
                                    format!("Collapse children ({})", group.child_count)
                                };
                                if menu_item(ui, &label, true).clicked() {
                                    collapse_toggle = Some(pid);
                                }
                                ui.separator();
                            }
                        }
                    }
                    if menu_item(ui, "End task", true).clicked() {
                        row_action = Some((ProcessRowAction::EndTask, key.clone()));
                    }
                    let restart = menu_item(ui, "Restart process", path_available);
                    let restart = if path_available {
                        restart.on_hover_text("Ends these processes, then opens the executable again.")
                    } else {
                        restart.on_disabled_hover_text(
                            "Restart is unavailable because Windows did not provide the executable path.",
                        )
                    };
                    if restart.clicked() {
                        row_action = Some((ProcessRowAction::Restart, key.clone()));
                    }
                    ui.separator();
                    let vt = menu_item(
                        ui,
                        "Check this file with VirusTotal",
                        hash_ready && !vt_busy,
                    );
                    let vt = if !hash_ready {
                        vt.on_disabled_hover_text(
                            "Wait until the SHA-256 hash for this executable is ready.",
                        )
                    } else if vt_busy {
                        vt.on_disabled_hover_text("A VirusTotal check is already running.")
                    } else {
                        vt.on_hover_text(
                            "Sends only the SHA-256 hash of this executable to VirusTotal. File contents stay on this PC.",
                        )
                    };
                    if vt.clicked() {
                        row_action = Some((ProcessRowAction::CheckVirusTotal, key.clone()));
                    }
                    ui.separator();
                    if menu_item(ui, "Copy path", path_available).clicked() {
                        row_action = Some((ProcessRowAction::CopyPath, key.clone()));
                    }
                    if menu_item(ui, "Copy SHA-256", hash_ready).clicked() {
                        row_action = Some((ProcessRowAction::CopyHash, key.clone()));
                    }
                });
            });
        });
        if let Some(pid) = collapse_toggle {
            if !self.processes.collapsed.remove(&pid) {
                self.processes.collapsed.insert(pid);
            }
        }
        if let Some(key) = sort_click {
            if self.processes.sort_key == key {
                self.processes.sort_desc = !self.processes.sort_desc;
            } else {
                self.processes.sort_key = key;
                self.processes.sort_desc = !matches!(key, ProcessSortKey::Name);
            }
        }
        (clicked, row_action)
    }

    fn process_detail_panel(
        &self,
        ui: &mut Ui,
        p: &Palette,
        actions: &mut ProcessDetailActions,
        groups: &[ProcessGroup],
    ) {
        ScrollArea::vertical()
            .id_salt("process_detail_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(Label::new(
                    RichText::new("Process details")
                        .font(semibold(15.0))
                        .color(p.text),
                ));

                let selected = self
                    .processes
                    .selected_key
                    .as_deref()
                    .and_then(|key| groups.iter().find(|group| group.key == key));
                let Some(group) = selected else {
                    ui.add_space(22.0);
                    ui.vertical_centered(|ui| {
                        icon_tile(ui, p, IC_PROCESSES, 42.0);
                        ui.add_space(8.0);
                        ui.add(Label::new(
                            RichText::new("Select an app")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        ui.add(
                            Label::new(
                                RichText::new("Choose a row in the table to inspect its processes, path, SHA-256 hash, and VirusTotal status.")
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                    return;
                };

                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new(&group.name)
                            .font(semibold(20.0))
                            .color(p.text),
                    )
                    .wrap(),
                );
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    pill(
                        ui,
                        p,
                        None,
                        &format!(
                            "{} process{}",
                            group.pids.len(),
                            if group.pids.len() == 1 { "" } else { "es" }
                        ),
                        p.info,
                        p.info_bg,
                    );
                });
                                if let Some(pid) = group.pid {
                    ui.add_space(12.0);
                    detail_caption(ui, p, "PROCESS TREE");
                    let parent = group.parent_pid.unwrap_or(0);
                    let parent_text = if parent == pid {
                        format!("PID {parent} (self)")
                    } else if let Some(process) = self
                        .processes
                        .processes
                        .iter()
                        .find(|process| process.pid == parent)
                    {
                        format!("PID {parent} ({})", process.name)
                    } else if parent == 0 {
                        "None (top-level process)".to_string()
                    } else {
                        format!("PID {parent} (not running)")
                    };
                    let mut children: Vec<&ProcessInfo> = self
                        .processes
                        .processes
                        .iter()
                        .filter(|process| process.parent_pid == pid && process.pid != pid)
                        .collect();
                    children.sort_by(|a, b| a.pid.cmp(&b.pid));
                    let children_text = if children.is_empty() {
                        "None in this snapshot".to_string()
                    } else {
                        children
                            .iter()
                            .map(|child| format!("PID {} ({})", child.pid, child.name))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    info_row(ui, p, "PID", &pid.to_string());
                    info_row(ui, p, "Parent", &parent_text);
                    ui.add(
                        Label::new(RichText::new("Children").size(11.5).color(p.faint)),
                    );
                    ui.add(
                        Label::new(RichText::new(&children_text).size(11.5).color(p.text)).wrap(),
                    );
                }

                ui.add_space(12.0);
                detail_caption(ui, p, "EXECUTABLE PATH");
                match &group.path {
                    Some(path) => {
                        let text = path.to_string_lossy().into_owned();
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                Label::new(RichText::new(text).monospace().size(11.0).color(p.text))
                                    .wrap(),
                            );
                        });
                    }
                    None => {
                        ui.add(
                            Label::new(
                                RichText::new("Unavailable — protected process or access denied.")
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                }

                ui.add_space(10.0);
                detail_caption(ui, p, "LIVE USAGE");
                let cpu = group
                    .cpu_percent
                    .map(|value| format!("{value:.1}%"))
                    .unwrap_or_else(|| "—".to_string());
                let memory = group
                    .memory_percent
                    .map(|value| format!("{value:.1}%"))
                    .unwrap_or_else(|| "—".to_string());
                let disk = group
                    .disk_bytes_per_sec
                    .map(processes::format_io_rate)
                    .unwrap_or_else(|| "—".to_string());
                let network = group
                    .network_bytes_per_sec
                    .map(processes::format_io_rate)
                    .unwrap_or_else(|| "—".to_string());
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "CPU {cpu}   ·   Memory {memory}   ·   Disk {disk}   ·   Network {network}"
                            ))
                            .size(11.5)
                            .color(p.text),
                        )
                        .wrap(),
                    );
                    if group.network_bytes_per_sec.is_none() {
                        if let Some(note) = &self.processes.network_note {
                            ui.add(
                                Label::new(RichText::new(note).size(11.0).color(p.faint)).wrap(),
                            );
                        }
                    }
                });

                ui.add_space(10.0);
                detail_caption(ui, p, "SHA-256");
                match &group.hash {
                    HashState::Pending => {
                        ui.add(Label::new(
                            RichText::new("Queued for background hashing…")
                                .size(12.0)
                                .color(p.muted),
                        ));
                    }
                    HashState::Hashing => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new("Hashing executable…")
                                    .size(12.0)
                                    .color(p.muted),
                            ));
                        });
                    }
                    HashState::Unavailable(reason) => {
                        ui.add(
                            Label::new(
                                RichText::new(format!("Unavailable — {reason}"))
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                    HashState::Ready(hash) => {
                        let hash = hash.clone();
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                Label::new(
                                    RichText::new(&hash).monospace().size(11.0).color(p.text),
                                )
                                .wrap(),
                            );
                        });
                        ui.add_space(8.0);
                        let checking_this =
                            self.processes.checking_hash.as_deref() == Some(hash.as_str());
                        let checking_any = self.processes.checking_hash.is_some();
                        if checking_this {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                                ui.add(Label::new(
                                    RichText::new("Checking VirusTotal…")
                                        .size(12.0)
                                        .color(p.muted),
                                ));
                            });
                        } else if self.processes.key.is_some() {
                            if action_button(
                                ui,
                                p,
                                "Check with VirusTotal",
                                ButtonKind::Primary,
                                !checking_any,
                            )
                            .clicked()
                            {
                                actions.check_hash = Some(hash.clone());
                            }
                        } else if action_button(
                            ui,
                            p,
                            "Add API key to check",
                            ButtonKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            actions.toggle_key_settings = true;
                        }

                        ui.add_space(4.0);
                        ui.add(
                            Label::new(
                                RichText::new("Only the SHA-256 hash is sent to VirusTotal. File contents stay on this PC.")
                                    .size(11.0)
                                    .color(p.faint),
                            )
                            .wrap(),
                        );

                        if let Some(report) = self.processes.vt_results.get(&hash) {
                            ui.add_space(10.0);
                            vt_report_ui(ui, p, report, actions);
                        }
                    }
                }

                ui.add_space(12.0);
                detail_caption(ui, p, "PROCESSES");
                for pid in &group.pids {
                    let Some(process) = self
                        .processes
                        .processes
                        .iter()
                        .find(|process| process.pid == *pid)
                    else {
                        continue;
                    };
                    let usage = self.processes.usage.get(pid).copied().unwrap_or_default();
                    let cpu = usage
                        .cpu_percent
                        .map(|value| format!("{value:.1}%"))
                        .unwrap_or_else(|| "—".to_string());
                    let memory = usage
                        .memory_percent
                        .map(|value| format!("{value:.1}%"))
                        .unwrap_or_else(|| "—".to_string());
                    let disk = usage
                        .disk_bytes_per_sec
                        .map(processes::format_io_rate)
                        .unwrap_or_else(|| "—".to_string());
                    let network = usage
                        .network_bytes_per_sec
                        .map(processes::format_io_rate)
                        .unwrap_or_else(|| "—".to_string());
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "PID {}  ·  CPU {cpu}  ·  Mem {memory}  ·  Disk {disk}  ·  Net {network}",
                                process.pid
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(3.0);
                }
            });
    }

    fn page_uninstaller(&mut self, ui: &mut Ui, _ctx: &egui::Context, p: &Palette) {
        let total = self.apps.apps.len();
        let mut refresh_clicked = false;
        let mut context_refresh = false;
        let apps_loading = self.apps.loading;
        page_context_menu(ui, "uninstaller_page", |ui| {
            if menu_item(ui, "Refresh app list", !apps_loading).clicked() {
                context_refresh = true;
            }
        });

        // After an uninstaller is started, refresh quietly until the app leaves
        // the list or the wait time ends.
        let mut auto_refresh = false;
        if !self.apps.loading {
            if let Some(pending) = &mut self.apps.pending_refresh {
                let now = Instant::now();
                if now >= pending.next_check {
                    pending.next_check = now + Duration::from_secs(3);
                    auto_refresh = true;
                }
            }
        }
        if auto_refresh {
            self.refresh_apps_inner(false);
        }

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.apps.search)
                    .hint_text("Search name, publisher, version, or location")
                    .desired_width(310.0),
            );
            copper_checkbox(
                ui,
                p,
                &mut self.apps.show_hidden,
                true,
                "Show updates & system components",
            );
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, true).clicked() {
                refresh_clicked = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.apps.loading {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.add(Label::new(
                        RichText::new(if total == 0 {
                            "Reading registry…"
                        } else {
                            "Refreshing…"
                        })
                        .size(12.0)
                        .color(p.muted),
                    ));
                } else {
                    ui.add(Label::new(
                        RichText::new(format!(
                            "{total} application{}",
                            if total == 1 { "" } else { "s" }
                        ))
                        .size(12.0)
                        .color(p.muted),
                    ));
                }
            });
        });

        if refresh_clicked || context_refresh {
            self.refresh_apps();
        }
        if let Some(notice) = self.apps.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        let mut indices = filtered_app_indices(
            &self.apps.apps,
            &self.apps.search,
            self.apps.show_hidden,
        );
        sort_app_indices(
            &self.apps.apps,
            &mut indices,
            self.apps.sort_key,
            self.apps.sort_desc,
        );
        let selected_app = self
            .apps
            .selected_key
            .as_ref()
            .and_then(|key| self.apps.apps.iter().find(|app| &app.identity() == key))
            .cloned();

        let mut uninstall_clicked: Option<String> = None;
        let mut clicked_identity: Option<String> = None;
        let mut sort_click: Option<AppSortKey> = None;
        let mut row_action: Option<(AppRowAction, String)> = None;

        egui::SidePanel::right("app_detail_panel")
            .resizable(false)
            .exact_width(316.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(14.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                app_detail_panel(ui, p, selected_app.as_ref(), &mut uninstall_clicked);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(12.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                if self.apps.apps.is_empty() {
                    if self.apps.loading {
                        spinner_message(ui, p, "Reading installed applications…");
                    } else {
                        centered_message(
                            ui,
                            p,
                            IC_APPS,
                            "No applications to show",
                            "Installed apps with a registered uninstaller appear here. Press Refresh to try again.",
                        );
                    }
                } else if indices.is_empty() {
                    centered_message(
                        ui,
                        p,
                        IC_APPS,
                        "No matching applications",
                        "Change the search text or enable updates and system components.",
                    );
                } else {
                    let (clicked, clicked_sort, clicked_action) =
                        app_table_ui(ui, p, &self.apps, &indices);
                    clicked_identity = clicked;
                    sort_click = clicked_sort;
                    row_action = clicked_action;
                }
            });

        if let Some(key) = sort_click {
            if self.apps.sort_key == key {
                self.apps.sort_desc = !self.apps.sort_desc;
            } else {
                self.apps.sort_key = key;
                self.apps.sort_desc = !matches!(key, AppSortKey::Name);
            }
        }
        if let Some(identity) = clicked_identity {
            self.apps.selected_key = Some(identity);
        }
        if let Some((action, identity)) = row_action {
            self.apps.selected_key = Some(identity.clone());
            match action {
                AppRowAction::Uninstall => {
                    self.apps.confirm_key = Some(identity);
                    self.apps.confirm_action = AppConfirmAction::Uninstall;
                }
                AppRowAction::ChangeRepair => {
                    self.apps.confirm_key = Some(identity);
                    self.apps.confirm_action = AppConfirmAction::ChangeRepair;
                }
                AppRowAction::Refresh => self.refresh_apps(),
            }
        }
        if let Some(identity) = uninstall_clicked {
            self.apps.selected_key = Some(identity.clone());
            self.apps.confirm_key = Some(identity);
            self.apps.confirm_action = AppConfirmAction::Uninstall;
        }
    }

    fn page_files(&mut self, ui: &mut Ui, p: &Palette) {
        let mut scan_clicked = false;
        let mut delete_clicked = false;
        let mut clear_clicked = false;
        let mut cancel_clicked = false;
        let mut open_file: Option<PathBuf> = None;
        let mut privacy_scan_clicked = false;
        let mut privacy_clear_clicked = false;
        let mut privacy_cancel_clicked = false;
        let mut privacy_refresh_clicked = false;
        let mut privacy_categories_changed = false;
        let is_admin = self.is_admin;
        if self.files.tab == FilesTab::Privacy && !self.privacy.detected {
            self.privacy.detect();
        }
        let privacy_busy = self.privacy.busy();
        let active_tab = self.files.tab;
        let files_busy = self.files.busy;
        let dup_checked_count = self.files.dup_checked.len();
        let cache_ready = self
            .files
            .caches
            .iter()
            .filter(|row| {
                row.selected
                    && !(row.cache.requires_admin() && !is_admin)
                    && row.scan.as_ref().is_some_and(|scan| scan.bytes > 0)
            })
            .count();
        let privacy_can_scan = self.privacy.any_selected();
        let privacy_can_clear = self.privacy.clean_ready();
        let privacy_scanning = self.privacy.scanning;
        page_context_menu(ui, "files_page", |ui| match active_tab {
            FilesTab::LargeFiles => {
                if menu_item(ui, "Scan locations", !files_busy).clicked() {
                    scan_clicked = true;
                }
                if menu_item(ui, "Cancel scan", files_busy).clicked() {
                    cancel_clicked = true;
                }
            }
            FilesTab::Duplicates => {
                if menu_item(ui, "Scan for duplicates", !files_busy).clicked() {
                    scan_clicked = true;
                }
                if menu_item(
                    ui,
                    &format!("Delete selected duplicates ({dup_checked_count})…"),
                    dup_checked_count > 0 && !files_busy,
                )
                .clicked()
                {
                    delete_clicked = true;
                }
                if menu_item(ui, "Cancel scan", files_busy).clicked() {
                    cancel_clicked = true;
                }
            }
            FilesTab::Caches => {
                if menu_item(ui, "Scan caches", !files_busy).clicked() {
                    scan_clicked = true;
                }
                if menu_item(
                    ui,
                    &format!("Clear selected caches ({cache_ready})…"),
                    cache_ready > 0 && !files_busy,
                )
                .clicked()
                {
                    clear_clicked = true;
                }
                if menu_item(ui, "Cancel scan", files_busy).clicked() {
                    cancel_clicked = true;
                }
            }
            FilesTab::Privacy => {
                if menu_item(ui, "Scan selected apps", !privacy_busy && privacy_can_scan).clicked() {
                    privacy_scan_clicked = true;
                }
                if menu_item(ui, "Clear selected data…", !privacy_busy && privacy_can_clear)
                    .clicked()
                {
                    privacy_clear_clicked = true;
                }
                if menu_item(ui, "Refresh apps", !privacy_busy).clicked() {
                    privacy_refresh_clicked = true;
                }
                if menu_item(ui, "Cancel scan", privacy_scanning).clicked() {
                    privacy_cancel_clicked = true;
                }
            }
        });

        ui.horizontal(|ui| {
            for (tab, label) in [
                (FilesTab::LargeFiles, "Folder map"),
                (FilesTab::Duplicates, "Duplicate files"),
                (FilesTab::Caches, "App caches"),
                (FilesTab::Privacy, "Privacy cleaner"),
            ] {
                let kind = if self.files.tab == tab {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                };
                if action_button(ui, p, label, kind, true).clicked() && self.files.tab != tab {
                    self.files.tab = tab;
                    self.files.notice = None;
                }
            }
            if self.files.busy || self.privacy.busy() {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
            }
        });
        ui.add_space(10.0);

        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            let can_collapse = self.files.tab == FilesTab::LargeFiles
                && self
                    .files
                    .usage
                    .as_ref()
                    .is_some_and(|usage| !usage.roots.is_empty());
            let scan_collapsed = can_collapse && !self.files.scan_options_open;
            if matches!(self.files.tab, FilesTab::LargeFiles | FilesTab::Duplicates) {
                if can_collapse {
                    ui.horizontal(|ui| {
                        ui.add(Label::new(
                            RichText::new("SCAN LOCATIONS")
                                .font(semibold(10.5))
                                .color(p.faint),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if scan_collapsed { "Change" } else { "Hide" };
                            if action_button(ui, p, label, ButtonKind::Ghost, true)
                                .on_hover_text("Show or hide the drive selector and scan options.")
                                .clicked()
                            {
                                self.files.scan_options_open = !self.files.scan_options_open;
                            }
                        });
                    });
                } else {
                    detail_caption(ui, p, "SCAN LOCATIONS");
                }
                if scan_collapsed {
                    let summary = if let Some(drive) = &self.files.selected_drive {
                        format!("Whole drive: {}", self.files.drive_label(drive))
                    } else {
                        "No drive selected.".to_string()
                    };
                    ui.add(Label::new(RichText::new(summary).size(12.0).color(p.muted)).wrap());
                } else {
                let drives = self.files.drives.clone();
                let drive_enabled = !self.files.busy && !drives.is_empty();
                let selected_text = self
                    .files
                    .selected_drive
                    .as_ref()
                    .map(|drive| self.files.drive_label(drive))
                    .unwrap_or_else(|| {
                        if drives.is_empty() {
                            "No fixed drives".to_string()
                        } else {
                            "None".to_string()
                        }
                    });
                let combo_height =
                    (((drives.len() + 1) as f32) * 40.0 + 24.0).min(420.0);
                let mut chosen_drive = self.files.selected_drive.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.add(Label::new(
                        RichText::new("Whole drive").size(12.5).color(p.muted),
                    ));
                    ui.add_enabled_ui(drive_enabled, |ui| {
                        egui::ComboBox::from_id_salt("files_scan_drive")
                            .selected_text(selected_text)
                            .width(190.0)
                            .height(combo_height)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut chosen_drive, None, "None");
                                for drive in &drives {
                                    ui.selectable_value(
                                        &mut chosen_drive,
                                        Some(drive.clone()),
                                        self.files.drive_label(drive),
                                    );
                                }
                            });
                    });
                });
                if chosen_drive != self.files.selected_drive {
                    self.files.selected_drive = chosen_drive;
                    if !self.files.busy
                        && (self.files.usage.is_some() || self.files.dups.is_some())
                    {
                        self.files.stop_watch();
                        self.files.usage = None;
                        self.files.dups = None;
                        self.files.dup_checked.clear();
                        self.files.large_roots.clear();
                        self.files.usage_expanded.clear();
                        self.files.usage_selected = None;
                        self.files.reset_usage_view();
                        self.files.notice = None;
                        self.files.scan_options_open = true;
                    }
                }
                ui.add(
                    Label::new(
                                                    RichText::new("Pick one whole drive. Right-click a folder to delete it after you confirm; the drive root stays protected. On an NTFS drive, running Ferrite as administrator uses the fast Master File Table (MFT) scan.")
                            .size(11.5)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                }
            }
            if !scan_collapsed {
            match self.files.tab {
                FilesTab::LargeFiles => {
                    ui.horizontal_wrapped(|ui| {
                        if action_button(
                            ui,
                            p,
                            "Scan locations",
                            ButtonKind::Primary,
                            !self.files.busy,
                        )
                        .clicked()
                        {
                            scan_clicked = true;
                        }
                        if self.files.busy
                            && action_button(ui, p, "Cancel", ButtonKind::Secondary, true)
                                .clicked()
                        {
                            cancel_clicked = true;
                        }
                    });
                    ui.add(
                        Label::new(
                            RichText::new("Scans one whole drive at a time and reads metadata only: every file counts toward the folder map, with no minimum file size. Right-click the map for folder actions such as Open folder, Show in File Explorer, Copy folder path, Up one folder, and Delete folder.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                }
                FilesTab::Duplicates => {
                    ui.horizontal_wrapped(|ui| {
                        if action_button(
                            ui,
                            p,
                            "Scan for duplicates",
                            ButtonKind::Primary,
                            !self.files.busy,
                        )
                        .clicked()
                        {
                            scan_clicked = true;
                        }
                        if self.files.busy
                            && action_button(ui, p, "Cancel", ButtonKind::Secondary, true)
                                .clicked()
                        {
                            cancel_clicked = true;
                        }
                        let count = self.files.dup_checked.len();
                        if action_button(
                            ui,
                            p,
                            &format!("Delete selected ({count})"),
                            ButtonKind::Danger,
                            count > 0 && !self.files.busy,
                        )
                        .on_hover_text(
                            "Delete the checked duplicate files after a confirmation. This cannot be undone.",
                        )
                        .clicked()
                        {
                            delete_clicked = true;
                        }
                    });
                    ui.add(
                        Label::new(
                            RichText::new("Files are compared by size and SHA-256 hash. Nothing is deleted until you confirm. The first file in each group is kept.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                }
                FilesTab::Caches => {
                    ui.horizontal_wrapped(|ui| {
                        if action_button(ui, p, "Scan caches", ButtonKind::Primary, !self.files.busy)
                            .clicked()
                        {
                            scan_clicked = true;
                        }
                        let ready = self
                            .files
                            .caches
                            .iter()
                            .filter(|row| {
                                row.selected
                                    && !(row.cache.requires_admin() && !is_admin)
                                    && row.scan.as_ref().is_some_and(|scan| scan.bytes > 0)
                            })
                            .count();
                        if action_button(
                            ui,
                            p,
                            &format!("Clear selected ({ready})"),
                            ButtonKind::Danger,
                            ready > 0 && !self.files.busy,
                        )
                        .on_hover_text("Clear the contents of the scanned cache folders after a confirmation.")
                        .clicked()
                        {
                            clear_clicked = true;
                        }
                    });
                    ui.add(
                        Label::new(
                            RichText::new("Scans installer and app caches first. Select Scan caches, then Clear selected. A cache folder is never deleted, only its contents.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                }
                FilesTab::Privacy => {
                    detail_caption(ui, p, "DATA TO CLEAR");
                    ui.horizontal_wrapped(|ui| {
                        let cache_changed = copper_checkbox(
                            ui,
                            p,
                            &mut self.privacy.cache,
                            !privacy_busy,
                            PrivacyCategory::Cache.name(),
                        )
                        .on_hover_text(PrivacyCategory::Cache.note())
                        .changed();
                        let cookies_changed = copper_checkbox(
                            ui,
                            p,
                            &mut self.privacy.cookies,
                            !privacy_busy,
                            PrivacyCategory::Cookies.name(),
                        )
                        .on_hover_text(PrivacyCategory::Cookies.note())
                        .changed();
                        let history_changed = copper_checkbox(
                            ui,
                            p,
                            &mut self.privacy.history,
                            !privacy_busy,
                            PrivacyCategory::History.name(),
                        )
                        .on_hover_text(PrivacyCategory::History.note())
                        .changed();
                        if cache_changed || cookies_changed || history_changed {
                            privacy_categories_changed = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if action_button(
                            ui,
                            p,
                            "Scan selected apps",
                            ButtonKind::Primary,
                            !privacy_busy && self.privacy.any_selected(),
                        )
                        .clicked()
                        {
                            privacy_scan_clicked = true;
                        }
                        if self.privacy.scanning
                            && action_button(ui, p, "Cancel", ButtonKind::Secondary, true)
                                .clicked()
                        {
                            privacy_cancel_clicked = true;
                        }
                        if action_button(
                            ui,
                            p,
                            "Clear selected data",
                            ButtonKind::Danger,
                            !privacy_busy && self.privacy.clean_ready(),
                        )
                        .on_hover_text(
                            "Clear the scanned cache, cookie, and history data for the selected apps after a confirmation.",
                        )
                        .clicked()
                        {
                            privacy_clear_clicked = true;
                        }
                        if action_button(ui, p, "Refresh apps", ButtonKind::Secondary, !privacy_busy)
                            .on_hover_text(
                                "Check again which catalog apps have data folders on this PC. Clears scan results.",
                            )
                            .clicked()
                        {
                            privacy_refresh_clicked = true;
                        }
                    });
                    ui.add(
                        Label::new(
                            RichText::new("Clears cache, cookies, and history only for apps in the built-in list whose data folders exist on this PC. Scan first: clearing stays disabled until every selected app has a current scan. Close browsers and apps first so cookies and history files are not locked. Clearing cookies signs you out; cleared history cannot be recovered.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                }
            }
            }
        });

        if scan_clicked {
            match self.files.tab {
                FilesTab::LargeFiles => self.start_large_scan(),
                FilesTab::Duplicates => self.start_duplicate_scan(),
                FilesTab::Caches => self.start_cache_scan(),
                FilesTab::Privacy => {}
            }
        }
        if cancel_clicked {
            if let Some(flag) = &self.files.cancel {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if delete_clicked {
            self.files.confirm = Some(FilesConfirm::DeleteDuplicates);
        }
        if clear_clicked {
            self.files.confirm = Some(FilesConfirm::ClearCaches);
        }
        if privacy_categories_changed {
            self.privacy.reset_scans();
        }
        if privacy_scan_clicked {
            self.start_privacy_scan();
        }
        if privacy_clear_clicked {
            self.privacy.confirm_open = true;
        }
        if privacy_cancel_clicked {
            if let Some(flag) = &self.privacy.cancel {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if privacy_refresh_clicked {
            self.privacy.reset_all();
        }

        if let Some(notice) = self.files.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        if self.files.tab == FilesTab::Privacy {
            if let Some(notice) = self.privacy.notice.clone() {
                ui.add_space(10.0);
                banner(ui, p, notice.tone, &notice.text);
            }
        }
        ui.add_space(10.0);
        let mut usage_expanded = self.files.usage_expanded.clone();
        let mut usage_selected = self.files.usage_selected.clone();
        let drives = self.files.drives.clone();
        let drive_labels = self.files.drive_labels.clone();
        let mut selected_drive = self.files.selected_drive.clone();
        let mut drive_changed = false;
        let mut folder_copied = false;
        let mut map_maximized = self.files.map_maximized;
        let mut map_fraction = self.files.map_fraction;
        let mut map_key_target = self.files.map_key_target.clone();
        let mut treemap_cache = std::mem::take(&mut self.files.treemap_cache);
        let mut tree_scroll_selected = self.files.tree_scroll_selected;
        let mut pending_confirm: Option<FilesConfirm> = None;
        let files_busy = self.files.busy;

        // While the scan card is expanded (Change clicked), the results step
        // aside so the options card and its message fit at the minimum window
        // size. Hide brings the pinned map back.
        let pinned_map = self.files.tab == FilesTab::LargeFiles
            && !self.files.scan_options_open
            && self
                .files
                .usage
                .as_ref()
                .is_some_and(|usage| !usage.roots.is_empty());
        if pinned_map {
            if let Some(usage) = self.files.usage.as_ref() {
                let focus_search = ui.input_mut(|input| {
                    input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                });
                let toolbar = usage_toolbar(
                    ui,
                    p,
                    usage,
                    &drives,
                    &drive_labels,
                    &mut selected_drive,
                    files_busy,
                    &mut self.files.usage_search,
                    self.files.usage_revision,
                    focus_search,
                );
                if let Some(path) = toolbar.jump {
                    usage_expand_to(&usage.roots, &path, &mut usage_expanded);
                    usage_selected = Some(path);
                    tree_scroll_selected = true;
                }
                ui.add_space(6.0);
                let content_h = (ui.available_height() - 10.0).max(140.0);
                let splitter_h = 10.0_f32;
                let usable = (content_h - splitter_h).max(120.0);
                let split_usable = (usable - MAP_PANEL_CHROME).max(1.0);
                let min_map_h = (MAP_PANEL_CHROME + MIN_MAP_DRAW_HEIGHT).min(usable);
                let max_map_h = (usable - MIN_TREE_HEIGHT).max(min_map_h).min(usable);
                let (tree_h, map_h) = if map_maximized {
                    (0.0, content_h)
                } else {
                    let shown_map_h = (MAP_PANEL_CHROME + split_usable * map_fraction)
                        .clamp(min_map_h, max_map_h);
                    ((usable - shown_map_h).max(0.0), shown_map_h)
                };
                if !map_maximized {
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, tree_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_height(tree_h);
                            ui.set_max_height(tree_h);
                            let header_top = ui.cursor().top();
                            usage_tree_header(ui, p);
                            let header_h = (ui.cursor().top() - header_top).max(0.0);
                            // Keep the scanned drive row pinned above the
                            // scrolling child rows so the top level stays in view.
                            let root_top = ui.cursor().top();
                            usage_tree_rows(
                                ui,
                                p,
                                usage,
                                &mut usage_selected,
                                &mut usage_expanded,
                                &mut open_file,
                                &mut pending_confirm,
                                files_busy,
                                &mut tree_scroll_selected,
                                true,
                            );
                            let root_h = (ui.cursor().top() - root_top).max(0.0);
                            let rows_h = (tree_h - header_h - root_h).max(0.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), rows_h),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_min_height(rows_h);
                                    ui.set_max_height(rows_h);
                                    ScrollArea::vertical()
                                        .id_salt("files_tree_scroll")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            usage_tree_rows(
                                                ui,
                                                p,
                                                usage,
                                                &mut usage_selected,
                                                &mut usage_expanded,
                                                &mut open_file,
                                                &mut pending_confirm,
                                                files_busy,
                                                &mut tree_scroll_selected,
                                                false,
                                            );
                                        });
                                },
                            );
                        },
                    );
                    let (splitter_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), splitter_h),
                        Sense::hover(),
                    );
                    let splitter = ui.interact(
                        splitter_rect,
                        ui.id().with("files_map_splitter"),
                        Sense::click_and_drag(),
                    );
                    if splitter.hovered() || splitter.dragged() {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
                    }
                    if splitter.dragged() {
                        let delta = splitter.drag_delta().y;
                        if delta != 0.0 {
                            let next = (map_h + delta).clamp(min_map_h, max_map_h);
                            map_fraction =
                                ((next - MAP_PANEL_CHROME) / split_usable).clamp(0.0, 1.0);
                        }
                    }
                    if splitter.double_clicked() {
                        map_fraction = DEFAULT_MAP_FRACTION;
                    }
                    let bar_color = if splitter.dragged() || splitter.hovered() {
                        p.accent_bright
                    } else {
                        p.border_strong
                    };
                    let bar = Rect::from_center_size(splitter_rect.center(), egui::vec2(42.0, 4.0));
                    ui.painter().rect_filled(bar, Rounding::same(2.0), bar_color);
                    let _ = splitter.on_hover_text(
                        "Drag to resize the folder map. Double-click to reset.",
                    );
                }
                let selected_before_panel = usage_selected.clone();
                let panel = usage_map_panel(
                    ui,
                    p,
                    usage,
                    &mut usage_selected,
                    &mut usage_expanded,
                    map_h,
                    &mut treemap_cache,
                    self.files.usage_revision,
                    &mut map_key_target,
                    map_maximized,
                    &mut open_file,
                    !toolbar.search_had_focus,
                    files_busy,
                );
                if panel.toggle_maximize {
                    map_maximized = !map_maximized;
                }
                if panel.copied {
                    folder_copied = true;
                }
                if let Some(confirm) = panel.delete_folder {
                    pending_confirm = Some(confirm);
                }
                if usage_selected != selected_before_panel {
                    tree_scroll_selected = true;
                }
            }
        } else {
        ScrollArea::vertical()
            .id_salt("files_results")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                match self.files.tab {
                    FilesTab::LargeFiles => match self.files.usage.as_ref() {
                        Some(usage) if !usage.roots.is_empty() => centered_message(
                            ui,
                            p,
                            IC_FILES,
                            "Scan options are open",
                            "Pick a drive and select Scan locations, or select Hide to see the current folder map.",
                        ),
                        Some(_) => centered_message(
                            ui,
                            p,
                            IC_FILES,
                            "No drive to show",
                            "The selected drive could not be read. Check the drive and try again.",
                        ),
                        None if self.files.busy => spinner_message(ui, p, "Scanning the drive…"),
                        None => centered_message(
                            ui,
                            p,
                            IC_FILES,
                            "No scan yet",
                            "Pick a whole drive, then select Scan locations to see folder sizes and the folder map.",
                        ),
                    },
                    FilesTab::Duplicates => {
                        let dups = self.files.dups.as_ref();
                        let Some(scan) = dups else {
                            if self.files.busy {
                                spinner_message(ui, p, "Comparing files by size and SHA-256…");
                            } else {
                                centered_message(ui, p, IC_FILES, "No duplicate results yet", "Pick a whole drive, then select Scan for duplicates.");
                            }
                            return;
                        };
                        if scan.groups.is_empty() {
                            centered_message(ui, p, IC_FILES, "No duplicate files found", "Try another drive. Files smaller than 1 KB are skipped.");
                            return;
                        }
                        let mut toggles: Vec<(PathBuf, bool)> = Vec::new();
                        let group_count = scan.groups.len();
                        for group in scan.groups.iter().take(200) {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(Label::new(RichText::new(format!(
                                        "{} copies · {} each · wastes {}",
                                        group.files.len(),
                                        format_bytes(group.size),
                                        format_bytes(group.wasted_bytes())
                                    ))
                                    .font(semibold(13.0))
                                    .color(p.text)));
                                    pill(ui, p, None, &format!("SHA-256 {}", &group.hash[..12.min(group.hash.len())]), p.muted, p.inset);
                                });
                                ui.add_space(4.0);
                                for (index, file) in group.files.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        if index == 0 {
                                            pill(ui, p, Some(IC_CHECK), "Keep", p.success, p.success_bg);
                                        } else {
                                            let mut checked = self.files.dup_checked.contains(&file.path);
                                            if copper_checkbox(ui, p, &mut checked, true, "Delete").changed() {
                                                toggles.push((file.path.clone(), checked));
                                            }
                                        }
                                        ui.add(
                                            Label::new(
                                                RichText::new(file.path.to_string_lossy())
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        )
                                        .on_hover_text(file.path.to_string_lossy().into_owned());
                                    });
                                }
                            });
                            ui.add_space(6.0);
                        }
                        if group_count > 200 {
                            ui.add(Label::new(RichText::new(format!("Showing the largest 200 of {group_count} groups. Check fewer files at a time.")).size(11.5).color(p.muted)));
                        }
                        for (path, checked) in toggles {
                            if checked {
                                self.files.dup_checked.insert(path);
                            } else {
                                self.files.dup_checked.remove(&path);
                            }
                        }
                    }
                    FilesTab::Caches => {
                        let mut rows: Vec<(AppCache, bool, Option<ScanResult>)> = self
                            .files
                            .caches
                            .iter()
                            .map(|row| (row.cache, row.selected, row.scan.clone()))
                            .collect();
                        for (cache, selected, scan) in &mut rows {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    copper_checkbox_named(
                                        ui,
                                        p,
                                        selected,
                                        !cache.requires_admin() || is_admin,
                                        "",
                                        cache.name(),
                                    );
                                    ui.vertical(|ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(Label::new(RichText::new(cache.name()).font(semibold(14.0)).color(p.text)));
                                            if cache.requires_admin() {
                                                if is_admin {
                                                    pill(ui, p, Some(IC_SHIELD), "Administrator", p.info, p.info_bg);
                                                } else {
                                                    pill(ui, p, Some(IC_SHIELD), "Administrator required", p.warning, p.warning_bg);
                                                }
                                            }
                                            match scan {
                                                Some(scan) if scan.missing => {
                                                    pill(ui, p, None, "Not found", p.faint, p.inset);
                                                }
                                                Some(scan) => {
                                                    pill(ui, p, None, &format!("{} · {} files", format_bytes(scan.bytes), scan.files), p.info, p.info_bg);
                                                }
                                                None => {
                                                    pill(ui, p, None, "Not scanned", p.muted, p.inset);
                                                }
                                            }
                                        });
                                        if let Some(root) = cache.root() {
                                            ui.add(Label::new(RichText::new(root.to_string_lossy()).monospace().size(10.5).color(p.faint)).selectable(false).wrap());
                                        }
                                        ui.add(Label::new(RichText::new(cache.note()).size(11.5).color(p.muted)).wrap());
                                    });
                                });
                            });
                            ui.add_space(6.0);
                        }
                        for (index, (_, selected, _)) in rows.into_iter().enumerate() {
                            if let Some(row) = self.files.caches.get_mut(index) {
                                row.selected = selected;
                            }
                        }
                    }
                    FilesTab::Privacy => {
                        if self.privacy.rows.is_empty() {
                            centered_message(
                                ui,
                                p,
                                IC_FILES,
                                "No supported apps found",
                                "Ferrite found no cache or profile folders for the popular apps in its built-in privacy list on this PC.",
                            );
                            return;
                        }
                        let categories = self.privacy.enabled_categories();
                        if categories.is_empty() {
                            centered_message(
                                ui,
                                p,
                                IC_FILES,
                                "Choose what to clear",
                                "Select Cache, Cookies & sign-ins, or Browsing history above, then scan.",
                            );
                            return;
                        }
                        let rows_busy = self.privacy.busy();
                        let mut rows = self.privacy.rows.clone();
                        for row in &mut rows {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_top(|ui| {
                                    copper_checkbox_named(
                                        ui,
                                        p,
                                        &mut row.selected,
                                        !rows_busy,
                                        "",
                                        row.app.name(),
                                    );
                                    ui.vertical(|ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(Label::new(
                                                RichText::new(row.app.name())
                                                    .font(semibold(14.0))
                                                    .color(p.text),
                                            ));
                                            for category in &categories {
                                                if !row.app.supports(*category) {
                                                    continue;
                                                }
                                                match &row.scans[category.index()] {
                                                    Some(scan) if scan.bytes > 0 => {
                                                        pill(
                                                            ui,
                                                            p,
                                                            None,
                                                            &format!(
                                                                "{} {}",
                                                                category.name(),
                                                                format_bytes(scan.bytes)
                                                            ),
                                                            p.info,
                                                            p.info_bg,
                                                        );
                                                    }
                                                    Some(_) => {
                                                        pill(
                                                            ui,
                                                            p,
                                                            None,
                                                            &format!("{}: nothing to clear", category.name()),
                                                            p.muted,
                                                            p.inset,
                                                        );
                                                    }
                                                    None => {
                                                        pill(
                                                            ui,
                                                            p,
                                                            None,
                                                            &format!("{}: not scanned", category.name()),
                                                            p.faint,
                                                            p.inset,
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                        ui.add(
                                            Label::new(
                                                RichText::new(row.app.note())
                                                    .size(11.5)
                                                    .color(p.muted),
                                            )
                                            .wrap(),
                                        );
                                        if let Some(root) = row.app.root_path() {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(root.to_string_lossy())
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(p.faint),
                                                )
                                                .selectable(false)
                                                .wrap(),
                                            );
                                        }
                                    });
                                });
                            });
                            ui.add_space(6.0);
                        }
                        self.privacy.rows = rows;
                    }
                }
            });
        }

        if selected_drive != self.files.selected_drive {
            self.files.selected_drive = selected_drive;
            drive_changed = true;
        }
        self.files.usage_expanded = usage_expanded;
        self.files.usage_selected = usage_selected;
        self.files.map_maximized = map_maximized;
        self.files.map_fraction = map_fraction;
        self.files.map_key_target = map_key_target;
        self.files.treemap_cache = treemap_cache;
        self.files.tree_scroll_selected = tree_scroll_selected;
        if folder_copied {
            self.files.notice = Some(Notice::info("Folder path copied to the clipboard."));
        }
        if let Some(confirm) = pending_confirm {
            if !self.files.busy {
                self.files.confirm = Some(confirm);
            }
        }

        if let Some(path) = open_file {
            if let Err(message) = reveal_in_explorer(&path) {
                self.files.notice = Some(Notice::error(format!(
                    "Could not open the folder: {message}"
                )));
            }
        }
        if drive_changed {
            self.start_large_scan();
        }
    }

    fn files_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(kind) = self.files.confirm.clone() else {
            return;
        };
        let (title, body, items, warning, button_label) = match &kind {
            FilesConfirm::DeleteDuplicates => {
                let paths: Vec<PathBuf> = {
                    let known: HashSet<PathBuf> = self
                        .files
                        .dups
                        .as_ref()
                        .map(|scan| {
                            scan.groups
                                .iter()
                                .flat_map(|group| group.files.iter().skip(1).map(|file| file.path.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.files
                        .dup_checked
                        .iter()
                        .filter(|path| known.contains(*path))
                        .cloned()
                        .collect()
                };
                let bytes: u64 = self
                    .files
                    .dups
                    .as_ref()
                    .map(|scan| {
                        scan.groups
                            .iter()
                            .flat_map(|group| group.files.iter())
                            .filter(|file| self.files.dup_checked.contains(&file.path))
                            .map(|file| file.size)
                            .sum()
                    })
                    .unwrap_or(0);
                (
                    "Delete duplicate files?",
                    format!(
                        "Ferrite will permanently delete {} checked duplicate files ({}). One copy in each group stays in place.",
                        paths.len(),
                        format_bytes(bytes)
                    ),
                    paths
                        .iter()
                        .take(12)
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    "This cannot be undone. Files in use or locked are skipped.",
                    "Delete files",
                )
            }
            FilesConfirm::ClearCaches => {
                let rows: Vec<(AppCache, ScanResult)> = self
                    .files
                    .caches
                    .iter()
                    .filter(|row| {
                        row.selected && !(row.cache.requires_admin() && !self.is_admin)
                    })
                    .filter_map(|row| {
                        row.scan
                            .as_ref()
                            .filter(|scan| scan.bytes > 0)
                            .map(|scan| (row.cache, scan.clone()))
                    })
                    .collect();
                let bytes: u64 = rows.iter().map(|(_, scan)| scan.bytes).sum();
                let items: Vec<String> = rows
                    .iter()
                    .map(|(cache, scan)| {
                        format!(
                            "{} — {} ({})",
                            cache.name(),
                            format_bytes(scan.bytes),
                            cache
                                .root()
                                .map(|root| root.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        )
                    })
                    .collect();
                (
                    "Clear app caches?",
                    format!(
                        "Ferrite will permanently delete the contents of {} selected cache folders ({}). Files in use are skipped.",
                        rows.len(),
                        format_bytes(bytes)
                    ),
                    items,
                    "This cannot be undone. Cache folders are kept, and apps rebuild their files as needed.",
                    "Clear caches",
                )
            }
            FilesConfirm::DeleteFolder { path, size, files } => (
                "Delete this folder?",
                format!(
                    "Ferrite will permanently delete this folder and its contents ({} files, {}).",
                    files,
                    format_bytes(*size)
                ),
                vec![path.to_string_lossy().into_owned()],
                "This cannot be undone. Files in use or locked are skipped. Links are never followed or deleted, and a folder that contains a link stays in place.",
                "Delete folder",
            ),
        };

        let window_title = if matches!(&kind, FilesConfirm::DeleteFolder { .. }) {
            "Confirm folder deletion"
        } else {
            "Confirm file cleanup"
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(window_title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.add(
                    Label::new(RichText::new(title).font(semibold(18.0)).color(p.text)).wrap(),
                );
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    for item in &items {
                        ui.add(
                            Label::new(
                                RichText::new(item)
                                    .monospace()
                                    .size(10.5)
                                    .color(p.text),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                    }
                });
                ui.add_space(8.0);
                ui.add(Label::new(RichText::new(warning).size(12.0).color(p.faint)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, button_label, ButtonKind::Danger, true).clicked() {
                        confirm = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if confirm {
            self.files.confirm = None;
            match kind {
                FilesConfirm::DeleteDuplicates => self.start_duplicate_delete(),
                FilesConfirm::ClearCaches => self.start_cache_clean(),
                FilesConfirm::DeleteFolder { path, .. } => self.start_folder_delete(path),
            }
        } else if cancel || !open {
            self.files.confirm = None;
        }
    }

    fn page_startup(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.startup.loaded {
            self.startup.loaded = true;
            self.refresh_startup();
        }
        let mut refresh_clicked = false;
        let mut context_refresh = false;
        let mut copied_command = false;
        let mut toggle: Option<(String, bool)> = None;
        let mut sort_click: Option<startup::StartupSortKey> = None;
        let startup_loading = self.startup.loading;
        page_context_menu(ui, "startup_page", |ui| {
            if menu_item(ui, "Refresh startup entries", !startup_loading).clicked() {
                context_refresh = true;
            }
        });
        ui.horizontal(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !self.startup.loading)
                .clicked()
            {
                refresh_clicked = true;
            }
            if self.startup.loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(Label::new(
                    RichText::new(format!(
                        "{} startup entr{}",
                        self.startup.entries.len(),
                        if self.startup.entries.len() == 1 { "y" } else { "ies" }
                    ))
                    .size(12.0)
                    .color(p.muted),
                ));
            });
        });
        if refresh_clicked {
            self.refresh_startup();
        }
        ui.add_space(6.0);
        let impact_hint = if self.startup.impact_failed {
            "Impact comes from the local Windows startup performance log (Diagnostics-Performance Event ID 101). The log could not be read, so impact values are hidden."
        } else {
            "Impact comes from the local Windows startup performance log (Diagnostics-Performance Event ID 101). Latest delay is the delay Windows measured for the app; a dash means no event is logged for that entry yet."
        };
        ui.add(
            Label::new(RichText::new(impact_hint).size(11.5).color(p.faint))
            .wrap(),
        );
        if let Some(notice) = self.startup.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        let impact_summaries: HashMap<String, startup::StartupImpactSummary> = self
            .startup
            .entries
            .iter()
            .filter_map(|entry| {
                startup::impact_summary(entry, &self.startup.impact)
                    .map(|summary| (entry.id.clone(), summary))
            })
            .collect();
        let selected = self
            .startup
            .selected_id
            .as_deref()
            .and_then(|id| self.startup.entries.iter().find(|entry| entry.id == id))
            .cloned();
        let mut clicked_id: Option<String> = None;
        let is_admin = self.is_admin;
        let impact_failed = self.startup.impact_failed;

        egui::SidePanel::right("startup_detail_panel")
            .resizable(false)
            .exact_width(330.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(14.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("startup_detail_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(Label::new(
                            RichText::new("Startup entry")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        let Some(entry) = &selected else {
                            ui.add_space(22.0);
                            ui.vertical_centered(|ui| {
                                icon_tile(ui, p, IC_STARTUP, 42.0);
                                ui.add_space(8.0);
                                ui.add(Label::new(RichText::new("Select an entry").font(semibold(15.0)).color(p.text)));
                                ui.add(Label::new(RichText::new("Choose a row in the table to see its command, source, and status.").size(12.0).color(p.muted)).wrap());
                            });
                            return;
                        };
                        ui.add_space(8.0);
                        ui.add(Label::new(RichText::new(&entry.name).font(semibold(18.0)).color(p.text)).wrap());
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            if entry.enabled {
                                pill(ui, p, Some(IC_CHECK), "Enabled", p.success, p.success_bg);
                            } else {
                                pill(ui, p, None, "Disabled", p.muted, p.inset);
                            }
                            pill(ui, p, None, entry.source.label(), p.info, p.info_bg);
                        });
                        ui.add_space(10.0);
                        detail_caption(ui, p, "COMMAND");
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(Label::new(RichText::new(&entry.command).monospace().size(11.0).color(p.text)).wrap());
                        });
                        if let Some(path) = &entry.path {
                            ui.add_space(8.0);
                            detail_caption(ui, p, "FILE");
                            ui.add(Label::new(RichText::new(path.to_string_lossy()).monospace().size(11.0).color(p.muted)).wrap());
                        }
                        ui.add_space(12.0);
                        detail_caption(ui, p, "STARTUP IMPACT");
                        if let Some(summary) = impact_summaries.get(&entry.id) {
                            let latest = summary
                                .latest_ms
                                .map(startup::format_impact_ms)
                                .unwrap_or_else(|| "—".to_string());
                            let average = summary
                                .average_ms
                                .map(startup::format_impact_ms)
                                .unwrap_or_else(|| "—".to_string());
                            let logged = summary
                                .last_logged_unix
                                .map(short_timestamp)
                                .unwrap_or_else(|| "Unknown".to_string());
                            info_row(ui, p, "Latest delay", &latest);
                            info_row(ui, p, "Average delay", &average);
                            info_row(ui, p, "Samples", &summary.samples.to_string());
                            info_row(ui, p, "Last logged", &logged);
                            ui.add_space(2.0);
                            ui.add(Label::new(RichText::new("From the local Windows startup performance log (Event ID 101).").size(11.0).color(p.faint)).wrap());
                        } else if impact_failed {
                            ui.add(Label::new(RichText::new("Startup impact could not be read. Run Ferrite as administrator to read the Windows startup performance log.").size(11.5).color(p.muted)).wrap());
                        } else {
                            ui.add(Label::new(RichText::new("No startup impact event is logged for this entry yet. Windows logs these events after a slow app startup.").size(11.5).color(p.muted)).wrap());
                        }
                        ui.add_space(12.0);
                        let locked = entry.source.requires_admin() && !is_admin;
                        let label = if entry.enabled { "Disable" } else { "Enable" };
                        if action_button(ui, p, label, if entry.enabled { ButtonKind::Secondary } else { ButtonKind::Primary }, !locked).clicked() {
                            toggle = Some((entry.id.clone(), !entry.enabled));
                        }
                        if locked {
                            ui.add_space(4.0);
                            ui.add(Label::new(RichText::new("Administrator required for all-users entries. Use Run as administrator.").size(11.5).color(p.warning)).wrap());
                        }
                        ui.add_space(8.0);
                        ui.add(Label::new(RichText::new("Enable and disable use the same StartupApproved registry values as Task Manager. Ferrite does not delete startup entries.").size(11.0).color(p.faint)).wrap());
                    });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(12.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                if self.startup.entries.is_empty() {
                    if self.startup.loading {
                        spinner_message(ui, p, "Reading startup entries…");
                    } else {
                        centered_message(ui, p, IC_STARTUP, "No startup entries found", "The standard Run keys and Startup folders are empty. Press Refresh to check again.");
                    }
                    return;
                }
                let body_height = (ui.available_height() - 30.0).max(100.0);
                let sort_key = self.startup.sort_key;
                let sort_desc = self.startup.sort_desc;
                let table = TableBuilder::new(ui)
                    .striped(false)
                    .resizable(true)
                    .sense(Sense::click())
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::initial(118.0).at_least(76.0).clip(true))
                    .column(Column::initial(126.0).at_least(88.0).clip(true))
                    .column(Column::initial(62.0).at_least(56.0).clip(true))
                    .column(Column::initial(82.0).at_least(64.0).clip(true))
                    .column(Column::remainder().at_least(90.0).clip(true))
                    .auto_shrink([false, false])
                    .max_scroll_height(body_height)
                    .header(28.0, |mut header| {
                        header.col(|ui| {
                            if sort_header(
                                ui,
                                p,
                                "Name",
                                sort_key == startup::StartupSortKey::Name,
                                sort_desc,
                            ) {
                                sort_click = Some(startup::StartupSortKey::Name);
                            }
                        });
                        header.col(|ui| {
                            if sort_header(
                                ui,
                                p,
                                "Source",
                                sort_key == startup::StartupSortKey::Source,
                                sort_desc,
                            ) {
                                sort_click = Some(startup::StartupSortKey::Source);
                            }
                        });
                        header.col(|ui| {
                            if sort_header(
                                ui,
                                p,
                                "Status",
                                sort_key == startup::StartupSortKey::Status,
                                sort_desc,
                            ) {
                                sort_click = Some(startup::StartupSortKey::Status);
                            }
                        });
                        header.col(|ui| {
                            if sort_header(
                                ui,
                                p,
                                "Impact",
                                sort_key == startup::StartupSortKey::Impact,
                                sort_desc,
                            ) {
                                sort_click = Some(startup::StartupSortKey::Impact);
                            }
                        });
                        header.col(|ui| {
                            if sort_header(
                                ui,
                                p,
                                "Command",
                                sort_key == startup::StartupSortKey::Command,
                                sort_desc,
                            ) {
                                sort_click = Some(startup::StartupSortKey::Command);
                            }
                        });
                    });
                let entries = &self.startup.entries;
                let indices = startup::sort_indices_with_impact(
                    entries,
                    sort_key,
                    sort_desc,
                    &impact_summaries,
                );
                table.body(|body| {
                    body.rows(31.0, indices.len(), |mut row| {
                        let entry = &entries[indices[row.index()]];
                        row.set_selected(self.startup.selected_id.as_deref() == Some(entry.id.as_str()));
                        row.col(|ui| {
                            ui.add(Label::new(RichText::new(&entry.name).size(12.5).color(p.text)).truncate().selectable(false)).on_hover_text(entry.name.as_str());
                        });
                        row.col(|ui| {
                            ui.add(Label::new(RichText::new(entry.source.label()).size(11.5).color(p.muted)).truncate().selectable(false)).on_hover_text(entry.source.label());
                        });
                        row.col(|ui| {
                            let (text, color) = if entry.enabled { ("Enabled", p.success) } else { ("Disabled", p.faint) };
                            ui.add(Label::new(RichText::new(text).size(12.0).color(color)).truncate().selectable(false));
                        });
                        row.col(|ui| {
                            match impact_summaries.get(&entry.id).and_then(|summary| {
                                summary.latest_ms.map(|latest| (latest, summary))
                            }) {
                                Some((latest, summary)) => {
                                    let color = if latest >= 3_000 {
                                        p.warning
                                    } else if latest >= 1_000 {
                                        p.text
                                    } else {
                                        p.muted
                                    };
                                    let hover = format!(
                                        "Latest delay {} · Average {} · {} sample{} · Last logged {}",
                                        startup::format_impact_ms(latest),
                                        summary.average_ms.map(startup::format_impact_ms).unwrap_or_else(|| "—".to_string()),
                                        summary.samples,
                                        if summary.samples == 1 { "" } else { "s" },
                                        summary.last_logged_unix.map(short_timestamp).unwrap_or_else(|| "unknown".to_string())
                                    );
                                    ui.add(Label::new(RichText::new(startup::format_impact_ms(latest)).size(12.0).color(color)).truncate().selectable(false)).on_hover_text(hover);
                                }
                                None => {
                                    ui.add(Label::new(RichText::new("—").size(12.0).color(p.faint)).selectable(false))
                                        .on_hover_text(if impact_failed {
                                            "Startup impact could not be read."
                                        } else {
                                            "No startup impact event is logged for this entry yet."
                                        });
                                }
                            }
                        });
                        row.col(|ui| {
                            ui.add(Label::new(RichText::new(&entry.command).monospace().size(11.0).color(p.muted)).truncate().selectable(false)).on_hover_text(entry.command.as_str());
                        });
                        let locked = entry.source.requires_admin() && !is_admin;
                        let response = row.response();
                        if response.clicked() || response.secondary_clicked() {
                            clicked_id = Some(entry.id.clone());
                        }
                        let _ = response.context_menu(|ui| {
                            let label = if entry.enabled { "Disable" } else { "Enable" };
                            let toggle_item = menu_item(ui, label, !locked);
                            if locked {
                                toggle_item.on_disabled_hover_text(
                                    "This all-users entry needs Administrator rights. Use Run as administrator.",
                                );
                            } else if toggle_item.clicked() {
                                toggle = Some((entry.id.clone(), !entry.enabled));
                            }
                            if menu_item(ui, "Copy command", true).clicked() {
                                ui.ctx().copy_text(entry.command.clone());
                                copied_command = true;
                            }
                        });
                    });
                });
            });

        if let Some(key) = sort_click {
            if self.startup.sort_key == key {
                self.startup.sort_desc = !self.startup.sort_desc;
            } else {
                self.startup.sort_key = key;
                self.startup.sort_desc = !matches!(key, startup::StartupSortKey::Name);
            }
        }
        if let Some(id) = clicked_id {
            self.startup.selected_id = Some(id);
        }
        if let Some((id, enable)) = toggle {
            if let Some(entry) = self.startup.entries.iter_mut().find(|entry| entry.id == id) {
                match startup::set_startup_enabled(entry, enable) {
                    Ok(()) => {
                        entry.enabled = enable;
                        self.startup.notice = Some(Notice::success(format!(
                            "{} was {}.",
                            entry.name,
                            if enable { "enabled" } else { "disabled" }
                        )));
                    }
                    Err(message) => self.startup.notice = Some(Notice::error(message)),
                }
            }
        }
        if context_refresh {
            self.refresh_startup();
        }
        if copied_command {
            self.startup.notice = Some(Notice::info("Command copied to the clipboard."));
        }
    }

    fn page_disks(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.disks.loaded {
            self.disks.loaded = true;
            self.start_disk_scan();
        }
        let loading = self.disks.loading;
        let disks = self.disks.disks.clone();
        let selected_number = self.disks.selected;
        let selected_disk = selected_number
            .and_then(|number| disks.iter().find(|disk| disk.number == number))
            .or_else(|| disks.first())
            .cloned();
        let is_admin = self.is_admin;
        let maint_running = self.disks.maintenance.rx.is_some();
        let mut refresh_clicked = false;
        let mut launch: Option<DiskTool> = None;
        let mut copy_notice: Option<String> = None;
        let mut request_maint: Option<DiskMaintenanceConfirm> = None;

        page_context_menu(ui, "disks_page", |ui| {
            if menu_item(ui, "Refresh drive data", !loading).clicked() {
                refresh_clicked = true;
            }
            if menu_item(ui, "Copy selected drive summary", selected_disk.is_some()).clicked() {
                if let Some(disk) = &selected_disk {
                    ui.ctx().copy_text(disk::disk_report_text(disk));
                    copy_notice = Some("Drive summary copied to the clipboard.".to_string());
                }
            }
            if menu_item(ui, "Copy all drives summary", !disks.is_empty()).clicked() {
                ui.ctx().copy_text(disk::all_disks_report_text(&disks));
                copy_notice = Some("All drive summaries copied to the clipboard.".to_string());
            }
            if let Some(disk) = &selected_disk {
                if !disk.drive_letters.is_empty() && disk::volume_action(disk).is_some() {
                    ui.separator();
                    volume_action_menu_items(ui, disk, is_admin, maint_running, &mut request_maint);
                }
            }
            ui.separator();
            for tool in [DiskTool::DiskManagement, DiskTool::OptimizeDrives] {
                if menu_item(ui, &format!("Open {}", tool.label()), true).clicked() {
                    launch = Some(tool);
                }
            }
        });

        ui.horizontal(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !loading).clicked() {
                refresh_clicked = true;
            }
            if loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(
                    RichText::new("Reading drive health…")
                        .size(12.0)
                        .color(p.muted),
                ));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(ui, p, "Optimize Drives", ButtonKind::Secondary, true).clicked() {
                    launch = Some(DiskTool::OptimizeDrives);
                }
                if action_button(ui, p, "Disk Management", ButtonKind::Secondary, true).clicked() {
                    launch = Some(DiskTool::DiskManagement);
                }
            });
        });
        if refresh_clicked {
            self.start_disk_scan();
        }
        if let Some(tool) = launch {
            match tool.launch() {
                Ok(()) => self.disks.notice = None,
                Err(message) => self.disks.notice = Some(Notice::error(message)),
            }
        }
        if let Some(message) = copy_notice {
            self.disks.notice = Some(Notice::info(message));
        }
        if let Some(notice) = self.disks.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        if !is_admin {
            ui.add_space(8.0);
            banner(
                ui,
                p,
                Tone::Info,
                "Defragment and Trim need Administrator rights. Use Run as administrator in the sidebar.",
            );
        }
        let mut stop_maint = false;
        let mut dismiss_maint = false;
        if let Some(job) = &self.disks.maintenance.job {
            ui.add_space(8.0);
            card(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    if job.running {
                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    }
                    let title = if job.running {
                        job.action.progress_label(&job.letter)
                    } else {
                        format!("{} {}", job.action.label(), job.letter)
                    };
                    ui.add(
                        Label::new(RichText::new(title).font(semibold(13.5)).color(p.text))
                            .selectable(false),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if job.running {
                            let label = if job.stopping { "Stopping…" } else { "Stop" };
                            if action_button(
                                ui,
                                p,
                                label,
                                ButtonKind::Secondary,
                                !job.stopping,
                            )
                            .clicked()
                            {
                                stop_maint = true;
                            }
                        } else if action_button(
                            ui,
                            p,
                            "Dismiss",
                            ButtonKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            dismiss_maint = true;
                        }
                    });
                });
                if let Some(preview) = disk::defrag_command_preview(&job.letter, job.action) {
                    ui.add(
                        Label::new(RichText::new(preview).monospace().size(10.5).color(p.faint))
                            .selectable(false)
                            .wrap(),
                    );
                }
                ui.add_space(4.0);
                if job.log.is_empty() {
                    ui.add(
                        Label::new(
                            RichText::new("Starting defrag.exe…")
                                .size(11.5)
                                .color(p.muted),
                        )
                        .selectable(false),
                    );
                } else {
                    inset_frame(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt("disk_maint_log")
                            .max_height(140.0)
                            .stick_to_bottom(true)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for line in &job.log {
                                    ui.add(
                                        Label::new(
                                            RichText::new(line)
                                                .monospace()
                                                .size(10.5)
                                                .color(p.text),
                                        )
                                        .selectable(false)
                                        .wrap(),
                                    );
                                }
                            });
                    });
                }
            });
        }
        if stop_maint {
            self.stop_disk_maintenance();
        }
        if dismiss_maint {
            if let Some(job) = &self.disks.maintenance.job {
                if !job.running {
                    self.disks.maintenance.job = None;
                }
            }
        }
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new("Reads drive details, temperature, NVMe health logs, and ATA S.M.A.R.T. data straight from Windows. Nothing leaves this PC. Some USB bridges and S.M.A.R.T. thresholds need administrator rights. Defragment and Trim run Windows' own defrag.exe and need administrator rights.")
                    .size(11.5)
                    .color(p.faint),
            )
            .wrap(),
        );
        ui.add_space(10.0);

        let loading_now = self.disks.loading;
        if disks.is_empty() {
            if loading_now {
                spinner_message(ui, p, "Reading drives and health data…");
            } else {
                centered_message(
                    ui,
                    p,
                    IC_DISK,
                    "No drives found",
                    "Windows did not return any physical drives. Press Refresh to try again.",
                );
            }
            return;
        }

        let mut select: Option<u32> = None;
        let mut card_copy: Option<String> = None;
        let mut card_refresh = false;
        let mut card_maint: Option<DiskMaintenanceConfirm> = None;

        egui::SidePanel::left("disk_list_panel")
            .resizable(false)
            .exact_width(256.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(10.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(Label::new(
                        RichText::new("DRIVES")
                            .font(semibold(10.5))
                            .color(p.faint),
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(Label::new(
                            RichText::new(format!("{} found", disks.len()))
                                .size(11.0)
                                .color(p.faint),
                        ));
                    });
                });
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("disk_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        for disk in &disks {
                            let is_selected = selected_number == Some(disk.number);
                            let inner = egui::Frame::none()
                                .fill(if is_selected { p.selection } else { p.inset })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if is_selected { p.accent } else { p.border },
                                ))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(Margin::same(9.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!("Disk {}", disk.number))
                                                    .font(semibold(10.0))
                                                    .color(p.faint),
                                            )
                                            .selectable(false),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let (fg, bg) = disk_health_colors(disk.health, p);
                                            pill(
                                                ui,
                                                p,
                                                Some(disk_health_icon(disk.health)),
                                                disk.health.label(),
                                                fg,
                                                bg,
                                            );
                                        });
                                    });
                                    ui.add_space(1.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(&disk.model)
                                                .font(semibold(12.5))
                                                .color(p.text),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                    let mut line = Vec::new();
                                    if !disk.drive_letters.is_empty() {
                                        line.push(disk.drive_letters.join(" "));
                                    }
                                    if let Some(capacity) = disk.capacity_bytes {
                                        line.push(format_bytes(capacity));
                                    }
                                    line.push(disk.bus.to_string());
                                    if disk.media != disk::MediaKind::Unknown {
                                        line.push(disk.media.label().to_string());
                                    }
                                    ui.add(
                                        Label::new(
                                            RichText::new(line.join(" · "))
                                                .size(11.0)
                                                .color(p.muted),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                    let mut status = match disk.temperature_c {
                                        Some(temperature) => format!("{temperature} °C"),
                                        None => "Temp —".to_string(),
                                    };
                                    if let Some(hours) = disk.power_on_hours {
                                        status.push_str(&format!(
                                            " · {} h",
                                            disk::group_digits(hours)
                                        ));
                                    }
                                    ui.add(
                                        Label::new(RichText::new(status).size(11.0).color(
                                            if disk_temperature_is_hot(disk) {
                                                disk_temperature_color(disk, p)
                                            } else {
                                                p.muted
                                            },
                                        ))
                                        .selectable(false),
                                    );
                                });
                            let response = ui.interact(
                                inner.response.rect,
                                ui.id().with(("disk_card", disk.number)),
                                Sense::click(),
                            );
                            if response.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if response.clicked() || response.secondary_clicked() {
                                select = Some(disk.number);
                            }
                            let _ = response.context_menu(|ui| {
                                if menu_item(ui, "Copy drive summary", true).clicked() {
                                    ui.ctx().copy_text(disk::disk_report_text(disk));
                                    card_copy = Some(format!(
                                        "Disk {} summary copied to the clipboard.",
                                        disk.number
                                    ));
                                }
                                if menu_item(ui, "Refresh drive data", !loading_now).clicked() {
                                    card_refresh = true;
                                }
                                if !disk.drive_letters.is_empty()
                                    && disk::volume_action(disk).is_some()
                                {
                                    ui.separator();
                                    volume_action_menu_items(
                                        ui,
                                        disk,
                                        is_admin,
                                        maint_running,
                                        &mut card_maint,
                                    );
                                }
                            });
                            ui.add_space(6.0);
                        }
                    });
            });

        let mut detail_maint: Option<DiskMaintenanceConfirm> = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(14.0))
                    .shadow(p.card_shadow()),
            )
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("disk_detail_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if let Some(disk) = &selected_disk {
                            let history_entry = self
                                .disks
                                .history
                                .iter()
                                .find(|entry| entry.disk_number == disk.number)
                                .cloned();
                            let mut maint_ui = DiskMaintUi {
                                is_admin,
                                running: maint_running,
                                request: &mut detail_maint,
                            };
                            disk_detail_ui(
                                ui,
                                p,
                                disk,
                                history_entry.as_ref(),
                                &mut self.disks.history_metric,
                                &mut maint_ui,
                            );
                        } else {
                            centered_message(
                                ui,
                                p,
                                IC_DISK,
                                "Select a drive",
                                "Choose a drive on the left to see its health details.",
                            );
                        }
                    });
            });

        if let Some(number) = select {
            self.disks.selected = Some(number);
        }
        if let Some(message) = card_copy {
            self.disks.notice = Some(Notice::info(message));
        }
        if let Some(request) = request_maint.or(card_maint).or(detail_maint) {
            self.disks.maintenance.confirm = Some(request);
        }
        if card_refresh {
            self.start_disk_scan();
        }
    }

    fn page_security(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.security.loaded && !self.security.loading {
            self.security.loaded = true;
            self.start_security_scan();
        }
        let loading = self.security.loading;
        let checks = self.security.checks.clone();
        let has_checks = !checks.is_empty();
        let mut refresh_clicked = false;
        let mut copy_clicked = false;
        let mut run_scan = false;
        let mut stop_waiting = false;
        let admin = self.is_admin;
        let scan_running = self.security.quick_scan_running;
        let scan_stopping = self.security.quick_scan_stopping;
        let mut exclusion_pick = false;
        let mut exclusion_load = false;
        let mut exclusion_add: Option<String> = None;
        let mut exclusion_remove: Option<String> = None;
        if admin
            && !self.security.exclusion_loaded
            && !self.security.exclusion_loading
            && !self.security.exclusion_busy
        {
            self.security.exclusion_loaded = true;
            self.start_exclusions_load();
        }

        page_context_menu(ui, "security_page", |ui| {
            let refresh = menu_item(ui, "Refresh security checks", !loading);
            let refresh = if loading {
                refresh.on_disabled_hover_text("The security check is still running.")
            } else {
                refresh
            };
            if refresh.clicked() {
                refresh_clicked = true;
            }
            let copy = menu_item(ui, "Copy security summary", has_checks);
            let copy = if has_checks {
                copy
            } else {
                copy.on_disabled_hover_text("No check results yet. Refresh the checks first.")
            };
            if copy.clicked() {
                ui.ctx().copy_text(security::report_text(&checks));
                copy_clicked = true;
            }
        });

        ui.horizontal_wrapped(|ui| {
            let refresh = action_button(ui, p, "Refresh", ButtonKind::Secondary, !loading);
            let refresh = if loading {
                refresh.on_disabled_hover_text("The security check is still running.")
            } else {
                refresh
            };
            if refresh.clicked() {
                refresh_clicked = true;
            }
            let copy = action_button(ui, p, "Copy summary", ButtonKind::Secondary, has_checks);
            let copy = if has_checks {
                copy
            } else {
                copy.on_disabled_hover_text("No check results yet.")
            };
            if copy.clicked() {
                ui.ctx().copy_text(security::report_text(&checks));
                copy_clicked = true;
            }
            if loading && has_checks {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(
                    Label::new(
                        RichText::new("Refreshing security checks…")
                            .size(12.0)
                            .color(p.muted),
                    ),
                );
            }
        });
        if refresh_clicked {
            self.start_security_scan();
        }
        if copy_clicked {
            self.security.notice = Some(Notice::info("Security summary copied to the clipboard."));
        }
        if let Some(notice) = self.security.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new("Checks these Windows settings on this PC: Microsoft Defender, Windows Firewall, Remote Desktop, SMBv1, User Account Control, Secure Boot, Windows Update, and drive encryption. Setting checks only read them and use no network. A quick scan runs only when you click Run quick scan. The Game Folder Defender Exclusion card below can add or remove one folder you choose after confirmation. Quick scans, exclusions, and BitLocker status need Administrator rights.")
                    .size(11.5)
                    .color(p.faint),
            )
            .wrap(),
        );
        ui.add_space(10.0);

        let mut exclusion_input = self.security.exclusion_input.clone();
        let exclusions = self.security.exclusions.clone();
        let exclusion_loading = self.security.exclusion_loading;
        let exclusion_busy = self.security.exclusion_busy;
        let exclusion_notice = self.security.exclusion_notice.clone();
        let exclusion_pick_running = self.security.exclusion_pick_rx.is_some();
        ScrollArea::vertical()
            .id_salt("security_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if has_checks {
                let (good, attention, unknown) = security::counts(&checks);
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("Security overview")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let (good_fg, good_bg) = if good > 0 {
                            (p.success, p.success_bg)
                        } else {
                            (p.muted, p.inset)
                        };
                        let (attention_fg, attention_bg) = if attention > 0 {
                            (p.warning, p.warning_bg)
                        } else {
                            (p.muted, p.inset)
                        };
                        let (unknown_fg, unknown_bg) = if unknown > 0 {
                            (p.info, p.info_bg)
                        } else {
                            (p.muted, p.inset)
                        };
                        pill(
                            ui,
                            p,
                            Some(IC_CHECK),
                            &format!("{good} good"),
                            good_fg,
                            good_bg,
                        );
                        pill(
                            ui,
                            p,
                            Some(IC_WARN),
                            &format!("{attention} need attention"),
                            attention_fg,
                            attention_bg,
                        );
                        pill(
                            ui,
                            p,
                            Some(IC_INFO),
                            &format!("{unknown} unknown"),
                            unknown_fg,
                            unknown_bg,
                        );
                    });
                    ui.add_space(6.0);
                    ui.add(
                        Label::new(
                            RichText::new("Counts include every check below. Review any protection marked Off or Disabled, and any item marked Unknown. This page checks selected settings; it is not a full security audit.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(10.0);
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Microsoft Defender quick scan")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        if !admin {
                            pill(
                                ui,
                                p,
                                Some(IC_SHIELD),
                                "Administrator required",
                                p.warning,
                                p.warning_bg,
                            );
                        }
                    });
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new("Starts a Microsoft Defender quick scan of common malware locations. It runs only when you click the button and can take several minutes. You can keep using Ferrite while it runs; the checks above refresh when it finishes.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if scan_running {
                            let stop = action_button(
                                ui,
                                p,
                                if scan_stopping { "Stopping…" } else { "Stop waiting" },
                                ButtonKind::Secondary,
                                !scan_stopping,
                            )
                            .on_hover_text(
                                "Stops waiting for the quick scan. Microsoft Defender may still finish the scan in the background.",
                            );
                            if stop.clicked() {
                                stop_waiting = true;
                            }
                            ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new(if scan_stopping {
                                    "Stopping…"
                                } else {
                                    "Scanning with Microsoft Defender…"
                                })
                                .size(12.0)
                                .color(p.muted),
                            ));
                        } else {
                            let run = action_button(ui, p, "Run quick scan", ButtonKind::Primary, admin);
                            let run = if admin {
                                run.on_hover_text(
                                    "Asks Microsoft Defender to run a quick scan. Needs Administrator rights.",
                                )
                            } else {
                                run.on_disabled_hover_text(
                                    "Run Ferrite as administrator to run a Microsoft Defender quick scan.",
                                )
                            };
                            if run.clicked() {
                                run_scan = true;
                            }
                            if !admin {
                                ui.add(
                                    Label::new(
                                        RichText::new("Run Ferrite as administrator from the sidebar to enable quick scans.")
                                            .size(11.5)
                                            .color(p.warning),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    });
                });
                } else {
                    if loading {
                        spinner_message(ui, p, "Checking security settings…");
                    } else {
                        centered_message(
                            ui,
                            p,
                            IC_SHIELD,
                            "No security results",
                            "Press Refresh to read the security settings on this PC. You can still manage the Defender exclusion below.",
                        );
                    }
                    ui.add_space(10.0);
                }
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Game Folder Defender Exclusion")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        pill(ui, p, Some(IC_SHIELD), "User-selected", p.info, p.info_bg);
                        if !admin {
                            pill(
                                ui,
                                p,
                                Some(IC_SHIELD),
                                "Administrator required",
                                p.warning,
                                p.warning_bg,
                            );
                        }
                    });
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new("Adds one folder you choose to Microsoft Defender's exclusion list. Defender will skip scanning files in that folder, so only pick a game folder you trust. Ferrite never adds wildcards or whole drives, and this is the only control on this page that changes a Windows security setting.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    if let Some(notice) = &exclusion_notice {
                        ui.add_space(8.0);
                        banner(ui, p, notice.tone, &notice.text);
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled(
                            !exclusion_busy && !exclusion_pick_running,
                            egui::TextEdit::singleline(&mut exclusion_input)
                                .hint_text("C:\\Games\\My Game")
                                .desired_width(360.0),
                        );
                        let pick_label = if exclusion_pick_running {
                            "Opening folder picker…"
                        } else {
                            "Browse…"
                        };
                        if action_button(
                            ui,
                            p,
                            pick_label,
                            ButtonKind::Secondary,
                            !exclusion_busy && !exclusion_pick_running,
                        )
                        .on_hover_text("Opens the native Windows folder picker. Pick the game folder you want Defender to skip.")
                        .clicked()
                        {
                            exclusion_pick = true;
                        }
                        let can_add = admin
                            && !exclusion_busy
                            && !exclusion_pick_running
                            && !exclusion_input.trim().is_empty();
                        let add_hint = if !admin {
                            "Run Ferrite as administrator to change Defender exclusions."
                        } else if exclusion_input.trim().is_empty() {
                            "Choose a game folder first."
                        } else {
                            "Asks for confirmation, then runs Add-MpPreference for this exact user-selected folder."
                        };
                        let add = action_button(ui, p, "Add exclusion", ButtonKind::Primary, can_add);
                        let add = if can_add {
                            add.on_hover_text(add_hint)
                        } else {
                            add.on_disabled_hover_text(add_hint)
                        };
                        if add.clicked() {
                            exclusion_add = Some(exclusion_input.trim().to_string());
                        }
                        if exclusion_busy {
                            ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new("Talking to Microsoft Defender…")
                                    .size(12.0)
                                    .color(p.muted),
                            ));
                        }
                    });
                    ui.add_space(8.0);
                    if !admin {
                        ui.add(
                            Label::new(
                                RichText::new("Run Ferrite as administrator to view or manage Defender exclusions. The folder picker still works, but adding or removing an exclusion needs Administrator rights.")
                                    .size(11.5)
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(Label::new(
                                RichText::new("Current Defender exclusions")
                                    .font(semibold(12.5))
                                    .color(p.text_soft),
                            ));
                            if exclusion_loading {
                                ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                            }
                            if action_button(
                                ui,
                                p,
                                "Refresh exclusions",
                                ButtonKind::Ghost,
                                !exclusion_loading && !exclusion_busy,
                            )
                            .clicked()
                            {
                                exclusion_load = true;
                            }
                        });
                        ui.add_space(4.0);
                        if exclusion_loading && exclusions.is_empty() {
                            ui.add(Label::new(
                                RichText::new("Reading Defender exclusions…")
                                    .size(11.5)
                                    .color(p.muted),
                            ));
                        } else if exclusions.is_empty() {
                            ui.add(Label::new(
                                RichText::new("No Defender exclusions are configured.")
                                    .size(11.5)
                                    .color(p.faint),
                            ));
                        } else {
                            for path in &exclusions {
                                inset_frame(ui, p, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.add(
                                        Label::new(
                                            RichText::new(path)
                                                .monospace()
                                                .size(10.5)
                                                .color(p.text_soft),
                                        )
                                        .selectable(false)
                                        .wrap(),
                                    );
                                    ui.add_space(4.0);
                                    let remove = action_button(
                                        ui,
                                        p,
                                        "Remove…",
                                        ButtonKind::Secondary,
                                        !exclusion_busy,
                                    );
                                    if remove.clicked() {
                                        exclusion_remove = Some(path.clone());
                                    }
                                });
                                ui.add_space(5.0);
                            }
                        }
                    }
                });
                ui.add_space(10.0);
                for category in security::SecurityCategory::ALL {
                    let rows: Vec<&security::SecurityCheck> = checks
                        .iter()
                        .filter(|check| check.category == category)
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(Label::new(
                            RichText::new(category.label())
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        ui.add_space(6.0);
                        for (index, check) in rows.iter().enumerate() {
                            if index > 0 {
                                ui.add_space(7.0);
                                ui.separator();
                                ui.add_space(7.0);
                            }
                            let (fg, bg) = security_colors(check.state, p);
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&check.title)
                                            .font(semibold(13.5))
                                            .color(p.text),
                                    )
                                    .selectable(false),
                                );
                                pill(
                                    ui,
                                    p,
                                    Some(security_icon(check.state)),
                                    &check.value,
                                    fg,
                                    bg,
                                );
                            });
                            ui.add_space(2.0);
                            ui.add(
                                Label::new(RichText::new(&check.detail).size(12.0).color(p.muted))
                                    .wrap(),
                            );
                        }
                    });
                    ui.add_space(10.0);
                }
            });
        self.security.exclusion_input = exclusion_input;
        if exclusion_pick {
            self.start_exclusion_pick();
        }
        if exclusion_load {
            self.security.exclusion_loaded = true;
            self.start_exclusions_load();
        }
        if let Some(path) = exclusion_add {
            self.security.exclusion_confirm = Some(ExclusionConfirm::Add(path));
        }
        if let Some(path) = exclusion_remove {
            self.security.exclusion_confirm = Some(ExclusionConfirm::Remove(path));
        }
        if run_scan {
            self.start_quick_scan();
        }
        if stop_waiting {
            self.stop_quick_scan();
        }
    }

    fn page_hardware(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.hardware.loaded && !self.hardware.loading {
            self.hardware.loaded = true;
            self.start_hardware_scan();
        }
        let loading = self.hardware.loading;
        let checks = self.hardware.checks.clone();
        let mut refresh_clicked = false;
        page_context_menu(ui, "hardware_page", |ui| {
            if menu_item(ui, "Refresh hardware checks", !loading).clicked() {
                refresh_clicked = true;
            }
        });

        ui.horizontal_wrapped(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !loading).clicked() {
                refresh_clicked = true;
            }
            if loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(
                    RichText::new("Running read-only hardware checks…")
                        .size(12.0)
                        .color(p.muted),
                ));
            }
        });
        if let Some(notice) = self.hardware.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new("Read-only hardware audit. Ferrite reads Windows and firmware status but does not change BIOS, hardware, or Windows settings on this page. Results that Windows cannot report show as Unable to verify.")
                    .size(11.5)
                    .color(p.faint),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        if refresh_clicked {
            self.start_hardware_scan();
        }

        let mut open_url: Option<String> = None;
        ScrollArea::vertical()
            .id_salt("hardware_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if checks.is_empty() {
                    if loading {
                        spinner_message(ui, p, "Running read-only hardware checks…");
                    } else {
                        centered_message(
                            ui,
                            p,
                            IC_RAM,
                            "No hardware results",
                            "Press Refresh to run the read-only hardware checks.",
                        );
                    }
                    return;
                }
                for check in &checks {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.add(Label::new(
                                RichText::new(&check.title)
                                    .font(semibold(15.5))
                                    .color(p.text),
                            ));
                            let (fg, bg, icon) = hardware_badge_style(check.badge, p);
                            pill(ui, p, Some(icon), check.badge.label(), fg, bg);
                        });
                        ui.add_space(4.0);
                        ui.add(
                            Label::new(
                                RichText::new(&check.summary)
                                    .size(13.0)
                                    .color(p.text_soft),
                            )
                            .wrap(),
                        );
                        if !check.detail.trim().is_empty() {
                            ui.add_space(5.0);
                            inset_frame(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new(&check.detail)
                                            .size(11.5)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        if let Some(tip) = &check.tip {
                            ui.add_space(6.0);
                            egui::CollapsingHeader::new(
                                RichText::new(
                                    "BIOS tip: enable Above 4G Decoding and Resizable BAR",
                                )
                                .font(semibold(12.5))
                                .color(p.text),
                            )
                            .id_salt(format!("hardware_tip_{}", check.id))
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(tip).size(12.0).color(p.muted),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        if let Some(url) = &check.action_url {
                            ui.add_space(6.0);
                            let open = action_button(
                                ui,
                                p,
                                "Open display settings",
                                ButtonKind::Primary,
                                true,
                            )
                            .on_hover_text(
                                "Opens Windows Settings for advanced display settings. If that page is unavailable, Ferrite opens the main Display page.",
                            );
                            if open.clicked() {
                                open_url = Some(url.clone());
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
            });
        if let Some(url) = open_url {
            let result = if url == hardware_checks::DISPLAY_SETTINGS_ADVANCED_URL {
                open_display_settings_advanced()
            } else {
                open_windows_target(&url)
            };
            self.hardware.notice = Some(match result {
                Ok(()) => Notice::info("Opened Windows display settings."),
                Err(message) => Notice::error(message),
            });
        }
    }

    fn page_tweaks(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.tweaks.loaded && !self.tweaks.loading {
            self.tweaks.loaded = true;
            self.start_tweaks_load();
        }
        let admin = self.is_admin;
        let busy = self.tweaks.busy();
        let loading = self.tweaks.loading;
        let protections = self.tweaks.protection.clone();
        let laptop = self.tweaks.laptop;
        let active_tab = self.tweaks.tab;
        let states = self.tweaks.states.clone();
        let activity = self.tweaks.activity.clone();
        let plans = self.tweaks.plans.clone();
        let plans_error = self.tweaks.plans_error.clone();
        let explorer_needed = self.tweaks.explorer_restart_needed;
        let busy_action = self.tweaks.busy_action.clone();
        let log_path = tweaks::activity_log_path();
        let log_folder = log_path
            .as_ref()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let backup_folder = tweaks::backup_dir();
        let mut refresh = false;
        let mut tab_click: Option<TweaksTab> = None;
        let mut confirm: Option<TweakConfirm> = None;
        let mut direct_action: Option<TweakAction> = None;
        let mut open_folder: Option<PathBuf> = None;
        let mut dismiss_explorer = false;

        page_context_menu(ui, "tweaks_page", |ui| {
            if menu_item(ui, "Refresh tweak states", !busy).clicked() {
                refresh = true;
            }
            if menu_item(ui, "Restart Explorer…", !busy).clicked() {
                confirm = Some(restart_explorer_confirm());
            }
        });

        let sp_off = protections
            .as_ref()
            .and_then(|status| status.enabled)
            == Some(false);
        let restore_enabled = admin && !busy && !sp_off;
        let restore_hint = if !admin {
            "Needs Administrator rights. Run Ferrite as administrator from the sidebar."
        } else if sp_off {
            "System Protection is off. Turn it on from System Restore before creating a restore point."
        } else if busy {
            "Wait for the current tweak action to finish."
        } else {
            "Runs Checkpoint-Computer with the description Ferrite Pre-Tweak and type MODIFY_SETTINGS."
        };
        ui.horizontal_wrapped(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !busy).clicked() {
                refresh = true;
            }
            let restore = action_button(
                ui,
                p,
                "Create restore point",
                ButtonKind::Secondary,
                restore_enabled,
            );
            let restore = if restore_enabled {
                restore.on_hover_text(restore_hint)
            } else {
                restore.on_disabled_hover_text(restore_hint)
            };
            if restore.clicked() {
                confirm = Some(restore_point_confirm());
            }
            match &protections {
                Some(status) => match status.enabled {
                    Some(true) => pill(
                        ui,
                        p,
                        Some(IC_CHECK),
                        "System Protection on",
                        p.success,
                        p.success_bg,
                    ),
                    Some(false) => pill(
                        ui,
                        p,
                        Some(IC_WARN),
                        "System Protection off",
                        p.warning,
                        p.warning_bg,
                    ),
                    None => pill(
                        ui,
                        p,
                        Some(IC_INFO),
                        "System Protection unknown",
                        p.muted,
                        p.inset,
                    ),
                },
                None => {
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                }
            }
        });
        if let Some(status) = &protections {
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(format!("System Protection: {}", status.detail))
                        .size(11.5)
                        .color(p.faint),
                )
                .wrap(),
            );
        }
        if !admin {
            ui.add_space(6.0);
            banner(
                ui,
                p,
                Tone::Info,
                "Some tweaks (Administrator badge) and Create restore point need Administrator rights. Run Ferrite as administrator from the sidebar to use them.",
            );
        }
        if let Some(notice) = self.tweaks.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        if explorer_needed {
            ui.add_space(8.0);
            card(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new("Restart Explorer to finish applying the Explorer changes.")
                                .size(12.5)
                                .color(p.text_soft),
                        )
                        .wrap(),
                    );
                    let restart = action_button(
                        ui,
                        p,
                        "Restart Explorer",
                        ButtonKind::Primary,
                        !busy,
                    );
                    if restart.clicked() {
                        confirm = Some(restart_explorer_confirm());
                    }
                    if action_button(ui, p, "Dismiss", ButtonKind::Ghost, true).clicked() {
                        dismiss_explorer = true;
                    }
                });
            });
        }
        if let Some(label) = &busy_action {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(RichText::new(label).size(12.0).color(p.muted)));
            });
        } else if loading && !states.is_empty() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(
                    RichText::new("Refreshing actual Windows state…")
                        .size(12.0)
                        .color(p.muted),
                ));
            });
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for tab in TweaksTab::ALL {
                let kind = if tab == active_tab {
                    ButtonKind::Tonal
                } else {
                    ButtonKind::Ghost
                };
                if action_button(ui, p, tab.label(), kind, true).clicked() {
                    tab_click = Some(tab);
                }
            }
        });
        ui.add_space(8.0);

        ScrollArea::vertical()
            .id_salt("tweaks_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new(active_tab.intro())
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                if states.is_empty() {
                    if loading {
                        spinner_message(ui, p, "Reading actual Windows state…");
                    } else {
                        centered_message(
                            ui,
                            p,
                            IC_SETTINGS,
                            "No tweak states",
                            "Press Refresh to read the current Windows settings.",
                        );
                    }
                } else {
                    for def in tweaks::definitions()
                        .iter()
                        .filter(|def| def.group == active_tab.group())
                    {
                        let state = states.iter().find(|state| state.id == def.id);
                        let applied = state.map(|state| state.applied).unwrap_or(false);
                        let can_revert = state.map(|state| state.can_revert).unwrap_or(false);
                        let state_detail = state
                            .map(|state| state.detail.as_str())
                            .unwrap_or("Reading current state…");
                        card(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.add(Label::new(
                                    RichText::new(def.name)
                                        .font(semibold(14.5))
                                        .color(p.text),
                                ));
                                if def.badges.admin {
                                    pill(ui, p, Some(IC_SHIELD), "Administrator", p.info, p.info_bg);
                                }
                                if def.badges.reboot {
                                    pill(ui, p, None, "Reboot", p.warning, p.warning_bg);
                                }
                                if def.badges.explorer_restart {
                                    pill(ui, p, None, "Explorer restart", p.info, p.info_bg);
                                }
                                if def.badges.desktop_only {
                                    if laptop {
                                        pill(
                                            ui,
                                            p,
                                            Some(IC_WARN),
                                            "Desktop only · laptop/battery detected",
                                            p.warning,
                                            p.warning_bg,
                                        );
                                    } else {
                                        pill(ui, p, None, "Desktop only", p.muted, p.inset);
                                    }
                                }
                            });
                            ui.add_space(3.0);
                            ui.add(
                                Label::new(
                                    RichText::new(def.description)
                                        .size(12.5)
                                        .color(p.text_soft),
                                )
                                .wrap(),
                            );
                            if let Some(note) = def.note {
                                ui.add_space(2.0);
                                ui.add(
                                    Label::new(
                                        RichText::new(note).size(11.0).color(p.faint),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(4.0);
                            ui.add(
                                Label::new(
                                    RichText::new(format!(
                                        "Current state: {} · {}",
                                        if applied { "Applied" } else { "Not applied" },
                                        state_detail
                                    ))
                                    .size(11.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(7.0);
                            ui.horizontal_wrapped(|ui| {
                                let admin_ok = !def.badges.admin || admin;
                                let desktop_ok = !def.badges.desktop_only || !laptop;
                                let can_apply = !busy && !applied && admin_ok && desktop_ok;
                                let apply_hint = if !admin_ok {
                                    "Needs Administrator rights. Run Ferrite as administrator from the sidebar."
                                } else if !desktop_ok {
                                    "Desktop only: this PC reports a laptop or battery."
                                } else if busy {
                                    "Wait for the current tweak action to finish."
                                } else if applied {
                                    "This tweak is already applied."
                                } else {
                                    "Backs up the original state first, then applies the change after confirmation."
                                };
                                let apply = action_button(
                                    ui,
                                    p,
                                    if applied { "Applied" } else { "Apply" },
                                    ButtonKind::Primary,
                                    can_apply,
                                );
                                let apply = if can_apply {
                                    apply.on_hover_text(apply_hint)
                                } else {
                                    apply.on_disabled_hover_text(apply_hint)
                                };
                                if apply.clicked() {
                                    confirm = Some(tweak_apply_confirm(def));
                                }
                                let revert = action_button(
                                    ui,
                                    p,
                                    "Revert",
                                    ButtonKind::Secondary,
                                    !busy && can_revert,
                                );
                                let revert_hint = if !can_revert {
                                    "No Ferrite backup is available yet. Apply the tweak first to create one."
                                } else if busy {
                                    "Wait for the current tweak action to finish."
                                } else {
                                    "Reverts to the original state saved in Ferrite's backup. One click; logged to the activity log."
                                };
                                let revert = if !busy && can_revert {
                                    revert.on_hover_text(revert_hint)
                                } else {
                                    revert.on_disabled_hover_text(revert_hint)
                                };
                                if revert.clicked() {
                                    direct_action = Some(TweakAction::Revert(def.id.to_string()));
                                }
                                if applied {
                                    pill(ui, p, Some(IC_CHECK), "Applied", p.success, p.success_bg);
                                }
                            });
                        });
                        ui.add_space(10.0);
                    }

                    if active_tab == TweaksTab::Enthusiast {
                        card(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(Label::new(
                                RichText::new("Power Plan Switcher")
                                    .font(semibold(15.0))
                                    .color(p.text),
                            ));
                            ui.add_space(4.0);
                            ui.add(
                                Label::new(
                                    RichText::new("Lists Windows power plans from powercfg /list and switches the active plan. Unlocking Ultimate Performance creates a hidden plan (needs Administrator). Every switch is logged to the activity log.")
                                        .size(12.0)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            if let Some(error) = &plans_error {
                                banner(ui, p, Tone::Warning, error);
                                ui.add_space(6.0);
                            }
                            if plans.is_empty() {
                                ui.add(Label::new(
                                    RichText::new(if loading {
                                        "Reading power plans…"
                                    } else {
                                        "No power plans reported."
                                    })
                                    .size(11.5)
                                    .color(p.faint),
                                ));
                            } else {
                                for plan in &plans {
                                    inset_frame(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(Label::new(
                                                RichText::new(&plan.name)
                                                    .font(semibold(13.0))
                                                    .color(p.text),
                                            ));
                                            if plan.active {
                                                pill(
                                                    ui,
                                                    p,
                                                    Some(IC_CHECK),
                                                    "Active",
                                                    p.success,
                                                    p.success_bg,
                                                );
                                            }
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&plan.guid)
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(p.faint),
                                                )
                                                .selectable(false),
                                            );
                                            if !plan.active {
                                                let activate = action_button(
                                                    ui,
                                                    p,
                                                    "Activate",
                                                    ButtonKind::Secondary,
                                                    !busy,
                                                )
                                                .on_hover_text(
                                                    "Switches the active Windows power plan. Asks for confirmation.",
                                                );
                                                if activate.clicked() {
                                                    confirm = Some(set_power_plan_confirm(plan));
                                                }
                                            }
                                        });
                                    });
                                    ui.add_space(5.0);
                                }
                            }
                            ui.add_space(4.0);
                            let ultimate_guid = "e9a42b02-d5df-448d-aa00-03f14749eb61";
                            let unlocked = plans
                                .iter()
                                .any(|plan| plan.guid.eq_ignore_ascii_case(ultimate_guid));
                            let unlock_enabled = admin && !busy && !unlocked;
                            let unlock_hint = if unlocked {
                                "The Ultimate Performance plan is already in the power plan list."
                            } else if !admin {
                                "Needs Administrator rights. Run Ferrite as administrator from the sidebar."
                            } else if busy {
                                "Wait for the current tweak action to finish."
                            } else {
                                "Runs powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61 to create the hidden Ultimate Performance plan."
                            };
                            let unlock = action_button(
                                ui,
                                p,
                                if unlocked {
                                    "Ultimate Performance unlocked"
                                } else {
                                    "Unlock Ultimate Performance"
                                },
                                ButtonKind::Secondary,
                                unlock_enabled,
                            );
                            let unlock = if unlock_enabled {
                                unlock.on_hover_text(unlock_hint)
                            } else {
                                unlock.on_disabled_hover_text(unlock_hint)
                            };
                            if unlock.clicked() {
                                confirm = Some(unlock_ultimate_confirm());
                            }
                            ui.add_space(4.0);
                            ui.add(
                                Label::new(
                                    RichText::new("Switching plans needs no reboot. The hidden Ultimate Performance plan usually needs Administrator rights to create.")
                                        .size(11.0)
                                        .color(p.faint),
                                )
                                .wrap(),
                            );
                        });
                        ui.add_space(10.0);
                    }
                }

                ui.add_space(4.0);
                detail_caption(ui, p, "ACTIVITY LOG");
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Tweak activity")
                                .font(semibold(14.5))
                                .color(p.text),
                        ));
                        pill(ui, p, None, "Applied & reverted", p.info, p.info_bg);
                    });
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new(match &log_path {
                                Some(path) => format!(
                                    "Every applied and reverted tweak, restore point, and power plan change is written to {}",
                                    path.display()
                                ),
                                None => "The activity log path is unavailable on this PC."
                                    .to_string(),
                            })
                            .size(11.5)
                            .color(p.faint),
                        )
                        .wrap(),
                    );
                    ui.add_space(3.0);
                    ui.add(
                        Label::new(
                            RichText::new("Registry backups with original values are stored in %APPDATA%\\Ferrite\\backups before each change.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                    ui.add_space(5.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(folder) = &log_folder {
                            if action_button(ui, p, "Open log folder", ButtonKind::Ghost, true)
                                .clicked()
                            {
                                open_folder = Some(folder.clone());
                            }
                        }
                        if let Some(folder) = &backup_folder {
                            if action_button(
                                ui,
                                p,
                                "Open backups folder",
                                ButtonKind::Ghost,
                                true,
                            )
                            .clicked()
                            {
                                open_folder = Some(folder.clone());
                            }
                        }
                    });
                    ui.add_space(5.0);
                    if activity.is_empty() {
                        ui.add(Label::new(
                            RichText::new("No tweak activity logged yet.")
                                .size(11.5)
                                .color(p.faint),
                        ));
                    } else {
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            for line in &activity {
                                ui.add(
                                    Label::new(
                                        RichText::new(line)
                                            .monospace()
                                            .size(10.0)
                                            .color(p.text_soft),
                                    )
                                    .selectable(false)
                                    .wrap(),
                                );
                            }
                        });
                    }
                });
                ui.add_space(8.0);
            });

        if let Some(tab) = tab_click {
            self.tweaks.tab = tab;
        }
        if dismiss_explorer {
            self.tweaks.explorer_restart_needed = false;
        }
        if let Some(folder) = open_folder {
            if let Err(message) = winutil::open_path(&folder) {
                self.tweaks.notice = Some(Notice::error(message));
            }
        }
        if let Some(confirm) = confirm {
            self.tweaks.confirm = Some(confirm);
        }
        if let Some(action) = direct_action {
            self.start_tweak_action(action);
        }
        if refresh {
            self.start_tweaks_load();
        }
    }

    fn page_updates(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.updates.upgrades_loaded && !self.updates.upgrades_loading {
            self.updates.upgrades_loaded = true;
            self.start_upgrades_list();
        }
        if !self.updates.drivers_loaded && !self.updates.drivers_loading {
            self.updates.drivers_loaded = true;
            self.start_gpu_scan();
        }
        let upgrades = self.updates.upgrades.clone();
        let mut selected = self.updates.selected.clone();
        let drivers = self.updates.drivers.clone();
        let output = self.updates.output.clone();
        let winget_found = self.updates.winget_found;
        let upgrades_loading = self.updates.upgrades_loading;
        let upgrades_loaded = self.updates.upgrades_loaded;
        let upgrades_error = self.updates.upgrades_error.clone();
        let drivers_loading = self.updates.drivers_loading;
        let drivers_error = self.updates.drivers_error.clone();
        let update_running = self.updates.update_running;
        let stopping = self
            .updates
            .update_cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed));
        let mut refresh_clicked = false;
        let mut stop_clicked = false;
        let mut update_one: Option<String> = None;
        let mut update_selected = false;
        let mut open_target: Option<String> = None;
        let mut pending_confirm: Option<Vec<String>> = None;

        page_context_menu(ui, "updates_page", |ui| {
            if menu_item(ui, "Refresh software updates", !upgrades_loading && !update_running).clicked() {
                refresh_clicked = true;
            }
            if menu_item(ui, "Refresh GPU driver check", !drivers_loading).clicked() {
                refresh_clicked = true;
            }
        });

        ui.horizontal_wrapped(|ui| {
            let refresh_button = action_button(
                ui,
                p,
                "Refresh",
                ButtonKind::Secondary,
                !upgrades_loading && !drivers_loading && !update_running,
            );
            let refresh_button = if update_running {
                refresh_button.on_disabled_hover_text("Wait for the current winget update run to finish.")
            } else {
                refresh_button
            };
            if refresh_button.clicked() {
                refresh_clicked = true;
            }
            let update_selected_button = action_button(
                ui,
                p,
                &format!("Update selected ({})", selected.len()),
                ButtonKind::Primary,
                !update_running && !selected.is_empty(),
            );
            let update_selected_button = if update_running {
                update_selected_button
                    .on_disabled_hover_text("Wait for the current winget update run to finish.")
            } else if selected.is_empty() {
                update_selected_button.on_disabled_hover_text("Select at least one app first.")
            } else {
                update_selected_button
                    .on_hover_text("Runs winget upgrade --id <ID> --silent for each selected app and streams output below.")
            };
            if update_selected_button.clicked() {
                update_selected = true;
            }
            if update_running {
                let stop = action_button(
                    ui,
                    p,
                    if stopping { "Stopping…" } else { "Stop" },
                    ButtonKind::Secondary,
                    !stopping,
                );
                if stop.clicked() {
                    stop_clicked = true;
                }
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(
                    RichText::new("Running winget upgrade…")
                        .size(12.0)
                        .color(p.muted),
                ));
            }
            match winget_found {
                Some(true) => pill(ui, p, Some(IC_CHECK), "winget found", p.success, p.success_bg),
                Some(false) => {
                    pill(ui, p, Some(IC_WARN), "winget not found", p.warning, p.warning_bg)
                }
                None => {
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                    ui.add(Label::new(
                        RichText::new("Checking winget…").size(12.0).color(p.muted),
                    ));
                }
            }
        });
        if let Some(notice) = self.updates.update_notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        if let Some(notice) = upgrades_error.clone() {
            if winget_found != Some(false) {
                ui.add_space(8.0);
                banner(ui, p, Tone::Warning, &notice);
            }
        }
        if let Some(notice) = drivers_error.clone() {
            ui.add_space(8.0);
            banner(ui, p, Tone::Warning, &notice);
        }
        ui.add_space(10.0);
        if refresh_clicked {
            self.start_upgrades_list();
            self.start_gpu_scan();
        }
        if stop_clicked {
            if let Some(cancel) = &self.updates.update_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
        }

        ScrollArea::vertical()
            .id_salt("updates_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Software updates via winget")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        pill(ui, p, None, "Official Windows package manager", p.info, p.info_bg);
                    });
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new("Runs winget upgrade --accept-source-agreements in the background and lists available package updates. Updating an app runs winget upgrade --id <ID> --silent and streams output below. winget covers apps it knows about; Microsoft Store and other apps update separately.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    if winget_found == Some(false) {
                        banner(
                            ui,
                            p,
                            Tone::Warning,
                            "winget was not found on this PC. Install or update App Installer from Microsoft Store, then press Refresh. Ferrite does not install winget or third-party package managers.",
                        );
                    } else if upgrades_loading && upgrades.is_empty() {
                        spinner_message(ui, p, "Reading winget upgrades…");
                    } else if upgrades.is_empty() && upgrades_loaded && upgrades_error.is_none() {
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                Label::new(
                                    RichText::new("No winget upgrades available. Apps managed by winget are up to date.")
                                        .size(12.0)
                                        .color(p.text_soft),
                                )
                                .wrap(),
                            );
                        });
                    } else if !upgrades.is_empty() {
                        let all_selected = upgrades.iter().all(|entry| selected.contains(&entry.id));
                        let table = TableBuilder::new(ui)
                            .id_salt("updates_table")
                            .striped(false)
                            .resizable(true)
                            .cell_layout(Layout::left_to_right(Align::Center))
                            .column(Column::exact(30.0))
                            .column(Column::initial(210.0).at_least(130.0).clip(true))
                            .column(Column::initial(180.0).at_least(110.0).clip(true))
                            .column(Column::initial(82.0).at_least(58.0).clip(true))
                            .column(Column::initial(90.0).at_least(58.0).clip(true))
                            .column(Column::initial(68.0).at_least(52.0).clip(true))
                            .column(Column::exact(82.0))
                            .auto_shrink([false, true])
                            .max_scroll_height(340.0)
                            .header(28.0, |mut header| {
                                let mut select_all = all_selected;
                                header.col(|ui| {
                                    if copper_checkbox_named(
                                        ui,
                                        p,
                                        &mut select_all,
                                        true,
                                        "",
                                        "Select all updates",
                                    )
                                    .changed()
                                    {
                                        if select_all {
                                            for entry in &upgrades {
                                                selected.insert(entry.id.clone());
                                            }
                                        } else {
                                            for entry in &upgrades {
                                                selected.remove(&entry.id);
                                            }
                                        }
                                    }
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("App Name")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("ID")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("Current")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("Available")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("Source")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                                header.col(|ui| {
                                    ui.add(Label::new(
                                        RichText::new("Action")
                                            .font(semibold(11.5))
                                            .color(p.text_soft),
                                    ));
                                });
                            });
                        table.body(|body| {
                            body.rows(36.0, upgrades.len(), |mut row| {
                                let entry = &upgrades[row.index()];
                                row.col(|ui| {
                                    let mut checked = selected.contains(&entry.id);
                                    if copper_checkbox_named(
                                        ui,
                                        p,
                                        &mut checked,
                                        true,
                                        "",
                                        &format!("Select {}", entry.name),
                                    )
                                    .changed()
                                    {
                                        if checked {
                                            selected.insert(entry.id.clone());
                                        } else {
                                            selected.remove(&entry.id);
                                        }
                                    }
                                });
                                row.col(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&entry.name)
                                                .size(12.5)
                                                .color(p.text),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(&entry.name);
                                });
                                row.col(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&entry.id)
                                                .monospace()
                                                .size(10.5)
                                                .color(p.muted),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(&entry.id);
                                });
                                row.col(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&entry.current)
                                                .size(12.0)
                                                .color(p.text_soft),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(&entry.current);
                                });
                                row.col(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&entry.available)
                                                .font(semibold(12.0))
                                                .color(p.accent_bright),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(&entry.available);
                                });
                                row.col(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&entry.source)
                                                .size(11.0)
                                                .color(p.faint),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(&entry.source);
                                });
                                row.col(|ui| {
                                    if action_button(
                                        ui,
                                        p,
                                        "Update",
                                        ButtonKind::Secondary,
                                        !update_running,
                                    )
                                    .clicked()
                                    {
                                        update_one = Some(entry.id.clone());
                                    }
                                });
                            });
                        });
                        ui.add_space(4.0);
                        ui.add(
                            Label::new(
                                RichText::new("Select an app to update it alone, or tick several apps and use Update selected. Every app asks for confirmation first.")
                                    .size(11.0)
                                    .color(p.faint),
                            )
                            .wrap(),
                        );
                    }
                    if upgrades_loading && !upgrades.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new("Refreshing winget upgrades…")
                                    .size(11.5)
                                    .color(p.muted),
                            ));
                        });
                    }
                });
                ui.add_space(10.0);

                if update_running || !output.is_empty() {
                    detail_caption(ui, p, "WINGET OUTPUT");
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.add(Label::new(
                                RichText::new("Live winget output")
                                    .font(semibold(14.0))
                                    .color(p.text),
                            ));
                            if update_running {
                                ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                                ui.add(Label::new(
                                    RichText::new("Updating in the background…")
                                        .size(12.0)
                                        .color(p.muted),
                                ));
                            }
                        });
                        ui.add_space(5.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            if output.is_empty() {
                                ui.add(Label::new(
                                    RichText::new("Waiting for winget output…")
                                        .size(11.5)
                                        .color(p.faint),
                                ));
                            }
                            ScrollArea::vertical()
                                .id_salt("winget_output_scroll")
                                .max_height(230.0)
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for line in &output {
                                        ui.add(
                                            Label::new(
                                                RichText::new(line)
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(p.text_soft),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                        });
                    });
                    ui.add_space(10.0);
                }

                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("GPU & chipset driver age check")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        pill(ui, p, None, "Official sources only", p.info, p.info_bg);
                    });
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new("Reads display adapters from Win32_VideoController (name, driver version, and DriverDate). A driver older than 90 days gets a notice. Use the official vendor pages below or Windows Update optional updates; Ferrite never downloads or installs drivers.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    if drivers_loading && drivers.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new("Checking GPU driver dates…")
                                    .size(12.0)
                                    .color(p.muted),
                            ));
                        });
                    } else if drivers.is_empty() {
                        ui.add(Label::new(
                            RichText::new("No display adapters were reported. Press Refresh to try again.")
                                .size(12.0)
                                .color(p.faint),
                        ));
                    } else {
                        let old_count = drivers.iter().filter(|driver| driver.needs_attention).count();
                        if old_count > 0 {
                            banner(
                                ui,
                                p,
                                Tone::Warning,
                                &format!(
                                    "{old_count} GPU driver{} older than 90 days. Check the official vendor page or Windows Update optional updates for a newer driver.",
                                    if old_count == 1 { " is" } else { "s are" }
                                ),
                            );
                            ui.add_space(6.0);
                        }
                        for driver in &drivers {
                            inset_frame(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(Label::new(
                                        RichText::new(&driver.name)
                                            .font(semibold(13.5))
                                            .color(p.text),
                                    ));
                                    if driver.needs_attention {
                                        pill(
                                            ui,
                                            p,
                                            Some(IC_WARN),
                                            "Older than 90 days",
                                            p.warning,
                                            p.warning_bg,
                                        );
                                    } else if driver.age_days.is_some() {
                                        pill(
                                            ui,
                                            p,
                                            Some(IC_CHECK),
                                            "Within 90 days",
                                            p.success,
                                            p.success_bg,
                                        );
                                    } else {
                                        pill(ui, p, None, "Date unknown", p.muted, p.inset);
                                    }
                                });
                                let version = if driver.driver_version.trim().is_empty() {
                                    "unknown".to_string()
                                } else {
                                    driver.driver_version.clone()
                                };
                                let date = driver
                                    .driver_date
                                    .clone()
                                    .unwrap_or_else(|| "unknown".to_string());
                                let age = driver
                                    .age_days
                                    .map(|days| format!("{days} day{}", if days == 1 { "" } else { "s" }))
                                    .unwrap_or_else(|| "unknown".to_string());
                                ui.add(Label::new(
                                    RichText::new(format!(
                                        "Driver {version} · Date {date} · Age {age}"
                                    ))
                                    .size(11.5)
                                    .color(p.muted),
                                ).wrap());
                            });
                            ui.add_space(5.0);
                        }
                    }
                    if drivers_loading && !drivers.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                            ui.add(Label::new(
                                RichText::new("Refreshing GPU driver dates…")
                                    .size(11.5)
                                    .color(p.muted),
                            ));
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new("Laptop makers may ship newer drivers through their own support app or Windows Update. The vendor pages open in your browser; nothing is downloaded by Ferrite.")
                                .size(11.0)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                    ui.add_space(7.0);
                    ui.horizontal_wrapped(|ui| {
                        if action_button(ui, p, "NVIDIA drivers", ButtonKind::Secondary, true)
                            .on_hover_text("Opens the official NVIDIA driver download page.")
                            .clicked()
                        {
                            open_target = Some(updates::NVIDIA_DOWNLOADS_URL.to_string());
                        }
                        if action_button(ui, p, "AMD drivers", ButtonKind::Secondary, true)
                            .on_hover_text("Opens the official AMD support page.")
                            .clicked()
                        {
                            open_target = Some(updates::AMD_DOWNLOADS_URL.to_string());
                        }
                        if action_button(ui, p, "Intel drivers", ButtonKind::Secondary, true)
                            .on_hover_text("Opens the official Intel download center.")
                            .clicked()
                        {
                            open_target = Some(updates::INTEL_DOWNLOADS_URL.to_string());
                        }
                        if action_button(
                            ui,
                            p,
                            "Windows Update optional updates",
                            ButtonKind::Primary,
                            true,
                        )
                        .on_hover_text("Opens Windows Settings for optional updates, including optional drivers.")
                        .clicked()
                        {
                            open_target = Some(updates::WINDOWS_OPTIONAL_UPDATES_URL.to_string());
                        }
                    });
                });
                ui.add_space(8.0);
            });

        self.updates.selected = selected;
        if update_selected && !update_running {
            let mut ids: Vec<String> = self.updates.selected.iter().cloned().collect();
            ids.sort();
            if !ids.is_empty() {
                pending_confirm = Some(ids);
            }
        }
        if let Some(id) = update_one {
            if !update_running {
                pending_confirm = Some(vec![id]);
            }
        }
        if let Some(ids) = pending_confirm {
            self.updates.confirm_ids = Some(ids);
        }
        if let Some(target) = open_target {
            self.updates.update_notice = Some(match open_windows_target(&target) {
                Ok(()) => {
                    if target.starts_with("ms-settings:") {
                        Notice::info("Opened Windows Update optional updates.")
                    } else {
                        Notice::info("Opened the official driver page in your browser.")
                    }
                }
                Err(message) => Notice::error(message),
            });
        }
    }

    fn page_bsod(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        if !self.bsod.loaded {
            self.bsod.loaded = true;
            self.start_bsod_load();
        }
        let is_admin = self.is_admin;
        let mut refresh_clicked = false;
        let mut open_dump: Option<PathBuf> = None;
        let mut select_event: Option<usize> = None;
        let mut analyze_dump: Option<PathBuf> = None;
        let mut cancel_analysis = false;
        let mut elevate = false;
        let bsod_loading = self.bsod.loading;
        page_context_menu(ui, "bsod_page", |ui| {
            if menu_item(ui, "Refresh crash history", !bsod_loading).clicked() {
                refresh_clicked = true;
            }
        });

        ui.horizontal(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !self.bsod.loading)
                .clicked()
            {
                refresh_clicked = true;
            }
            if self.bsod.loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(Label::new(
                    RichText::new("Reading crash history and dumps…")
                        .size(12.0)
                        .color(p.muted),
                ));
            }
        });
        if refresh_clicked {
            self.start_bsod_load();
        }
        if let Some(error) = self.bsod.error.clone() {
            ui.add_space(10.0);
            banner(ui, p, Tone::Error, &error);
        }
        ui.add_space(10.0);

        let report = self.bsod.report.clone();
        let selected_index = self.bsod.selected;
        ScrollArea::vertical()
            .id_salt("bsod_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new("Reads bug check events from the Windows System event log and the crash dump files in C:\\Windows\\Minidump and C:\\Windows\\MEMORY.DMP. When Debugging Tools for Windows (kd.exe) is installed, Analyze with WinDbg runs !analyze -v locally to show the likely faulting driver and stack. Nothing leaves this PC and no symbols are downloaded.")
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                let Some(report) = report.as_ref() else {
                    if self.bsod.loading {
                        spinner_message(ui, p, "Reading crash history…");
                    } else {
                        centered_message(
                            ui,
                            p,
                            IC_WARN,
                            "No crash history loaded",
                            "Press Refresh to read bug check events and crash dump files.",
                        );
                    }
                    return;
                };
                if let Some(error) = &report.events_error {
                    banner(
                        ui,
                        p,
                        Tone::Warning,
                        &format!("Could not read the System event log: {error}"),
                    );
                    ui.add_space(8.0);
                }

                detail_caption(ui, p, "BUG CHECK HISTORY");
                if report.events.is_empty() {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new("No bug check events were found in the System event log.")
                                    .size(12.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                } else {
                    for (index, event) in report.events.iter().enumerate() {
                        let is_selected = selected_index == Some(index);
                        let frame = egui::Frame::none()
                            .fill(if is_selected { p.selection } else { p.card })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if is_selected { p.accent } else { p.border },
                            ))
                            .rounding(Rounding::same(12.0))
                            .inner_margin(Margin::same(10.0));
                        let inner = frame.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(bsod::bugcheck_name(event.code))
                                            .font(semibold(13.5))
                                            .color(p.text),
                                    )
                                    .selectable(false),
                                );
                                pill(ui, p, None, &bsod_time_text(event), p.info, p.info_bg);
                            });
                            if event.has_params {
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "0x{:016x}  0x{:016x}  0x{:016x}  0x{:016x}",
                                            event.params[0],
                                            event.params[1],
                                            event.params[2],
                                            event.params[3]
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.faint),
                                    )
                                    .selectable(false),
                                );
                            }
                        });
                        let response = ui.interact(
                            inner.response.rect,
                            ui.id().with(("bsod_event", index)),
                            Sense::click(),
                        );
                        if response.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if response.clicked() || response.secondary_clicked() {
                            select_event = Some(index);
                        }
                        let _ = response.context_menu(|ui| {
                            if menu_item(ui, "Copy bug check details", true).clicked() {
                                let mut text = format!(
                                    "{} (0x{:08X})",
                                    bsod::bugcheck_name(event.code),
                                    event.code
                                );
                                if event.has_params {
                                    text.push_str(&format!(
                                        "\nParameters: 0x{:016x} 0x{:016x} 0x{:016x} 0x{:016x}",
                                        event.params[0],
                                        event.params[1],
                                        event.params[2],
                                        event.params[3]
                                    ));
                                }
                                ui.ctx().copy_text(text);
                            }
                        });
                        ui.add_space(6.0);
                    }
                }

                if let Some(event) = selected_index.and_then(|index| report.events.get(index)) {
                    ui.add_space(4.0);
                    detail_caption(ui, p, "SELECTED CRASH");
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new(bsod::bugcheck_name(event.code))
                                    .font(semibold(17.0))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            pill(ui, p, None, &bsod_time_text(event), p.info, p.info_bg);
                            if bsod::bugcheck_info(event.code).is_some() {
                                pill(ui, p, Some(IC_CHECK), "In built-in stop code list", p.success, p.success_bg);
                            } else {
                                pill(ui, p, Some(IC_WARN), "Not in built-in stop code list", p.warning, p.warning_bg);
                            }
                        });
                        ui.add_space(6.0);
                        if let Some(info) = bsod::bugcheck_info(event.code) {
                            ui.add(
                                Label::new(RichText::new(info.summary).size(13.0).color(p.text))
                                    .wrap(),
                            );
                        } else {
                            ui.add(
                                Label::new(
                                    RichText::new("This stop code is not in the built-in list. Search the stop code and its parameters together to find the cause.")
                                        .size(12.5)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                        }
                        if event.has_params {
                            ui.add_space(8.0);
                            detail_caption(ui, p, "PARAMETERS");
                            let labels = bsod::parameter_labels(event.code);
                            for (index, value) in event.params.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    width_cell(ui, 330.0, false, |ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new(labels[index])
                                                    .size(11.5)
                                                    .color(p.muted),
                                            )
                                            .selectable(false),
                                        );
                                    });
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!("0x{value:016x}"))
                                                .monospace()
                                                .size(11.0)
                                                .color(p.text),
                                        )
                                        .selectable(false),
                                    );
                                });
                            }
                        }
                        if let Some(info) = bsod::bugcheck_info(event.code) {
                            ui.add_space(8.0);
                            detail_caption(ui, p, "LIKELY CAUSES");
                            ui.add(
                                Label::new(RichText::new(info.causes).size(12.5).color(p.muted))
                                    .wrap(),
                            );
                            ui.add_space(8.0);
                            detail_caption(ui, p, "WHAT TO TRY");
                            ui.add(
                                Label::new(RichText::new(info.actions).size(12.5).color(p.muted))
                                    .wrap(),
                            );
                        }
                        if let Some(dump) = &event.dump_path {
                            ui.add_space(8.0);
                            detail_caption(ui, p, "DUMP REPORTED BY WINDOWS");
                            ui.add(
                                Label::new(
                                    RichText::new(dump).monospace().size(11.0).color(p.muted),
                                )
                                .selectable(false)
                                .wrap(),
                            );
                        }
                        if let Some(report_id) = &event.report_id {
                            ui.add_space(8.0);
                            detail_caption(ui, p, "REPORT ID");
                            ui.add(
                                Label::new(
                                    RichText::new(report_id)
                                        .monospace()
                                        .size(11.0)
                                        .color(p.muted),
                                )
                                .selectable(false)
                                .wrap(),
                            );
                        }
                    });
                }

                ui.add_space(10.0);
                detail_caption(ui, p, "CRASH DUMP FILES");
                match &report.windbg {
                    Some(kd) => {
                        ui.add(
                            Label::new(
                                RichText::new(format!("WinDbg found: {}", kd.display()))
                                    .monospace()
                                    .size(10.5)
                                    .color(p.faint),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(format!(
                                    "Local symbols folder (no symbol server): {}",
                                    bsod::local_symbols_dir().display()
                                ))
                                .monospace()
                                .size(10.5)
                                .color(p.faint),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                        ui.add_space(6.0);
                    }
                    None => {
                        banner(ui, p, Tone::Info, bsod::WINDBG_MISSING);
                        ui.add_space(6.0);
                    }
                }
                if !is_admin && report.dumps.iter().any(|dump| dump.open_failed) {
                    banner(
                        ui,
                        p,
                        Tone::Info,
                        "Some dump files need Administrator rights to open. Restart Ferrite as administrator to read them and run WinDbg.",
                    );
                    ui.add_space(4.0);
                    if action_button(ui, p, "Run as administrator", ButtonKind::Secondary, true)
                        .clicked()
                    {
                        elevate = true;
                    }
                    ui.add_space(8.0);
                }
                if report.dumps.is_empty() {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new("No crash dump files were found in C:\\Windows\\Minidump or C:\\Windows\\MEMORY.DMP. Small memory dumps may be turned off in Windows settings.")
                                    .size(12.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                } else {
                    for dump in &report.dumps {
                        card(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            let header = ui.scope(|ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(dump.path.to_string_lossy())
                                            .font(semibold(13.0))
                                            .color(p.text),
                                    )
                                    .selectable(false)
                                    .wrap(),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    pill(ui, p, None, &format_bytes(dump.size), p.info, p.info_bg);
                                    pill(ui, p, None, &dump_time_text(dump), p.muted, p.inset);
                                    if let Some(event) = dump
                                        .matched_event
                                        .and_then(|index| report.events.get(index))
                                    {
                                        pill(
                                            ui,
                                            p,
                                            None,
                                            &format!("Matches {}", bsod::bugcheck_name(event.code)),
                                            p.warning,
                                            p.warning_bg,
                                        );
                                    }
                                });
                                if dump.open_failed {
                                    ui.add(
                                        Label::new(
                                            RichText::new("Ferrite could not open this file. Run as administrator to read the dump header time.")
                                                .size(11.0)
                                                .color(p.faint),
                                        )
                                        .wrap(),
                                    );
                                } else if !dump.header_read {
                                    ui.add(
                                        Label::new(
                                            RichText::new("The file is too small or could not be read as a minidump. Showing the file modified time.")
                                                .size(11.0)
                                                .color(p.faint),
                                        )
                                        .wrap(),
                                    );
                                } else if dump.header_secs.is_none() {
                                    ui.add(
                                        Label::new(
                                            RichText::new("No standard minidump header was found. Showing the file modified time.")
                                                .size(11.0)
                                                .color(p.faint),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                            let can_analyze = report.windbg.is_some()
                                && self.bsod.analyzing.is_none()
                                && !dump.open_failed;
                            let analyze_hover = if report.windbg.is_none() {
                                "WinDbg (kd.exe) was not found on this PC."
                            } else if dump.open_failed {
                                "Run Ferrite as administrator so WinDbg can open this dump."
                            } else {
                                "Runs kd.exe with !analyze -v on this dump on this PC. Uses a local symbols folder only: nothing is downloaded or uploaded."
                            };
                            let _ = header
                                .response
                                .interact(Sense::click())
                                .context_menu(|ui| {
                                    let analyze = menu_item(ui, "Analyze with WinDbg", can_analyze);
                                    let analyze = if can_analyze {
                                        analyze.on_hover_text(analyze_hover)
                                    } else {
                                        analyze.on_disabled_hover_text(analyze_hover)
                                    };
                                    if analyze.clicked() {
                                        analyze_dump = Some(dump.path.clone());
                                    }
                                    if menu_item(ui, "Open folder", true).clicked() {
                                        open_dump = Some(dump.path.clone());
                                    }
                                    if menu_item(ui, "Copy dump path", true).clicked() {
                                        ui.ctx().copy_text(dump.path.to_string_lossy().into_owned());
                                    }
                                });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if action_button(ui, p, "Open folder", ButtonKind::Ghost, true)
                                    .clicked()
                                {
                                    open_dump = Some(dump.path.clone());
                                }
                                if action_button(
                                    ui,
                                    p,
                                    "Analyze with WinDbg",
                                    ButtonKind::Secondary,
                                    can_analyze,
                                )
                                .on_hover_text(analyze_hover)
                                .clicked()
                                {
                                    analyze_dump = Some(dump.path.clone());
                                }
                            });
                        });
                        ui.add_space(6.0);
                    }
                }

                if let Some(path) = &self.bsod.analyzing {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    ui.add_space(6.0);
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                            ui.add(
                                Label::new(
                                    RichText::new(format!(
                                        "Running WinDbg !analyze -v on {name}… Large dumps can take a while."
                                    ))
                                    .size(12.0)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            if action_button(ui, p, "Cancel", ButtonKind::Secondary, true)
                                .clicked()
                            {
                                cancel_analysis = true;
                            }
                        });
                    });
                }

                if let Some((path, result)) = &self.bsod.analysis {
                    ui.add_space(10.0);
                    detail_caption(ui, p, "WINDBG ANALYSIS");
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new(path.to_string_lossy())
                                    .monospace()
                                    .size(10.5)
                                    .color(p.faint),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                        ui.add_space(4.0);
                        match result {
                            Ok(analysis) => {
                                let summary = &analysis.summary;
                                if let Some(driver) = &summary.likely_driver {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new("Likely faulting driver")
                                                    .size(12.0)
                                                    .color(p.muted),
                                            )
                                            .selectable(false),
                                        );
                                        pill(ui, p, None, driver, p.warning, p.warning_bg);
                                    });
                                } else {
                                    ui.add(
                                        Label::new(
                                            RichText::new("WinDbg did not name a likely faulting driver. Local symbols may be missing; check the stack and full output below.")
                                                .size(12.5)
                                                .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.add_space(4.0);
                                let mut details: Vec<(&str, &str)> = Vec::new();
                                if let Some(module) = &summary.module_name {
                                    details.push(("Module", module));
                                }
                                if let Some(image) = &summary.image_name {
                                    details.push(("Image", image));
                                }
                                if let Some(process) = &summary.process_name {
                                    details.push(("Process", process));
                                }
                                if let Some(bucket) = &summary.failure_bucket {
                                    details.push(("Failure bucket", bucket));
                                }
                                for (label, value) in details {
                                    ui.horizontal(|ui| {
                                        width_cell(ui, 130.0, false, |ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(label)
                                                        .size(11.5)
                                                        .color(p.muted),
                                                )
                                                .selectable(false),
                                            );
                                        });
                                        ui.add(
                                            Label::new(
                                                RichText::new(value)
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text),
                                            )
                                            .selectable(false)
                                            .wrap(),
                                        );
                                    });
                                }
                                ui.add_space(6.0);
                                detail_caption(ui, p, "STACK");
                                if summary.stack.is_empty() {
                                    ui.add(
                                        Label::new(
                                            RichText::new("WinDbg did not report a decoded stack. Local symbols may be missing.")
                                                .size(11.5)
                                                .color(p.faint),
                                        )
                                        .wrap(),
                                    );
                                } else {
                                    inset_frame(ui, p, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        for line in &summary.stack {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(line)
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(p.text),
                                                )
                                                .selectable(false)
                                                .wrap(),
                                            );
                                        }
                                    });
                                }
                                ui.add_space(6.0);
                                let raw_line_count = analysis.raw_output.lines().count();
                                egui::CollapsingHeader::new(
                                    RichText::new("Full !analyze -v output")
                                        .size(11.5)
                                        .color(p.muted),
                                )
                                .id_salt(("windbg_raw", path))
                                .show(ui, |ui| {
                                    for line in analysis.raw_output.lines().take(400) {
                                        ui.add(
                                            Label::new(
                                                RichText::new(line)
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(p.muted),
                                            )
                                            .selectable(false)
                                            .wrap(),
                                        );
                                    }
                                    if raw_line_count > 400 {
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!(
                                                    "Showing the first 400 of {raw_line_count} lines."
                                                ))
                                                .size(11.0)
                                                .color(p.faint),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    Label::new(
                                        RichText::new("WinDbg ran locally with kd.exe. Ferrite passed a local symbols folder only, so no symbols were downloaded and nothing was uploaded.")
                                            .size(11.0)
                                            .color(p.faint),
                                    )
                                    .wrap(),
                                );
                            }
                            Err(message) => {
                                banner(ui, p, Tone::Error, message);
                            }
                        }
                    });
                }
            });

        if let Some(index) = select_event {
            self.bsod.selected = Some(index);
        }
        if let Some(path) = open_dump {
            if let Err(message) = reveal_in_explorer(&path) {
                self.bsod.error = Some(format!("Could not open the folder: {message}"));
            }
        }
        if let Some(path) = analyze_dump {
            self.start_bsod_analysis(path);
        }
        if cancel_analysis {
            if let Some(flag) = &self.bsod.analyze_cancel {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if elevate {
            self.request_elevation_ui(None, ctx);
        }
    }

    fn page_ram(&mut self, ui: &mut Ui, p: &Palette) {
        self.ram.status = ram::memory_status();
        let status = self.ram.status;
        let mut trim_clicked = false;
        let mut boost_changed = false;
        let mut boost_dragging = false;
        let mut toggle_booster = false;
        let ram_trimming = self.ram.trimming;
        let booster_on = self.ram.booster_enabled;
        page_context_menu(ui, "ram_page", |ui| {
            if menu_item(ui, "Clear cached RAM", !ram_trimming).clicked() {
                trim_clicked = true;
            }
            if menu_item(
                ui,
                if booster_on {
                    "Turn background booster off"
                } else {
                    "Turn background booster on"
                },
                true,
            )
            .clicked()
            {
                toggle_booster = true;
            }
        });

        ScrollArea::vertical()
            .id_salt("ram_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("Physical memory")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(6.0);
                    match status {
                        Some(status) => {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 14.0),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, Rounding::same(6.0), p.inset);
                            let fill_width = rect.width()
                                * (status.used_percent / 100.0).clamp(0.0, 1.0);
                            if fill_width > 1.0 {
                                let fill = Rect::from_min_size(
                                    rect.min,
                                    egui::vec2(fill_width, rect.height()),
                                );
                                ui.painter().rect_filled(fill, Rounding::same(6.0), p.accent);
                            }
                            ui.add_space(6.0);
                            ui.add(
                                Label::new(
                                    RichText::new(format!(
                                        "{:.0}% used · {} of {} in use · {} available",
                                        status.used_percent,
                                        format_bytes(status.used_bytes),
                                        format_bytes(status.total_bytes),
                                        format_bytes(status.available_bytes)
                                    ))
                                    .size(12.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                        }
                        None => {
                            ui.add(Label::new(RichText::new("Memory status is not available.").size(12.5).color(p.muted)));
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if action_button(
                            ui,
                            p,
                            if self.ram.trimming {
                                "Clearing…"
                            } else {
                                "Clear cached RAM"
                            },
                            ButtonKind::Primary,
                            !self.ram.trimming,
                        )
                        .on_hover_text("Ask Windows to free cached working sets for processes Ferrite can open. No apps are closed.")
                        .clicked()
                        {
                            trim_clicked = true;
                        }
                        if self.ram.trimming {
                            ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                        }
                    });
                    ui.add(
                        Label::new(
                            RichText::new("This trims cached working sets for processes Ferrite can open. No apps are closed. Windows reloads what it needs from disk, so apps may feel slower for a moment.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(10.0);
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("Background RAM booster")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(4.0);
                    if copper_checkbox(
                        ui,
                        p,
                        &mut self.ram.booster_enabled,
                        true,
                        "Run the booster while Ferrite is open",
                    )
                    .changed()
                    {
                        boost_changed = true;
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Run when available memory is at or below")
                                .size(12.5)
                                .color(p.muted),
                        ));
                        let threshold = ui.add(
                            egui::Slider::new(&mut self.ram.threshold_percent, 5..=50)
                                .suffix(" %"),
                        );
                        if threshold.changed() {
                            boost_changed = true;
                        }
                        if threshold.dragged() {
                            boost_dragging = true;
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.add(Label::new(
                            RichText::new("Check every").size(12.5).color(p.muted),
                        ));
                        let interval = ui.add(
                            egui::Slider::new(&mut self.ram.interval_secs, 15..=600)
                                .suffix(" s"),
                        );
                        if interval.changed() {
                            boost_changed = true;
                        }
                        if interval.dragged() {
                            boost_dragging = true;
                        }
                    });
                    let state_text = if self.ram.booster_enabled {
                        format!(
                            "Booster is active: checks every {} s and trims when available memory is at or below {} %. Runs: {}.",
                            self.ram.interval_secs.max(15),
                            self.ram.threshold_percent,
                            self.ram.boosts
                        )
                    } else {
                        format!(
                            "Booster is off. Runs this session: {}.",
                            self.ram.boosts
                        )
                    };
                    ui.add(Label::new(RichText::new(state_text).size(12.0).color(p.muted)).wrap());
                    if let Some(at) = self.ram.last_boost {
                        ui.add(Label::new(
                            RichText::new(format!(
                                "Last background trim: {} ago",
                                format_elapsed(at.elapsed())
                            ))
                            .size(11.5)
                            .color(p.faint),
                        ));
                    }
                    ui.add(
                        Label::new(
                            RichText::new("The booster runs only while Ferrite is open. It trims working sets and never closes apps. Settings are saved for your Windows account; if saved on, the booster starts when Ferrite opens.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                });
                if let Some(notice) = self.ram.notice.clone() {
                    ui.add_space(10.0);
                    banner(ui, p, notice.tone, &notice.text);
                }
            });

        if toggle_booster {
            self.ram.booster_enabled = !self.ram.booster_enabled;
            boost_changed = true;
        }
        if trim_clicked {
            self.start_ram_trim();
        }
        if boost_changed || self.ram.settings_dirty {
            if boost_dragging {
                // Wait for the drag to end so the booster is not restarted and the
                // profile is not written on every frame.
                self.ram.settings_dirty = true;
            } else {
                self.ram.settings_dirty = false;
                self.stop_ram_booster();
                if self.ram.booster_enabled {
                    self.start_ram_booster();
                }
                self.save_profile();
            }
        }
    }

    fn page_restore(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.restore.loaded {
            self.restore.loaded = true;
            self.start_restore_load();
        }
        let is_admin = self.is_admin;
        let loading = self.restore.loading;
        let action_running = self.restore.action_running;
        let busy = loading || action_running.is_some();
        let can_act = is_admin && !busy;
        let points = self.restore.points.clone();
        let error = self.restore.error.clone();
        let mut refresh_clicked = false;
        let mut copy_clicked = false;
        let mut ask_create = false;
        let mut ask_enable = false;
        let mut ask_restore: Option<restore::RestorePoint> = None;

        page_context_menu(ui, "restore_page", |ui| {
            if menu_item(ui, "Refresh restore points", !loading).clicked() {
                refresh_clicked = true;
            }
            let copy = menu_item(ui, "Copy restore point list", !points.is_empty());
            let copy = if points.is_empty() {
                copy.on_disabled_hover_text("No restore points are listed yet.")
            } else {
                copy
            };
            if copy.clicked() {
                copy_clicked = true;
            }
        });

        ui.horizontal_wrapped(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !loading).clicked() {
                refresh_clicked = true;
            }
            if action_running.is_some() {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(
                    Label::new(
                        RichText::new("Working on your restore point…")
                            .size(12.0)
                            .color(p.muted),
                    ),
                );
            } else if loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(
                    Label::new(
                        RichText::new("Reading restore points…")
                            .size(12.0)
                            .color(p.muted),
                    ),
                );
            }
        });
        if refresh_clicked {
            self.start_restore_load();
        }
        if copy_clicked {
            ui.ctx().copy_text(restore_copy_text(&points));
            self.restore.notice = Some(Notice::info(
                "Restore point list copied to the clipboard.",
            ));
        }
        if let Some(notice) = self.restore.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        if !is_admin {
            ui.add_space(8.0);
            banner(
                ui,
                p,
                Tone::Warning,
                "System Restore needs Administrator rights. Use Run as administrator in the sidebar, then try again.",
            );
        }
        ui.add_space(8.0);

        ScrollArea::vertical()
            .id_salt("restore_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new("Restore points let you roll back system files, drivers, and settings to an earlier date. Your personal files stay put, but apps and drivers installed after the point may be removed. Restoring restarts your PC. Ferrite lists and creates points, and starts a restore, only when you ask.")
                            .size(12.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);

                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("Create a restore point")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(3.0);
                    ui.add(
                        Label::new(
                            RichText::new("Name it after the change you are about to make, such as a driver or app update. Leave it blank to use \"Ferrite restore point\".")
                                .size(12.5)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_enabled(
                            can_act,
                            egui::TextEdit::singleline(&mut self.restore.description)
                                .hint_text("Before driver update")
                                .desired_width(320.0),
                        );
                        let create = action_button(
                            ui,
                            p,
                            "Create restore point…",
                            ButtonKind::Primary,
                            can_act,
                        );
                        let create = if !is_admin {
                            create.on_disabled_hover_text("Run Ferrite as Administrator first.")
                        } else if busy {
                            create.on_disabled_hover_text(
                                "Wait for the current System Restore action to finish.",
                            )
                        } else {
                            create
                        };
                        if create.clicked() {
                            ask_create = true;
                        }
                        let enable = action_button(
                            ui,
                            p,
                            "Turn on System Protection…",
                            ButtonKind::Secondary,
                            can_act,
                        );
                        let enable = if !is_admin {
                            enable.on_disabled_hover_text("Run Ferrite as Administrator first.")
                        } else if busy {
                            enable.on_disabled_hover_text(
                                "Wait for the current System Restore action to finish.",
                            )
                        } else {
                            enable
                        };
                        if enable.clicked() {
                            ask_enable = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.add(
                        Label::new(
                            RichText::new("Needs System Protection turned on for the system drive. Creating a point can take up to a minute.")
                                .size(11.5)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(10.0);

                detail_caption(ui, p, &format!("RESTORE POINTS ({})", points.len()));
                if loading && points.is_empty() {
                    spinner_message(ui, p, "Reading restore points…");
                } else if let Some(error) = error {
                    if is_admin {
                        banner(
                            ui,
                            p,
                            Tone::Warning,
                            &format!("Restore points could not be read: {error}"),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            Label::new(
                                RichText::new("System Protection may be turned off, or Windows denied access. Turn on System Protection for the system drive, then press Refresh.")
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.add(
                            Label::new(
                                RichText::new("Restore points are not listed for standard users. Use Run as administrator in the sidebar, then press Refresh.")
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                } else if points.is_empty() {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            Label::new(
                                RichText::new("No restore points were found. System Protection may be turned off, or Windows may not have created any points yet. Turn on System Protection, then create a point above.")
                                    .size(12.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                } else {
                    for point in &points {
                        egui::Frame::none()
                            .fill(p.card)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .rounding(Rounding::same(12.0))
                            .inner_margin(Margin::same(12.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&point.description)
                                                .font(semibold(13.5))
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    pill(ui, p, None, point.type_label(), p.info, p.info_bg);
                                });
                                ui.add_space(2.0);
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "Point #{} · {}",
                                            point.sequence,
                                            point.date_text()
                                        ))
                                        .size(11.5)
                                        .color(p.muted),
                                    )
                                    .selectable(false),
                                );
                                if can_act {
                                    ui.add_space(8.0);
                                    if action_button(
                                        ui,
                                        p,
                                        "Restore to this point…",
                                        ButtonKind::Secondary,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        ask_restore = Some(point.clone());
                                    }
                                }
                            });
                        ui.add_space(6.0);
                    }
                }
                ui.add_space(4.0);
            });

        if ask_create {
            self.restore.confirm = Some(RestoreConfirm {
                kind: RestoreActionKind::Create,
                sequence: None,
                description: self.restore.description.clone(),
            });
        }
        if ask_enable {
            self.restore.confirm = Some(RestoreConfirm {
                kind: RestoreActionKind::Enable,
                sequence: None,
                description: String::new(),
            });
        }
        if let Some(point) = ask_restore {
            self.restore.confirm = Some(RestoreConfirm {
                kind: RestoreActionKind::Restore,
                sequence: Some(point.sequence),
                description: format!(
                    "{} · {} · {}",
                    point.description,
                    point.date_text(),
                    point.type_label()
                ),
            });
        }
    }

    fn page_eventlog(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.eventlog.loaded {
            self.eventlog.loaded = true;
            self.start_eventlog_load();
        }
        let loading = self.eventlog.loading;
        let tab = self.eventlog.tab;
        let active_filter = self.eventlog.filter;
        let report = self.eventlog.report.clone();
        let mut refresh_clicked = false;
        let mut switch_tab: Option<EventLogTab> = None;
        let mut set_filter: Option<Option<eventlog::EventPriority>> = None;
        let mut copy_clicked = false;

        let has_events = report.as_ref().is_some_and(|report| !report.events.is_empty());
        let has_reliability = report
            .as_ref()
            .is_some_and(|report| !report.reliability.is_empty());
        page_context_menu(ui, "eventlog_page", |ui| {
            if menu_item(ui, "Refresh event log and reliability history", !loading).clicked() {
                refresh_clicked = true;
            }
            ui.separator();
            let (label, enabled) = match tab {
                EventLogTab::Events => ("Copy event explanations", has_events),
                EventLogTab::Reliability => ("Copy reliability explanations", has_reliability),
            };
            let copy = menu_item(ui, label, enabled);
            let copy = if enabled {
                copy
            } else {
                copy.on_disabled_hover_text("Load the logs first, then try again.")
            };
            if copy.clicked() {
                copy_clicked = true;
            }
        });

        ui.horizontal_wrapped(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !loading).clicked() {
                refresh_clicked = true;
            }
            let events_label = match &report {
                Some(report) => format!("Event log ({})", report.events.len()),
                None => "Event log".to_string(),
            };
            let events_kind = if tab == EventLogTab::Events {
                ButtonKind::Tonal
            } else {
                ButtonKind::Secondary
            };
            if action_button(ui, p, &events_label, events_kind, true).clicked() {
                switch_tab = Some(EventLogTab::Events);
            }
            let reliability_label = match &report {
                Some(report) => format!("Reliability history ({})", report.reliability.len()),
                None => "Reliability history".to_string(),
            };
            let reliability_kind = if tab == EventLogTab::Reliability {
                ButtonKind::Tonal
            } else {
                ButtonKind::Secondary
            };
            if action_button(ui, p, &reliability_label, reliability_kind, true).clicked() {
                switch_tab = Some(EventLogTab::Reliability);
            }
            if loading {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                ui.add(
                    Label::new(
                        RichText::new("Reading Windows logs…")
                            .size(12.0)
                            .color(p.muted),
                    ),
                );
            }
        });
        if refresh_clicked {
            self.start_eventlog_load();
        }
        if let Some(tab) = switch_tab {
            self.eventlog.tab = tab;
        }
        if copy_clicked {
            if let Some(report) = report.as_ref() {
                let text = match tab {
                    EventLogTab::Events => eventlog_copy_summary(report, active_filter),
                    EventLogTab::Reliability => reliability_copy_summary(report),
                };
                ui.ctx().copy_text(text);
                self.eventlog.notice = Some(Notice::info("Explanations copied to the clipboard."));
            }
        }
        if let Some(notice) = self.eventlog.notice.clone() {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new("Reads recent Critical, Error, and Warning events from the System and Application logs, plus Reliability Monitor scores and problem records. Ferrite only reads these logs; it never clears, edits, or uploads them. Each entry gets a plain-English note, and events outside the built-in list are marked Not translated yet rather than guessed. Nothing here changes your PC.")
                    .size(12.0)
                    .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(10.0);

        let Some(report) = report.as_ref() else {
            if loading {
                spinner_message(ui, p, "Reading event logs and reliability history…");
            } else {
                centered_message(
                    ui,
                    p,
                    IC_EVENTLOG,
                    "No event log loaded",
                    "Press Refresh to read recent Windows errors, warnings, and reliability records.",
                );
            }
            return;
        };

        match tab {
            EventLogTab::Events => {
                if let Some(error) = &report.events_error {
                    banner(
                        ui,
                        p,
                        Tone::Warning,
                        &format!("Some event logs could not be read: {error}"),
                    );
                    ui.add_space(8.0);
                }
                let counts = eventlog::priority_counts(&report.events);
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("What matters here")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        pill(
                            ui,
                            p,
                            Some(IC_WARN),
                            &format!("{} need attention", counts[0]),
                            if counts[0] > 0 { p.danger } else { p.muted },
                            if counts[0] > 0 { p.danger_bg } else { p.inset },
                        );
                        pill(
                            ui,
                            p,
                            Some(IC_INFO),
                            &format!("{} worth checking", counts[1]),
                            if counts[1] > 0 { p.info } else { p.muted },
                            if counts[1] > 0 { p.info_bg } else { p.inset },
                        );
                        pill(
                            ui,
                            p,
                            None,
                            &format!("{} usually harmless", counts[2]),
                            p.muted,
                            p.inset,
                        );
                        pill(
                            ui,
                            p,
                            None,
                            &format!("{} not translated yet", counts[3]),
                            p.muted,
                            p.inset,
                        );
                    });
                    ui.add_space(6.0);
                    ui.add(
                        Label::new(
                            RichText::new("Start with Needs attention. Those events often point to a real problem. Worth checking events matter when they repeat or line up with something you noticed. Usually harmless events are routine noise on most PCs.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                });
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    ui.add(Label::new(RichText::new("Show").size(12.0).color(p.muted)));
                    let all_active = active_filter.is_none();
                    let all_kind = if all_active {
                        ButtonKind::Tonal
                    } else {
                        ButtonKind::Secondary
                    };
                    if action_button(
                        ui,
                        p,
                        &format!("All ({})", report.events.len()),
                        all_kind,
                        true,
                    )
                    .clicked()
                    {
                        set_filter = Some(None);
                    }
                    for (index, priority) in eventlog::EventPriority::ALL.iter().enumerate() {
                        let active = active_filter == Some(*priority);
                        let label = format!("{} ({})", priority.label(), counts[index]);
                        let kind = if active {
                            ButtonKind::Tonal
                        } else {
                            ButtonKind::Secondary
                        };
                        if action_button(ui, p, &label, kind, true)
                            .on_hover_text(priority.hint())
                            .clicked()
                        {
                            set_filter = Some(if active { None } else { Some(*priority) });
                        }
                    }
                });
                if let Some(filter) = set_filter {
                    self.eventlog.filter = filter;
                }
                let filter = set_filter.unwrap_or(active_filter);
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new("Right-click an event title to copy its explanation. Open Event details for the raw Windows fields.")
                            .size(11.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                ScrollArea::vertical()
                    .id_salt("eventlog_events_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if report.events.is_empty() {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new("No Critical, Error, or Warning events were found in the System and Application logs.")
                                            .size(12.5)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                            });
                            return;
                        }
                        let mut shown = 0usize;
                        for (index, event) in report.events.iter().enumerate() {
                            let explanation = event.explanation();
                            if filter.is_some_and(|filter| explanation.priority != filter) {
                                continue;
                            }
                            shown += 1;
                            egui::Frame::none()
                                .fill(p.card)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .rounding(Rounding::same(12.0))
                                .inner_margin(Margin::same(12.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        priority_pill(ui, p, explanation.priority);
                                        pill(ui, p, None, event.level_label(), p.muted, p.inset);
                                        let when = event
                                            .time_secs
                                            .map(short_timestamp)
                                            .unwrap_or_else(|| event.time_utc.clone());
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!(
                                                    "{} · Event {} · {}",
                                                    event.log, event.event_id, when
                                                ))
                                                .size(11.0)
                                                .color(p.muted),
                                            )
                                            .selectable(false),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    let title = ui.add(
                                        Label::new(
                                            RichText::new(&explanation.title)
                                                .font(semibold(14.0))
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    let _ = title.context_menu(|ui| {
                                        if menu_item(ui, "Copy explanation", true).clicked() {
                                            ui.ctx().copy_text(event_copy_text(event, &explanation));
                                        }
                                        if menu_item(ui, "Copy Windows fields", true).clicked() {
                                            let mut text = format!(
                                                "{} · Event {} · {} · {} · {}\n",
                                                event.provider,
                                                event.event_id,
                                                event.level_label(),
                                                event.log,
                                                event.time_utc
                                            );
                                            for (name, value) in &event.data {
                                                text.push_str(&format!("{name}: {value}\n"));
                                            }
                                            ui.ctx().copy_text(text);
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(&explanation.what)
                                                .size(12.5)
                                                .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    if !explanation.known && !event.summary.is_empty() {
                                        ui.add_space(2.0);
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!(
                                                    "Recorded details: {}",
                                                    event.summary
                                                ))
                                                .size(11.5)
                                                .color(p.muted),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    ui.add_space(4.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!(
                                                "What it means: {}",
                                                explanation.matters
                                            ))
                                            .size(12.0)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!(
                                                "What to try: {}",
                                                explanation.next_step
                                            ))
                                            .size(12.0)
                                            .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    if !event.data.is_empty() || !event.provider.is_empty() {
                                        ui.add_space(4.0);
                                        egui::CollapsingHeader::new(
                                            RichText::new("Event details")
                                                .size(11.5)
                                                .color(p.muted),
                                        )
                                        .id_salt(("event_details", index))
                                        .show(ui, |ui| {
                                            info_row(ui, p, "Source", &event.provider);
                                            info_row(ui, p, "Event ID", &event.event_id.to_string());
                                            info_row(ui, p, "Level", event.level_label());
                                            info_row(ui, p, "Log", &event.log);
                                            if event.record_id > 0 {
                                                info_row(ui, p, "Record", &event.record_id.to_string());
                                            }
                                            if !event.time_utc.is_empty() {
                                                info_row(ui, p, "Time", &event.time_utc);
                                            }
                                            for (name, value) in &event.data {
                                                ui.add(
                                                    Label::new(
                                                        RichText::new(format!("{name}: {value}"))
                                                            .monospace()
                                                            .size(11.0)
                                                            .color(p.muted),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        });
                                    }
                                });
                            ui.add_space(6.0);
                        }
                        if shown == 0 {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new("No events match this filter. Pick another filter or press Refresh.")
                                            .size(12.5)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                    });
            }
            EventLogTab::Reliability => {
                if let Some(error) = &report.stability_error {
                    banner(
                        ui,
                        p,
                        Tone::Warning,
                        &format!("Stability scores could not be read: {error}"),
                    );
                    ui.add_space(8.0);
                }
                let stability = &report.stability;
                card(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(
                        RichText::new("Reliability score")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(
                            RichText::new("Windows Reliability Monitor records a score from 0 (worst) to 10 (best) about once an hour. Red dots mark hours below 5.")
                                .size(11.5)
                                .color(p.faint),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    if stability.is_empty() {
                        let text = if report.stability_error.is_some() {
                            "No stability scores were shown because the scores could not be read on this PC."
                        } else {
                            "No stability scores have been recorded on this PC yet."
                        };
                        ui.add(Label::new(RichText::new(text).size(12.5).color(p.muted)).wrap());
                    } else {
                        let latest = stability.last().map(|point| point.index).unwrap_or(0.0);
                        let lowest = stability
                            .iter()
                            .map(|point| point.index)
                            .fold(10.0_f32, f32::min);
                        let average = stability
                            .iter()
                            .map(|point| f64::from(point.index))
                            .sum::<f64>()
                            / stability.len() as f64;
                        ui.horizontal_wrapped(|ui| {
                            pill(
                                ui,
                                p,
                                None,
                                &format!("Latest {latest:.1} / 10"),
                                p.info,
                                p.info_bg,
                            );
                            pill(
                                ui,
                                p,
                                None,
                                &format!("7-day average {average:.1} / 10"),
                                p.muted,
                                p.inset,
                            );
                            pill(
                                ui,
                                p,
                                None,
                                &format!("Lowest {lowest:.1} / 10"),
                                if lowest < 5.0 { p.danger } else { p.muted },
                                if lowest < 5.0 { p.danger_bg } else { p.inset },
                            );
                        });
                        ui.add_space(8.0);
                        stability_chart(ui, p, stability);
                    }
                });
                ui.add_space(10.0);
                detail_caption(ui, p, &format!("RECENT PROBLEMS ({})", report.reliability.len()));
                if let Some(error) = &report.reliability_error {
                    banner(
                        ui,
                        p,
                        Tone::Warning,
                        &format!("Reliability records could not be read: {error}"),
                    );
                    ui.add_space(8.0);
                }
                ScrollArea::vertical()
                    .id_salt("eventlog_reliability_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if report.reliability.is_empty() {
                            card(ui, p, |ui| {
                                ui.set_min_width(ui.available_width());
                                let text = if report.reliability_error.is_some() {
                                    "No problem records were shown because Reliability Monitor could not be read on this PC."
                                } else {
                                    "No problem records were found in Reliability Monitor. Successful updates and app installs are left out."
                                };
                                ui.add(Label::new(RichText::new(text).size(12.5).color(p.muted)).wrap());
                            });
                            return;
                        }
                        for (index, record) in report.reliability.iter().enumerate() {
                            let explanation = record.explanation();
                            egui::Frame::none()
                                .fill(p.card)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .rounding(Rounding::same(12.0))
                                .inner_margin(Margin::same(12.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        priority_pill(ui, p, explanation.priority);
                                        pill(ui, p, None, &record.time_utc, p.muted, p.inset);
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!(
                                                    "{} · Event {}",
                                                    record.source, record.event_id
                                                ))
                                                .size(11.0)
                                                .color(p.muted),
                                            )
                                            .selectable(false),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    let title = ui.add(
                                        Label::new(
                                            RichText::new(&explanation.title)
                                                .font(semibold(14.0))
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    let _ = title.context_menu(|ui| {
                                        if menu_item(ui, "Copy explanation", true).clicked() {
                                            ui.ctx().copy_text(reliability_copy_text(record, &explanation));
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(&explanation.what)
                                                .size(12.5)
                                                .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(4.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!(
                                                "What it means: {}",
                                                explanation.matters
                                            ))
                                            .size(12.0)
                                            .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!(
                                                "What to try: {}",
                                                explanation.next_step
                                            ))
                                            .size(12.0)
                                            .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(4.0);
                                    egui::CollapsingHeader::new(
                                        RichText::new("Original Windows record")
                                            .size(11.5)
                                            .color(p.faint),
                                    )
                                    .id_salt(("reliability_details", index))
                                    .show(ui, |ui| {
                                        info_row(ui, p, "Source", &record.source);
                                        info_row(ui, p, "Event ID", &record.event_id.to_string());
                                        if !record.logfile.is_empty() {
                                            info_row(ui, p, "Log", &record.logfile);
                                        }
                                        ui.add(
                                            Label::new(
                                                RichText::new(&record.message)
                                                    .size(11.5)
                                                    .color(p.muted),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });
            }
        }
    }

    fn restore_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(confirm) = self.restore.confirm.clone() else {
            return;
        };
        let mut open = true;
        let mut confirmed = false;
        let mut cancel = false;
        let (window_title, heading, body, warning, confirm_label, confirm_kind) = match confirm.kind {
            RestoreActionKind::Create => (
                "Create a restore point",
                "Create this restore point?",
                format!(
                    "Windows will create a restore point named \"{}\". This can take up to a minute and changes nothing else.",
                    restore::normalize_description(&confirm.description)
                ),
                "Needs Administrator rights and System Protection turned on for the system drive.",
                "Create restore point",
                ButtonKind::Primary,
            ),
            RestoreActionKind::Enable => (
                "Turn on System Protection",
                "Turn on System Protection?",
                "Windows will turn on System Protection for the system drive and reserve disk space for restore points. You can turn it off again in Windows System Protection settings.".to_string(),
                "This changes a Windows setting and needs Administrator rights.",
                "Turn on System Protection",
                ButtonKind::Primary,
            ),
            RestoreActionKind::Restore => (
                "Confirm System Restore",
                "Restore Windows to this point?",
                format!(
                    "Restore point: {}. Windows will restart your PC to finish. Personal files are not changed, but apps, drivers, and settings installed or changed after this point may be removed.",
                    confirm.description
                ),
                "Save your work and close other apps first. Do not turn off the PC during the restore.",
                "Restore now",
                ButtonKind::Danger,
            ),
        };
        egui::Window::new(window_title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.set_max_width(470.0);
                ui.add(
                    Label::new(RichText::new(heading).font(semibold(18.0)).color(p.text)).wrap(),
                );
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                let warning_color = if confirm.kind == RestoreActionKind::Restore {
                    p.danger
                } else {
                    p.faint
                };
                ui.add(
                    Label::new(RichText::new(warning).size(12.0).color(warning_color)).wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, confirm_label, confirm_kind, true).clicked() {
                        confirmed = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if confirmed {
            self.restore.confirm = None;
            self.start_restore_action(confirm.kind, confirm.sequence, confirm.description.clone());
        } else if cancel || !open {
            self.restore.confirm = None;
        }
    }

    fn page_network(&mut self, ui: &mut Ui, p: &Palette) {
        if !self.nic.loaded {
            self.reload_nic_interfaces();
        }
        let mut refresh_clicked = false;
        let mut request_action: Option<NicAction> = None;
        let admin = self.is_admin;
        let nic_busy = self.nic.busy;
        let speed_running = self.speedtest.running;
        let speed_stopping = self.speedtest.stopping;
        let speed_scanning = self.speedtest.location_scanning;
        let mut start_speedtest = false;
        let mut stop_speedtest = false;
        page_context_menu(ui, "network_page", |ui| {
            if menu_item(ui, "Refresh adapters", !nic_busy).clicked() {
                refresh_clicked = true;
            }
            ui.separator();
            if menu_item(ui, "Flush DNS cache", !nic_busy).clicked() {
                request_action = Some(NicAction::FlushDns);
            }
            let reset_winsock = menu_item(ui, "Reset Winsock catalog", admin && !nic_busy);
            let reset_winsock = if admin && !nic_busy {
                reset_winsock.on_hover_text("Runs netsh winsock reset. Requires Administrator and a restart.")
            } else {
                reset_winsock.on_disabled_hover_text(
                    "Needs Administrator rights. Run as administrator from the sidebar.",
                )
            };
            if reset_winsock.clicked() {
                request_action = Some(NicAction::ResetWinsock);
            }
            let can_modify = admin && !nic_busy;
            let modify_hint = "Needs Administrator rights. Run as administrator from the top bar.";
            let apply = menu_item(ui, "Apply low-latency tweak", can_modify);
            let apply = if can_modify {
                apply.on_hover_text(
                    "Adds TcpAckFrequency=1, TCPNoDelay=1, and TcpDelAckTicks=0 to the selected adapters.",
                )
            } else {
                apply.on_disabled_hover_text(modify_hint)
            };
            if apply.clicked() {
                request_action = Some(NicAction::ApplyLowLatency);
            }
            let restore = menu_item(ui, "Restore defaults", can_modify);
            let restore = if can_modify {
                restore
            } else {
                restore.on_disabled_hover_text(modify_hint)
            };
            if restore.clicked() {
                request_action = Some(NicAction::RestoreLowLatency);
            }
            let autotune = menu_item(ui, "Reset autotuning", can_modify);
            let autotune = if can_modify {
                autotune
            } else {
                autotune.on_disabled_hover_text(modify_hint)
            };
            if autotune.clicked() {
                request_action = Some(NicAction::ResetAutotuning);
            }
            ui.separator();
            if speed_running {
                let label = if speed_stopping {
                    "Stopping speed test…"
                } else {
                    "Stop speed test"
                };
                let stop = menu_item(ui, label, !speed_stopping);
                let stop = if speed_stopping {
                    stop.on_disabled_hover_text("The speed test is stopping now.")
                } else {
                    stop
                };
                if stop.clicked() {
                    stop_speedtest = true;
                }
            } else {
                let run = menu_item(ui, "Run speed test", !speed_scanning);
                let run = if speed_scanning {
                    run.on_disabled_hover_text(
                        "Checking Speedtest.net servers. Wait for the request to finish.",
                    )
                } else {
                    run.on_hover_text(
                        "Measures download, upload, and latency to Speedtest.net. Sends test data to the selected Speedtest.net server.",
                    )
                };
                if run.clicked() {
                    start_speedtest = true;
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, !self.nic.busy).clicked() {
                refresh_clicked = true;
            }
            let can_modify = admin && !self.nic.busy;
            if action_button(
                ui,
                p,
                "Apply low-latency tweak",
                ButtonKind::Primary,
                can_modify,
            )
            .on_hover_text("Adds TcpAckFrequency=1, TCPNoDelay=1, and TcpDelAckTicks=0 to the selected adapters. Requires Administrator.")
            .clicked()
            {
                request_action = Some(NicAction::ApplyLowLatency);
            }
            if action_button(ui, p, "Restore defaults", ButtonKind::Secondary, can_modify).clicked() {
                request_action = Some(NicAction::RestoreLowLatency);
            }
            if action_button(ui, p, "Reset autotuning", ButtonKind::Secondary, can_modify)
                .on_hover_text("Sets the Windows TCP receive-window autotuning level to normal. Requires Administrator.")
                .clicked()
            {
                request_action = Some(NicAction::ResetAutotuning);
            }
            if action_button(ui, p, "Flush DNS cache", ButtonKind::Secondary, !self.nic.busy)
                .clicked()
            {
                request_action = Some(NicAction::FlushDns);
            }
            let reset_winsock = action_button(
                ui,
                p,
                "Reset Winsock",
                ButtonKind::Secondary,
                admin && !self.nic.busy,
            );
            let reset_winsock = if admin && !self.nic.busy {
                reset_winsock.on_hover_text(
                    "Runs netsh winsock reset. Requires Administrator; restart Windows afterward.",
                )
            } else {
                reset_winsock.on_disabled_hover_text(
                    "Needs Administrator rights. Run Ferrite as administrator from the sidebar.",
                )
            };
            if reset_winsock.clicked() {
                request_action = Some(NicAction::ResetWinsock);
            }
            if self.nic.busy {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
            }
        });

        if !admin {
            ui.add_space(10.0);
            banner(
                ui,
                p,
                Tone::Info,
                "Network changes need Administrator rights. Use Run as administrator in the sidebar. Flush DNS cache and the speed test work for a standard user.",
            );
        }
        if let Some(notice) = self.nic.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        let interfaces = self.nic.interfaces.clone();
        let mut selected = self.nic.selected.clone();
        let nic_log = self.nic.log.clone();
        let nic_action = self.nic.action;
        let nic_busy = self.nic.busy;
        let mut speed_action: Option<SpeedTestAction> = None;
        ScrollArea::vertical()
            .id_salt("network_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let streaming = matches!(
                    nic_action,
                    Some(NicAction::FlushDns) | Some(NicAction::ResetWinsock)
                );
                if !nic_log.is_empty() || (nic_busy && streaming) {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.add(Label::new(
                                RichText::new("Network command output")
                                    .font(semibold(14.0))
                                    .color(p.text),
                            ));
                            if nic_busy && streaming {
                                ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                                ui.add(Label::new(
                                    RichText::new(format!(
                                        "Running {}…",
                                        nic_action.map(NicAction::title).unwrap_or("command")
                                    ))
                                    .size(12.0)
                                    .color(p.muted),
                                ));
                            }
                        });
                        ui.add_space(5.0);
                        inset_frame(ui, p, |ui| {
                            ui.set_min_width(ui.available_width());
                            if nic_log.is_empty() {
                                ui.add(Label::new(
                                    RichText::new("Waiting for command output…")
                                        .size(11.5)
                                        .color(p.faint),
                                ));
                            }
                            ScrollArea::vertical()
                                .id_salt("network_output_scroll")
                                .max_height(200.0)
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for line in &nic_log {
                                        ui.add(
                                            Label::new(
                                                RichText::new(line)
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(p.text_soft),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                        });
                    });
                    ui.add_space(10.0);
                }
                speed_action = speedtest_card(ui, p, &mut self.speedtest);
                ui.add_space(10.0);
                ui.add(
                    Label::new(
                        RichText::new("The low-latency tweak adds three TCP registry values to the adapters you pick. Some games and apps may respond faster, and CPU use can rise a little. Restore defaults removes the values. You may need to restart Windows or reset the adapter.")
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                if interfaces.is_empty() {
                    centered_message(ui, p, IC_NETWORK, "No network adapters found", "Windows did not report any TCP/IP interfaces. Press Refresh to try again.");
                    return;
                }
                for interface in &interfaces {
                    card(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            let mut checked = selected.contains(&interface.guid);
                            if copper_checkbox_named(
                                ui,
                                p,
                                &mut checked,
                                true,
                                "",
                                &interface.name,
                            )
                            .changed()
                            {
                                if checked {
                                    selected.insert(interface.guid.clone());
                                } else {
                                    selected.remove(&interface.guid);
                                }
                            }
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(Label::new(RichText::new(&interface.name).font(semibold(14.0)).color(p.text)));
                                    if interface.low_latency {
                                        pill(ui, p, Some(IC_CHECK), "Low-latency tweak on", p.success, p.success_bg);
                                    } else {
                                        pill(ui, p, None, "Default TCP values", p.muted, p.inset);
                                    }
                                });
                                ui.add(Label::new(RichText::new(&interface.description).size(12.0).color(p.muted)).wrap());
                                ui.add(Label::new(RichText::new(if interface.ipv4.is_empty() { interface.guid.clone() } else { format!("{} · {}", interface.ipv4, interface.guid) }).monospace().size(10.5).color(p.faint)).selectable(false).wrap());
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
            });
        self.nic.selected = selected;

        if start_speedtest || speed_action == Some(SpeedTestAction::Start) {
            self.start_speedtest();
        }
        if stop_speedtest || speed_action == Some(SpeedTestAction::Stop) {
            self.stop_speedtest();
        }
        if speed_action == Some(SpeedTestAction::DiscoverLocations) {
            self.start_location_scan(None);
        }
        if speed_action == Some(SpeedTestAction::SearchLocations) {
            self.start_location_search();
        }
        if speed_action == Some(SpeedTestAction::FavoriteChanged) {
            self.save_profile();
        }
        if speed_action == Some(SpeedTestAction::ExportCsv) {
            self.export_speedtest_history_csv();
        }
        if refresh_clicked {
            self.nic.loaded = false;
        }
        if let Some(action) = request_action {
            if action.needs_confirm() {
                self.nic.confirm = Some(action);
            } else {
                self.start_nic_action(action);
            }
        }
    }

    fn privacy_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.privacy.confirm_open {
            return;
        }
        let targets = self.privacy.clean_targets();
        if targets.is_empty() {
            self.privacy.confirm_open = false;
            return;
        }
        let bytes: u64 = targets
            .iter()
            .filter_map(|(index, _, category)| {
                self.privacy
                    .rows
                    .get(*index)
                    .and_then(|row| row.scans[category.index()].as_ref())
                    .map(|scan| scan.bytes)
            })
            .sum();
        let mut lines: Vec<String> = Vec::new();
        for (index, app, category) in &targets {
            if let Some(scan) = self
                .privacy
                .rows
                .get(*index)
                .and_then(|row| row.scans[category.index()].as_ref())
            {
                lines.push(format!(
                    "{} — {} ({})",
                    app.name(),
                    category.name(),
                    format_bytes(scan.bytes)
                ));
            }
        }
        let clears_sign_ins = targets
            .iter()
            .any(|(_, _, category)| *category == PrivacyCategory::Cookies);
        let clears_history = targets
            .iter()
            .any(|(_, _, category)| *category == PrivacyCategory::History);
        let warning = if clears_sign_ins && clears_history {
            "Clearing cookies signs you out of websites, and cleared history cannot be recovered. Close browsers and apps first: locked files are skipped."
        } else if clears_sign_ins {
            "Clearing cookies signs you out of websites and apps. Close browsers and apps first: locked files are skipped."
        } else if clears_history {
            "Cleared browsing history cannot be recovered. Close browsers first: locked files are skipped."
        } else {
            "Close browsers and apps first: files in use are skipped. Apps download cached files again when needed."
        };
        let body = format!(
            "Ferrite will permanently clear the selected privacy data ({} spread over {} data sets). This cannot be undone.",
            format_bytes(bytes),
            targets.len()
        );

        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Confirm privacy cleanup")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.add(
                    Label::new(RichText::new("Clear privacy data?").font(semibold(18.0)).color(p.text))
                        .wrap(),
                );
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    for line in &lines {
                        ui.add(
                            Label::new(RichText::new(line).monospace().size(10.5).color(p.text))
                                .selectable(false)
                                .wrap(),
                        );
                    }
                });
                ui.add_space(8.0);
                ui.add(Label::new(RichText::new(warning).size(12.0).color(p.warning)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Clear data", ButtonKind::Danger, true).clicked() {
                        confirm = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if confirm {
            self.start_privacy_clean();
        } else if cancel || !open {
            self.privacy.confirm_open = false;
        }
    }

    fn security_exclusion_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(confirm) = self.security.exclusion_confirm.clone() else {
            return;
        };
        let (window_title, heading, body, warning, confirm_label, danger) = match &confirm {
            ExclusionConfirm::Add(path) => (
                "Confirm Defender exclusion",
                "Exclude this user-selected folder from Microsoft Defender?",
                format!(
                    "Ferrite will add this exact folder to Microsoft Defender's exclusion list with Add-MpPreference:\n{path}\n\nDefender will skip scanning files in this folder. Only exclude a game folder you trust."
                ),
                "This lowers Defender coverage for that folder. You can remove the exclusion from the Security page at any time.",
                "Add exclusion",
                true,
            ),
            ExclusionConfirm::Remove(path) => (
                "Confirm remove Defender exclusion",
                "Remove this Microsoft Defender exclusion?",
                format!(
                    "Ferrite will remove this path from Microsoft Defender's exclusion list with Remove-MpPreference:\n{path}"
                ),
                "Defender will resume scanning this path. This needs Administrator rights.",
                "Remove exclusion",
                false,
            ),
        };
        let mut open = true;
        let mut run = false;
        let mut cancel = false;
        egui::Window::new(window_title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.add(Label::new(RichText::new(heading).font(semibold(18.0)).color(p.text)).wrap());
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                ui.add(Label::new(RichText::new(warning).size(12.0).color(p.warning)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let kind = if danger {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Primary
                    };
                    if action_button(ui, p, confirm_label, kind, true).clicked() {
                        run = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });
        if run {
            self.security.exclusion_confirm = None;
            self.start_exclusion_action(confirm);
        } else if cancel || !open {
            self.security.exclusion_confirm = None;
        }
    }

    fn tweaks_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(confirm) = self.tweaks.confirm.clone() else {
            return;
        };
        let mut open = true;
        let mut run = false;
        let mut cancel = false;
        egui::Window::new("Confirm tweak change")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.add(
                    Label::new(RichText::new(&confirm.title).font(semibold(18.0)).color(p.text))
                        .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    Label::new(RichText::new(&confirm.body).size(13.0).color(p.muted)).wrap(),
                );
                if let Some(warning) = &confirm.warning {
                    ui.add_space(8.0);
                    banner(ui, p, Tone::Warning, warning);
                }
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("Only fixed, documented Windows settings are changed. This action is logged to the activity log.")
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let kind = if confirm.danger {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Primary
                    };
                    if action_button(ui, p, confirm.confirm_label, kind, true).clicked() {
                        run = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });
        if run {
            self.tweaks.confirm = None;
            self.start_tweak_action(confirm.action);
        } else if cancel || !open {
            self.tweaks.confirm = None;
        }
    }

    fn updates_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(ids) = self.updates.confirm_ids.clone() else {
            return;
        };
        let mut lines: Vec<String> = Vec::new();
        for id in &ids {
            if let Some(entry) = self.updates.upgrades.iter().find(|entry| &entry.id == id) {
                lines.push(format!(
                    "{} — {} -> {} ({})",
                    entry.name, entry.current, entry.available, entry.id
                ));
            } else {
                lines.push(id.clone());
            }
        }
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Confirm app updates")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(540.0)
            .show(ctx, |ui| {
                ui.set_max_width(540.0);
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "Update {} app{} with winget?",
                            ids.len(),
                            if ids.len() == 1 { "" } else { "s" }
                        ))
                        .font(semibold(18.0))
                        .color(p.text),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new("Ferrite will run winget upgrade --id <ID> --silent for each selected app and stream the output. Silent updates can close or restart apps. Some installers show their own Administrator prompt; locked apps or apps needing a UAC prompt may fail and will be listed.")
                            .size(13.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    for line in &lines {
                        ui.add(
                            Label::new(
                                RichText::new(line)
                                    .monospace()
                                    .size(10.5)
                                    .color(p.text),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                    }
                });
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("Keep Ferrite open while winget runs. Stop cancels the current app update when possible. Non-zero exit codes are shown in the output.")
                            .size(12.0)
                            .color(p.warning),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Update apps", ButtonKind::Primary, true).clicked() {
                        confirm = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm {
            self.updates.confirm_ids = None;
            self.start_app_updates(ids);
        } else if cancel || !open {
            self.updates.confirm_ids = None;
        }
    }

    fn nic_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(action) = self.nic.confirm else {
            return;
        };
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("Confirm network change")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.set_max_width(470.0);
                ui.add(Label::new(RichText::new(action.title()).font(semibold(18.0)).color(p.text)).wrap());
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(action.detail()).size(13.0).color(p.muted)).wrap());
                if matches!(
                    action,
                    NicAction::ApplyLowLatency | NicAction::RestoreLowLatency
                ) {
                    ui.add_space(8.0);
                    inset_frame(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        for interface in self
                            .nic
                            .interfaces
                            .iter()
                            .filter(|interface| self.nic.selected.contains(&interface.guid))
                        {
                            ui.add(
                                Label::new(
                                    RichText::new(format!(
                                        "{} — {}",
                                        interface.name, interface.description
                                    ))
                                    .size(12.0)
                                    .color(p.text),
                                )
                                .selectable(false)
                                .wrap(),
                            );
                        }
                    });
                }
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("This changes Windows network settings and needs Administrator rights. The adapter tweak can be undone with Restore defaults.")
                            .size(12.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Apply", ButtonKind::Danger, true).clicked() {
                        confirm = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if confirm {
            self.start_nic_action(action);
        } else if cancel || !open {
            self.nic.confirm = None;
        }
    }

    fn disk_maint_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(confirm) = self.disks.maintenance.confirm.clone() else {
            return;
        };
        let preview = disk::defrag_command_preview(&confirm.letter, confirm.action)
            .unwrap_or_else(|| format!("defrag.exe {}", confirm.letter));
        let (window_title, heading, body, warning, confirm_label) = match confirm.action {
            disk::VolumeAction::Defragment => (
                "Confirm defragmentation",
                format!("Defragment {}?", confirm.letter),
                format!(
                    "Ferrite will run Windows defrag.exe on {} to put the pieces of files back together on this hard drive. defrag.exe runs at low priority by default. A full defrag can take from a few minutes to over an hour.",
                    confirm.letter
                ),
                "This changes where files sit on the drive. Do not unplug the drive or turn off the PC while it runs. Stop ends defrag.exe.",
                "Defragment",
            ),
            disk::VolumeAction::Trim => (
                "Confirm TRIM",
                format!("Trim {}?", confirm.letter),
                format!(
                    "Ferrite will run Windows defrag.exe on {} to send TRIM to this SSD. TRIM tells the drive which blocks are free so it can reuse them. This usually takes a few minutes.",
                    confirm.letter
                ),
                "Trim does not erase your files. Do not unplug the drive or turn off the PC while it runs. Stop ends defrag.exe.",
                "Trim",
            ),
        };
        let media_label = if confirm.media == disk::MediaKind::Unknown {
            "Unknown media"
        } else {
            confirm.media.label()
        };
        let mut open = true;
        let mut run = false;
        let mut cancel = false;
        egui::Window::new(window_title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(500.0)
            .show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.add(
                    Label::new(RichText::new(heading).font(semibold(18.0)).color(p.text)).wrap(),
                );
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "Disk {} · {} · {}",
                                confirm.disk_number, confirm.model, media_label
                            ))
                            .size(12.0)
                            .color(p.text),
                        )
                        .selectable(false)
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    detail_caption(ui, p, "COMMAND");
                    ui.add(
                        Label::new(RichText::new(&preview).monospace().size(11.0).color(p.text))
                            .selectable(false)
                            .wrap(),
                    );
                });
                ui.add_space(8.0);
                ui.add(Label::new(RichText::new(warning).size(12.0).color(p.warning)).wrap());
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new("Needs Administrator rights. One drive operation runs at a time.")
                            .size(12.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, confirm_label, ButtonKind::Danger, true).clicked() {
                        run = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });
        if run {
            self.start_disk_maintenance(confirm);
        } else if cancel || !open {
            self.disks.maintenance.confirm = None;
        }
    }

    fn process_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(confirm) = self.processes.confirm.clone() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut run = false;
        let is_restart = confirm.kind == ProcessConfirmKind::Restart;
        let title = if is_restart {
            "Confirm restart process"
        } else {
            "Confirm end task"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.set_max_width(470.0);
                let heading = if is_restart {
                    format!("Restart {}?", confirm.name)
                } else {
                    format!("End {}?", confirm.name)
                };
                ui.add(
                    Label::new(RichText::new(heading).font(semibold(18.0)).color(p.text)).wrap(),
                );
                ui.add_space(4.0);
                let pid_list = confirm
                    .pids
                    .iter()
                    .map(|pid| pid.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let count = confirm.pids.len();
                let plural = if count == 1 { "" } else { "es" };
                let body = if is_restart {
                    format!(
                        "Ferrite will end {count} process{plural} of {} (PID {pid_list}), then open the executable again. Unsaved work in this app can be lost.",
                        confirm.name
                    )
                } else {
                    format!(
                        "Ferrite will ask Windows to end {count} process{plural} of {} (PID {pid_list}). Unsaved work in this app can be lost.",
                        confirm.name
                    )
                };
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                if let Some(path) = &confirm.path {
                    ui.add_space(8.0);
                    inset_frame(ui, p, |ui| {
                        ui.set_min_width(ui.available_width());
                        detail_caption(ui, p, if is_restart { "EXECUTABLE" } else { "FILE" });
                        ui.add(
                            Label::new(
                                RichText::new(path.to_string_lossy())
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                }
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("If the app runs as administrator, Windows can refuse to end it unless Ferrite also runs as administrator.")
                            .size(12.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if is_restart { "Restart process" } else { "End task" };
                    if action_button(ui, p, label, ButtonKind::Danger, true).clicked() {
                        run = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if run {
            self.processes.confirm = None;
            let targets: Vec<processes::ProcessTarget> = confirm
                .pids
                .iter()
                .map(|&pid| processes::ProcessTarget {
                    pid,
                    name: confirm.name.clone(),
                    path: confirm.path.clone(),
                })
                .collect();
            let report = processes::terminate_processes(&targets);
            let total = confirm.pids.len();
            let failure_text = report
                .failed
                .iter()
                .map(|(pid, reason)| format!("PID {pid}: {reason}"))
                .collect::<Vec<_>>()
                .join("; ");
            if is_restart {
                if !report.failed.is_empty() {
                    let partial = if report.ended.is_empty() {
                        String::new()
                    } else {
                        format!("{} of {total} processes were ended, but ", report.ended.len())
                    };
                    self.processes.notice = Some(Notice::error(format!(
                        "Could not restart {}: {partial}the running process could not be ended ({failure_text}). Close any remaining processes yourself, then start the app again.",
                        confirm.name
                    )));
                } else {
                    let result = match confirm.path.as_ref() {
                        Some(path) => {
                            let exe = path.to_string_lossy().into_owned();
                            let dir = path
                                .parent()
                                .map(|dir| dir.to_string_lossy().into_owned());
                            winutil::shell_execute("open", &exe, None, dir.as_deref())
                        }
                        None => Err("The executable path is unknown.".to_string()),
                    };
                    self.processes.notice = Some(match result {
                        Ok(()) => Notice::success(format!(
                            "Restarted {}. The process list refreshes automatically.",
                            confirm.name
                        )),
                        Err(message) => Notice::error(format!(
                            "Ended {}, but could not start it again: {message}",
                            confirm.name
                        )),
                    });
                }
            } else if report.failed.is_empty() {
                self.processes.notice = Some(if report.ended.is_empty() {
                    Notice::info(format!("{} had already closed.", confirm.name))
                } else if report.already_gone.is_empty() {
                    Notice::success(format!(
                        "Ended {}. The process list refreshes automatically.",
                        confirm.name
                    ))
                } else {
                    Notice::success(format!(
                        "Ended {} of {total} processes of {}; {} had already closed. The process list refreshes automatically.",
                        report.ended.len(),
                        confirm.name,
                        report.already_gone.len()
                    ))
                });
            } else {
                let already_note = if report.already_gone.is_empty() {
                    String::new()
                } else {
                    format!(" {} had already closed.", report.already_gone.len())
                };
                if report.ended.is_empty() {
                    self.processes.notice = Some(Notice::error(format!(
                        "Could not end {}: {failure_text}.{already_note}",
                        confirm.name
                    )));
                } else {
                    self.processes.notice = Some(Notice::warning(format!(
                        "Ended {} of {total} processes of {}.{already_note} Could not end: {failure_text}",
                        report.ended.len(),
                        confirm.name
                    )));
                }
            }
        } else if cancel || !open {
            self.processes.confirm = None;
        }
    }

    fn uninstall_confirm_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(key) = self.apps.confirm_key.clone() else {
            return;
        };
        let Some(app) = self
            .apps
            .apps
            .iter()
            .find(|app| app.identity() == key)
            .cloned()
        else {
            self.apps.confirm_key = None;
            return;
        };
        let action = self.apps.confirm_action;

        let mut open = true;
        let mut cancel = false;
        let mut launch = false;
        let title = match action {
            AppConfirmAction::Uninstall => "Confirm uninstall",
            AppConfirmAction::ChangeRepair => "Confirm change or repair",
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(490.0)
            .show(ctx, |ui| {
                ui.set_max_width(490.0);
                let (heading, body) = match action {
                    AppConfirmAction::Uninstall => (
                        format!("Uninstall {}?", app.name),
                        format!(
                            "Ferrite will launch the official uninstaller for {} ({}).",
                            app.name,
                            app.publisher_display()
                        ),
                    ),
                    AppConfirmAction::ChangeRepair => (
                        format!("Change or repair {}?", app.name),
                        format!(
                            "Ferrite will open the official Windows Installer maintenance dialog for {} ({}). You can change, repair, or remove the app there.",
                            app.name,
                            app.publisher_display()
                        ),
                    ),
                };
                ui.add(
                    Label::new(RichText::new(heading).font(semibold(18.0)).color(p.text)).wrap(),
                );
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(body).size(13.0).color(p.muted)).wrap());
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    match action {
                        AppConfirmAction::Uninstall => {
                            detail_caption(ui, p, "COMMAND");
                            ui.add(
                                Label::new(
                                    RichText::new(app.effective_uninstall_string())
                                        .monospace()
                                        .size(11.0)
                                        .color(p.text),
                                )
                                .wrap(),
                            );
                        }
                        AppConfirmAction::ChangeRepair => {
                            detail_caption(ui, p, "WINDOWS INSTALLER COMMAND");
                            let command = uninstaller::msi_maintenance_args(
                                app.effective_uninstall_string(),
                            )
                            .map(|args| format!("msiexec.exe {args}"))
                            .unwrap_or_else(|err| err);
                            ui.add(
                                Label::new(
                                    RichText::new(command)
                                        .monospace()
                                        .size(11.0)
                                        .color(p.text),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
                ui.add_space(8.0);
                let note = match action {
                    AppConfirmAction::Uninstall => "Ferrite does not remove files itself. Follow the uninstaller's prompts; Windows may ask for administrator permission. Press Refresh when it finishes.",
                    AppConfirmAction::ChangeRepair => "Ferrite does not change files itself. Follow the Windows Installer prompts; Windows may ask for administrator permission.",
                };
                ui.add(Label::new(RichText::new(note).size(12.0).color(p.muted)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (label, kind) = match action {
                        AppConfirmAction::Uninstall => {
                            ("Launch uninstaller", ButtonKind::Danger)
                        }
                        AppConfirmAction::ChangeRepair => {
                            ("Open Windows Installer", ButtonKind::Primary)
                        }
                    };
                    if action_button(ui, p, label, kind, true).clicked() {
                        launch = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if launch {
            self.apps.confirm_key = None;
            match action {
                AppConfirmAction::Uninstall => {
                    self.apps.notice = Some(match uninstaller::launch_uninstaller(&app) {
                        Ok(()) => {
                            let now = Instant::now();
                            self.apps.pending_refresh = Some(PendingAppRefresh {
                                identity: app.identity(),
                                name: app.name.clone(),
                                next_check: now + Duration::from_secs(3),
                                until: now + Duration::from_secs(900),
                            });
                            Notice::info(format!(
                                "The uninstaller for {} was launched. Follow its prompts; the list refreshes automatically when the app is removed.",
                                app.name
                            ))
                        }
                        Err(message) => Notice::error(message),
                    });
                }
                AppConfirmAction::ChangeRepair => {
                    self.apps.notice = Some(match uninstaller::launch_msi_maintenance(&app) {
                        Ok(()) => Notice::info(format!(
                            "Windows Installer maintenance opened for {}. Follow its prompts.",
                            app.name
                        )),
                        Err(message) => Notice::error(message),
                    });
                }
            }
        } else if cancel || !open {
            self.apps.confirm_key = None;
        }
    }
}

fn set_process_hash(processes: &mut [ProcessInfo], pid: u32, path: &Path, state: HashState) {
    if let Some(process) = processes
        .iter_mut()
        .find(|process| process.pid == pid && process.path.as_deref() == Some(path))
    {
        process.hash = state;
    }
}

fn security_colors(state: security::CheckState, p: &Palette) -> (Color32, Color32) {
    match state {
        security::CheckState::Good => (p.success, p.success_bg),
        security::CheckState::Attention => (p.warning, p.warning_bg),
        security::CheckState::Unknown => (p.muted, p.inset),
    }
}

fn security_icon(state: security::CheckState) -> &'static str {
    match state {
        security::CheckState::Good => IC_CHECK,
        security::CheckState::Attention => IC_WARN,
        security::CheckState::Unknown => IC_INFO,
    }
}

fn nav_hover_label(ui: &Ui, p: &Palette, rect: Rect, label: &str) {
    egui::Area::new(egui::Id::new("collapsed_nav_hover_label"))
        .order(egui::Order::Tooltip)
        .pivot(Align2::LEFT_CENTER)
        .fixed_pos(Pos2::new(rect.right() + 10.0, rect.center().y))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::none()
                .fill(p.card_hover)
                .stroke(Stroke::new(1.0_f32, p.border_strong))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(12.0, 7.0))
                .shadow(p.card_shadow())
                .show(ui, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(label)
                                .font(semibold(13.5))
                                .color(p.text),
                        )
                        .selectable(false)
                        .extend(),
                    );
                });
        });
}

fn nav_item(
    ui: &mut Ui,
    p: &Palette,
    selected: bool,
    icon: &str,
    label: &str,
    collapsed: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let rounding = Rounding::same(10.0);
        if selected {
            ui.painter().rect_filled(rect, rounding, p.accent_soft);
            ui.painter()
                .rect_stroke(rect, rounding, Stroke::new(1.0_f32, p.accent_border));
            let bar = Rect::from_min_size(
                Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
                egui::vec2(3.0, rect.height() - 12.0),
            );
            ui.painter().rect_filled(bar, Rounding::same(2.0), p.accent);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, rounding, p.card_hover);
        }
        let icon_color = if selected {
            p.accent_bright
        } else if response.hovered() {
            p.text
        } else {
            p.text_soft
        };
        if collapsed {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon,
                icon_font(15.0),
                icon_color,
            );
        } else {
            ui.painter().text(
                Pos2::new(rect.left() + 22.0, rect.center().y),
                Align2::CENTER_CENTER,
                icon,
                icon_font(15.0),
                icon_color,
            );
            ui.painter().text(
                Pos2::new(rect.left() + 42.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                if selected {
                    semibold(13.5)
                } else {
                    FontId::proportional(13.5)
                },
                if selected {
                    p.accent_bright
                } else if response.hovered() {
                    p.text
                } else {
                    p.text_soft
                },
            );
        }
    }
    if collapsed && response.hovered() {
        nav_hover_label(ui, p, rect, label);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn overview_surface_color(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0x111317)
    } else {
        p.inset
    }
}

fn overview_card_color(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0x181B20)
    } else {
        p.card
    }
}

fn overview_tile_color(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0x13161B)
    } else {
        p.inset
    }
}

fn overview_accent_color(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0xD96B38)
    } else {
        p.accent
    }
}

fn overview_warm_start(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0xD96B38)
    } else {
        p.primary
    }
}

fn overview_cyan_color(p: &Palette) -> Color32 {
    if p.dark {
        rgb(0x3BB2B8)
    } else {
        p.info
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |start: u8, end: u8| -> u8 {
        (f32::from(start) + (f32::from(end) - f32::from(start)) * t).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn overview_card<R>(
    ui: &mut Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::none()
        .fill(overview_card_color(p))
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::same(14.0))
        .show(ui, add_contents)
}

fn overview_badge(ui: &mut Ui, fg: Color32, bg: Color32, text: &str) {
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, with_alpha(fg, 70)))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.add(
                Label::new(RichText::new(text).font(semibold(10.0)).color(fg)).selectable(false),
            );
        });
}

fn overview_section_header(ui: &mut Ui, p: &Palette, icon: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.add(
            Label::new(
                RichText::new(icon)
                    .font(icon_font(14.0))
                    .color(overview_accent_color(p)),
            )
            .selectable(false),
        );
        ui.add(
            Label::new(RichText::new(title).font(semibold(13.5)).color(p.text)).selectable(false),
        );
    });
}

fn overview_legend(ui: &mut Ui, p: &Palette, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.2, color);
        ui.add(Label::new(RichText::new(text).size(9.8).color(p.muted)).selectable(false));
    });
}

fn overview_progress_bar(
    ui: &mut Ui,
    p: &Palette,
    fraction: f32,
    start: Color32,
    end: Color32,
) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(4.0), p.raised);
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 || rect.width() <= 0.0 {
        return;
    }
    let fill_width = rect.width() * fraction;
    let segments = 28usize;
    for index in 0..segments {
        let t0 = index as f32 / segments as f32;
        if t0 >= fraction {
            break;
        }
        let t1 = ((index + 1) as f32 / segments as f32).min(fraction);
        let x0 = rect.left() + fill_width * t0;
        let x1 = rect.left() + fill_width * t1;
        let color = lerp_color(start, end, (t0 + t1) * 0.5);
        let segment = Rect::from_min_max(
            Pos2::new(x0, rect.top()),
            Pos2::new(x1.max(x0 + 0.2), rect.bottom()),
        );
        ui.painter().rect_filled(segment, Rounding::same(0.0), color);
    }
}

fn overview_stacked_bar(ui: &mut Ui, p: &Palette, segments: &[(u64, Color32)]) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 10.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(5.0), p.raised);
    let total: u64 = segments.iter().map(|(bytes, _)| *bytes).sum();
    if total == 0 {
        return;
    }
    let visible = segments.iter().filter(|(bytes, _)| *bytes > 0).count();
    let gap = 2.0;
    let usable = (rect.width() - gap * visible.saturating_sub(1) as f32).max(0.0);
    let mut x = rect.left();
    for (bytes, color) in segments {
        if *bytes == 0 {
            continue;
        }
        let segment_width = usable * (*bytes as f64 / total as f64) as f32;
        let segment = Rect::from_min_size(
            Pos2::new(x, rect.top()),
            egui::vec2(segment_width.max(1.0), rect.height()),
        );
        ui.painter()
            .rect_filled(segment, Rounding::same(3.0), *color);
        x += segment_width + gap;
    }
}

fn overview_ring_gauge(ui: &mut Ui, p: &Palette, percent: Option<u8>) {
    let size = 54.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let center = rect.center();
    let radius: f32 = size * 0.5 - 5.0;
    let stroke_width: f32 = 5.0;
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(stroke_width, p.raised));
    if let Some(percent) = percent {
        let fraction = f32::from(percent.min(100)) / 100.0;
        if fraction > 0.0 {
            let steps = 40usize;
            let start_angle = -std::f32::consts::FRAC_PI_2;
            let sweep = std::f32::consts::TAU * fraction;
            let start_color = overview_accent_color(p);
            let end_color = overview_cyan_color(p);
            for index in 0..steps {
                let a0 = start_angle + sweep * (index as f32 / steps as f32);
                let a1 = start_angle + sweep * ((index + 1) as f32 / steps as f32);
                let p0 = Pos2::new(
                    center.x + radius * a0.cos(),
                    center.y + radius * a0.sin(),
                );
                let p1 = Pos2::new(
                    center.x + radius * a1.cos(),
                    center.y + radius * a1.sin(),
                );
                let color =
                    lerp_color(start_color, end_color, (index as f32 + 0.5) / steps as f32);
                ui.painter()
                    .line_segment([p0, p1], Stroke::new(stroke_width, color));
            }
        }
    }
    let text = percent
        .map(|value| format!("{value}%"))
        .unwrap_or_else(|| "—".to_string());
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        text,
        semibold(if percent.is_some() { 13.5 } else { 16.0 }),
        if percent.is_some() { p.text } else { p.muted },
    );
}

fn overview_sparkline(
    ui: &mut Ui,
    p: &Palette,
    history: &VecDeque<f32>,
    offline: bool,
) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::hover());
    let line_color = overview_cyan_color(p);
    if history.len() < 2 {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 1.0),
                Pos2::new(rect.right(), rect.bottom() - 1.0),
            ],
            Stroke::new(1.0_f32, with_alpha(line_color, 70)),
        );
        ui.painter().text(
            Pos2::new(rect.left() + 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            if offline {
                "Telemetry offline"
            } else {
                "Collecting live samples…"
            },
            FontId::proportional(8.8),
            p.faint,
        );
        return;
    }
    let points: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let t = index as f32 / (history.len() - 1) as f32;
            let x = rect.left() + rect.width() * t;
            let y = rect.bottom() - (value.clamp(0.0, 100.0) / 100.0) * rect.height();
            Pos2::new(x, y)
        })
        .collect();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let top = a.y.min(b.y);
        let segment = Rect::from_min_max(
            Pos2::new(a.x, top),
            Pos2::new(b.x, rect.bottom()),
        );
        if segment.width() > 0.0 && segment.height() > 0.0 {
            ui.painter().rect_filled(
                segment,
                Rounding::same(0.0),
                with_alpha(line_color, 24),
            );
        }
    }
    for pair in points.windows(2) {
        ui.painter()
            .line_segment([pair[0], pair[1]], Stroke::new(1.6_f32, line_color));
    }
}

fn overview_primary_cta(ui: &mut Ui, p: &Palette, label: &str) -> egui::Response {
    let width = ui.available_width().max(1.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 36.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let base = if p.dark { rgb(0xD96B38) } else { p.primary };
        let hover = if p.dark { rgb(0xC85A28) } else { p.primary_hover };
        let text_color = if p.dark { rgb(0x0B0806) } else { p.on_accent };
        let fill = if response.hovered() || response.is_pointer_button_down_on() {
            hover
        } else {
            base
        };
        ui.painter()
            .rect_filled(rect, Rounding::same(9.0), fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            semibold(12.5),
            text_color,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn overview_task_tile(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    description: &str,
    icon: &str,
    icon_fg: Color32,
    icon_bg: Color32,
    badge: &str,
    badge_fg: Color32,
    badge_bg: Color32,
    enabled: bool,
    hover: &str,
) -> egui::Response {
    let id = ui.make_persistent_id(("overview_task", title));
    let frame = egui::Frame::none()
        .fill(overview_tile_color(p))
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(9.0, 7.0));
    let output = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.set_min_height(62.0);
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(25.0, 25.0), Sense::hover());
            ui.painter().rect_filled(icon_rect, Rounding::same(7.0), icon_bg);
            ui.painter().rect_stroke(
                icon_rect,
                Rounding::same(7.0),
                Stroke::new(1.0_f32, with_alpha(icon_fg, 90)),
            );
            ui.painter().text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                icon,
                icon_font(12.5),
                icon_fg,
            );
            ui.add_space(1.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                overview_badge(ui, badge_fg, badge_bg, badge);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(title)
                                .font(semibold(11.5))
                                .color(if enabled { p.text } else { p.muted }),
                        )
                        .wrap(),
                    );
                });
            });
        });
        ui.add_space(4.0);
        ui.add(
            Label::new(RichText::new(description).size(10.2).color(p.muted)).wrap(),
        );
    });
    let rect = output.response.rect;
    let response = if enabled {
        ui.interact(rect, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hover)
    } else {
        ui.interact(rect, id, Sense::hover()).on_hover_text(hover)
    };
    if response.hovered() {
        let color = if enabled {
            overview_accent_color(p)
        } else {
            p.border_strong
        };
        ui.painter()
            .rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, color));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            Rounding::same(11.5),
            Stroke::new(2.0_f32, p.accent_bright),
        );
    }
    response
}

fn overview_diag_tile_spec(kind: DiagnosticKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        DiagnosticKind::DismRestoreHealth => (
            "DISM / RestoreHealth",
            "Repair the Windows component store",
            IC_DIAGNOSTICS,
        ),
        DiagnosticKind::SfcScannow => (
            "sfc /scannow",
            "Verify and repair protected system files",
            IC_FILES,
        ),
        DiagnosticKind::DxDiagExport => (
            "dxdiag",
            "Write a DirectX diagnostic report",
            IC_DOCUMENT,
        ),
        DiagnosticKind::MemoryDiagnostic => (
            "Memory Diagnostic",
            "Check RAM with Windows Memory Diagnostic",
            IC_RAM,
        ),
        _ => ("Diagnostic", "Run a local diagnostic task", IC_DIAGNOSTICS),
    }
}

fn overview_diag_icon_colors(kind: DiagnosticKind, p: &Palette) -> (Color32, Color32) {
    match kind {
        DiagnosticKind::DismRestoreHealth => (p.accent_bright, p.accent_soft),
        DiagnosticKind::SfcScannow => {
            (overview_cyan_color(p), with_alpha(overview_cyan_color(p), 30))
        }
        DiagnosticKind::DxDiagExport => (p.warning, p.warning_bg),
        DiagnosticKind::MemoryDiagnostic => (p.success, p.success_bg),
        _ => (p.accent_bright, p.accent_soft),
    }
}

fn overview_diag_badge(
    kind: DiagnosticKind,
    running_kind: Option<DiagnosticKind>,
    saved: Option<&OverviewDiagState>,
    is_admin: bool,
    p: &Palette,
) -> (String, Color32, Color32) {
    if running_kind == Some(kind) {
        return ("Running".to_string(), p.info, p.info_bg);
    }
    if let Some(state) = saved {
        return match state {
            OverviewDiagState::Passed => ("Passed".to_string(), p.success, p.success_bg),
            OverviewDiagState::NeedsAttention => {
                ("Needs attention".to_string(), p.warning, p.warning_bg)
            }
            OverviewDiagState::Failed => ("Failed".to_string(), p.danger, p.danger_bg),
            OverviewDiagState::Cancelled => ("Cancelled".to_string(), p.muted, p.inset),
            OverviewDiagState::Launched => ("Opened".to_string(), p.success, p.success_bg),
        };
    }
    if kind.requires_admin() && !is_admin {
        ("Needs admin".to_string(), p.warning, p.warning_bg)
    } else if kind.requires_admin() {
        ("Not run".to_string(), p.muted, p.inset)
    } else {
        ("Ready".to_string(), p.muted, p.inset)
    }
}

fn overview_diag_hover(
    kind: DiagnosticKind,
    running_kind: Option<DiagnosticKind>,
    saved: Option<&OverviewDiagState>,
    is_admin: bool,
) -> String {
    if let Some(running) = running_kind {
        if running == kind {
            return "Running on Diagnostics. Open Diagnostics to watch the live output or stop it."
                .to_string();
        }
        return "Another diagnostic task is running. Wait for it to finish on Diagnostics."
            .to_string();
    }
    if kind.requires_admin() && !is_admin {
        return "Needs Administrator rights. Opens Diagnostics and shows the normal Windows UAC prompt for this task."
            .to_string();
    }
    if matches!(saved, Some(OverviewDiagState::Launched)) {
        return "Windows Memory Diagnostic opened. The RAM test runs after you choose Restart now and restart Windows."
            .to_string();
    }
    "Opens Diagnostics and runs this task with live output.".to_string()
}

fn overview_drive_word(drive_health: Option<overview::DriveHealth>) -> &'static str {
    drive_health
        .map(overview::DriveHealth::label)
        .unwrap_or("not checked")
}

fn overview_drive_status(
    drive_health: Option<overview::DriveHealth>,
    junk_loading: bool,
) -> String {
    if drive_health.is_none() && junk_loading {
        "drive health checking…".to_string()
    } else {
        format!("drive health: {}", overview_drive_word(drive_health))
    }
}

/// Outcomes that still count toward the health ring. A completed RestoreHealth
/// supersedes an earlier CheckHealth result; a later CheckHealth counts again.
fn overview_integrity_outcomes(
    diag_results: &HashMap<DiagnosticKind, OverviewDiagState>,
    diag_order: &[DiagnosticKind],
) -> Vec<overview::IntegrityOutcome> {
    let outcome = |kind: DiagnosticKind| match diag_results.get(&kind) {
        Some(OverviewDiagState::Passed) => Some(overview::IntegrityOutcome::Passed),
        Some(OverviewDiagState::NeedsAttention) => {
            Some(overview::IntegrityOutcome::NeedsAttention)
        }
        Some(OverviewDiagState::Failed) => Some(overview::IntegrityOutcome::Failed),
        _ => None,
    };
    let include_check_health = {
        let check = diag_order
            .iter()
            .rposition(|kind| *kind == DiagnosticKind::DismCheckHealth);
        let restore = diag_order
            .iter()
            .rposition(|kind| *kind == DiagnosticKind::DismRestoreHealth);
        match (check, restore) {
            (Some(check), Some(restore)) => check > restore,
            _ => true,
        }
    };
    let mut outcomes = Vec::new();
    for kind in [
        DiagnosticKind::DismCheckHealth,
        DiagnosticKind::DismRestoreHealth,
        DiagnosticKind::SfcScannow,
    ] {
        if kind == DiagnosticKind::DismCheckHealth && !include_check_health {
            continue;
        }
        if let Some(outcome) = outcome(kind) {
            outcomes.push(outcome);
        }
    }
    outcomes
}

fn overview_health_subtext(
    integrity: &[overview::IntegrityOutcome],
    drive_health: Option<overview::DriveHealth>,
    junk_loading: bool,
) -> String {
    let failed = integrity.contains(&overview::IntegrityOutcome::Failed);
    let attention = integrity.contains(&overview::IntegrityOutcome::NeedsAttention);
    let passed = integrity.contains(&overview::IntegrityOutcome::Passed);
    let scan = if failed {
        "Integrity scan failed"
    } else if attention {
        "Integrity needs attention"
    } else if passed {
        "Integrity scan passed"
    } else {
        "No integrity scan yet"
    };
    let drive = if drive_health.is_none() && junk_loading {
        "drive checking…".to_string()
    } else {
        format!("drive {}", overview_drive_word(drive_health))
    };
    format!("{scan} · {drive}")
}

fn overview_junk_legend_text(label: &str, bytes: Option<u64>) -> String {
    format!(
        "{label} {}",
        bytes.map(format_bytes).unwrap_or_else(|| "—".to_string())
    )
}

fn overview_junk_footnote(junk: Option<&overview::JunkScan>, loading: bool) -> String {
    let Some(junk) = junk else {
        return if loading {
            "Measuring temp files and caches in the background. Locked or in-use files are skipped when cleaning.".to_string()
        } else {
            "Junk sizes have not been measured yet. Locked or in-use files are skipped when cleaning.".to_string()
        };
    };
    let mut foot = String::from(
        "Locked or in-use files are skipped. Cleaner measures first and asks before deleting.",
    );
    if junk.admin_cache_skipped {
        foot.push_str(" Windows cache folders need Administrator rights.");
    }
    if junk.skipped > 0 {
        foot.push_str(&format!(" {} items skipped.", junk.skipped));
    }
    if junk.errors > 0 {
        foot.push_str(&format!(
            " Scan errors: {}; sizes may be lower.",
            junk.errors
        ));
    }
    foot
}

fn overview_ram_amount(ram: Option<&overview::RamStats>) -> String {
    let Some(ram) = ram else {
        return "—".to_string();
    };
    if ram.total_bytes == 0 {
        return "—".to_string();
    }
    let gib = 1024.0 * 1024.0 * 1024.0;
    let used = ram.used_bytes as f64 / gib;
    let total = ram.total_bytes as f64 / gib;
    if total >= 10.0 {
        format!("{used:.1} / {total:.0} GB")
    } else {
        format!("{used:.1} / {total:.1} GB")
    }
}

fn overview_ram_footer(ram: &overview::RamStats) -> String {
    let mut parts = Vec::new();
    if let Some(kind) = &ram.kind {
        parts.push(kind.clone());
    }
    if let Some(speed) = ram.speed_mts {
        parts.push(format!("{speed} MT/s"));
    }
    if let Some(count) = ram.module_count {
        parts.push(format!("{count} modules"));
    }
    if parts.is_empty() {
        "Memory type not reported".to_string()
    } else {
        parts.join(" · ")
    }
}

fn overview_vt_pill(ui: &mut Ui, p: &Palette, text: &str, tone: VtTone) -> egui::Response {
    let (fg, bg) = match tone {
        VtTone::Success => (p.success, p.success_bg),
        VtTone::Danger => (p.danger, p.danger_bg),
        VtTone::Info => (p.info, p.info_bg),
        VtTone::Warning => (p.warning, p.warning_bg),
        VtTone::Muted => (p.muted, p.raised),
        VtTone::Faint => (p.faint, p.inset),
    };
    egui::Frame::none()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, with_alpha(fg, 70)))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.add(
                Label::new(RichText::new(text).font(semibold(10.0)).color(fg))
                    .truncate()
                    .selectable(false),
            );
        })
        .response
}

#[derive(Clone)]
struct OverviewProcessRow {
    key: String,
    name: String,
    pid: u32,
    cpu_percent: Option<f32>,
    ram_bytes: Option<u64>,
    vt_text: String,
    vt_tone: VtTone,
    vt_hover: Option<String>,
}

fn overview_vt_cell(hash: &HashState, state: &ProcessState) -> (String, VtTone, Option<String>) {
    if let HashState::Ready(value) = hash {
        let hash = value.to_ascii_lowercase();
        if state.checking_hash.as_deref() == Some(hash.as_str()) {
            return ("Checking…".to_string(), VtTone::Muted, None);
        }
        if state.vt_queue.contains(&hash) {
            return ("Queued".to_string(), VtTone::Faint, None);
        }
        if let Some(report) = state.vt_results.get(&hash) {
            let tone = match report.status {
                VirusTotalStatus::Clean => VtTone::Success,
                VirusTotalStatus::Flagged => VtTone::Danger,
                VirusTotalStatus::NotFound => VtTone::Info,
                VirusTotalStatus::RateLimited
                | VirusTotalStatus::ServerError
                | VirusTotalStatus::NetworkError
                | VirusTotalStatus::InvalidResponse => VtTone::Warning,
                VirusTotalStatus::MissingApiKey
                | VirusTotalStatus::InvalidApiKey
                | VirusTotalStatus::Forbidden => VtTone::Danger,
            };
            let text = overview::vt_status_label(
                true,
                Some(report.status),
                report.detections(),
                report.engines_total(),
            );
            return (text, tone, Some(report.message.clone()));
        }
    }
    if state.key.is_none() {
        return (
            overview::vt_status_label(false, None, 0, 0),
            VtTone::Muted,
            None,
        );
    }
    match hash {
        HashState::Ready(_) => (
            overview::vt_status_label(true, None, 0, 0),
            VtTone::Faint,
            None,
        ),
        HashState::Unavailable(reason) => (
            "Not checked".to_string(),
            VtTone::Faint,
            Some(reason.clone()),
        ),
        HashState::Pending | HashState::Hashing => {
            ("Hashing…".to_string(), VtTone::Muted, None)
        }
    }
}

fn overview_process_rows(
    state: &ProcessState,
    total_ram_bytes: u64,
    limit: usize,
) -> Vec<OverviewProcessRow> {
    let mut rows: Vec<OverviewProcessRow> = state
        .processes
        .iter()
        .filter(|process| process.pid != 0)
        .map(|process| {
            let usage = state.usage.get(&process.pid).copied().unwrap_or_default();
            let ram_bytes = usage.memory_percent.and_then(|percent| {
                if total_ram_bytes > 0 {
                    Some((percent as f64 / 100.0 * total_ram_bytes as f64) as u64)
                } else {
                    None
                }
            });
            let (vt_text, vt_tone, vt_hover) = overview_vt_cell(&process.hash, state);
            OverviewProcessRow {
                key: process_group_key(process),
                name: process.name.clone(),
                pid: process.pid,
                cpu_percent: usage.cpu_percent,
                ram_bytes,
                vt_text,
                vt_tone,
                vt_hover,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        let cpu = b
            .cpu_percent
            .unwrap_or(-1.0)
            .total_cmp(&a.cpu_percent.unwrap_or(-1.0));
        if cpu != std::cmp::Ordering::Equal {
            return cpu;
        }
        let memory = b.ram_bytes.unwrap_or(0).cmp(&a.ram_bytes.unwrap_or(0));
        if memory != std::cmp::Ordering::Equal {
            return memory;
        }
        a.name.to_lowercase().cmp(&b.name.to_lowercase())
    });
    rows.truncate(limit);
    rows
}

fn diag_task_card(
    ui: &mut Ui,
    p: &Palette,
    kind: DiagnosticKind,
    any_running: bool,
    is_admin: bool,
) -> bool {
    let mut clicked = false;
    let icon = match kind {
        DiagnosticKind::DismCheckHealth | DiagnosticKind::DismRestoreHealth => IC_DIAGNOSTICS,
        DiagnosticKind::SfcScannow => IC_DOCUMENT,
        DiagnosticKind::MemoryDiagnostic => IC_PROCESSES,
        DiagnosticKind::DxDiagExport | DiagnosticKind::DxDiagLaunch => IC_DOCUMENT,
    };

    card(ui, p, |ui| {
        ui.set_min_height(198.0);
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            icon_tile(ui, p, icon, 34.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add(Label::new(
                    RichText::new(kind.title())
                        .font(semibold(15.0))
                        .color(p.text),
                ));
                ui.horizontal_wrapped(|ui| {
                    if kind.requires_admin() {
                        if is_admin {
                            pill(ui, p, Some(IC_SHIELD), "Administrator", p.info, p.info_bg);
                        } else {
                            pill(
                                ui,
                                p,
                                Some(IC_SHIELD),
                                "Admin required",
                                p.warning,
                                p.warning_bg,
                            );
                        }
                    } else if kind == DiagnosticKind::MemoryDiagnostic {
                        pill(ui, p, Some(IC_SHIELD), "UAC prompt", p.muted, p.inset);
                    } else {
                        pill(ui, p, None, "No admin needed", p.success, p.success_bg);
                    }
                    pill(ui, p, None, kind.estimate(), p.muted, p.inset);
                });
            });
        });
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new(kind.description())
                    .size(12.5)
                    .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        inset_frame(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                Label::new(
                    RichText::new(kind.command_preview())
                        .monospace()
                        .size(11.0)
                        .color(p.muted),
                )
                .wrap(),
            );
        });
        ui.add_space(10.0);
        let run_label = match kind {
            DiagnosticKind::DismCheckHealth => "Run CheckHealth",
            DiagnosticKind::DismRestoreHealth => "Run RestoreHealth",
            DiagnosticKind::SfcScannow => "Run scannow",
            DiagnosticKind::MemoryDiagnostic => "Open Memory Diagnostic",
            _ => "Run",
        };
        let label = if kind.requires_admin() && !is_admin {
            "Run as administrator"
        } else {
            run_label
        };
        if action_button(ui, p, label, ButtonKind::Primary, !any_running).clicked() {
            clicked = true;
        }
    });
    clicked
}

fn diag_dxdiag_card(ui: &mut Ui, p: &Palette, any_running: bool) -> (bool, bool) {
    let mut export = false;
    let mut launch = false;
    card(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            icon_tile(ui, p, IC_DOCUMENT, 34.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add(Label::new(
                    RichText::new("DirectX Diagnostic Tool (dxdiag)")
                        .font(semibold(15.0))
                        .color(p.text),
                ));
                ui.horizontal_wrapped(|ui| {
                    pill(ui, p, None, "No admin needed", p.success, p.success_bg);
                    pill(ui, p, None, "Under 1 minute", p.muted, p.inset);
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(ui, p, "Launch dxdiag", ButtonKind::Secondary, !any_running)
                    .clicked()
                {
                    launch = true;
                }
                if action_button(ui, p, "Export report", ButtonKind::Primary, !any_running).clicked()
                {
                    export = true;
                }
            });
        });
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new("Export runs dxdiag.exe /t and writes a full system report to Ferrite's reports folder. Launch opens the tool for manual inspection or saving.")
                    .size(12.5)
                    .color(p.muted),
            )
            .wrap(),
        );
    });
    (export, launch)
}

fn save_diag_log(active: &mut ActiveDiag) {
    let dir = match winutil::reports_dir() {
        Ok(dir) => dir,
        Err(message) => {
            active.note = Some(Notice::error(message));
            return;
        }
    };
    let path = dir.join(format!(
        "{}-{}.log",
        active.kind.cli_id(),
        file_timestamp_now()
    ));
    let mut text = String::new();
    text.push_str("Ferrite diagnostic log\r\n");
    text.push_str(&format!("Task: {}\r\n", active.kind.title()));
    text.push_str(&format!("Command: {}\r\n", active.kind.command_preview()));
    text.push_str(&format!("Elapsed: {}\r\n", format_elapsed(active.elapsed())));
    if let Some(outcome) = &active.outcome {
        text.push_str(&format!("Result: {}\r\n", outcome.summary));
        text.push_str(&format!("Exit code: {:?}\r\n", outcome.exit_code));
        if let Some(report) = &outcome.report_path {
            text.push_str(&format!("Report: {}\r\n", report.display()));
        }
    } else {
        text.push_str(&format!("Status: {}\r\n", active.status));
    }
    text.push_str("\r\n");
    text.push_str(&active.log.join("\r\n"));
    text.push_str("\r\n");
    active.note = Some(match processes::write_text_file(&path, &text) {
        Ok(()) => Notice::info(format!("Log saved to {}", path.display())),
        Err(message) => Notice::error(message),
    });
}

impl eframe::App for FerriteApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.applied_theme != Some(self.theme_setting) {
            ctx.set_theme(theme_preference(self.theme_setting));
            self.applied_theme = Some(self.theme_setting);
        }
        if self.applied_accent != Some(self.accent) {
            apply_theme(ctx, self.accent);
            self.applied_accent = Some(self.accent);
        }
        let dark = theme_is_dark(ctx, self.theme_setting);

        self.poll_diag();
        self.poll_overview();
        self.poll_cleaner();
        self.poll_files();
        self.poll_watch();
        self.poll_privacy();
        self.poll_processes();
        self.poll_vt();
        self.poll_apps();
        self.poll_startup();
        self.poll_bsod();
        self.poll_restore();
        self.poll_eventlog();
        self.poll_hardware();
        self.poll_tweaks();
        self.poll_updates();
        self.poll_disks();
        self.poll_disk_maintenance();
        self.poll_security();
        self.poll_security_exclusions();
        self.poll_ram();
        self.poll_nic();
        self.poll_speedtest();

        if let Some((_, at)) = &self.global_notice {
            if at.elapsed() > Duration::from_secs(14) {
                self.global_notice = None;
            }
        }

        if let Some(kind) = self.pending_startup_task.take() {
            self.section = Section::Diagnostics;
            self.startup_task_page = true;
            self.start_diag(kind, ctx);
        }

        let p = Palette::for_theme(dark, self.accent);
        self.sidebar(ctx, &p);
        self.central(ctx, &p);
        if self.section != Section::Overview {
            self.stop_overview_telemetry();
        }
        if self.section != Section::Overview && self.section != Section::Processes {
            self.stop_process_monitor();
        }
        self.restore_confirm_window(ctx, &p);
        self.cleaner_confirm_window(ctx, &p);
        self.files_confirm_window(ctx, &p);
        self.privacy_confirm_window(ctx, &p);
        self.process_confirm_window(ctx, &p);
        self.uninstall_confirm_window(ctx, &p);
        self.nic_confirm_window(ctx, &p);
        self.disk_maint_confirm_window(ctx, &p);
        self.security_exclusion_confirm_window(ctx, &p);
        self.tweaks_confirm_window(ctx, &p);
        self.updates_confirm_window(ctx, &p);
        self.settings_window(ctx, &p);

        if self.startup_task_page && self.section != Section::Diagnostics {
            self.startup_task_page = false;
        }
        if let Some(section) = next_recorded_section(
            self.remember_last_page,
            self.startup_task_page,
            self.last_recorded_section,
            self.section,
        ) {
            self.last_recorded_section = section;
            self.save_profile();
        }

        if self.needs_repaint() {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else if self.processes.rx.is_some() {
            // Poll the live process monitor several times per second.
            ctx.request_repaint_after(Duration::from_millis(200));
        } else if self.overview.telemetry_rx.is_some() || self.overview.junk_rx.is_some() {
            // Pick up live telemetry samples and the background junk scan.
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if self.files.watch_rx.is_some() {
            // Pick up deletions on disk while the folder map is open.
            ctx.request_repaint_after(Duration::from_millis(500));
        } else if self.apps.pending_refresh.is_some() || self.ram.booster_enabled {
            // Check regularly for uninstall results and RAM booster activity.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let pid = self.disks.maintenance.pid.load(Ordering::Relaxed);
        if pid != 0 {
            if let Some(cancel) = &self.disks.maintenance.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            disk::stop_volume_maintenance(pid);
        }
    }
}

#[derive(Default)]
struct ProcessDetailActions {
    toggle_key_settings: bool,
    check_hash: Option<String>,
    open_url: Option<String>,
}

fn cleaner_card(
    ui: &mut Ui,
    p: &Palette,
    row: &mut CleanerRow,
    is_admin: bool,
    can_edit: bool,
    preferred: &mut HashSet<String>,
) -> bool {
    let locked_admin = row.category.requires_admin() && !is_admin;
    let can_toggle = can_edit && !locked_admin;
    let mut changed = false;

    card(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let before = row.selected;
            let response = copper_checkbox_named(
                ui,
                p,
                &mut row.selected,
                can_toggle,
                "",
                row.category.name(),
            );
            if locked_admin {
                row.selected = false;
            }
            if response.changed() && before != row.selected && row.selected {
                row.scan = None;
                row.clean_result = None;
            }
            if response.changed() && !locked_admin {
                if row.selected {
                    preferred.insert(row.category.id().to_string());
                } else {
                    preferred.remove(row.category.id());
                }
                changed = true;
            }
            ui.add_space(4.0);

            let left_width = (ui.available_width() - 172.0).max(210.0);
            ui.vertical(|ui| {
                ui.set_max_width(left_width);
                ui.horizontal_wrapped(|ui| {
                    ui.add(Label::new(
                        RichText::new(row.category.name())
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    if row.category.requires_admin() {
                        if is_admin {
                            pill(ui, p, Some(IC_SHIELD), "Administrator", p.info, p.info_bg);
                        } else {
                            pill(
                                ui,
                                p,
                                Some(IC_SHIELD),
                                "Administrator required",
                                p.warning,
                                p.warning_bg,
                            );
                        }
                    }
                    if row.category.is_optional() {
                        pill(ui, p, None, "Optional", p.muted, p.inset);
                    }
                });
                let path_text = row
                    .category
                    .root()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Folder unavailable on this system".to_string());
                ui.add(
                    Label::new(
                        RichText::new(path_text)
                            .monospace()
                            .size(11.0)
                            .color(p.faint),
                    )
                    .wrap(),
                );
                ui.add_space(3.0);
                ui.add(
                    Label::new(
                        RichText::new(row.category.description())
                            .size(12.5)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add(
                    Label::new(
                        RichText::new(row.category.note())
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );

                let (issues, skipped) = if let Some(scan) = &row.scan {
                    (scan.errors.clone(), scan.skipped)
                } else if let Some(clean) = &row.clean_result {
                    (clean.errors.clone(), clean.skipped)
                } else {
                    (Vec::new(), 0)
                };
                if !issues.is_empty() {
                    ui.add_space(3.0);
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Details ({} message{})",
                            issues.len(),
                            if issues.len() == 1 { "" } else { "s" }
                        ))
                        .size(11.0)
                        .color(p.muted),
                    )
                    .id_salt((row.category.id(), "issues"))
                    .show(ui, |ui| {
                        for issue in &issues {
                            ui.add(
                                Label::new(RichText::new(issue).size(10.5).color(p.muted))
                                    .wrap(),
                            );
                        }
                        ui.add(
                            Label::new(
                                RichText::new(format!(
                                    "Skipped or inaccessible items: {skipped}. Showing at most {} messages.",
                                    cleaner::MAX_ERROR_SAMPLES
                                ))
                                .size(10.0)
                                .color(p.faint),
                            )
                            .wrap(),
                        );
                    });
                }
            });

            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                ui.set_min_width(156.0);
                if row.cleaning {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                        ui.add(Label::new(
                            RichText::new("Cleaning…").size(12.0).color(p.muted),
                        ));
                    });
                } else if row.scanning {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                        ui.add(Label::new(
                            RichText::new("Scanning…").size(12.0).color(p.muted),
                        ));
                    });
                } else if let Some(scan) = &row.scan {
                    if scan.missing {
                        ui.add(Label::new(
                            RichText::new("Not found")
                                .font(semibold(14.0))
                                .color(p.muted),
                        ));
                        ui.add(Label::new(
                            RichText::new("Folder does not exist").size(11.0).color(p.faint),
                        ));
                    } else {
                        ui.add(Label::new(
                            RichText::new(format_bytes(scan.bytes))
                                .font(semibold(21.0))
                                .color(p.text),
                        ));
                        ui.add(Label::new(
                            RichText::new(format!("{} files · {} folders", scan.files, scan.dirs))
                                .size(11.0)
                                .color(p.muted),
                        ));
                        if scan.skipped > 0 {
                            ui.add(Label::new(
                                RichText::new(format!("{} inaccessible", scan.skipped))
                                    .size(11.0)
                                    .color(p.warning),
                            ));
                        }
                    }
                } else if let Some(clean) = &row.clean_result {
                    ui.add(Label::new(
                        RichText::new(format!("Cleaned {}", format_bytes(clean.bytes_freed)))
                            .font(semibold(14.0))
                            .color(if clean.has_issues() {
                                p.warning
                            } else {
                                p.success
                            }),
                    ));
                    ui.add(Label::new(
                        RichText::new(format!(
                            "{} files · {} folders removed",
                            clean.files_deleted, clean.dirs_deleted
                        ))
                        .size(11.0)
                        .color(p.muted),
                    ));
                    if clean.skipped > 0 {
                        ui.add(Label::new(
                            RichText::new(format!("{} skipped (in use or denied)", clean.skipped))
                                .size(11.0)
                                .color(p.warning),
                        ));
                    }
                } else {
                    ui.add(Label::new(
                        RichText::new("Not scanned")
                            .font(semibold(13.0))
                            .color(p.muted),
                    ));
                    ui.add(Label::new(
                        RichText::new("Select, then Scan").size(11.0).color(p.faint),
                    ));
                }
            });
        });
    });
    changed
}

fn process_matches(process: &ProcessInfo, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if process.name.to_lowercase().contains(query) {
        return true;
    }
    if process.pid.to_string().contains(query) {
        return true;
    }
    if let Some(path) = &process.path {
        if path.to_string_lossy().to_lowercase().contains(query) {
            return true;
        }
    }
    if let Some(hash) = process.hash.ready_hash() {
        if hash.contains(query) {
            return true;
        }
    }
    false
}

fn disk_health_colors(rating: disk::HealthRating, p: &Palette) -> (Color32, Color32) {
    match rating {
        disk::HealthRating::Good => (p.success, p.success_bg),
        disk::HealthRating::Caution => (p.warning, p.warning_bg),
        disk::HealthRating::Bad => (p.danger, p.danger_bg),
        disk::HealthRating::Unknown => (p.muted, p.inset),
    }
}

fn disk_health_icon(rating: disk::HealthRating) -> &'static str {
    match rating {
        disk::HealthRating::Good => IC_CHECK,
        disk::HealthRating::Caution => IC_WARN,
        disk::HealthRating::Bad => IC_ERROR,
        disk::HealthRating::Unknown => IC_INFO,
    }
}

fn disk_temperature_is_hot(disk: &disk::DiskInfo) -> bool {
    let Some(temperature) = disk.temperature_c else {
        return false;
    };
    disk.temperature_critical_c
        .is_some_and(|limit| temperature >= limit)
        || disk
            .temperature_warning_c
            .is_some_and(|limit| temperature >= limit)
}

fn disk_temperature_color(disk: &disk::DiskInfo, p: &Palette) -> Color32 {
    if let Some(temperature) = disk.temperature_c {
        if disk
            .temperature_critical_c
            .is_some_and(|limit| temperature >= limit)
        {
            return p.danger;
        }
        if disk
            .temperature_warning_c
            .is_some_and(|limit| temperature >= limit)
        {
            return p.warning;
        }
    }
    p.text
}

fn disk_metric_tile(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    value: &str,
    value_color: Color32,
) {
    egui::Frame::none()
        .fill(p.inset)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(9.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(124.0);
            ui.add(
                Label::new(RichText::new(label).font(semibold(9.5)).color(p.faint))
                    .selectable(false),
            );
            ui.add(
                Label::new(
                    RichText::new(value)
                        .font(semibold(14.0))
                        .color(value_color),
                )
                .truncate()
                .selectable(false),
            )
            .on_hover_text(value);
        });
}

fn disk_smart_table(ui: &mut Ui, p: &Palette, attributes: &[disk::SmartAttribute]) {
    egui::Frame::none()
        .fill(p.inset)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let id_width = 28.0;
            let name_width = 150.0;
            let value_width = 42.0;
            let worst_width = 42.0;
            let threshold_width = 54.0;
            let gaps = 5.0 * ui.spacing().item_spacing.x;
            let fixed = id_width + name_width + value_width + worst_width + threshold_width;
            let raw_width = (ui.available_width() - fixed - gaps).max(90.0);
            ui.horizontal(|ui| {
                width_cell(ui, id_width, false, |ui| table_header(ui, p, "ID"));
                width_cell(ui, name_width, false, |ui| table_header(ui, p, "Attribute"));
                width_cell(ui, value_width, true, |ui| table_header(ui, p, "Cur"));
                width_cell(ui, worst_width, true, |ui| table_header(ui, p, "Worst"));
                width_cell(ui, threshold_width, true, |ui| table_header(ui, p, "Thresh"));
                width_cell(ui, raw_width, false, |ui| table_header(ui, p, "Raw"));
            });
            ui.add_space(3.0);
            for attribute in attributes {
                ui.horizontal(|ui| {
                    width_cell(ui, id_width, false, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(attribute.id.to_string())
                                    .monospace()
                                    .size(11.5)
                                    .color(p.muted),
                            )
                            .selectable(false),
                        );
                    });
                    width_cell(ui, name_width, false, |ui| {
                        ui.add(
                            Label::new(RichText::new(attribute.name).size(11.5).color(p.text))
                                .truncate()
                                .selectable(false),
                        )
                        .on_hover_text(attribute.name);
                    });
                    width_cell(ui, value_width, true, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(attribute.value.to_string())
                                    .size(11.5)
                                    .color(p.text),
                            )
                            .selectable(false),
                        );
                    });
                    width_cell(ui, worst_width, true, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(attribute.worst.to_string())
                                    .size(11.5)
                                    .color(p.text),
                            )
                            .selectable(false),
                        );
                    });
                    width_cell(ui, threshold_width, true, |ui| {
                        let threshold = attribute
                            .threshold
                            .map_or_else(|| "—".to_string(), |value| value.to_string());
                        ui.add(
                            Label::new(RichText::new(threshold).size(11.5).color(p.text))
                                .selectable(false),
                        );
                    });
                    width_cell(ui, raw_width, false, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(&attribute.raw_display)
                                    .size(11.5)
                                    .color(p.text),
                            )
                            .truncate()
                            .selectable(false),
                        )
                        .on_hover_text(attribute.raw_display.as_str());
                    });
                });
            }
        });
}

fn disk_history_ui(
    ui: &mut Ui,
    p: &Palette,
    entry: Option<&disk::DiskHistoryEntry>,
    metric: &mut disk::DiskHistoryMetric,
) {
    detail_caption(ui, p, "HEALTH HISTORY");
    let points: &[disk::DiskHistoryPoint] = entry
        .map(|entry| entry.points.as_slice())
        .unwrap_or(&[]);
    ui.horizontal_wrapped(|ui| {
        ui.add(
            Label::new(RichText::new("Metric").size(12.0).color(p.muted)).selectable(false),
        );
        egui::ComboBox::from_id_salt("disk_history_metric")
            .selected_text(metric.label())
            .width(210.0)
            .show_ui(ui, |ui| {
                for option in disk::DiskHistoryMetric::ALL {
                    ui.selectable_value(metric, option, option.label());
                }
            });
        if let Some(last) = points.last() {
            ui.add(
                Label::new(
                    RichText::new(format!(
                        "{} readings · last {}",
                        points.len(),
                        short_timestamp(last.timestamp)
                    ))
                    .size(11.5)
                    .color(p.faint),
                )
                .wrap(),
            );
        }
    });
    if points.is_empty() {
        ui.add_space(4.0);
        ui.add(
            Label::new(
                RichText::new("No saved readings yet. Each drive scan or Refresh adds one point. History stays on this PC (up to 200 readings per drive).")
                    .size(11.5)
                    .color(p.muted),
            )
            .wrap(),
        );
        return;
    }
    let stats = disk::metric_stats(points, *metric);
    if stats.count == 0 {
        ui.add_space(4.0);
        ui.add(
            Label::new(
                RichText::new(format!(
                    "No saved readings for {} yet. Pick another metric or scan again after Windows reports it.",
                    metric.label()
                ))
                .size(11.5)
                .color(p.muted),
            )
            .wrap(),
        );
        return;
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let text_for = |value: Option<f64>| {
            value
                .map(|value| metric.format_value(value))
                .unwrap_or_else(|| "—".to_string())
        };
        let latest = text_for(stats.latest);
        let average = text_for(stats.average);
        let min = text_for(stats.min);
        let max = text_for(stats.max);
        disk_metric_tile(ui, p, "LATEST", &latest, p.text);
        disk_metric_tile(ui, p, "AVERAGE", &average, p.text);
        disk_metric_tile(ui, p, "MIN", &min, p.text);
        disk_metric_tile(ui, p, "MAX", &max, p.text);
        disk_metric_tile(ui, p, "READINGS", &stats.count.to_string(), p.muted);
    });
    ui.add_space(6.0);

    let data: Vec<(u64, f64)> = points
        .iter()
        .filter_map(|point| metric.value(point).map(|value| (point.timestamp, value)))
        .collect();
    let chart_size = egui::vec2(ui.available_width().max(240.0), 156.0);
    let (rect, _) = ui.allocate_exact_size(chart_size, Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, Rounding::same(10.0), p.inset);
    let plot = Rect::from_min_max(
        egui::pos2(rect.left() + 58.0, rect.top() + 12.0),
        egui::pos2(rect.right() - 12.0, rect.bottom() - 24.0),
    );
    let (mut y_min, mut y_max) = data.iter().fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(min, max), (_, value)| (min.min(*value), max.max(*value)),
    );
    if *metric == disk::DiskHistoryMetric::Health {
        y_min = 0.0;
        y_max = 2.0;
    } else if (y_max - y_min).abs() < f64::EPSILON {
        let pad = (y_max.abs() * 0.05).max(1.0);
        y_min = (y_min - pad).max(0.0);
        y_max = y_max + pad;
        if y_max <= y_min {
            y_max = y_min + 1.0;
        }
    }
    let y_span = (y_max - y_min).max(f64::EPSILON);
    let y_for = |value: f64| -> f32 {
        plot.bottom() - ((value - y_min) / y_span).clamp(0.0, 1.0) as f32 * plot.height()
    };
    for (fraction, tick) in [
        (0.0_f32, y_max),
        (0.5_f32, (y_min + y_max) / 2.0),
        (1.0_f32, y_min),
    ] {
        let y = plot.top() + fraction * plot.height();
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            Stroke::new(1.0_f32, p.border),
        );
        painter.text(
            egui::pos2(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            metric.format_value(tick),
            FontId::proportional(10.0),
            p.faint,
        );
    }
    let x_for = |timestamp: u64, t_min: u64, t_max: u64| -> f32 {
        if data.len() == 1 || t_max <= t_min {
            plot.center().x
        } else {
            let fraction = (timestamp.saturating_sub(t_min)) as f64 / (t_max - t_min) as f64;
            plot.left() + fraction as f32 * plot.width()
        }
    };
    let t_min = data.first().map(|(timestamp, _)| *timestamp).unwrap_or(0);
    let t_max = data.last().map(|(timestamp, _)| *timestamp).unwrap_or(0);
    let positions: Vec<egui::Pos2> = data
        .iter()
        .map(|(timestamp, value)| egui::pos2(x_for(*timestamp, t_min, t_max), y_for(*value)))
        .collect();
    if positions.len() >= 2 {
        painter.add(egui::Shape::line(
            positions.clone(),
            Stroke::new(2.0_f32, p.accent),
        ));
    }
    for (index, position) in positions.iter().enumerate() {
        let radius = if index + 1 == positions.len() { 3.5 } else { 2.5 };
        painter.circle_filled(*position, radius, p.accent);
    }
    if data.len() == 1 {
        painter.text(
            egui::pos2(rect.center().x, rect.bottom() - 4.0),
            Align2::CENTER_BOTTOM,
            short_timestamp(t_min),
            FontId::proportional(10.0),
            p.faint,
        );
    } else {
        painter.text(
            egui::pos2(plot.left(), rect.bottom() - 4.0),
            Align2::LEFT_BOTTOM,
            short_timestamp(t_min),
            FontId::proportional(10.0),
            p.faint,
        );
        painter.text(
            egui::pos2(plot.right(), rect.bottom() - 4.0),
            Align2::RIGHT_BOTTOM,
            short_timestamp(t_max),
            FontId::proportional(10.0),
            p.faint,
        );
    }
    ui.add_space(3.0);
    ui.add(
        Label::new(
            RichText::new("One point per drive scan, oldest on the left. Up to 200 readings are kept per drive on this PC.")
                .size(11.0)
                .color(p.faint),
        )
        .wrap(),
    );
}

fn volume_action_menu_items(
    ui: &mut Ui,
    disk: &disk::DiskInfo,
    is_admin: bool,
    maintenance_running: bool,
    request: &mut Option<DiskMaintenanceConfirm>,
) {
    let Some(action) = disk::volume_action(disk) else {
        return;
    };
    for letter in &disk.drive_letters {
        let Some(letter) = disk::normalize_drive_letter(letter) else {
            continue;
        };
        let label = format!("{} {}", action.label(), letter);
        let enabled = is_admin && !maintenance_running;
        let item = menu_item(ui, &label, enabled);
        let item = if !is_admin {
            item.on_disabled_hover_text(DISK_MAINT_ADMIN_HINT)
        } else if maintenance_running {
            item.on_disabled_hover_text(DISK_MAINT_BUSY_HINT)
        } else {
            match disk::defrag_command_preview(&letter, action) {
                Some(preview) => item.on_hover_text(format!("Runs {preview}.")),
                None => item,
            }
        };
        if item.clicked() {
            *request = Some(DiskMaintenanceConfirm::from_disk(disk, letter, action));
        }
    }
}

fn disk_detail_ui(
    ui: &mut Ui,
    p: &Palette,
    disk: &disk::DiskInfo,
    history: Option<&disk::DiskHistoryEntry>,
    history_metric: &mut disk::DiskHistoryMetric,
    maint: &mut DiskMaintUi<'_>,
) {
    let is_admin = maint.is_admin;
    let maintenance_running = maint.running;
    ui.set_min_width(ui.available_width());
    ui.add(
        Label::new(
            RichText::new(&disk.model)
                .font(semibold(19.0))
                .color(p.text),
        )
        .wrap(),
    );
    let mut subtitle = vec![format!("Disk {}", disk.number), disk.bus.to_string()];
    if disk.media != disk::MediaKind::Unknown {
        subtitle.push(disk.media.label().to_string());
    }
    if let Some(capacity) = disk.capacity_bytes {
        subtitle.push(format_bytes(capacity));
    }
    if !disk.drive_letters.is_empty() {
        subtitle.push(disk.drive_letters.join(", "));
    }
    ui.add(
        Label::new(RichText::new(subtitle.join(" · ")).size(12.0).color(p.muted))
            .wrap()
            .selectable(false),
    );
    ui.add_space(10.0);

    let (health_fg, health_bg) = disk_health_colors(disk.health, p);
    egui::Frame::none()
        .fill(health_bg)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let icon = disk_health_icon(disk.health);
                ui.add(
                    Label::new(RichText::new(icon).font(icon_font(15.0)).color(health_fg))
                        .selectable(false),
                );
                ui.add(
                    Label::new(
                        RichText::new(disk.health.label())
                            .font(semibold(16.5))
                            .color(health_fg),
                    )
                    .selectable(false),
                );
            });
            ui.add_space(2.0);
            let summary_color = if disk.health == disk::HealthRating::Unknown {
                p.muted
            } else {
                p.text
            };
            ui.add(
                Label::new(RichText::new(&disk.health_summary).size(12.5).color(summary_color))
                    .wrap(),
            );
            for note in &disk.health_notes {
                ui.horizontal_top(|ui| {
                    ui.add(
                        Label::new(RichText::new("•").size(12.5).color(health_fg))
                            .selectable(false),
                    );
                    ui.add(Label::new(RichText::new(note).size(12.5).color(p.text)).wrap());
                });
            }
        });
    if disk.health == disk::HealthRating::Unknown {
        if let Some(hint) = &disk.health_hint {
            ui.add_space(6.0);
            ui.add(Label::new(RichText::new(hint).size(12.0).color(p.muted)).wrap());
        }
    }

    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        let temperature_text = disk
            .temperature_c
            .map_or_else(|| "—".to_string(), |temperature| format!("{temperature} °C"));
        disk_metric_tile(
            ui,
            p,
            "TEMPERATURE",
            &temperature_text,
            disk_temperature_color(disk, p),
        );
        let hours_text = disk.power_on_hours.map_or_else(
            || "—".to_string(),
            |hours| format!("{} h", disk::group_digits(hours)),
        );
        disk_metric_tile(ui, p, "POWER-ON HOURS", &hours_text, p.text);
        let cycles_text = disk
            .power_cycles
            .map_or_else(|| "—".to_string(), disk::group_digits);
        disk_metric_tile(ui, p, "POWER CYCLES", &cycles_text, p.text);
        if let Some(life) = disk.life_remaining_percent {
            disk_metric_tile(ui, p, "LIFE REMAINING", &format!("{life}%"), p.text);
        }
        if let Some(bytes) = disk.host_reads_bytes {
            disk_metric_tile(ui, p, "HOST READS", &format_bytes(bytes), p.text);
        }
        if let Some(bytes) = disk.host_writes_bytes {
            disk_metric_tile(ui, p, "HOST WRITES", &format_bytes(bytes), p.text);
        }
    });
    ui.add_space(12.0);
    detail_caption(ui, p, "DRIVE MAINTENANCE");
    match disk::volume_action(disk) {
        Some(action) => {
            if disk.drive_letters.is_empty() {
                ui.add(
                    Label::new(
                        RichText::new(
                            "This drive has no drive letter, so there is no volume to defragment or trim.",
                        )
                        .size(12.0)
                        .color(p.muted),
                    )
                    .wrap(),
                );
            } else {
                let hint = match action {
                    disk::VolumeAction::Defragment => {
                        "Defragment puts the pieces of each file back together on a hard drive. It can take minutes to hours. Do not unplug the drive while it runs."
                    }
                    disk::VolumeAction::Trim => {
                        "Trim tells an SSD which blocks are free so it can reuse them. It does not erase your files. Do not unplug the drive while it runs."
                    }
                };
                ui.add(Label::new(RichText::new(hint).size(11.5).color(p.muted)).wrap());
                ui.add_space(6.0);
                for letter in &disk.drive_letters {
                    let Some(normalized) = disk::normalize_drive_letter(letter) else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new(
                                RichText::new(&normalized)
                                    .monospace()
                                    .size(12.5)
                                    .color(p.text),
                            )
                            .selectable(false),
                        );
                        let enabled = is_admin && !maintenance_running;
                        let button =
                            action_button(ui, p, action.label(), ButtonKind::Secondary, enabled);
                        let button = if !is_admin {
                            button.on_disabled_hover_text(DISK_MAINT_ADMIN_HINT)
                        } else if maintenance_running {
                            button.on_disabled_hover_text(DISK_MAINT_BUSY_HINT)
                        } else if let Some(preview) =
                            disk::defrag_command_preview(&normalized, action)
                        {
                            button.on_hover_text(format!("Runs {preview}."))
                        } else {
                            button
                        };
                        if button.clicked() {
                            *maint.request =
                                Some(DiskMaintenanceConfirm::from_disk(disk, normalized.clone(), action));
                        }
                    });
                    ui.add_space(3.0);
                }
            }
        }
        None => {
            ui.add(
                Label::new(
                    RichText::new(disk::volume_action_hint(disk))
                        .size(12.0)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
    }
    ui.add_space(12.0);
    disk_history_ui(ui, p, history, history_metric);

    detail_caption(ui, p, "DRIVE DETAILS");
    info_row(ui, p, "Disk number", &format!("Disk {}", disk.number));
    let serial = if disk.serial.is_empty() {
        "—"
    } else {
        disk.serial.as_str()
    };
    info_row(ui, p, "Serial number", serial);
    let firmware = if disk.firmware.is_empty() {
        "—"
    } else {
        disk.firmware.as_str()
    };
    info_row(ui, p, "Firmware", firmware);
    info_row(ui, p, "Interface", disk.bus);
    info_row(ui, p, "Media type", disk.media.label());
    let capacity_text = disk.capacity_bytes.map_or_else(
        || "—".to_string(),
        |capacity| {
            format!(
                "{} ({} bytes)",
                format_bytes(capacity),
                disk::group_digits(capacity)
            )
        },
    );
    info_row(ui, p, "Capacity", &capacity_text);
    let letters_text = if disk.drive_letters.is_empty() {
        "None".to_string()
    } else {
        disk.drive_letters.join(", ")
    };
    info_row(ui, p, "Drive letters", &letters_text);
    let health_source = if disk.nvme.is_some() {
        "NVMe health log"
    } else if disk.predict_failure.is_some() || !disk.smart_attributes.is_empty() {
        "S.M.A.R.T."
    } else {
        "Not available"
    };
    info_row(ui, p, "Health data", health_source);

    if let Some(nvme) = &disk.nvme {
        ui.add_space(12.0);
        detail_caption(ui, p, "NVME HEALTH LOG");
        egui::Frame::none()
            .fill(p.inset)
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for (label, value) in disk::nvme_log_rows(nvme) {
                    ui.horizontal(|ui| {
                        width_cell(ui, 188.0, false, |ui| {
                            ui.add(
                                Label::new(RichText::new(label).size(11.5).color(p.muted))
                                    .selectable(false),
                            );
                        });
                        ui.add(
                            Label::new(RichText::new(value).size(12.0).color(p.text))
                                .wrap()
                                .selectable(false),
                        );
                    });
                }
            });
    }

    if !disk.smart_attributes.is_empty() {
        ui.add_space(12.0);
        detail_caption(ui, p, "S.M.A.R.T. ATTRIBUTES");
        disk_smart_table(ui, p, &disk.smart_attributes);
        let has_threshold = disk
            .smart_attributes
            .iter()
            .any(|attribute| attribute.threshold.is_some());
        if !has_threshold && !is_admin {
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new("Normalized values and raw data are shown. Thresholds and USB-bridge S.M.A.R.T. access need administrator rights.")
                        .size(11.0)
                        .color(p.faint),
                )
                .wrap(),
            );
        }
    }
}

fn table_header(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        Label::new(RichText::new(text).font(semibold(11.0)).color(p.text_soft))
            .selectable(false),
    );
}

fn centered_message(ui: &mut Ui, p: &Palette, icon: &str, title: &str, detail: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.22).max(24.0));
        icon_tile(ui, p, icon, 44.0);
        ui.add_space(8.0);
        ui.add(Label::new(
            RichText::new(title).font(semibold(16.0)).color(p.text),
        ));
        ui.add(Label::new(RichText::new(detail).size(12.5).color(p.muted)).wrap());
    });
}

fn spinner_message(ui: &mut Ui, p: &Palette, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(24.0));
        ui.add(egui::Spinner::new().size(24.0).color(p.accent));
        ui.add_space(8.0);
        ui.add(Label::new(RichText::new(text).size(13.0).color(p.muted)));
    });
}

fn vt_bar_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    count: u32,
    max_count: u32,
    color: Color32,
) {
    let width = ui.available_width().max(160.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 18.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let center_y = rect.center().y;
    painter.text(
        egui::pos2(rect.left(), center_y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.0),
        p.muted,
    );
    let bar_left = rect.left() + 90.0;
    let bar_right = (rect.right() - 34.0).max(bar_left + 24.0);
    let track = Rect::from_min_max(
        egui::pos2(bar_left, center_y - 4.0),
        egui::pos2(bar_right, center_y + 4.0),
    );
    painter.rect_filled(track, 2.0, p.border);
    if count > 0 && max_count > 0 {
        let fraction = (count as f32 / max_count as f32).clamp(0.0, 1.0);
        let fill_right = bar_left + ((bar_right - bar_left) * fraction).max(2.0);
        let fill = Rect::from_min_max(
            egui::pos2(bar_left, center_y - 4.0),
            egui::pos2(fill_right, center_y + 4.0),
        );
        painter.rect_filled(fill, 2.0, color);
    }
    painter.text(
        egui::pos2(rect.right(), center_y),
        Align2::RIGHT_CENTER,
        count.to_string(),
        FontId::monospace(10.5),
        if count > 0 { p.text } else { p.faint },
    );
}

fn usage_value_cell(ui: &mut Ui, p: &Palette, value: Option<String>, empty_hover: &str) {
    match value {
        Some(text) => {
            ui.add(
                Label::new(RichText::new(text).monospace().size(11.0).color(p.text))
                    .truncate()
                    .selectable(false),
            );
        }
        None => {
            ui.add(
                Label::new(RichText::new("—").size(11.5).color(p.faint)).selectable(false),
            )
            .on_hover_text(empty_hover);
        }
    }
}

fn bsod_time_text(event: &bsod::CrashEvent) -> String {
    event
        .time_secs
        .map(display_timestamp_for_secs)
        .unwrap_or_else(|| {
            if event.time_utc.is_empty() {
                "Time unknown".to_string()
            } else {
                event.time_utc.clone()
            }
        })
}

fn dump_time_text(dump: &bsod::DumpFile) -> String {
    match dump.header_secs.or(dump.modified_secs) {
        Some(secs) => display_timestamp_for_secs(secs),
        None => "Time unknown".to_string(),
    }
}

fn usage_percent(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64 * 100.0) as f32
    }
}

fn usage_find<'a>(
    nodes: &'a [filestools::UsageNode],
    path: &Path,
) -> Option<&'a filestools::UsageNode> {
    for node in nodes {
        if node.path == path {
            return Some(node);
        }
        if let Some(found) = usage_find(&node.children, path) {
            return Some(found);
        }
    }
    None
}

fn usage_parent<'a>(
    nodes: &'a [filestools::UsageNode],
    path: &Path,
) -> Option<&'a filestools::UsageNode> {
    for node in nodes {
        if node.children.iter().any(|child| child.path == path) {
            return Some(node);
        }
        if let Some(found) = usage_parent(&node.children, path) {
            return Some(found);
        }
    }
    None
}

/// Expand every ancestor of `target` so its row is visible in the tree.
fn usage_expand_to(
    nodes: &[filestools::UsageNode],
    target: &Path,
    expanded: &mut HashSet<PathBuf>,
) -> bool {
    for node in nodes {
        if node.path == target {
            return true;
        }
        if usage_expand_to(&node.children, target, expanded) {
            expanded.insert(node.path.clone());
            return true;
        }
    }
    false
}

fn usage_collect_rows<'a>(
    nodes: &'a [filestools::UsageNode],
    parent_size: u64,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    out: &mut Vec<(usize, &'a filestools::UsageNode, u64)>,
) {
    for node in nodes {
        out.push((depth, node, parent_size));
        if expanded.contains(&node.path) {
            usage_collect_rows(&node.children, node.size, depth + 1, expanded, out);
        }
    }
}

fn usage_rows<'a>(
    roots: &'a [filestools::UsageNode],
    expanded: &HashSet<PathBuf>,
) -> Vec<(usize, &'a filestools::UsageNode, u64)> {
    let mut rows = Vec::new();
    for root in roots {
        usage_collect_rows(std::slice::from_ref(root), root.size, 0, expanded, &mut rows);
    }
    rows
}

#[derive(Default)]
struct UsageToolbarResult {
    jump: Option<PathBuf>,
    search_had_focus: bool,
}

/// Toolbar above the folder tree: totals, the drive selector, and folder search.
#[allow(clippy::too_many_arguments)]
fn usage_toolbar(
    ui: &mut Ui,
    p: &Palette,
    usage: &filestools::UsageScan,
    drives: &[PathBuf],
    drive_labels: &HashMap<PathBuf, String>,
    selected_drive: &mut Option<PathBuf>,
    files_busy: bool,
    search: &mut UsageSearchState,
    revision: u64,
    focus_search: bool,
) -> UsageToolbarResult {
    let mut result = UsageToolbarResult::default();
    let drive_label = |drive: &Path| {
        drive_labels
            .get(drive)
            .cloned()
            .unwrap_or_else(|| filestools::drive_label(drive))
    };
    ui.horizontal_wrapped(|ui| {
        ui.add(Label::new(
            RichText::new(format!(
                "{} files · {}",
                usage.total_files,
                format_bytes(usage.total_bytes)
            ))
            .size(11.5)
            .color(p.muted),
        ));
        ui.add(Label::new(RichText::new("Drive").size(11.5).color(p.muted)));
        let selected_text = selected_drive
            .as_ref()
            .map(|drive| drive_label(drive))
            .unwrap_or_else(|| "No drive".to_string());
        let mut chosen = selected_drive.clone();
        ui.add_enabled_ui(!files_busy, |ui| {
            let combo_height = (drives.len() as f32 * 40.0 + 24.0).min(420.0);
            egui::ComboBox::from_id_salt("files_map_drive")
                .selected_text(selected_text)
                .width(170.0)
                .height(combo_height)
                .show_ui(ui, |ui| {
                    for drive in drives {
                        ui.selectable_value(
                            &mut chosen,
                            Some(drive.clone()),
                            drive_label(drive),
                        );
                    }
                });
        });
        if chosen != *selected_drive {
            *selected_drive = chosen;
        }

        ui.add_space(8.0);
        ui.add(
            Label::new(RichText::new("Find folder").size(11.5).color(p.muted))
                .selectable(false),
        )
        .on_hover_text("Search folder names in this scan. Ctrl+F focuses this field.");
        let field = ui.add(
            egui::TextEdit::singleline(&mut search.query)
                .hint_text("Name, for example Shows")
                .desired_width(180.0),
        );
        if focus_search {
            field.request_focus();
        }
        let escape_pressed = ui.input(|input| input.key_pressed(egui::Key::Escape));
        let field_lost_on_escape = escape_pressed && field.lost_focus();
        if (focus_search || field.has_focus() || field_lost_on_escape) && escape_pressed {
            search.query.clear();
            field.surrender_focus();
        }
        // Sync after the field is edited so the result list, count, and Enter
        // jump use the current query in the same frame.
        search.sync(&usage.roots, revision);
        result.search_had_focus = focus_search || field.has_focus() || field.lost_focus();
        let enter_pressed =
            field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if !search.query.trim().is_empty() {
            let count = search.matches.len();
            if count == 0 {
                ui.add(
                    Label::new(RichText::new("No matching folders").size(11.5).color(p.faint))
                        .selectable(false),
                );
            } else {
                let index = search.index.min(count - 1);
                let hover_path = search.matches[index].to_string_lossy().into_owned();
                let status = if search.total > count {
                    format!("{} of {} shown ({} matches)", index + 1, count, search.total)
                } else {
                    format!("{} of {}", index + 1, count)
                };
                ui.add(
                    Label::new(RichText::new(status).size(11.5).color(p.muted))
                        .selectable(false),
                )
                .on_hover_text(hover_path);
                if enter_pressed {
                    result.jump = Some(search.matches[index].clone());
                }
                if action_button(ui, p, "Previous", ButtonKind::Ghost, true)
                    .on_hover_text("Jump to the previous matching folder.")
                    .clicked()
                {
                    if let Some(next_index) =
                        folder_nav::step_search_match(index, count, true)
                    {
                        search.index = next_index;
                        result.jump = Some(search.matches[next_index].clone());
                    }
                }
                if action_button(ui, p, "Next", ButtonKind::Ghost, true)
                    .on_hover_text("Jump to the next matching folder.")
                    .clicked()
                {
                    if let Some(next_index) =
                        folder_nav::step_search_match(index, count, false)
                    {
                        search.index = next_index;
                        result.jump = Some(search.matches[next_index].clone());
                    }
                }
            }
        }
    });
    result
}

fn usage_tree_widths(ui: &Ui) -> (f32, f32, f32, f32, f32) {
    let pct_w = 78.0_f32;
    let size_w = 90.0_f32;
    let files_w = 66.0_f32;
    let gap = 6.0_f32;
    let inner_width = (ui.available_width() - 4.0).max(236.0);
    let folder_w = (inner_width - pct_w - size_w - files_w - gap * 3.0).max(120.0);
    (folder_w, pct_w, size_w, files_w, gap)
}

/// Column header row for the folder tree. It stays outside the tree scroll
/// area when the map is pinned.
fn usage_tree_header(ui: &mut Ui, p: &Palette) {
    let (folder_w, pct_w, size_w, files_w, _gap) = usage_tree_widths(ui);
    ui.horizontal(|ui| {
        width_cell(ui, folder_w, false, |ui| {
            ui.add(
                Label::new(
                    RichText::new("Folder")
                        .font(semibold(11.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
        });
        width_cell(ui, pct_w, true, |ui| {
            ui.add(
                Label::new(
                    RichText::new("% of Parent")
                        .font(semibold(11.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
        });
        width_cell(ui, size_w, true, |ui| {
            ui.add(
                Label::new(
                    RichText::new("Size")
                        .font(semibold(11.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
        });
        width_cell(ui, files_w, true, |ui| {
            ui.add(
                Label::new(
                    RichText::new("Files")
                        .font(semibold(11.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
        });
    });
    ui.separator();
}

/// Folder tree rows. When `roots_only` is true, only the scanned drive root
/// rows are drawn so they stay pinned above the scrolling child rows.
#[allow(clippy::too_many_arguments)]
fn usage_tree_rows(
    ui: &mut Ui,
    p: &Palette,
    usage: &filestools::UsageScan,
    usage_selected: &mut Option<PathBuf>,
    usage_expanded: &mut HashSet<PathBuf>,
    open_file: &mut Option<PathBuf>,
    pending_confirm: &mut Option<FilesConfirm>,
    busy: bool,
    scroll_to_selected: &mut bool,
    roots_only: bool,
) {
    let selected_path = usage_selected
        .as_ref()
        .cloned()
        .filter(|path| usage_find(&usage.roots, path).is_some())
        .or_else(|| usage.roots.first().map(|root| root.path.clone()));
    let rows = usage_rows(&usage.roots, &*usage_expanded);
    let (folder_w, pct_w, size_w, files_w, gap) = usage_tree_widths(ui);
    let mut toggle_path: Option<PathBuf> = None;
    let mut tree_open: Option<PathBuf> = None;
    let mut tree_delete: Option<FilesConfirm> = None;
    for (depth, node, parent_size) in &rows {
        if (*depth == 0) != roots_only {
            continue;
        }
        let is_selected = selected_path.as_deref() == Some(node.path.as_path());
        let frame = egui::Frame::none()
            .fill(if is_selected {
                p.selection
            } else {
                Color32::TRANSPARENT
            })
            .rounding(Rounding::same(5.0))
            .inner_margin(Margin::symmetric(2.0, 1.0));
        let mut arrow_rect: Option<Rect> = None;
        let row_inner = frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                width_cell(ui, folder_w, false, |ui| {
                    let indent = 14.0 * *depth as f32;
                    ui.add_space(indent);
                    if node.children.is_empty() {
                        ui.add_space(16.0);
                    } else {
                        let is_open = usage_expanded.contains(&node.path);
                        let arrow = ui.add(
                            Label::new(
                                RichText::new(if is_open { "▾" } else { "▸" })
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .selectable(false),
                        );
                        arrow_rect = Some(arrow.rect.expand(3.0));
                    }
                    let badge: Option<(String, &str)> = if node.removed {
                        Some((
                            "deleted".to_string(),
                            "This folder was deleted or renamed away after the scan.",
                        ))
                    } else if node.deleted_files > 0 {
                        Some((
                            format!("{} deleted", node.deleted_files),
                            "Items in this folder were deleted or renamed away after the scan.",
                        ))
                    } else {
                        None
                    };
                    let reserve = if badge.is_some() { 62.0 } else { 0.0 };
                    let max_chars = ((folder_w - indent - 24.0 - reserve) / 6.4).max(4.0) as usize;
                    ui.add(
                        Label::new(
                            RichText::new(truncate_chars(&node.name, max_chars))
                                .size(12.5)
                                .color(p.text),
                        )
                        .truncate()
                        .selectable(false),
                    )
                    .on_hover_text(node.path.to_string_lossy().into_owned());
                    if let Some((text, hover)) = badge {
                        ui.add(
                            Label::new(
                                RichText::new(text)
                                    .font(semibold(10.0))
                                    .color(p.danger),
                            )
                            .selectable(false),
                        )
                        .on_hover_text(hover);
                    }
                });
                let pct = format!("{:.1}%", usage_percent(node.size, *parent_size));
                width_cell(ui, pct_w, true, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(pct)
                                .monospace()
                                .size(11.5)
                                .color(if is_selected { p.text } else { p.muted }),
                        )
                        .selectable(false),
                    );
                });
                width_cell(ui, size_w, true, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(format_bytes(node.size))
                                .monospace()
                                .size(11.5)
                                .color(p.text),
                        )
                        .selectable(false),
                    );
                });
                width_cell(ui, files_w, true, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(node.files.to_string())
                                .monospace()
                                .size(11.5)
                                .color(p.muted),
                        )
                        .selectable(false),
                    );
                });
            });
        });
        let row_rect = row_inner.response.rect;
        if is_selected && *scroll_to_selected {
            if !roots_only && !ui.clip_rect().contains_rect(row_rect) {
                ui.scroll_to_rect(row_rect, Some(Align::Center));
            }
            *scroll_to_selected = false;
        }
        let row_response = ui.interact(
            row_rect,
            ui.id().with(("usage_row", &node.path)),
            Sense::click(),
        );
        if row_response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if row_response.clicked() {
            let on_arrow = arrow_rect.is_some_and(|rect| {
                row_response
                    .interact_pointer_pos()
                    .is_some_and(|pos| rect.contains(pos))
            });
            if on_arrow {
                toggle_path = Some(node.path.clone());
            } else {
                *usage_selected = Some(node.path.clone());
            }
        }
        if row_response.secondary_clicked() {
            *usage_selected = Some(node.path.clone());
        }
        let mut row_open = false;
        let mut row_delete = false;
        let _ = row_response.context_menu(|ui| {
            if menu_item(ui, "Show in File Explorer", true).clicked() {
                row_open = true;
            }
            if menu_item(ui, "Copy folder path", true).clicked() {
                ui.ctx()
                    .copy_text(node.path.to_string_lossy().into_owned());
            }
            ui.separator();
            if delete_folder_menu_item(ui, &node.path, usage, busy) {
                row_delete = true;
            }
        });
        if row_open {
            tree_open = Some(node.path.clone());
        }
        if row_delete {
            tree_delete = Some(FilesConfirm::DeleteFolder {
                path: node.path.clone(),
                size: node.size,
                files: node.files,
            });
        }
    }
    if let Some(path) = tree_open {
        *open_file = Some(path);
    }
    if let Some(confirm) = tree_delete {
        *pending_confirm = Some(confirm);
    }
    if let Some(path) = toggle_path {
        if !usage_expanded.remove(&path) {
            usage_expanded.insert(path);
        }
    }
}

/// Folder deletion stays available inside the scanned drive. The scanned drive
/// root itself stays protected, and its disabled label says so.
fn delete_folder_menu_item(
    ui: &mut Ui,
    path: &Path,
    usage: &filestools::UsageScan,
    busy: bool,
) -> bool {
    let roots: Vec<PathBuf> = usage.roots.iter().map(|root| root.path.clone()).collect();
    let can_delete = filestools::folder_can_delete(path, &roots);
    let label = if can_delete {
        "Delete folder…"
    } else {
        "Delete folder… (drive root stays protected)"
    };
    let enabled = can_delete && !busy;
    let item = menu_item(ui, label, enabled);
    let item = if busy {
        item.on_disabled_hover_text("Wait for the current scan or delete to finish.")
    } else if !can_delete {
        item.on_disabled_hover_text(
            "The scanned drive root cannot be deleted. Open it in File Explorer to manage the drive.",
        )
    } else {
        item.on_hover_text(
            "Permanently delete this folder and everything inside it after you confirm.",
        )
    };
    item.clicked()
}

#[derive(Default)]
struct MapPanelResult {
    toggle_maximize: bool,
    copied: bool,
    delete_folder: Option<FilesConfirm>,
}

/// Header, breadcrumb, actions, hint, and squarified map for the selected folder.
#[allow(clippy::too_many_arguments)]
fn usage_map_panel(
    ui: &mut Ui,
    p: &Palette,
    usage: &filestools::UsageScan,
    usage_selected: &mut Option<PathBuf>,
    usage_expanded: &mut HashSet<PathBuf>,
    panel_height: f32,
    treemap_cache: &mut TreemapCache,
    usage_revision: u64,
    map_key_target: &mut Option<PathBuf>,
    maximized: bool,
    open_file: &mut Option<PathBuf>,
    allow_map_keys: bool,
    busy: bool,
) -> MapPanelResult {
    let mut result = MapPanelResult::default();
    let selected_path = usage_selected
        .as_ref()
        .cloned()
        .filter(|path| usage_find(&usage.roots, path).is_some())
        .or_else(|| usage.roots.first().map(|root| root.path.clone()));
    let selected_node = selected_path
        .as_deref()
        .and_then(|path| usage_find(&usage.roots, path))
        .unwrap_or(&usage.roots[0]);
    let parent_path = usage_parent(&usage.roots, &selected_node.path)
        .map(|parent| parent.path.clone());
    let breadcrumb = folder_nav::folder_breadcrumb(&usage.roots, &selected_node.path);
    let breadcrumb = if breadcrumb.is_empty() {
        vec![(selected_node.path.clone(), selected_node.name.clone())]
    } else {
        breadcrumb
    };
    let panel_height = panel_height.max(110.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), panel_height),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_min_height(panel_height);
            ui.set_max_height(panel_height);
            let mut jump_to: Option<PathBuf> = None;
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    Label::new(
                        RichText::new("FOLDER MAP")
                            .font(semibold(10.5))
                            .color(p.faint),
                    )
                    .selectable(false),
                );
                for (index, (path, name)) in breadcrumb.iter().enumerate() {
                    if index > 0 {
                        ui.add(
                            Label::new(RichText::new("›").size(12.0).color(p.faint))
                                .selectable(false),
                        );
                    }
                    let shown = truncate_chars(name, 32);
                    if index + 1 == breadcrumb.len() {
                        ui.add(
                            Label::new(
                                RichText::new(shown)
                                    .font(semibold(11.5))
                                    .color(p.text),
                            )
                            .selectable(false),
                        )
                        .on_hover_text(path.to_string_lossy().into_owned());
                    } else {
                        let link = ui
                            .add(egui::Link::new(
                                RichText::new(shown).size(11.5).color(p.accent_bright),
                            ))
                            .on_hover_text(format!("Open {}", path.display()));
                        if link.clicked() {
                            jump_to = Some(path.clone());
                        }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "{} ({:.1}% of scan)",
                            format_bytes(selected_node.size),
                            usage_percent(selected_node.size, usage.total_bytes.max(1))
                        ))
                        .size(11.5)
                        .color(p.muted),
                    )
                    .selectable(false),
                );
                if selected_node.removed {
                    ui.add(
                        Label::new(
                            RichText::new("Deleted since scan")
                                .font(semibold(10.5))
                                .color(p.danger),
                        )
                        .selectable(false),
                    )
                    .on_hover_text(
                        "This folder was deleted or renamed away after the scan. The map still shows the scan result.",
                    );
                } else if selected_node.deleted_files > 0 {
                    let count = if selected_node.deleted_files == 1 {
                        "1 deleted item".to_string()
                    } else {
                        format!("{} deleted items", selected_node.deleted_files)
                    };
                    ui.add(
                        Label::new(
                            RichText::new(format!("{count} since scan"))
                                .font(semibold(10.5))
                                .color(p.danger),
                        )
                        .selectable(false),
                    )
                    .on_hover_text(
                        "These files were deleted or renamed away after the scan.",
                    );
                }
                if action_button(ui, p, "Open in File Explorer", ButtonKind::Ghost, true)
                    .on_hover_text("Show this folder in File Explorer.")
                    .clicked()
                {
                    *open_file = Some(selected_node.path.clone());
                }
                if action_button(ui, p, "Copy path", ButtonKind::Ghost, true)
                    .on_hover_text("Copy this folder path to the clipboard.")
                    .clicked()
                {
                    ui.ctx()
                        .copy_text(selected_node.path.to_string_lossy().into_owned());
                    result.copied = true;
                }
                if let Some(parent) = &parent_path {
                    if action_button(ui, p, "Up one folder", ButtonKind::Ghost, true)
                        .on_hover_text(parent.to_string_lossy().into_owned())
                        .clicked()
                    {
                        jump_to = Some(parent.clone());
                    }
                }
                let max_label = if maximized { "Restore map" } else { "Maximize map" };
                if action_button(ui, p, max_label, ButtonKind::Ghost, true)
                    .on_hover_text(if maximized {
                        "Show the folder tree again."
                    } else {
                        "Give the folder map the whole results area."
                    })
                    .clicked()
                {
                    result.toggle_maximize = true;
                }
            });
            let map_hint = if parent_path.is_some() {
                "Click a folder block to open it, or a named folder to jump straight in. Right-click for folder actions. Arrow keys move, Enter opens. Backspace or Esc goes up. Red marks items deleted after the scan."
            } else {
                "Click a folder block to open it. Right-click for folder actions. Arrow keys move, Enter opens. Red marks items deleted after the scan."
            };
            ui.add(
                Label::new(RichText::new(map_hint).size(10.8).color(p.faint)).wrap(),
            );
            ui.add_space(4.0);
            if let Some(path) = jump_to {
                usage_expand_to(&usage.roots, &path, usage_expanded);
                *usage_selected = Some(path);
                *map_key_target = None;
            }
            let map_height = (ui.available_height() - 2.0).max(MIN_TREEMAP_HEIGHT);
            let treemap = usage_treemap(
                ui,
                p,
                selected_node,
                parent_path.as_deref(),
                map_height,
                treemap_cache,
                usage_revision,
                map_key_target,
                allow_map_keys,
                usage,
                busy,
            );
            if let Some(path) = treemap.open_file {
                *open_file = Some(path);
            }
            if treemap.copied {
                result.copied = true;
            }
            if let Some(path) = treemap.clicked {
                usage_expand_to(&usage.roots, &path, usage_expanded);
                *usage_selected = Some(path);
                *map_key_target = None;
            }
            if let Some(path) = treemap.up {
                *usage_selected = Some(path);
                *map_key_target = None;
            }
            if let Some(path) = treemap.delete_folder {
                if let Some(target) = usage_find(&usage.roots, &path) {
                    result.delete_folder = Some(FilesConfirm::DeleteFolder {
                        path,
                        size: target.size,
                        files: target.files,
                    });
                }
            }
        },
    );
    result
}

/// Fixed-width cell used by the folder tree and BSOD parameter rows.
fn width_cell(ui: &mut Ui, width: f32, right: bool, add: impl FnOnce(&mut Ui)) {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.allocate_ui_with_layout(egui::vec2(width, 22.0), layout, |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}

fn treemap_color(index: usize) -> Color32 {
    const COLORS: [Color32; 8] = [
        Color32::from_rgb(41, 116, 132),
        Color32::from_rgb(54, 100, 176),
        Color32::from_rgb(112, 86, 186),
        Color32::from_rgb(178, 104, 52),
        Color32::from_rgb(62, 138, 88),
        Color32::from_rgb(168, 84, 148),
        Color32::from_rgb(84, 136, 148),
        Color32::from_rgb(154, 128, 58),
    ];
    COLORS[index % COLORS.len()]
}

/// Brighter, varied colors for nested map chunks so small pieces stand out
/// next to each other. Red tones stay out of this palette for deletions.
fn treemap_nested_color(index: usize) -> Color32 {
    const COLORS: [Color32; 12] = [
        Color32::from_rgb(48, 140, 156),
        Color32::from_rgb(64, 122, 206),
        Color32::from_rgb(208, 122, 60),
        Color32::from_rgb(134, 102, 214),
        Color32::from_rgb(74, 162, 102),
        Color32::from_rgb(190, 152, 66),
        Color32::from_rgb(82, 158, 176),
        Color32::from_rgb(168, 104, 176),
        Color32::from_rgb(124, 166, 86),
        Color32::from_rgb(86, 154, 212),
        Color32::from_rgb(206, 136, 84),
        Color32::from_rgb(138, 112, 218),
    ];
    COLORS[index % COLORS.len()]
}

#[derive(Default)]
struct TreemapActions {
    clicked: Option<PathBuf>,
    up: Option<PathBuf>,
    open_file: Option<PathBuf>,
    copied: bool,
    delete_folder: Option<PathBuf>,
}

#[derive(Clone)]
struct TreemapMenuTarget {
    path: PathBuf,
}

fn treemap_chunk_rect(chunk: &CachedTreemapChunk) -> Rect {
    let inset = if chunk.depth == 0 { 1.0 } else { 0.75 };
    Rect::from_min_size(
        Pos2::new(chunk.rect.x, chunk.rect.y),
        egui::vec2(chunk.rect.w, chunk.rect.h),
    )
    .shrink(inset)
}

fn treemap_chunk_at(chunks: &[CachedTreemapChunk], pos: Pos2) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, chunk) in chunks.iter().enumerate() {
        if chunk.rect.w <= 0.0 || chunk.rect.h <= 0.0 {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 || !area.contains(pos) {
            continue;
        }
        if best.map_or(true, |current| chunk.depth >= chunks[current].depth) {
            best = Some(index);
        }
    }
    best
}

/// Pick a folder chunk covering `pos`. Clicks use the shallowest folder as
/// their unnamed-area fallback; the context menu uses the deepest folder so a
/// right-click inside a nested folder acts on that folder.
fn treemap_folder_block_at(
    chunks: &[CachedTreemapChunk],
    pos: Pos2,
    deepest: bool,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, chunk) in chunks.iter().enumerate() {
        if chunk.kind != filestools::TreemapChunkKind::Folder
            || chunk.rect.w <= 0.0
            || chunk.rect.h <= 0.0
        {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 || !area.contains(pos) {
            continue;
        }
        let better = best.map_or(true, |current| {
            if deepest {
                chunk.depth > chunks[current].depth
            } else {
                chunk.depth < chunks[current].depth
            }
        });
        if better {
            best = Some(index);
        }
    }
    best
}

/// Pick the current-level (shallowest) folder chunk under `pos`. Clicking a
/// named top-level folder block must zoom into that folder, not into an
/// unnamed nested chunk that happens to sit under the pointer.
fn treemap_folder_at(chunks: &[CachedTreemapChunk], pos: Pos2) -> Option<usize> {
    treemap_folder_block_at(chunks, pos, false)
}

/// True when a nested folder is named on the map, either through its header
/// strip or as a flat nested block large enough for a compact name.
fn treemap_has_compact_name(chunk: &CachedTreemapChunk) -> bool {
    if chunk.kind != filestools::TreemapChunkKind::Folder || chunk.depth == 0 {
        return false;
    }
    if chunk.header_height > 0.0 {
        return true;
    }
    let area = treemap_chunk_rect(chunk);
    !chunk.has_children && area.width() >= 28.0 && area.height() >= 14.0
}

/// Pick a named nested folder directly (its header or compact flat block), so
/// clicking `Shows` inside `Jellyfin` opens `Shows` in one step. Falls back to
/// the shallowest enclosing folder for unnamed nested blocks.
fn treemap_direct_folder_at(chunks: &[CachedTreemapChunk], pos: Pos2) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, chunk) in chunks.iter().enumerate() {
        if chunk.kind != filestools::TreemapChunkKind::Folder
            || chunk.rect.w <= 0.0
            || chunk.rect.h <= 0.0
        {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 || !area.contains(pos) {
            continue;
        }
        let direct = if chunk.depth == 0 {
            true
        } else if chunk.header_height > 0.0 {
            let header_h = (chunk.rect.y + chunk.header_height - area.min.y)
                .max(0.0)
                .min(area.height());
            let header_rect =
                Rect::from_min_size(area.min, egui::vec2(area.width(), header_h));
            header_rect.contains(pos)
        } else {
            treemap_has_compact_name(chunk)
        };
        if direct && best.map_or(true, |current| chunk.depth > chunks[current].depth) {
            best = Some(index);
        }
    }
    best
}

fn treemap_click_target_at(chunks: &[CachedTreemapChunk], pos: Pos2) -> Option<usize> {
    treemap_direct_folder_at(chunks, pos).or_else(|| treemap_folder_at(chunks, pos))
}

/// Deepest folder block under `pos`, used by the map context menu.
fn treemap_deepest_folder_at(chunks: &[CachedTreemapChunk], pos: Pos2) -> Option<usize> {
    treemap_folder_block_at(chunks, pos, true)
}

/// Folder path the map context menu acts on: the nearest folder block under
/// the pointer, or the folder shown in the map when the pointer is outside
/// folder blocks (for example on a direct file block).
fn treemap_menu_folder_at(
    chunks: &[CachedTreemapChunk],
    pos: Pos2,
    fallback: &Path,
) -> PathBuf {
    treemap_deepest_folder_at(chunks, pos)
        .map(|index| chunks[index].folder_path.clone())
        .unwrap_or_else(|| fallback.to_path_buf())
}

fn treemap_chunk_fill(
    chunk: &CachedTreemapChunk,
    chunk_index: usize,
    hovered: bool,
) -> Color32 {
    if chunk.removed {
        let base = Color32::from_rgb(196, 58, 58);
        return if hovered {
            base.gamma_multiply(1.12)
        } else {
            base
        };
    }
    if chunk.kind != filestools::TreemapChunkKind::Folder && chunk.deleted {
        let base = Color32::from_rgb(148, 66, 66);
        return if hovered {
            base.gamma_multiply(1.12)
        } else {
            base
        };
    }
    // Top-level blocks keep their index color. Every nested piece gets its own
    // color from the detail palette, so small pieces do not blend into one hue.
    let base = if chunk.depth == 0 {
        treemap_color(chunk.top_index)
    } else {
        treemap_nested_color(chunk_index)
    };
    let (normal, bright) = match chunk.depth {
        0 => (0.82_f32, 1.05_f32),
        _ => match &chunk.kind {
            filestools::TreemapChunkKind::Folder => {
                if chunk.depth % 2 == 1 {
                    (0.98_f32, 1.12_f32)
                } else {
                    (1.06_f32, 1.18_f32)
                }
            }
            _ => {
                if chunk.depth % 2 == 1 {
                    (0.92_f32, 1.06_f32)
                } else {
                    (1.0_f32, 1.12_f32)
                }
            }
        },
    };
    base.gamma_multiply(if hovered { bright } else { normal })
}

/// Draw the nested squarified folder map for `node` and return its click and menu actions.
#[allow(clippy::too_many_arguments)]
fn usage_treemap(
    ui: &mut Ui,
    p: &Palette,
    node: &filestools::UsageNode,
    parent_path: Option<&Path>,
    treemap_height: f32,
    treemap_cache: &mut TreemapCache,
    usage_revision: u64,
    map_key_target: &mut Option<PathBuf>,
    allow_map_keys: bool,
    usage: &filestools::UsageScan,
    busy: bool,
) -> TreemapActions {
    let mut actions = TreemapActions::default();
    let height = if treemap_height.is_finite() {
        treemap_height.max(MIN_TREEMAP_HEIGHT)
    } else {
        220.0
    };
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let chunks = treemap_cache.chunks(
        node,
        usage_revision,
        rect.min.x,
        rect.min.y,
        rect.width(),
        rect.height(),
    );
    if chunks.is_empty() {
        *map_key_target = None;
        ui.painter().rect_filled(rect, Rounding::same(10.0), p.inset);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No files or subfolders to map",
            FontId::proportional(12.0),
            p.muted,
        );
        // Keep going so the map context menu and Backspace/Esc still work.
    }
    let folder_targets: Vec<(usize, PathBuf, folder_nav::NavRect)> = chunks
        .iter()
        .enumerate()
        .filter(|(_, chunk)| {
            chunk.kind == filestools::TreemapChunkKind::Folder && chunk.depth == 0
        })
        .map(|(index, chunk)| {
            (
                index,
                chunk.folder_path.clone(),
                folder_nav::NavRect {
                    x: chunk.rect.x,
                    y: chunk.rect.y,
                    w: chunk.rect.w,
                    h: chunk.rect.h,
                },
            )
        })
        .collect();
    if map_key_target.as_ref().is_some_and(|target| {
        !folder_targets.iter().any(|(_, path, _)| path == target)
    }) {
        *map_key_target = None;
    }
    let key_ready = allow_map_keys
        && (response.has_focus()
            || (response.hovered() && !ui.ctx().wants_keyboard_input()));
    if key_ready {
        let mut used_key = false;
        if !folder_targets.is_empty() {
            let left = ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
            });
            let right = ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
            });
            let up_arrow = ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
            });
            let down_arrow = ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
            });
            let direction = if left {
                Some(folder_nav::NavDirection::Left)
            } else if right {
                Some(folder_nav::NavDirection::Right)
            } else if up_arrow {
                Some(folder_nav::NavDirection::Up)
            } else if down_arrow {
                Some(folder_nav::NavDirection::Down)
            } else {
                None
            };
            if let Some(direction) = direction {
                used_key = true;
                let current = map_key_target.as_ref().and_then(|target| {
                    folder_targets
                        .iter()
                        .position(|(_, path, _)| path == target)
                });
                let next = match current {
                    Some(index) => {
                        let rects: Vec<folder_nav::NavRect> = folder_targets
                            .iter()
                            .map(|(_, _, rect)| *rect)
                            .collect();
                        folder_nav::next_spatial(index, &rects, direction)
                    }
                    None => Some(0),
                };
                if let Some(index) = next {
                    *map_key_target = Some(folder_targets[index].1.clone());
                }
            }
            let enter_key = ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            });
            if enter_key {
                used_key = true;
                let index = map_key_target
                    .as_ref()
                    .and_then(|target| {
                        folder_targets
                            .iter()
                            .position(|(_, path, _)| path == target)
                    })
                    .unwrap_or(0);
                if let Some((_, path, _)) = folder_targets.get(index) {
                    *map_key_target = Some(path.clone());
                    actions.clicked = Some(path.clone());
                }
            }
        }
        let parent_key = ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
        });
        let escape_key = ui.input_mut(|input| {
            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        });
        if parent_key || escape_key {
            used_key = true;
            if parent_path.is_some() {
                actions.up = parent_path.map(Path::to_path_buf);
            }
        }
        if used_key {
            response.request_focus();
        }
    }
    let hovered = response
        .hover_pos()
        .and_then(|pos| treemap_chunk_at(chunks, pos));
    let click_target = response
        .hover_pos()
        .and_then(|pos| treemap_click_target_at(chunks, pos));
    // Fill every chunk first so nested blocks paint over their parent folder.
    for (index, chunk) in chunks.iter().enumerate() {
        if chunk.rect.w <= 0.0 || chunk.rect.h <= 0.0 {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            continue;
        }
        let is_hovered = hovered == Some(index);
        let fill = treemap_chunk_fill(chunk, index, is_hovered);
        let rounding = if chunk.depth == 0 { 2.0_f32 } else { 1.0_f32 };
        ui.painter().rect_filled(area, Rounding::same(rounding), fill);
        let header = chunk.header_height;
        let header_h = (chunk.rect.y + header - area.min.y).max(0.0);
        if header > 0.0 && chunk.depth > 0 && header_h > 0.0 {
            // Darken the nested folder header so its name stays readable on
            // every detail color.
            let header_rect = Rect::from_min_size(
                area.min,
                egui::vec2(area.width(), header_h.min(area.height())),
            );
            ui.painter().rect_filled(
                header_rect,
                Rounding {
                    nw: rounding,
                    ne: rounding,
                    sw: 0.0,
                    se: 0.0,
                },
                fill.gamma_multiply(0.55),
            );
        }
    }
    // Draw outlines in passes so child strokes never cover a split folder's
    // frame and the hover outline stays on top.
    for chunk in chunks {
        if chunk.rect.w <= 0.0 || chunk.rect.h <= 0.0 {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            continue;
        }
        let rounding = if chunk.depth == 0 { 2.0_f32 } else { 1.0_f32 };
        // Give every chunk a thin box. Very small tiles skip the box so the
        // stroke cannot cover their fill.
        if area.width() >= 4.0 && area.height() >= 4.0 {
            ui.painter().rect_stroke(
                area,
                Rounding::same(rounding),
                Stroke::new(0.75_f32, Color32::from_rgba_unmultiplied(10, 13, 18, 95)),
            );
        }
        if chunk.removed || chunk.deleted {
            ui.painter().rect_stroke(
                area,
                Rounding::same(rounding),
                Stroke::new(1.0_f32, Color32::from_rgb(255, 170, 170)),
            );
        }
        if chunk.unshown_deleted {
            // Keep the folder fill normal, but mark that a deletion lives in a
            // branch too deep or too small to draw as its own red chunk here.
            let side = (area.width().min(area.height()) * 0.3).clamp(2.5_f32, 7.0_f32);
            let pad = (area.width().min(area.height()) * 0.1).clamp(1.0_f32, 3.0_f32);
            if area.width() > side + pad * 2.0 && area.height() > side + pad * 2.0 {
                let marker = Rect::from_min_size(
                    Pos2::new(area.max.x - pad - side, area.min.y + pad),
                    egui::vec2(side, side),
                );
                ui.painter().rect_filled(
                    marker,
                    Rounding::same(1.0),
                    Color32::from_rgb(196, 58, 58),
                );
            }
        }
    }
    // Give split folders a stronger frame so folder boxes stay visible even
    // when they have no header. Draw these after child strokes.
    for chunk in chunks {
        if chunk.kind != filestools::TreemapChunkKind::Folder || !chunk.has_children {
            continue;
        }
        if chunk.rect.w <= 0.0 || chunk.rect.h <= 0.0 {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            continue;
        }
        let rounding = if chunk.depth == 0 { 2.0_f32 } else { 1.0_f32 };
        ui.painter().rect_stroke(
            area,
            Rounding::same(rounding),
            Stroke::new(1.25_f32, Color32::from_rgba_unmultiplied(10, 13, 18, 190)),
        );
    }
    if let Some(index) = hovered {
        if let Some(chunk) = chunks.get(index) {
            if chunk.rect.w > 0.0 && chunk.rect.h > 0.0 {
                let area = treemap_chunk_rect(chunk);
                if area.width() > 0.0 && area.height() > 0.0 {
                    let rounding = if chunk.depth == 0 { 2.0_f32 } else { 1.0_f32 };
                    let folder_hover = chunk.kind == filestools::TreemapChunkKind::Folder;
                    ui.painter().rect_stroke(
                        area,
                        Rounding::same(rounding),
                        Stroke::new(
                            if folder_hover { 1.5_f32 } else { 1.0_f32 },
                            if folder_hover { Color32::WHITE } else { p.text },
                        ),
                    );
                }
            }
        }
    }
    if let Some(target) = map_key_target.as_ref() {
        if let Some((index, _, _)) = folder_targets
            .iter()
            .find(|(_, path, _)| path == target)
        {
            if let Some(chunk) = chunks.get(*index) {
                let area = treemap_chunk_rect(chunk);
                if area.width() > 0.0 && area.height() > 0.0 {
                    let rounding = if chunk.depth == 0 { 2.0_f32 } else { 1.0_f32 };
                    ui.painter().rect_stroke(
                        area.expand(1.0),
                        Rounding::same(rounding),
                        Stroke::new(4.0_f32, Color32::from_rgba_unmultiplied(10, 13, 18, 220)),
                    );
                    ui.painter().rect_stroke(
                        area.expand(1.0),
                        Rounding::same(rounding),
                        Stroke::new(2.0_f32, Color32::WHITE),
                    );
                }
            }
        }
    }
    // Top-level chunks get full labels; split nested folders with a header get
    // a compact name so nested chunks visibly sit inside them. Smaller nested
    // chunks stay unnamed until the user zooms into their folder. Labels go
    // last so nested fills never cover them.
    let text_color = Color32::from_rgb(245, 247, 250);
    for chunk in chunks {
        if chunk.rect.w <= 0.0 || chunk.rect.h <= 0.0 {
            continue;
        }
        let area = treemap_chunk_rect(chunk);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            continue;
        }
        if chunk.depth != 0 {
            if chunk.kind != filestools::TreemapChunkKind::Folder {
                continue;
            }
            if chunk.header_height <= 0.0 {
                // Flat nested folders have no header strip, but a compact name
                // still fits on larger blocks. Split folders without a header
                // stay unnamed because their children cover the block.
                if chunk.has_children || area.width() < 28.0 || area.height() < 14.0 {
                    continue;
                }
            }
            // Leave room for the hidden-deletion marker at the top right.
            let marker_space = if chunk.unshown_deleted { 16.0 } else { 0.0 };
            let max_chars = ((area.width() - 8.0 - marker_space) / 5.9).max(1.0) as usize;
            let label = chunk.label.as_str();
            ui.painter().text(
                area.min + egui::vec2(5.0, filestools::TREEMAP_NESTED_LABEL_TOP),
                Align2::LEFT_TOP,
                truncate_chars(label, max_chars),
                FontId::proportional(10.0),
                text_color,
            );
            continue;
        }
        if area.width() <= filestools::TREEMAP_LABEL_MIN_WIDTH
            || area.height() <= filestools::TREEMAP_LABEL_MIN_HEIGHT
        {
            continue;
        }
        let max_chars = ((area.width() - 8.0) / 6.2).max(1.0) as usize;
        let label = chunk.label.as_str();
        let pct = usage_percent(chunk.size, node.size.max(1));
        ui.painter().text(
            area.min + egui::vec2(5.0, filestools::TREEMAP_LABEL_TOP),
            Align2::LEFT_TOP,
            truncate_chars(label, max_chars),
            FontId::proportional(11.0),
            text_color,
        );
        if area.height() > filestools::TREEMAP_DETAIL_MIN_HEIGHT {
            let detail = if chunk.removed {
                format!("{:.1}% · {} · DELETED", pct, format_bytes(chunk.size))
            } else if chunk.kind == filestools::TreemapChunkKind::DeletedItems {
                if chunk.item_count == 1 {
                    "1 deleted item".to_string()
                } else {
                    format!("{} deleted items", chunk.item_count)
                }
            } else if chunk.kind == filestools::TreemapChunkKind::Other {
                if chunk.deleted {
                    format!(
                        "{:.1}% · {} · deleted inside",
                        pct,
                        format_bytes(chunk.size)
                    )
                } else {
                    format!(
                        "{:.1}% · {} · {} items",
                        pct,
                        format_bytes(chunk.size),
                        chunk.item_count
                    )
                }
            } else if chunk.kind == filestools::TreemapChunkKind::Folder {
                if chunk.deleted_inside {
                    format!(
                        "{:.1}% · {} · deleted inside",
                        pct,
                        format_bytes(chunk.size)
                    )
                } else {
                    format!("{:.1}% · {}", pct, format_bytes(chunk.size))
                }
            } else if chunk.deleted {
                format!("{:.1}% · {} · deleted", pct, format_bytes(chunk.size))
            } else {
                format!("{:.1}% · {}", pct, format_bytes(chunk.size))
            };
            ui.painter().text(
                area.min + egui::vec2(5.0, filestools::TREEMAP_DETAIL_TOP),
                Align2::LEFT_TOP,
                truncate_chars(&detail, max_chars),
                FontId::proportional(10.0),
                text_color,
            );
        }
    }
    if response.clicked_by(egui::PointerButton::Primary) {
        response.request_focus();
        if let Some(pos) = response.interact_pointer_pos() {
            if let Some(index) = treemap_click_target_at(chunks, pos) {
                actions.clicked = Some(chunks[index].folder_path.clone());
            }
        }
    }
    let menu_target_id = response.id.with("treemap_menu_target");
    if response.secondary_clicked() {
        let target = response
            .interact_pointer_pos()
            .map(|pos| treemap_menu_folder_at(chunks, pos, &node.path))
            .unwrap_or_else(|| node.path.clone());
        ui.ctx().data_mut(|data| {
            data.insert_temp(menu_target_id, TreemapMenuTarget { path: target });
        });
    }
    if response.hovered() && click_target.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = response.context_menu(|ui| {
        let target: Option<TreemapMenuTarget> =
            ui.ctx().data(|data| data.get_temp(menu_target_id));
        let Some(target) = target else {
            return;
        };
        let can_open = target.path.as_path() != node.path.as_path();
        let open = menu_item(ui, "Open folder", can_open);
        let open = if can_open {
            open
        } else {
            open.on_disabled_hover_text("This folder is already open.")
        };
        if open.clicked() {
            actions.clicked = Some(target.path.clone());
        }
        if menu_item(ui, "Show in File Explorer", true).clicked() {
            actions.open_file = Some(target.path.clone());
        }
        if menu_item(ui, "Copy folder path", true).clicked() {
            ui.ctx()
                .copy_text(target.path.to_string_lossy().into_owned());
            actions.copied = true;
        }
        ui.separator();
        let up = menu_item(ui, "Up one folder", parent_path.is_some());
        let up = if parent_path.is_some() {
            up.on_hover_text("Open the parent folder of the folder shown in the map.")
        } else {
            up.on_disabled_hover_text("You are at the top of the scan.")
        };
        if up.clicked() {
            actions.up = parent_path.map(Path::to_path_buf);
        }
        ui.separator();
        if delete_folder_menu_item(ui, &target.path, usage, busy) {
            actions.delete_folder = Some(target.path.clone());
        }
    });
    if let Some(index) = hovered {
        let chunk = &chunks[index];
        let pct = usage_percent(chunk.size, chunk.container_size.max(1));
        let hover_is_direct = click_target == Some(index);
        let state = if chunk.removed {
            " · folder deleted since the scan"
        } else if chunk.kind == filestools::TreemapChunkKind::DeletedItems {
            " · deleted since the scan"
        } else if chunk.kind == filestools::TreemapChunkKind::Folder {
            if chunk.unshown_deleted {
                " · contains deleted items; zoom in to see where"
            } else if chunk.deleted_inside {
                " · contains deleted items"
            } else {
                ""
            }
        } else if chunk.kind == filestools::TreemapChunkKind::Other && chunk.deleted {
            " · contains deleted items"
        } else if chunk.kind == filestools::TreemapChunkKind::File && chunk.deleted {
            " · deleted since the scan"
        } else {
            ""
        };
        let text = match &chunk.kind {
            filestools::TreemapChunkKind::Folder => {
                let hint = if chunk.depth == 0 || hover_is_direct {
                    " · Click to open this folder"
                } else {
                    " · Click to open the enclosing folder"
                };
                format!(
                    "{} — {} ({pct:.1}% of {}){state}{hint}",
                    chunk.label,
                    format_bytes(chunk.size),
                    chunk.container_name
                )
            }
            filestools::TreemapChunkKind::File => format!(
                "{} — {} ({pct:.1}% of {}){state}",
                chunk.label,
                format_bytes(chunk.size),
                chunk.container_name
            ),
            filestools::TreemapChunkKind::Other => {
                let items = if chunk.item_count == 1 {
                    "1 smaller item".to_string()
                } else {
                    format!("{} smaller items", chunk.item_count)
                };
                format!(
                    "Other items — {} ({pct:.1}% of {}) · {items}{state}",
                    format_bytes(chunk.size),
                    chunk.container_name
                )
            }
            filestools::TreemapChunkKind::DeletedItems => {
                if chunk.item_count == 1 {
                    "1 deleted item — deleted since the scan".to_string()
                } else {
                    format!("{} deleted items — deleted since the scan", chunk.item_count)
                }
            }
        };
        let _ = response.on_hover_text(text);
    }
    actions
}

fn sort_header(ui: &mut Ui, p: &Palette, text: &str, active: bool, desc: bool) -> bool {
    let arrow = if active {
        if desc {
            " ▼"
        } else {
            " ▲"
        }
    } else {
        ""
    };
    let color = if active { p.accent_bright } else { p.text_soft };
    // Use the whole header cell as the click target, not only the label text.
    let cell = ui.max_rect();
    let label = Label::new(
        RichText::new(format!("{text}{arrow}"))
            .font(semibold(11.0))
            .color(color),
    )
    .selectable(false);
    let label_response = ui.add(label);
    let response = ui.interact(cell, ui.id().with(("sort_header", text)), Sense::click());
    if response.hovered() || label_response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text(format!("Sort by {text}")).clicked()
}

fn table_sort_header(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    key: ProcessSortKey,
    state: &ProcessState,
) -> bool {
    sort_header(ui, p, text, state.sort_key == key, state.sort_desc)
}

#[derive(Clone, Copy)]
enum VtTone {
    Success,
    Danger,
    Info,
    Warning,
    Muted,
    Faint,
}

struct VtCellInfo {
    text: String,
    tone: VtTone,
    hover: Option<String>,
}

fn vt_tone_color(tone: VtTone, p: &Palette) -> Color32 {
    match tone {
        VtTone::Success => p.success,
        VtTone::Danger => p.danger,
        VtTone::Info => p.info,
        VtTone::Warning => p.warning,
        VtTone::Muted => p.muted,
        VtTone::Faint => p.faint,
    }
}

fn vt_cell_info(hash: &HashState, state: &ProcessState) -> VtCellInfo {
    match hash {
        HashState::Ready(hash) => {
            let hash = hash.to_ascii_lowercase();
            if state.checking_hash.as_deref() == Some(hash.as_str()) {
                VtCellInfo {
                    text: "Checking…".to_string(),
                    tone: VtTone::Muted,
                    hover: None,
                }
            } else if state.vt_queue.contains(&hash) {
                VtCellInfo {
                    text: "Queued".to_string(),
                    tone: VtTone::Faint,
                    hover: None,
                }
            } else if let Some(report) = state.vt_results.get(&hash) {
                let tone = match report.status {
                    VirusTotalStatus::Clean => VtTone::Success,
                    VirusTotalStatus::Flagged => VtTone::Danger,
                    VirusTotalStatus::NotFound => VtTone::Info,
                    VirusTotalStatus::RateLimited
                    | VirusTotalStatus::ServerError
                    | VirusTotalStatus::NetworkError
                    | VirusTotalStatus::InvalidResponse => VtTone::Warning,
                    VirusTotalStatus::MissingApiKey
                    | VirusTotalStatus::InvalidApiKey
                    | VirusTotalStatus::Forbidden => VtTone::Danger,
                };
                let text = match report.status {
                    VirusTotalStatus::Clean => "Clean".to_string(),
                    VirusTotalStatus::Flagged => format!(
                        "Flagged {}/{}",
                        report.detections(),
                        report.engines_total()
                    ),
                    VirusTotalStatus::NotFound => "Not found".to_string(),
                    VirusTotalStatus::RateLimited => "Rate limited".to_string(),
                    VirusTotalStatus::ServerError => "Server error".to_string(),
                    VirusTotalStatus::NetworkError => "Network error".to_string(),
                    VirusTotalStatus::InvalidResponse => "Bad response".to_string(),
                    other => other.label().to_string(),
                };
                VtCellInfo {
                    text,
                    tone,
                    hover: Some(report.message.clone()),
                }
            } else {
                VtCellInfo {
                    text: "Not checked".to_string(),
                    tone: VtTone::Faint,
                    hover: None,
                }
            }
        }
        HashState::Unavailable(_) => VtCellInfo {
            text: "No hash".to_string(),
            tone: VtTone::Faint,
            hover: None,
        },
        HashState::Pending | HashState::Hashing => VtCellInfo {
            text: "—".to_string(),
            tone: VtTone::Faint,
            hover: None,
        },
    }
}

/// Sort rank for the VirusTotal column: flagged first when sorted descending.
fn vt_rank_for_hash(hash: &HashState, state: &ProcessState) -> Option<u8> {
    let HashState::Ready(hash) = hash else {
        return None;
    };
    let hash = hash.to_ascii_lowercase();
    let report = state.vt_results.get(&hash)?;
    Some(match report.status {
        VirusTotalStatus::Flagged => 4,
        VirusTotalStatus::RateLimited
        | VirusTotalStatus::ServerError
        | VirusTotalStatus::NetworkError
        | VirusTotalStatus::InvalidResponse
        | VirusTotalStatus::MissingApiKey
        | VirusTotalStatus::InvalidApiKey
        | VirusTotalStatus::Forbidden => 3,
        VirusTotalStatus::NotFound => 2,
        VirusTotalStatus::Clean => 1,
    })
}

fn vt_hash_cell(ui: &mut Ui, p: &Palette, hash: &HashState, state: &ProcessState) {
    let cell = vt_cell_info(hash, state);
    let color = vt_tone_color(cell.tone, p);
    let response = ui.add(
        Label::new(RichText::new(cell.text).size(12.0).color(color))
            .truncate()
            .selectable(false),
    );
    if let Some(hover) = cell.hover {
        response.on_hover_text(hover);
    }
}

fn process_report_text(state: &ProcessState, groups: &[ProcessGroup]) -> String {
    let mut text = String::new();
    text.push_str(&format!("Ferrite {APP_VERSION} process report\r\n"));
    text.push_str(&format!("Generated: {}\r\n", file_timestamp_now()));
    text.push_str(&format!(
        "{} processes in {} apps\r\n",
        state.processes.len(),
        groups.len()
    ));
    text.push_str(
        "Note: this report includes executable paths, SHA-256 hashes, and VirusTotal status.\r\n\r\n",
    );
    text.push_str("App\tPID\tCPU %\tMem %\tDisk\tNetwork\tVirusTotal\tSHA-256\tPath\r\n");
    let by_pid: HashMap<u32, &ProcessInfo> = state
        .processes
        .iter()
        .map(|process| (process.pid, process))
        .collect();
    for group in groups {
        for pid in &group.pids {
            let Some(process) = by_pid.get(pid) else {
                continue;
            };
            let usage = state.usage.get(pid).copied().unwrap_or_default();
            let cpu = usage
                .cpu_percent
                .map(|value| format!("{value:.1}"))
                .unwrap_or_else(|| "-".to_string());
            let memory = usage
                .memory_percent
                .map(|value| format!("{value:.1}"))
                .unwrap_or_else(|| "-".to_string());
            let disk = usage
                .disk_bytes_per_sec
                .map(processes::format_io_rate)
                .unwrap_or_else(|| "-".to_string());
            let network = usage
                .network_bytes_per_sec
                .map(processes::format_io_rate)
                .unwrap_or_else(|| "-".to_string());
            let vt = vt_cell_info(&group.hash, state).text;
            let hash = match &group.hash {
                HashState::Ready(hash) => hash.clone(),
                HashState::Unavailable(_) => "Unavailable".to_string(),
                _ => "Pending".to_string(),
            };
            let path = process
                .path
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Unavailable".to_string());
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\r\n",
                group.name, pid, cpu, memory, disk, network, vt, hash, path
            ));
        }
    }
    text
}

fn vt_report_ui(
    ui: &mut Ui,
    p: &Palette,
    report: &VirusTotalReport,
    actions: &mut ProcessDetailActions,
) {
    let tone = match report.status {
        VirusTotalStatus::Clean => Tone::Success,
        VirusTotalStatus::Flagged => Tone::Error,
        VirusTotalStatus::NotFound => Tone::Info,
        VirusTotalStatus::RateLimited => Tone::Warning,
        VirusTotalStatus::MissingApiKey
        | VirusTotalStatus::InvalidApiKey
        | VirusTotalStatus::Forbidden => Tone::Error,
        VirusTotalStatus::ServerError
        | VirusTotalStatus::NetworkError
        | VirusTotalStatus::InvalidResponse => Tone::Warning,
    };
    let (fg, bg, icon) = tone.colors(p);

    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(10.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(Label::new(
                    RichText::new(icon).font(icon_font(13.0)).color(fg),
                ));
                ui.add(Label::new(
                    RichText::new(report.status.label())
                        .font(semibold(13.0))
                        .color(fg),
                ));
            });
            ui.add_space(2.0);
            ui.add(
                Label::new(RichText::new(&report.message).size(11.5).color(fg)).wrap(),
            );

            if matches!(
                report.status,
                VirusTotalStatus::Clean | VirusTotalStatus::Flagged
            ) {
                ui.add_space(8.0);
                detail_caption(ui, p, "ENGINE RESULTS");
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "{} engine report{}",
                            report.reported_total(),
                            if report.reported_total() == 1 { "" } else { "s" }
                        ))
                        .size(11.0)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(2.0);
                let mut rows: Vec<(&str, u32, Color32)> = vec![
                    ("Malicious", report.malicious, p.danger),
                    ("Suspicious", report.suspicious, p.warning),
                    ("Undetected", report.undetected, p.info),
                    ("Harmless", report.harmless, p.success),
                ];
                if report.type_unsupported > 0 {
                    rows.push(("Type unsupported", report.type_unsupported, p.faint));
                }
                let timeouts = report.timeout.saturating_add(report.confirmed_timeout);
                if timeouts > 0 {
                    rows.push(("Timed out", timeouts, p.warning));
                }
                if report.failure > 0 {
                    rows.push(("Failed", report.failure, p.faint));
                }
                let max_count = rows
                    .iter()
                    .map(|(_, count, _)| *count)
                    .max()
                    .unwrap_or(0)
                    .max(1);
                for (label, count, color) in rows {
                    vt_bar_row(ui, p, label, count, max_count, color);
                }
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new("Bars show the engine reports VirusTotal returned. Counts are not a malware family verdict.")
                            .size(10.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );

                if report.detections() > 0 {
                    ui.add_space(8.0);
                    detail_caption(ui, p, "WHO FLAGGED IT");
                    if report.flagged_engines.is_empty() {
                        ui.add(
                            Label::new(
                                RichText::new("VirusTotal did not return engine names in this response. Open the report for the per-engine list.")
                                    .size(11.0)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    } else {
                        for finding in &report.flagged_engines {
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&finding.engine)
                                            .font(semibold(11.5))
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                let verdict_color = match finding.verdict {
                                    virustotal::EngineVerdict::Malicious => p.danger,
                                    virustotal::EngineVerdict::Suspicious => p.warning,
                                };
                                ui.add(Label::new(
                                    RichText::new(finding.verdict.label())
                                        .font(semibold(10.5))
                                        .color(verdict_color),
                                ));
                            });
                            let label = if finding.result.is_empty() {
                                "No finding label reported"
                            } else {
                                finding.result.as_str()
                            };
                            ui.add(
                                Label::new(
                                    RichText::new(label)
                                        .monospace()
                                        .size(10.5)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(4.0);
                        }
                        if report.detections() as usize > report.flagged_engines.len() {
                            ui.add(
                                Label::new(
                                    RichText::new(format!(
                                        "Showing {} of {} flagged engines. Open the report for the full list.",
                                        report.flagged_engines.len(),
                                        report.detections()
                                    ))
                                    .size(10.5)
                                    .color(p.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(3.0);
                        }
                        ui.add(
                            Label::new(
                                RichText::new("Finding labels are copied from VirusTotal. A label is that engine's own finding name, not a confirmed malware family.")
                                    .size(10.5)
                                    .color(p.faint),
                            )
                            .wrap(),
                        );
                    }
                }
            }

            ui.add_space(8.0);
            if ui
                .add(egui::Link::new(
                    RichText::new("Open report on VirusTotal ↗")
                        .size(12.0)
                        .color(p.accent),
                ))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.open_url = Some(report.report_url.clone());
            }
        });
}

fn error_suffix(errors: &[String]) -> String {
    errors
        .first()
        .map(|error| format!(" First problem: {error}"))
        .unwrap_or_default()
}

fn ram_trim_notice(result: &ram::TrimResult) -> Notice {
    if result.processes_trimmed == 0 {
        Notice::warning(
            "Windows did not let Ferrite trim any process working sets. Try running as administrator.",
        )
    } else {
        Notice::success(format!(
            "Trimmed {} processes and freed {} of RAM.",
            result.processes_trimmed,
            format_bytes(result.freed_bytes)
        ))
    }
}

fn apply_nic_tweak(guids: &[String], enabled: bool) -> Result<String, String> {
    let mut changed = 0usize;
    let mut errors = Vec::new();
    for guid in guids {
        match nic::set_low_latency(guid, enabled) {
            Ok(()) => changed += 1,
            Err(message) => errors.push(message),
        }
    }
    if changed == 0 {
        Err(errors
            .into_iter()
            .next()
            .unwrap_or_else(|| "No adapter was changed.".to_string()))
    } else if errors.is_empty() {
        Ok(if enabled {
            format!(
                "Low-latency TCP values applied to {} adapter(s). Restart Windows or reset the adapter if the change does not take effect.",
                changed
            )
        } else {
            format!("Default TCP values restored on {} adapter(s).", changed)
        })
    } else {
        Err(format!(
            "Changed {} adapter(s), but {} failed. {}",
            changed,
            errors.len(),
            errors.first().cloned().unwrap_or_default()
        ))
    }
}

/// Show a file in File Explorer with the file selected.
fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    let explorer = winutil::windows_dir().join("explorer.exe");
    let args = format!("/select,\"{}\"", path.display());
    winutil::shell_execute("open", &explorer.to_string_lossy(), Some(&args), None)
}

fn filtered_app_indices(apps: &[InstalledApp], search: &str, show_hidden: bool) -> Vec<usize> {
    let query = search.trim().to_lowercase();
    apps.iter()
        .enumerate()
        .filter(|(_, app)| {
            if !show_hidden && app.hidden {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            app.name.to_lowercase().contains(&query)
                || app.publisher.to_lowercase().contains(&query)
                || app.version.to_lowercase().contains(&query)
                || app.install_location.to_lowercase().contains(&query)
        })
        .map(|(index, _)| index)
        .collect()
}

fn non_empty_lower(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_lowercase())
    }
}

fn sort_app_indices(apps: &[InstalledApp], indices: &mut [usize], key: AppSortKey, desc: bool) {
    indices.sort_by(|left, right| {
        let a = &apps[*left];
        let b = &apps[*right];
        let primary = match key {
            AppSortKey::Name => {
                let ordering = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                if desc {
                    ordering.reverse()
                } else {
                    ordering
                }
            }
            AppSortKey::Publisher => compare_optional(
                non_empty_lower(&a.publisher_display()),
                non_empty_lower(&b.publisher_display()),
                desc,
            ),
            AppSortKey::Version => compare_optional(
                non_empty_lower(&a.version),
                non_empty_lower(&b.version),
                desc,
            ),
            AppSortKey::Installed => compare_optional(
                non_empty_lower(&a.install_date),
                non_empty_lower(&b.install_date),
                desc,
            ),
            AppSortKey::Size => {
                compare_optional(a.estimated_size_kb, b.estimated_size_kb, desc)
            }
        };
        primary
            .then_with(|| compare_optional(non_empty_lower(&a.name), non_empty_lower(&b.name), false))
            .then_with(|| a.identity().cmp(&b.identity()))
    });
}

fn app_table_ui(
    ui: &mut Ui,
    p: &Palette,
    state: &UninstallerState,
    indices: &[usize],
) -> (Option<String>, Option<AppSortKey>, Option<(AppRowAction, String)>) {
    let apps = &state.apps;
    let body_height = (ui.available_height() - 30.0).max(100.0);
    let mut clicked = None;
    let mut sort_click = None;
    let mut row_action: Option<(AppRowAction, String)> = None;
    let table = TableBuilder::new(ui)
        .striped(false)
        .resizable(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::initial(140.0).at_least(84.0).clip(true))
        .column(Column::initial(92.0).at_least(62.0).clip(true))
        .column(Column::initial(54.0).at_least(42.0).clip(true))
        .column(Column::initial(70.0).at_least(54.0).clip(true))
        .column(Column::remainder().at_least(58.0).clip(true))
        .auto_shrink([false, false])
        .max_scroll_height(body_height)
        .header(28.0, |mut header| {
            header.col(|ui| {
                if sort_header(
                    ui,
                    p,
                    "Name",
                    state.sort_key == AppSortKey::Name,
                    state.sort_desc,
                ) {
                    sort_click = Some(AppSortKey::Name);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    p,
                    "Publisher",
                    state.sort_key == AppSortKey::Publisher,
                    state.sort_desc,
                ) {
                    sort_click = Some(AppSortKey::Publisher);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    p,
                    "Version",
                    state.sort_key == AppSortKey::Version,
                    state.sort_desc,
                ) {
                    sort_click = Some(AppSortKey::Version);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    p,
                    "Installed",
                    state.sort_key == AppSortKey::Installed,
                    state.sort_desc,
                ) {
                    sort_click = Some(AppSortKey::Installed);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    p,
                    "Size",
                    state.sort_key == AppSortKey::Size,
                    state.sort_desc,
                ) {
                    sort_click = Some(AppSortKey::Size);
                }
            });
        });

    table.body(|body| {
        body.rows(31.0, indices.len(), |mut row| {
            let app = &apps[indices[row.index()]];
            let identity = app.identity();
            row.set_selected(state.selected_key.as_deref() == Some(identity.as_str()));
            row.col(|ui| {
                ui.add(
                    Label::new(RichText::new(&app.name).size(12.5).color(p.text))
                        .truncate()
                        .selectable(false),
                )
                .on_hover_text(app.name.as_str());
            });
            row.col(|ui| {
                let publisher = app.publisher_display();
                ui.add(
                    Label::new(RichText::new(publisher).size(12.0).color(p.muted))
                        .truncate()
                        .selectable(false),
                )
                .on_hover_text(publisher);
            });
            row.col(|ui| {
                let version = if app.version.trim().is_empty() {
                    "—"
                } else {
                    app.version.as_str()
                };
                ui.add(
                    Label::new(RichText::new(version).size(12.0).color(p.muted))
                        .truncate()
                        .selectable(false),
                );
            });
            row.col(|ui| {
                let date = if app.install_date.trim().is_empty() {
                    "—"
                } else {
                    app.install_date.as_str()
                };
                ui.add(
                    Label::new(RichText::new(date).size(12.0).color(p.muted))
                        .truncate()
                        .selectable(false),
                );
            });
            row.col(|ui| {
                ui.add(
                    Label::new(
                        RichText::new(uninstaller::format_estimated_size(app.estimated_size_kb))
                            .size(12.0)
                            .color(p.muted),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
            let msi_available = uninstaller::msi_maintenance_available(app);
            let response = row.response();
            if response.clicked() || response.secondary_clicked() {
                clicked = Some(identity.clone());
            }
            let _ = response.context_menu(|ui| {
                if menu_item(ui, "Uninstall…", true).clicked() {
                    row_action = Some((AppRowAction::Uninstall, identity.clone()));
                }
                let repair = menu_item(ui, "Change or repair (MSI)…", msi_available);
                let repair = if msi_available {
                    repair.on_hover_text(
                        "Opens the official Windows Installer maintenance dialog for this MSI package.",
                    )
                } else {
                    repair.on_disabled_hover_text(
                        "Change or repair is available only for Windows Installer (MSI) packages with a registered product code.",
                    )
                };
                if repair.clicked() {
                    row_action = Some((AppRowAction::ChangeRepair, identity.clone()));
                }
                ui.separator();
                if menu_item(ui, "Refresh list", true).clicked() {
                    row_action = Some((AppRowAction::Refresh, identity.clone()));
                }
            });
        });
    });
    (clicked, sort_click, row_action)
}

fn app_detail_panel(
    ui: &mut Ui,
    p: &Palette,
    app: Option<&InstalledApp>,
    uninstall_clicked: &mut Option<String>,
) {
    ScrollArea::vertical()
        .id_salt("app_detail_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(Label::new(
                RichText::new("Application details")
                    .font(semibold(15.0))
                    .color(p.text),
            ));

            let Some(app) = app else {
                ui.add_space(22.0);
                ui.vertical_centered(|ui| {
                    icon_tile(ui, p, IC_APPS, 42.0);
                    ui.add_space(8.0);
                    ui.add(Label::new(
                        RichText::new("Select an application")
                            .font(semibold(15.0))
                            .color(p.text),
                    ));
                    ui.add(
                        Label::new(
                            RichText::new("Choose a row in the table to view its details and start its official uninstaller.")
                                .size(12.0)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                });
                return;
            };

            ui.add_space(8.0);
            ui.add(
                Label::new(
                    RichText::new(&app.name)
                        .font(semibold(19.0))
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add(
                Label::new(
                    RichText::new(app.publisher_display())
                        .size(12.5)
                        .color(p.muted),
                )
                .wrap(),
            );
            if app.hidden {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    pill(
                        ui,
                        p,
                        None,
                        "Update / system component",
                        p.warning,
                        p.warning_bg,
                    );
                });
            }

            ui.add_space(10.0);
            detail_caption(ui, p, "PUBLISHER");
            detail_value(ui, p, app.publisher_display());
            ui.add_space(6.0);
            detail_caption(ui, p, "VERSION");
            detail_value(
                ui,
                p,
                if app.version.is_empty() {
                    "Not listed"
                } else {
                    &app.version
                },
            );
            ui.add_space(6.0);
            detail_caption(ui, p, "INSTALL DATE");
            detail_value(
                ui,
                p,
                if app.install_date.is_empty() {
                    "Not listed"
                } else {
                    &app.install_date
                },
            );
            ui.add_space(6.0);
            detail_caption(ui, p, "ESTIMATED SIZE");
            detail_value(
                ui,
                p,
                &uninstaller::format_estimated_size(app.estimated_size_kb),
            );
            ui.add_space(6.0);
            detail_caption(ui, p, "REGISTRY SOURCE");
            detail_value(ui, p, &app.source_label());
            if !app.registry_key.trim().is_empty() {
                ui.add_space(6.0);
                detail_caption(ui, p, "REGISTRY KEY");
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        Label::new(
                            RichText::new(&app.registry_key)
                                .monospace()
                                .size(10.5)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                });
            }

            if !app.install_location.trim().is_empty() {
                ui.add_space(6.0);
                detail_caption(ui, p, "INSTALL LOCATION");
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        Label::new(
                            RichText::new(&app.install_location)
                                .monospace()
                                .size(11.0)
                                .color(p.text),
                        )
                        .wrap(),
                    );
                });
            }

            ui.add_space(8.0);
            detail_caption(ui, p, "UNINSTALL COMMAND");
            inset_frame(ui, p, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    Label::new(
                        RichText::new(app.effective_uninstall_string())
                            .monospace()
                            .size(11.0)
                            .color(p.text),
                    )
                    .wrap(),
                );
            });
            ui.add_space(12.0);
            if action_button(ui, p, "Uninstall…", ButtonKind::Danger, true).clicked() {
                *uninstall_clicked = Some(app.identity());
            }
            ui.add_space(6.0);
            ui.add(
                Label::new(
                    RichText::new("Runs the app's official registered uninstaller. Windows may ask for administrator permission, and the app may show its own prompts.")
                        .size(11.0)
                        .color(p.faint),
                )
                .wrap(),
            );
        });
}

fn speedtest_metric_tile(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    value: &str,
    value_color: Color32,
) {
    egui::Frame::none()
        .fill(p.inset)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                Label::new(RichText::new(label).font(semibold(9.5)).color(p.faint))
                    .selectable(false),
            );
            ui.add(
                Label::new(
                    RichText::new(value)
                        .font(semibold(16.0))
                        .color(value_color),
                )
                .truncate()
                .selectable(false),
            )
            .on_hover_text(value);
        });
}

fn speedtest_card(ui: &mut Ui, p: &Palette, state: &mut SpeedTestState) -> Option<SpeedTestAction> {
    let mut action = None;
    card(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.add(Label::new(
                RichText::new("Speed test")
                    .font(semibold(15.0))
                    .color(p.text),
            ));
            ui.add_space(4.0);
            pill(ui, p, Some(IC_NETWORK), "Speedtest.net", p.info, p.info_bg);
        });
        ui.add_space(4.0);
        ui.add(
            Label::new(
                RichText::new("Measures download speed, upload speed, and idle latency against Speedtest.net. Auto picks the nearest reachable server. Use Find locations or Search to test another area. It runs only when you start it and sends test data to the servers you pick. Download runs for about 13 seconds and upload for about 11 seconds, so a full test on a 2 Gbps line can use up to about 6 GB.")
                    .size(12.0)
                    .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);

        let scanning = state.location_scanning;
        let locked = state.running || scanning;
        let selected_label = state.location_label();
        let selected_location = state.selected_location();
        let favorite = selected_location
            .as_ref()
            .is_some_and(|location| state.is_favorite(location));
        let favorites_full = state.favorites.len() >= speedtest::MAX_FAVORITE_SERVERS;
        let filter = state.location_query.trim().to_lowercase();
        let locations = state.locations.clone();
        let favorites = state.favorites.clone();
        let visible_favorites: Vec<&speedtest::SpeedLocation> = favorites
            .iter()
            .filter(|location| filter.is_empty() || location.matches_query(&filter))
            .collect();
        let visible_discovered: Vec<&speedtest::SpeedLocation> = locations
            .iter()
            .filter(|location| {
                !favorites
                    .iter()
                    .any(|saved| saved.host == location.host || saved.id == location.id)
                    && (filter.is_empty() || location.matches_query(&filter))
            })
            .collect();
        let finding = scanning && state.location_scan_query.is_none();
        let searching = scanning && state.location_scan_query.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                Label::new(
                    RichText::new("Location")
                        .font(semibold(12.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
            ui.add_enabled_ui(!locked, |ui| {
                let combo = egui::ComboBox::from_id_salt("speedtest_location")
                    .selected_text(selected_label.clone())
                    .width(420.0)
                    .height(232.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.selected_id,
                            None,
                            speedtest::AUTO_LOCATION_LABEL,
                        );
                        let mut shown = 0usize;
                        if !visible_favorites.is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new("SAVED FAVORITES")
                                        .font(semibold(10.0))
                                        .color(p.faint),
                                )
                                .selectable(false),
                            );
                            for location in &visible_favorites {
                                shown += 1;
                                ui.selectable_value(
                                    &mut state.selected_id,
                                    Some(location.id.clone()),
                                    location.label(),
                                );
                            }
                        }
                        if !visible_discovered.is_empty() {
                            if shown > 0 {
                                ui.separator();
                            }
                            ui.add(
                                Label::new(
                                    RichText::new("DISCOVERED SERVERS")
                                        .font(semibold(10.0))
                                        .color(p.faint),
                                )
                                .selectable(false),
                            );
                            for location in &visible_discovered {
                                shown += 1;
                                ui.selectable_value(
                                    &mut state.selected_id,
                                    Some(location.id.clone()),
                                    location.label(),
                                );
                            }
                        }
                        if shown == 0 && !filter.is_empty() {
                            ui.add(
                                Label::new(
                                    RichText::new("No loaded matches. Press Enter or click Search to search Speedtest.net.")
                                        .size(11.5)
                                        .color(p.faint),
                                )
                                .wrap(),
                            );
                        }
                    });
                let _ = combo.response.on_hover_text(selected_label);
            });
            let favorite_enabled = !locked
                && selected_location.is_some()
                && (favorite || !favorites_full);
            let favorite_button = action_button(
                ui,
                p,
                if favorite { "Remove favorite" } else { "Add favorite" },
                ButtonKind::Secondary,
                favorite_enabled,
            );
            let favorite_button = if locked {
                favorite_button.on_disabled_hover_text("Stop the current test before changing favorites.")
            } else if selected_location.is_none() {
                favorite_button.on_disabled_hover_text("Pick a server first. Auto is not a saved server.")
            } else if !favorite && favorites_full {
                favorite_button.on_disabled_hover_text(format!(
                    "Saved favorites are full ({} servers). Remove one first.",
                    speedtest::MAX_FAVORITE_SERVERS
                ))
            } else if favorite {
                favorite_button.on_hover_text("Removes this server from saved favorites.")
            } else {
                favorite_button.on_hover_text(
                    "Saves this server in your saved preferences for the next time you open Ferrite.",
                )
            };
            if favorite_button.clicked() {
                state.toggle_selected_favorite();
                action = Some(SpeedTestAction::FavoriteChanged);
            }
            let find = action_button(
                ui,
                p,
                if finding { "Finding…" } else { "Find locations" },
                ButtonKind::Secondary,
                !locked,
            );
            let find = if scanning {
                find.on_disabled_hover_text("Wait for the Speedtest.net server request to finish.")
            } else if locked {
                find.on_disabled_hover_text("Stop the current test before finding locations.")
            } else {
                find.on_hover_text(
                    "Fetches nearby Speedtest.net servers so you can pick a different location. Auto picks the nearest reachable server.",
                )
            };
            if find.clicked() {
                action = Some(SpeedTestAction::DiscoverLocations);
            }
            if scanning {
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                let scanning_text = match state.location_scan_query.as_deref() {
                    Some(query) => format!("Searching Speedtest.net servers for \"{query}\"…"),
                    None => "Checking Speedtest.net servers…".to_string(),
                };
                ui.add(
                    Label::new(RichText::new(scanning_text).size(11.5).color(p.faint)).wrap(),
                );
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                Label::new(
                    RichText::new("Search location")
                        .font(semibold(12.0))
                        .color(p.muted),
                )
                .selectable(false),
            );
            let field = ui.add_enabled(
                !locked,
                egui::TextEdit::singleline(&mut state.location_query)
                    .hint_text("City or country, for example Japan")
                    .desired_width(300.0),
            );
            let submitted =
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if submitted && !locked {
                action = Some(SpeedTestAction::SearchLocations);
            }
            let can_search = !locked && !state.location_query.trim().is_empty();
            let search = action_button(
                ui,
                p,
                if searching { "Searching…" } else { "Search" },
                ButtonKind::Secondary,
                can_search,
            );
            let search = if scanning {
                search.on_disabled_hover_text("Wait for the Speedtest.net server request to finish.")
            } else if locked {
                search.on_disabled_hover_text("Stop the current test before searching locations.")
            } else if state.location_query.trim().is_empty() {
                search.on_disabled_hover_text("Type a city or country first.")
            } else {
                search.on_hover_text(
                    "Searches Speedtest.net servers by city or country. Press Enter in the field to search.",
                )
            };
            if search.clicked() {
                action = Some(SpeedTestAction::SearchLocations);
            }
            ui.add(
                Label::new(
                    RichText::new("Filters the list as you type; press Enter to search Speedtest.net.")
                        .size(11.5)
                        .color(p.faint),
                )
                .wrap(),
            );
        });

        ui.add_space(8.0);
        if state.running {
            ui.horizontal_wrapped(|ui| {
                let stopping = state.stopping;
                if action_button(
                    ui,
                    p,
                    if stopping { "Stopping…" } else { "Stop test" },
                    ButtonKind::Secondary,
                    !stopping,
                )
                .clicked()
                {
                    action = Some(SpeedTestAction::Stop);
                }
                ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                let phase = state.phase.unwrap_or(speedtest::SpeedPhase::Latency);
                let status = match (phase, state.live_mbps) {
                    (speedtest::SpeedPhase::Latency, _) => "Measuring latency…".to_string(),
                    (_, Some(rate)) => format!(
                        "{}… {} · {}",
                        phase.label(),
                        speedtest::format_speed(rate),
                        format_bytes(state.transferred_bytes)
                    ),
                    (_, None) => format!("{}…", phase.label()),
                };
                ui.add(Label::new(RichText::new(status).size(12.5).color(p.muted)).wrap());
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                let run = action_button(
                    ui,
                    p,
                    "Run speed test",
                    ButtonKind::Primary,
                    !scanning,
                );
                let run = if scanning {
                    run.on_disabled_hover_text("Wait for the location scan to finish.")
                } else {
                    run.on_hover_text(
                        "Starts a one-time test to Speedtest.net. No test runs automatically.",
                    )
                };
                if run.clicked() {
                    action = Some(SpeedTestAction::Start);
                }
                ui.add(
                    Label::new(
                        RichText::new("No test runs automatically.")
                            .size(11.5)
                            .color(p.faint),
                    )
                    .wrap(),
                );
            });
            if let Some(result) = &state.result {
                ui.add_space(10.0);
                if state.notice.is_some() {
                    detail_caption(ui, p, "PREVIOUS RESULT");
                }
                ui.columns(3, |columns| {
                    speedtest_metric_tile(
                        &mut columns[0],
                        p,
                        "DOWNLOAD",
                        &speedtest::format_speed(result.download_mbps),
                        p.accent,
                    );
                    speedtest_metric_tile(
                        &mut columns[1],
                        p,
                        "UPLOAD",
                        &speedtest::format_speed(result.upload_mbps),
                        p.success,
                    );
                    speedtest_metric_tile(
                        &mut columns[2],
                        p,
                        "LATENCY (IDLE)",
                        &format!("{:.1} ms", result.latency_ms),
                        p.text,
                    );
                });
                ui.add_space(6.0);
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "Jitter {:.1} ms · Server {} · Used {} down and {} up. Four-connection average; results vary with network load.",
                            result.jitter_ms,
                            result.server,
                            format_bytes(result.download_bytes),
                            format_bytes(result.upload_bytes)
                        ))
                        .size(11.5)
                        .color(p.faint),
                    )
                    .wrap(),
                );
            }
        }
        if let Some(notice) = &state.notice {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(Label::new(
                RichText::new("Speed test history")
                    .font(semibold(13.5))
                    .color(p.text),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let export = action_button(
                    ui,
                    p,
                    "Export CSV",
                    ButtonKind::Secondary,
                    !state.history.is_empty(),
                );
                let export = if state.history.is_empty() {
                    export.on_disabled_hover_text("Run a speed test first.")
                } else {
                    export.on_hover_text(
                        "Saves all saved tests as a CSV file in the Ferrite reports folder.",
                    )
                };
                if export.clicked() {
                    action = Some(SpeedTestAction::ExportCsv);
                }
            });
        });
        if state.history.is_empty() {
            ui.add(
                Label::new(
                    RichText::new("No saved tests yet. Completed tests are saved on this PC automatically (last 100, newest first).")
                        .size(11.5)
                        .color(p.faint),
                )
                .wrap(),
            );
        } else {
            ui.add(
                Label::new(
                    RichText::new("Saved on this PC (last 100 tests, newest first). CSV exports every saved row to the reports folder.")
                        .size(11.5)
                        .color(p.faint),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            ui.push_id("speedtest_history", |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("speedtest_history_scroll")
                    .max_height(168.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new("speedtest_history_grid")
                            .num_columns(6)
                            .striped(true)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                table_header(ui, p, "WHEN");
                                table_header(ui, p, "DOWN");
                                table_header(ui, p, "UP");
                                table_header(ui, p, "PING");
                                table_header(ui, p, "JITTER");
                                table_header(ui, p, "SERVER");
                                ui.end_row();
                                for entry in &state.history {
                                    ui.add(
                                        Label::new(
                                            RichText::new(short_timestamp(entry.timestamp))
                                                .size(11.5)
                                                .color(p.muted),
                                        )
                                        .selectable(false),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(speedtest::format_speed(entry.download_mbps))
                                                .size(11.5)
                                                .color(p.text),
                                        )
                                        .selectable(false),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(speedtest::format_speed(entry.upload_mbps))
                                                .size(11.5)
                                                .color(p.success),
                                        )
                                        .selectable(false),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!("{:.1} ms", entry.latency_ms))
                                                .size(11.5)
                                                .color(p.text),
                                        )
                                        .selectable(false),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!("{:.1} ms", entry.jitter_ms))
                                                .size(11.5)
                                                .color(p.muted),
                                        )
                                        .selectable(false),
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(entry.server.as_str())
                                                .size(11.5)
                                                .color(p.muted),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    )
                                    .on_hover_text(entry.server.as_str());
                                    ui.end_row();
                                }
                            });
                    });
            });
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(value: u8) -> f32 {
        let value = f32::from(value) / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color: Color32| {
            0.2126 * channel(color.r())
                + 0.7152 * channel(color.g())
                + 0.0722 * channel(color.b())
        };
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn accent_presets_keep_text_contrast() {
        for dark in [true, false] {
            for accent in profile::AccentSetting::ALL {
                let p = Palette::for_theme(dark, accent);
                assert!(
                    contrast(p.primary, p.on_accent) >= 4.5,
                    "primary contrast failed for {accent:?}, dark={dark}"
                );
                assert!(
                    contrast(p.primary_hover, p.on_accent) >= 4.5,
                    "primary hover contrast failed for {accent:?}, dark={dark}"
                );
                assert!(
                    contrast(p.accent_bright, p.card) >= 4.5,
                    "card accent contrast failed for {accent:?}, dark={dark}"
                );
                assert!(
                    contrast(p.accent_bright, p.accent_soft) >= 4.5,
                    "soft accent contrast failed for {accent:?}, dark={dark}"
                );
                assert!(
                    contrast(p.accent_bright, p.selection) >= 4.5,
                    "selection accent contrast failed for {accent:?}, dark={dark}"
                );
            }
        }
    }

    #[test]
    fn overview_integrity_results_supersede_and_match_subtext() {
        let mut results = HashMap::new();
        results.insert(DiagnosticKind::DismCheckHealth, OverviewDiagState::Failed);
        results.insert(DiagnosticKind::DismRestoreHealth, OverviewDiagState::Passed);
        results.insert(DiagnosticKind::SfcScannow, OverviewDiagState::Passed);
        let order = vec![
            DiagnosticKind::DismCheckHealth,
            DiagnosticKind::DismRestoreHealth,
            DiagnosticKind::SfcScannow,
        ];
        let outcomes = overview_integrity_outcomes(&results, &order);
        assert_eq!(
            outcomes,
            vec![
                overview::IntegrityOutcome::Passed,
                overview::IntegrityOutcome::Passed
            ]
        );
        let health =
            overview::system_health(&outcomes, Some(overview::DriveHealth::Good)).unwrap();
        assert_eq!(health.percent, 100);
        assert_eq!(health.rating, overview::SystemHealthRating::Healthy);
        assert_eq!(
            overview_health_subtext(&outcomes, Some(overview::DriveHealth::Good), false),
            "Integrity scan passed · drive Good"
        );

        let mut results = HashMap::new();
        results.insert(DiagnosticKind::DismCheckHealth, OverviewDiagState::Failed);
        results.insert(DiagnosticKind::DismRestoreHealth, OverviewDiagState::Passed);
        let order = vec![
            DiagnosticKind::DismRestoreHealth,
            DiagnosticKind::DismCheckHealth,
        ];
        let outcomes = overview_integrity_outcomes(&results, &order);
        assert_eq!(
            outcomes,
            vec![
                overview::IntegrityOutcome::Failed,
                overview::IntegrityOutcome::Passed
            ]
        );
        let health =
            overview::system_health(&outcomes, Some(overview::DriveHealth::Good)).unwrap();
        assert_eq!(health.rating, overview::SystemHealthRating::AtRisk);
        assert_eq!(
            overview_health_subtext(&outcomes, Some(overview::DriveHealth::Good), false),
            "Integrity scan failed · drive Good"
        );
    }

    #[test]
    fn overview_unrun_states_and_badges_stay_honest() {
        assert_eq!(
            overview_health_subtext(&[], Some(overview::DriveHealth::Good), false),
            "No integrity scan yet · drive Good"
        );
        assert_eq!(
            overview_health_subtext(&[], None, true),
            "No integrity scan yet · drive checking…"
        );
        assert_eq!(
            overview_health_subtext(&[], None, false),
            "No integrity scan yet · drive not checked"
        );
        assert_eq!(overview_junk_legend_text("Temp", None), "Temp —");
        assert_eq!(overview_junk_legend_text("Temp", Some(0)), "Temp 0 B");

        let p = Palette::for_theme(true, profile::AccentSetting::Copper);
        assert_eq!(
            overview_diag_badge(DiagnosticKind::SfcScannow, None, None, false, &p).0,
            "Needs admin"
        );
        assert_eq!(
            overview_diag_badge(DiagnosticKind::SfcScannow, None, None, true, &p).0,
            "Not run"
        );
        assert_eq!(
            overview_diag_badge(DiagnosticKind::DxDiagExport, None, None, false, &p).0,
            "Ready"
        );
        assert_eq!(
            overview_diag_badge(
                DiagnosticKind::DxDiagExport,
                None,
                Some(&OverviewDiagState::Passed),
                false,
                &p
            )
            .0,
            "Passed"
        );
        assert_eq!(
            overview_diag_badge(
                DiagnosticKind::DxDiagExport,
                Some(DiagnosticKind::DxDiagExport),
                None,
                false,
                &p
            )
            .0,
            "Running"
        );
        assert_eq!(
            overview_diag_badge(
                DiagnosticKind::MemoryDiagnostic,
                None,
                Some(&OverviewDiagState::Launched),
                false,
                &p
            )
            .0,
            "Opened"
        );

        let measured = overview::JunkScan {
            skipped: 2,
            errors: 1,
            admin_cache_skipped: true,
            scanned: true,
            ..overview::JunkScan::default()
        };
        let foot = overview_junk_footnote(Some(&measured), false);
        assert!(foot.contains("Windows cache folders need Administrator rights."));
        assert!(foot.contains("2 items skipped."));
        assert!(foot.contains("Scan errors: 1; sizes may be lower."));
        assert!(overview_junk_footnote(None, true).contains("Measuring temp files"));
        assert!(overview_junk_footnote(None, false).contains("have not been measured"));
    }

    #[test]
    fn section_ids_match_profile_page_ids() {
        let ids: Vec<&str> = SectionGroup::ALL
            .iter()
            .flat_map(|group| group.sections().iter().map(|section| section.id()))
            .collect();
        assert_eq!(ids.as_slice(), &profile::PAGE_IDS);
        for id in profile::PAGE_IDS {
            let section = Section::from_id(id).expect("known page id");
            assert_eq!(section.id(), id);
        }
        assert_eq!(Section::from_id("missing"), None);
    }

    #[test]
    fn startup_task_does_not_overwrite_last_page() {
        assert_eq!(
            next_recorded_section(true, true, Section::Files, Section::Diagnostics),
            None
        );
        assert_eq!(
            next_recorded_section(true, false, Section::Files, Section::Overview),
            Some(Section::Overview)
        );
        assert_eq!(
            next_recorded_section(false, false, Section::Files, Section::Overview),
            None
        );
    }

    #[test]
    fn copper_palette_matches_original_colors() {
        let dark = Palette::for_theme(true, profile::AccentSetting::Copper);
        assert_eq!(dark.accent_border, rgb(0x5A3E2E));
        assert_eq!(dark.accent, rgb(0xE86C3A));
        assert_eq!(dark.accent_bright, rgb(0xF08A56));
        assert_eq!(dark.on_accent, rgb(0x1C1208));
        assert_eq!(dark.accent_soft, rgb(0x2A1E1A));
        assert_eq!(dark.selection, rgb(0x3A2820));
        assert_eq!(dark.primary_hover, rgb(0xF07B4B));
        let light = Palette::for_theme(false, profile::AccentSetting::Copper);
        assert_eq!(light.accent_border, rgb(0xEAC7B2));
        assert_eq!(light.accent, rgb(0xC2581B));
        assert_eq!(light.accent_bright, rgb(0xA8460F));
        assert_eq!(light.on_accent, rgb(0x1C1208));
        assert_eq!(light.accent_soft, rgb(0xFAEEE6));
        assert_eq!(light.selection, rgb(0xF4DFD0));
        assert_eq!(light.primary_hover, rgb(0xF0803A));
    }

    #[allow(clippy::too_many_arguments)]
    fn cached_folder(
        name: &str,
        depth: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        header: f32,
        has_children: bool,
    ) -> CachedTreemapChunk {
        CachedTreemapChunk {
            rect: filestools::TreemapRect { x, y, w, h },
            depth,
            top_index: 0,
            kind: filestools::TreemapChunkKind::Folder,
            folder_path: PathBuf::from(name),
            label: name.to_string(),
            container_name: "parent".to_string(),
            container_size: 1000,
            size: 100,
            header_height: header,
            has_children,
            removed: false,
            deleted: false,
            deleted_inside: false,
            unshown_deleted: false,
            item_count: 1,
        }
    }

    #[test]
    fn treemap_click_opens_named_nested_folder_header_and_flat_folder() {
        let chunks = vec![
            cached_folder("Jellyfin", 0, 0.0, 0.0, 400.0, 200.0, 32.0, true),
            cached_folder("Shows", 1, 200.0, 32.0, 200.0, 168.0, 17.0, true),
            cached_folder("Masterchef", 1, 20.0, 40.0, 100.0, 60.0, 0.0, false),
        ];
        // Clicking the `Shows` header opens `Shows`, not the outer `Jellyfin`.
        assert_eq!(
            treemap_click_target_at(&chunks, Pos2::new(250.0, 38.0)),
            Some(1)
        );
        // Inside the split folder body there is no header, so the click opens
        // the current-level folder instead.
        assert_eq!(
            treemap_click_target_at(&chunks, Pos2::new(250.0, 120.0)),
            Some(0)
        );
        // A flat nested folder with room for its compact name opens directly.
        assert_eq!(
            treemap_click_target_at(&chunks, Pos2::new(60.0, 70.0)),
            Some(2)
        );
        assert_eq!(
            treemap_click_target_at(&chunks, Pos2::new(150.0, 150.0)),
            Some(0)
        );
    }

    #[test]
    fn treemap_menu_targets_folder_under_pointer_or_current_map_folder() {
        let current = PathBuf::from("root");
        let mut file = cached_folder("setup.exe", 0, 350.0, 0.0, 100.0, 100.0, 0.0, false);
        file.kind = filestools::TreemapChunkKind::File;
        file.folder_path = current.clone();
        let chunks = vec![
            cached_folder("SteamLibrary", 0, 0.0, 0.0, 300.0, 200.0, 32.0, true),
            cached_folder("steamapps", 1, 200.0, 32.0, 100.0, 168.0, 17.0, true),
            file,
        ];
        // A nested folder header or body targets that nested folder.
        assert_eq!(
            treemap_menu_folder_at(&chunks, Pos2::new(250.0, 38.0), &current),
            PathBuf::from("steamapps")
        );
        assert_eq!(
            treemap_menu_folder_at(&chunks, Pos2::new(250.0, 120.0), &current),
            PathBuf::from("steamapps")
        );
        // An unnamed nested area targets its enclosing current-level folder.
        assert_eq!(
            treemap_menu_folder_at(&chunks, Pos2::new(50.0, 100.0), &current),
            PathBuf::from("SteamLibrary")
        );
        // A direct file block and empty map space target the folder shown in
        // the map.
        assert_eq!(
            treemap_menu_folder_at(&chunks, Pos2::new(380.0, 50.0), &current),
            current
        );
        assert_eq!(
            treemap_menu_folder_at(&chunks, Pos2::new(500.0, 50.0), &current),
            current
        );
    }

    #[test]
    fn usage_search_syncs_matches_and_resets_index_on_query_change() {
        let child = |name: &str| filestools::UsageNode {
            path: PathBuf::from(name),
            name: name.to_string(),
            size: 1,
            files: 1,
            children: Vec::new(),
            file_entries: Vec::new(),
            removed: false,
            deleted: false,
            deleted_files: 0,
        };
        let roots = vec![filestools::UsageNode {
            path: PathBuf::from("root"),
            name: "root".to_string(),
            size: 3,
            files: 3,
            children: vec![child("Shows"), child("Masterchef"), child("Show archive")],
            file_entries: Vec::new(),
            removed: false,
            deleted: false,
            deleted_files: 0,
        }];
        let mut search = UsageSearchState {
            query: "show".to_string(),
            ..UsageSearchState::default()
        };
        search.sync(&roots, 1);
        assert_eq!(search.matches.len(), 2);
        assert_eq!(search.total, 2);
        search.index = 1;
        search.sync(&roots, 1);
        assert_eq!(search.index, 1);
        search.query = "master".to_string();
        search.sync(&roots, 1);
        assert_eq!(search.matches, vec![PathBuf::from("Masterchef")]);
        assert_eq!(search.index, 0);
        search.query.clear();
        search.sync(&roots, 1);
        assert!(search.matches.is_empty());
        assert_eq!(search.total, 0);
    }
}
