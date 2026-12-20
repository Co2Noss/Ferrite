//! Native Windows 11 user interface for Ferrite, built with eframe/egui.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{
    Align, Align2, Color32, CursorIcon, FontFamily, FontId, Label, Layout, Margin, Pos2, Rect,
    RichText, Rounding, ScrollArea, Sense, Stroke, Ui,
};
use egui_extras::{Column, TableBuilder};

use crate::cleaner::{self, CleanCategory, CleanResult, ScanResult};
use crate::diagnostics::{self, DiagEvent, DiagOutcome, DiagnosticKind};
use crate::processes::{self, HashEvent, HashState, ProcessInfo};
use crate::secrets;
use crate::uninstaller::{self, InstalledApp};
use crate::util::{file_timestamp_now, format_bytes, format_duration_short, format_elapsed};
use crate::virustotal::{self, VirusTotalReport, VirusTotalStatus};
use crate::winutil;

// ---------------------------------------------------------------------------
// Branding, icons, palette, and fonts
// ---------------------------------------------------------------------------

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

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

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    sidebar: Color32,
    card: Color32,
    card_hover: Color32,
    inset: Color32,
    border: Color32,
    border_strong: Color32,
    text: Color32,
    muted: Color32,
    faint: Color32,
    accent: Color32,
    accent_hover: Color32,
    on_accent: Color32,
    accent_soft: Color32,
    selection: Color32,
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
    hero_bg: Color32,
    hero_border: Color32,
}

impl Palette {
    fn for_dark(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(0x1C1C1C),
                sidebar: rgb(0x171717),
                card: rgb(0x272727),
                card_hover: rgb(0x303030),
                inset: rgb(0x1E1E1E),
                border: rgb(0x3A3A3A),
                border_strong: rgb(0x4E4E4E),
                text: rgb(0xF4F4F4),
                muted: rgb(0xB6B6B6),
                faint: rgb(0x8A8A8A),
                accent: rgb(0x60CDFF),
                accent_hover: rgb(0x7CD8FF),
                on_accent: rgb(0x002A42),
                accent_soft: rgb(0x1B3746),
                selection: rgb(0x2A4759),
                success: rgb(0x6CCB5F),
                success_bg: rgb(0x1F3820),
                danger: rgb(0xFF99A4),
                danger_bg: rgb(0x43242A),
                danger_solid: rgb(0xC42B1C),
                danger_solid_hover: rgb(0xD63A2A),
                warning: rgb(0xF2D049),
                warning_bg: rgb(0x3B3418),
                info: rgb(0x7AD7FF),
                info_bg: rgb(0x1B3645),
                hero_bg: rgb(0x193442),
                hero_border: rgb(0x2B5A73),
            }
        } else {
            Self {
                bg: rgb(0xF3F3F3),
                sidebar: rgb(0xEAEAEA),
                card: rgb(0xFFFFFF),
                card_hover: rgb(0xF8F8F8),
                inset: rgb(0xF5F5F5),
                border: rgb(0xE0E0E0),
                border_strong: rgb(0xC6C6C6),
                text: rgb(0x1A1A1A),
                muted: rgb(0x5A5A5A),
                faint: rgb(0x7C7C7C),
                accent: rgb(0x0F6CBD),
                accent_hover: rgb(0x115EA3),
                on_accent: rgb(0xFFFFFF),
                accent_soft: rgb(0xE5F1FB),
                selection: rgb(0xD8EAF8),
                success: rgb(0x0F7B0F),
                success_bg: rgb(0xDFF6DD),
                danger: rgb(0xC42B1C),
                danger_bg: rgb(0xFDE7E9),
                danger_solid: rgb(0xC42B1C),
                danger_solid_hover: rgb(0xA92519),
                warning: rgb(0x7A5200),
                warning_bg: rgb(0xFFF4CE),
                info: rgb(0x0F6CBD),
                info_bg: rgb(0xE5F1FB),
                hero_bg: rgb(0xE8F3FB),
                hero_border: rgb(0xC7E0F4),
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

    if let Some(bytes) = load("segoeui.ttf") {
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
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

fn apply_theme(ctx: &egui::Context, dark: bool) {
    let p = Palette::for_dark(dark);
    let mut style = (*ctx.style()).clone();
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = p.bg;
    visuals.window_fill = p.card;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.window_rounding = Rounding::same(12.0);
    visuals.menu_rounding = Rounding::same(8.0);
    visuals.extreme_bg_color = p.inset;
    visuals.faint_bg_color = p.card_hover;
    visuals.code_bg_color = p.inset;
    visuals.hyperlink_color = p.accent;
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.text);

    visuals.widgets.noninteractive.bg_fill = p.card;
    visuals.widgets.noninteractive.weak_bg_fill = p.card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.muted);
    visuals.widgets.noninteractive.rounding = Rounding::same(6.0);

    visuals.widgets.inactive.bg_fill = p.card;
    visuals.widgets.inactive.weak_bg_fill = p.card;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = p.card_hover;
    visuals.widgets.hovered.weak_bg_fill = p.card_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.active.rounding = Rounding::same(6.0);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.card_hover;
    visuals.widgets.open.weak_bg_fill = p.card_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.open.rounding = Rounding::same(6.0);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size = egui::vec2(40.0, 30.0);
    style.spacing.window_margin = Margin::same(16.0);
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
    ctx.set_style(style);
}

// A white "F" mark on a rounded blue tile; generated in code so the binary
// needs no external icon resource.
fn build_icon() -> egui::IconData {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let top = [0x22, 0x8B, 0xDA];
    let bottom = [0x0A, 0x4D, 0x86];

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let radius = 14.0;
            let cx = px.clamp(radius, 64.0 - radius);
            let cy = py.clamp(radius, 64.0 - radius);
            let dx = px - cx;
            let dy = py - cy;
            if dx * dx + dy * dy > radius * radius {
                continue;
            }

            let t = ((px + py) / 128.0).clamp(0.0, 1.0);
            let mut color = [
                top[0] as f32 * (1.0 - t) + bottom[0] as f32 * t,
                top[1] as f32 * (1.0 - t) + bottom[1] as f32 * t,
                top[2] as f32 * (1.0 - t) + bottom[2] as f32 * t,
            ];
            let in_range = |value: f32, low: f32, high: f32| (low..=high).contains(&value);
            let in_f = (in_range(px, 21.0, 29.0) && in_range(py, 15.0, 49.0))
                || (in_range(px, 21.0, 45.0) && in_range(py, 15.0, 23.0))
                || (in_range(px, 21.0, 39.0) && in_range(py, 30.0, 37.0));
            if in_f {
                color = [255.0, 255.0, 255.0];
            }
            let index = ((y * size + x) * 4) as usize;
            rgba[index] = color[0] as u8;
            rgba[index + 1] = color[1] as u8;
            rgba[index + 2] = color[2] as u8;
            rgba[index + 3] = 255;
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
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
    let (fill, hover, fg, stroke, hover_stroke) = match kind {
        ButtonKind::Primary => (
            p.accent,
            p.accent_hover,
            p.on_accent,
            p.accent,
            p.accent_hover,
        ),
        ButtonKind::Secondary => (p.card, p.card_hover, p.text, p.border, p.border_strong),
        ButtonKind::Tonal => (
            p.accent_soft,
            p.accent,
            p.accent,
            p.accent_soft,
            p.accent_hover,
        ),
        ButtonKind::Danger => (
            p.danger_solid,
            p.danger_solid_hover,
            Color32::WHITE,
            p.danger_solid,
            p.danger_solid_hover,
        ),
        ButtonKind::Ghost => (
            Color32::TRANSPARENT,
            p.card_hover,
            p.text,
            Color32::TRANSPARENT,
            p.border,
        ),
    };
    let hover_fg = match kind {
        ButtonKind::Tonal => p.on_accent,
        _ => fg,
    };

    ui.scope(|ui| {
        let widgets = &mut ui.style_mut().visuals.widgets;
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
                .rounding(Rounding::same(6.0))
                .min_size(egui::vec2(0.0, 32.0)),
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
        .rounding(Rounding::same(11.0))
        .inner_margin(Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.horizontal(|ui| {
                if let Some(icon) = icon {
                    ui.add(Label::new(RichText::new(icon).font(icon_font(11.0)).color(fg)));
                }
                ui.add(Label::new(RichText::new(text).font(semibold(11.0)).color(fg)));
            });
        });
}

fn banner(ui: &mut Ui, p: &Palette, tone: Tone, text: &str) {
    let (fg, bg, icon) = tone.colors(p);
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add(Label::new(RichText::new(icon).font(icon_font(14.0)).color(fg)));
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
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(16.0))
        .show(ui, add_contents)
}

fn inset_frame<R>(
    ui: &mut Ui,
    p: &Palette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let _ = p;
    egui::Frame::none()
        .fill(p.inset)
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(10.0, 7.0))
        .show(ui, add_contents)
}

fn icon_tile(ui: &mut Ui, p: &Palette, icon: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(size * 0.26), p.accent_soft);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        icon_font(size * 0.46),
        p.accent,
    );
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

// ---------------------------------------------------------------------------
// Application state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Overview,
    Diagnostics,
    Cleaner,
    Processes,
    Uninstaller,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Overview,
        Section::Diagnostics,
        Section::Cleaner,
        Section::Processes,
        Section::Uninstaller,
    ];

    fn title(self) -> &'static str {
        match self {
            Section::Overview => "System overview",
            Section::Diagnostics => "Repair & diagnostics",
            Section::Cleaner => "Cleanup",
            Section::Processes => "Processes & VirusTotal",
            Section::Uninstaller => "Installed applications",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::Overview => "A lightweight Windows 11 toolkit that runs only while this window is open.",
            Section::Diagnostics => "Run DISM, SFC, dxdiag, and Windows Memory Diagnostic with live output.",
            Section::Cleaner => "Measure temporary files and caches first, then remove only what you select.",
            Section::Processes => "Inspect running programs and check executable hashes with VirusTotal.",
            Section::Uninstaller => "Review installed apps and start their official uninstallers.",
        }
    }

    fn nav_label(self) -> &'static str {
        match self {
            Section::Overview => "Overview",
            Section::Diagnostics => "Diagnostics",
            Section::Cleaner => "Cleaner",
            Section::Processes => "Processes",
            Section::Uninstaller => "Uninstaller",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Overview => IC_HOME,
            Section::Diagnostics => IC_DIAGNOSTICS,
            Section::Cleaner => IC_CLEANER,
            Section::Processes => IC_PROCESSES,
            Section::Uninstaller => IC_APPS,
        }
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
                    CleanCategory::ShaderCache => true,
                    CleanCategory::WindowsUpdateCache | CleanCategory::Prefetch => false,
                },
                scan: None,
                scanning: false,
                cleaning: false,
                clean_result: None,
            })
            .collect();
        Self {
            rows,
            scanning: false,
            cleaning: false,
            rx: None,
            confirm_open: false,
            notice: None,
        }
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
    Loaded(Vec<ProcessInfo>),
    Hash(HashEvent),
    Failed(String),
    Done,
}

struct ProcessState {
    processes: Vec<ProcessInfo>,
    rx: Option<Receiver<ProcessEvent>>,
    loading: bool,
    hashing: bool,
    search: String,
    selected_pid: Option<u32>,
    key: Option<String>,
    key_error: Option<String>,
    key_input: String,
    key_notice: Option<Notice>,
    show_key_settings: bool,
    checking_hash: Option<String>,
    vt_rx: Option<Receiver<(String, VirusTotalReport)>>,
    vt_results: HashMap<String, VirusTotalReport>,
    notice: Option<Notice>,
}

impl ProcessState {
    fn selected(&self) -> Option<&ProcessInfo> {
        let pid = self.selected_pid?;
        self.processes.iter().find(|process| process.pid == pid)
    }
}

// --- Uninstaller state ---

struct UninstallerState {
    apps: Vec<InstalledApp>,
    rx: Option<Receiver<Result<Vec<InstalledApp>, String>>>,
    loading: bool,
    search: String,
    show_hidden: bool,
    selected_key: Option<String>,
    confirm_key: Option<String>,
    notice: Option<Notice>,
}

struct FerriteApp {
    section: Section,
    is_admin: bool,
    system: winutil::SystemSummary,
    applied_dark: Option<bool>,
    pending_startup_task: Option<DiagnosticKind>,
    global_notice: Option<(Notice, Instant)>,
    active_diag: Option<ActiveDiag>,
    cleaner: CleanerState,
    processes: ProcessState,
    apps: UninstallerState,
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Run the native Ferrite window.
pub fn run() -> eframe::Result<()> {
    let startup_task = diagnostics::parse_cli_task(std::env::args_os().skip(1));
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ferrite")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_icon(Arc::new(build_icon())),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Ferrite",
        native_options,
        Box::new(move |cc| Ok(Box::new(FerriteApp::new(cc, startup_task)))),
    )
}

impl FerriteApp {
    fn new(cc: &eframe::CreationContext<'_>, startup_task: Option<DiagnosticKind>) -> Self {
        configure_fonts(&cc.egui_ctx);
        let is_admin = winutil::is_elevated();
        let system = winutil::system_summary();

        let (key, key_error) = match secrets::load_vt_api_key() {
            Ok(key) => (key, None),
            Err(error) => (None, Some(error)),
        };
        let show_key_settings = key_error.is_some();

        let mut app = Self {
            section: if startup_task.is_some() {
                Section::Diagnostics
            } else {
                Section::Overview
            },
            is_admin,
            system,
            applied_dark: None,
            pending_startup_task: startup_task,
            global_notice: None,
            active_diag: None,
            cleaner: CleanerState::new(is_admin),
            processes: ProcessState {
                processes: Vec::new(),
                rx: None,
                loading: false,
                hashing: false,
                search: String::new(),
                selected_pid: None,
                key,
                key_error,
                key_input: String::new(),
                key_notice: None,
                show_key_settings,
                checking_hash: None,
                vt_rx: None,
                vt_results: HashMap::new(),
                notice: None,
            },
            apps: UninstallerState {
                apps: Vec::new(),
                rx: None,
                loading: false,
                search: String::new(),
                show_hidden: false,
                selected_key: None,
                confirm_key: None,
                notice: None,
            },
        };

        // Both lists load in the background so the first frame is immediate.
        app.refresh_processes();
        app.refresh_apps();
        app
    }

    fn set_global_notice(&mut self, notice: Notice) {
        self.global_notice = Some((notice, Instant::now()));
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
            || self.processes.checking_hash.is_some()
            || self.apps.loading
    }

    // --- Worker starts ---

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

    fn refresh_processes(&mut self) {
        self.processes.rx = None;
        self.processes.loading = true;
        self.processes.hashing = false;
        self.processes.notice = None;

        let (tx, rx) = mpsc::channel();
        self.processes.rx = Some(rx);
        thread::spawn(move || match processes::enumerate_processes() {
            Ok(list) => {
                if tx.send(ProcessEvent::Loaded(list.clone())).is_err() {
                    return;
                }
                processes::hash_processes(&list, |event| {
                    tx.send(ProcessEvent::Hash(event)).is_ok()
                });
                let _ = tx.send(ProcessEvent::Done);
            }
            Err(message) => {
                let _ = tx.send(ProcessEvent::Failed(message));
            }
        });
    }

    fn check_vt(&mut self, sha256: &str) {
        if self.processes.checking_hash.is_some() {
            return;
        }
        let Some(key) = self.processes.key.clone() else {
            self.processes.show_key_settings = true;
            self.processes.key_error =
                Some("Enter a VirusTotal API key before checking a hash.".to_string());
            return;
        };
        let hash = sha256.to_ascii_lowercase();
        let (tx, rx) = mpsc::channel();
        self.processes.vt_rx = Some(rx);
        self.processes.checking_hash = Some(hash.clone());
        self.processes.notice = None;
        thread::spawn(move || {
            let report = virustotal::lookup_hash(&key, &hash);
            let _ = tx.send((hash, report));
        });
    }

    fn refresh_apps(&mut self) {
        self.apps.rx = None;
        self.apps.loading = true;
        self.apps.notice = None;

        let (tx, rx) = mpsc::channel();
        self.apps.rx = Some(rx);
        thread::spawn(move || {
            let result = uninstaller::enumerate_installed_apps();
            let _ = tx.send(result);
        });
    }

    // --- Polling ---

    fn poll_diag(&mut self) {
        let Some(active) = self.active_diag.as_mut() else {
            return;
        };
        if active.outcome.is_some() {
            return;
        }
        loop {
            match active.rx.try_recv() {
                Ok(DiagEvent::Status(status)) => active.status = status,
                Ok(DiagEvent::Output(line)) => {
                    if active.log.len() >= 6000 {
                        active.log.remove(0);
                    }
                    active.log.push(line);
                }
                Ok(DiagEvent::Finished(outcome)) => {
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
                    break;
                }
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
                    self.cleaner.notice = Some(if skipped > 0 {
                        Notice::warning(format!(
                            "Freed {} ({} files). {} items were skipped because they are locked or inaccessible.",
                            format_bytes(freed),
                            files,
                            skipped
                        ))
                    } else {
                        Notice::success(format!(
                            "Freed {} ({} files deleted). Scan again to see the remaining size.",
                            format_bytes(freed),
                            files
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
        let mut terminal = false;
        let mut disconnected = false;
        if let Some(rx) = &self.processes.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        let is_terminal = matches!(
                            event,
                            ProcessEvent::Done | ProcessEvent::Failed(_)
                        );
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
                ProcessEvent::Loaded(list) => {
                    self.processes.loading = false;
                    self.processes.hashing = true;
                    if let Some(pid) = self.processes.selected_pid {
                        if !list.iter().any(|process| process.pid == pid) {
                            self.processes.selected_pid = None;
                        }
                    }
                    self.processes.processes = list;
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
                    self.processes.loading = false;
                    self.processes.hashing = false;
                    self.processes.notice =
                        Some(Notice::error(format!("Could not list processes: {message}")));
                }
                ProcessEvent::Done => {}
            }
        }

        if terminal {
            self.processes.rx = None;
            self.processes.loading = false;
            self.processes.hashing = false;
        }
        if disconnected {
            self.processes.notice = Some(Notice::error(
                "The process worker stopped unexpectedly. Press Refresh to try again.",
            ));
        }
    }

    fn poll_vt(&mut self) {
        let result = match &self.processes.vt_rx {
            Some(rx) => match rx.try_recv() {
                Ok(value) => Some(value),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.processes.vt_rx = None;
                    self.processes.checking_hash = None;
                    self.processes.notice = Some(Notice::error(
                        "The VirusTotal lookup stopped unexpectedly. Try again.",
                    ));
                    return;
                }
            },
            None => return,
        };

        if let Some((hash, report)) = result {
            self.processes.vt_rx = None;
            self.processes.checking_hash = None;
            if matches!(
                report.status,
                VirusTotalStatus::InvalidApiKey | VirusTotalStatus::MissingApiKey
            ) {
                self.processes.key_error = Some(report.message.clone());
                self.processes.show_key_settings = true;
            }
            self.processes.vt_results.insert(hash, report);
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
                self.apps.apps = apps;
            }
            Err(message) => {
                self.apps.notice = Some(Notice::error(format!(
                    "Could not read installed applications: {message}"
                )));
            }
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut select: Option<Section> = None;
        let mut elevate = false;

        egui::SidePanel::left("ferrite_sidebar")
            .resizable(false)
            .exact_width(220.0)
            .frame(
                egui::Frame::none()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(12.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, Rounding::same(9.0), p.accent);
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "F",
                        semibold(21.0),
                        p.on_accent,
                    );
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.add(Label::new(
                            RichText::new("Ferrite")
                                .font(semibold(20.0))
                                .color(p.text),
                        ));
                        ui.add(Label::new(
                            RichText::new("Windows Toolkit").size(11.0).color(p.faint),
                        ));
                    });
                });

                ui.add_space(22.0);
                ui.add(Label::new(
                    RichText::new("TOOLS")
                        .font(semibold(10.5))
                        .color(p.faint),
                ));
                ui.add_space(4.0);

                for section in Section::ALL {
                    if nav_item(
                        ui,
                        p,
                        self.section == section,
                        section.icon(),
                        section.nav_label(),
                    )
                    .clicked()
                    {
                        select = Some(section);
                    }
                    ui.add_space(2.0);
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add(Label::new(
                        RichText::new(format!("Ferrite {APP_VERSION} · GPL-3.0"))
                            .size(10.5)
                            .color(p.faint),
                    ));
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                icon_tile(ui, p, IC_SHIELD, 28.0);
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

        if let Some(section) = select {
            if self.section != section {
                self.section = section;
                self.global_notice = None;
            }
        }
        if elevate {
            self.request_elevation_ui(None, ctx);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &Palette) {
        let section = self.section;
        let mut elevate = false;

        ui.horizontal(|ui| {
            let left_width = (ui.available_width() - 330.0).max(240.0);
            ui.vertical(|ui| {
                ui.set_max_width(left_width);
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
                    if self.is_admin { p.success } else { p.muted },
                    if self.is_admin {
                        p.success_bg
                    } else {
                        p.inset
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
            });
        });

        if let Some((notice, _)) = &self.global_notice {
            ui.add_space(8.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(12.0);

        if elevate {
            self.request_elevation_ui(None, ctx);
        }
    }

    fn central(&mut self, ctx: &egui::Context, p: &Palette) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(24.0, 16.0)),
            )
            .show(ctx, |ui| {
                self.top_bar(ui, ctx, p);
                match self.section {
                    Section::Overview => self.page_overview(ui, p),
                    Section::Diagnostics => self.page_diagnostics(ui, ctx, p),
                    Section::Cleaner => self.page_cleaner(ui, ctx, p),
                    Section::Processes => self.page_processes(ui, ctx, p),
                    Section::Uninstaller => self.page_uninstaller(ui, ctx, p),
                }
            });
    }

    fn page_overview(&mut self, ui: &mut Ui, p: &Palette) {
        let mut go: Option<Section> = None;
        let system = self.system.clone();

        ScrollArea::vertical()
            .id_salt("overview_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::none()
                    .fill(p.hero_bg)
                    .stroke(Stroke::new(1.0_f32, p.hero_border))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::same(22.0))
                    .show(ui, |ui| {
                        ui.add(Label::new(
                            RichText::new("Your Windows 11 toolkit")
                                .font(semibold(23.0))
                                .color(p.text),
                        ));
                        ui.add_space(4.0);
                        ui.add(
                            Label::new(
                                RichText::new("Repair Windows, reclaim disk space, audit running processes with VirusTotal, and launch the official uninstaller for installed apps from one lightweight window.")
                                    .size(13.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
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
                            let edition = format!(
                                "{} {}",
                                system.product_name, system.display_version
                            );
                            pill(ui, p, None, edition.trim(), p.text, p.card);
                            pill(
                                ui,
                                p,
                                None,
                                &format!(
                                    "Uptime {}",
                                    format_duration_short(system.uptime_secs)
                                ),
                                p.text,
                                p.card,
                            );
                        });
                    });

                ui.add_space(16.0);
                let tools = [
                    (
                        Section::Diagnostics,
                        IC_DIAGNOSTICS,
                        "Repair & diagnostics",
                        "Run DISM, SFC, dxdiag, and Windows Memory Diagnostic with live output and clean UAC handling.",
                        "Open diagnostics",
                    ),
                    (
                        Section::Cleaner,
                        IC_CLEANER,
                        "Smart cleanup",
                        "Measure temp files and optional caches first. Remove only what you select; locked files are skipped.",
                        "Open cleaner",
                    ),
                    (
                        Section::Processes,
                        IC_PROCESSES,
                        "Processes & VirusTotal",
                        "See every running process with its executable path and SHA-256 hash, then check hashes with VirusTotal.",
                        "Open processes",
                    ),
                    (
                        Section::Uninstaller,
                        IC_APPS,
                        "Application uninstaller",
                        "List installed apps from all registry views and launch each app's official uninstaller cleanly.",
                        "Open uninstaller",
                    ),
                ];

                for pair in tools.chunks(2) {
                    ui.columns(2, |cols| {
                        for (index, tool) in pair.iter().enumerate() {
                            if overview_tool_card(
                                &mut cols[index],
                                p,
                                tool.1,
                                tool.2,
                                tool.3,
                                tool.4,
                            ) {
                                go = Some(tool.0);
                            }
                        }
                    });
                    ui.add_space(14.0);
                }

                ui.columns(2, |cols| {
                    card(&mut cols[0], p, |ui| {
                        ui.set_min_height(178.0);
                        ui.horizontal(|ui| {
                            icon_tile(ui, p, IC_HOME, 30.0);
                            ui.add(Label::new(
                                RichText::new("This PC")
                                    .font(semibold(15.0))
                                    .color(p.text),
                            ));
                        });
                        ui.add_space(8.0);
                        info_row(ui, p, "Device", &system.computer_name);
                        info_row(ui, p, "User", &system.user_name);
                        let edition = format!("{} {}", system.product_name, system.display_version);
                        info_row(ui, p, "Edition", edition.trim());
                        info_row(ui, p, "Build", &system.build);
                        info_row(
                            ui,
                            p,
                            "Uptime",
                            &format_duration_short(system.uptime_secs),
                        );
                    });

                    card(&mut cols[1], p, |ui| {
                        ui.set_min_height(178.0);
                        ui.horizontal(|ui| {
                            icon_tile(ui, p, IC_SHIELD, 30.0);
                            ui.add(Label::new(
                                RichText::new("Private and lightweight")
                                    .font(semibold(15.0))
                                    .color(p.text),
                            ));
                        });
                        ui.add_space(8.0);
                        for text in [
                            "No telemetry, ads, or background service.",
                            "VirusTotal lookups send only a SHA-256 hash, and only when you ask.",
                            "Cleanup measures first and skips files that are locked or in use.",
                            "Your VirusTotal API key is kept in Windows Credential Manager.",
                        ] {
                            ui.horizontal(|ui| {
                                ui.add(Label::new(
                                    RichText::new(IC_CHECK)
                                        .font(icon_font(12.0))
                                        .color(p.success),
                                ));
                                ui.add(
                                    Label::new(RichText::new(text).size(12.5).color(p.muted))
                                        .wrap(),
                                );
                            });
                            ui.add_space(2.0);
                        }
                    });
                });
                ui.add_space(8.0);
            });

        if let Some(section) = go {
            self.section = section;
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
                                RichText::new("Safe, measured cleanup")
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
                            RichText::new("Scanning only measures the selected folders. Cleaning asks for confirmation and permanently deletes only their contents. Files in use are skipped.")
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
                    cleaner_card(ui, p, row, is_admin, !busy);
                    ui.add_space(10.0);
                }
                ui.add_space(4.0);
            });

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

    fn page_processes(&mut self, ui: &mut Ui, _ctx: &egui::Context, p: &Palette) {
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
        let status_text = if self.processes.loading {
            if self.processes.processes.is_empty() {
                "Listing processes…".to_string()
            } else {
                "Refreshing…".to_string()
            }
        } else if self.processes.hashing {
            format!("Hashing executables {ready_count}/{path_count}…")
        } else {
            format!("{} processes", self.processes.processes.len())
        };

        let mut refresh_clicked = false;
        let mut toggle_key = false;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.processes.search)
                    .hint_text("Search name, PID, path, or hash")
                    .desired_width(280.0),
            );
            if action_button(ui, p, "Refresh", ButtonKind::Secondary, true).clicked() {
                refresh_clicked = true;
            }
            let key_label = if self.processes.key.is_some() {
                "VirusTotal key: saved"
            } else {
                "Set VirusTotal key"
            };
            if action_button(ui, p, key_label, ButtonKind::Secondary, true).clicked() {
                toggle_key = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.processes.loading || self.processes.hashing {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                }
                ui.add(Label::new(
                    RichText::new(&status_text).size(12.0).color(p.muted),
                ));
            });
        });

        if refresh_clicked {
            self.refresh_processes();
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

        let query = self.processes.search.trim().to_lowercase();
        let indices: Vec<usize> = self
            .processes
            .processes
            .iter()
            .enumerate()
            .filter(|(_, process)| process_matches(process, &query))
            .map(|(index, _)| index)
            .collect();

        let mut detail_actions = ProcessDetailActions::default();
        let mut clicked_pid: Option<u32> = None;

        egui::SidePanel::right("process_detail_panel")
            .resizable(false)
            .exact_width(336.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(14.0)),
            )
            .show_inside(ui, |ui| {
                self.process_detail_panel(ui, p, &mut detail_actions);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(12.0)),
            )
            .show_inside(ui, |ui| {
                clicked_pid = self.process_table_ui(ui, p, &indices);
            });

        if let Some(pid) = clicked_pid {
            self.processes.selected_pid = Some(pid);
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
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(14.0))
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

    fn process_table_ui(&self, ui: &mut Ui, p: &Palette, indices: &[usize]) -> Option<u32> {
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
            return None;
        }
        if indices.is_empty() {
            centered_message(
                ui,
                p,
                IC_PROCESSES,
                "No matching processes",
                "Try a different name, PID, path, or hash.",
            );
            return None;
        }

        let body_height = (ui.available_height() - 30.0).max(100.0);
        let mut clicked = None;
        let table = TableBuilder::new(ui)
            .striped(false)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(132.0).at_least(82.0).clip(true))
            .column(Column::initial(44.0).at_least(40.0).clip(true))
            .column(Column::initial(120.0).at_least(82.0).clip(true))
            .column(Column::remainder().at_least(104.0).clip(true))
            .auto_shrink([false, false])
            .max_scroll_height(body_height)
            .header(28.0, |mut header| {
                header.col(|ui| table_header(ui, p, "Name"));
                header.col(|ui| table_header(ui, p, "PID"));
                header.col(|ui| table_header(ui, p, "Path"));
                header.col(|ui| table_header(ui, p, "SHA-256"));
            });

        table.body(|body| {
            body.rows(31.0, indices.len(), |mut row| {
                let process = &self.processes.processes[indices[row.index()]];
                let selected = self.processes.selected_pid == Some(process.pid);
                row.set_selected(selected);
                row.col(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new(&process.name)
                                .size(12.5)
                                .color(p.text),
                        )
                        .truncate()
                        .selectable(false),
                    )
                    .on_hover_text(process.name.as_str());
                });
                row.col(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new(process.pid.to_string())
                                .monospace()
                                .size(11.5)
                                .color(p.muted),
                        )
                        .selectable(false),
                    );
                });
                row.col(|ui| match &process.path {
                    Some(path) => {
                        let text = path.to_string_lossy();
                        ui.add(
                            Label::new(RichText::new(text.as_ref()).size(12.0).color(p.muted))
                                .truncate()
                                .selectable(false),
                        )
                        .on_hover_text(text.as_ref());
                    }
                    None => {
                        ui.add(
                            Label::new(RichText::new("Unavailable").size(12.0).color(p.faint))
                                .truncate()
                                .selectable(false),
                        )
                        .on_hover_text("Protected process or access denied");
                    }
                });
                row.col(|ui| match &process.hash {
                    HashState::Ready(hash) => {
                        ui.add(
                            Label::new(
                                RichText::new(processes::hash_display(&process.hash))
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
                if row.response().clicked() {
                    clicked = Some(process.pid);
                }
            });
        });
        clicked
    }

    fn process_detail_panel(
        &self,
        ui: &mut Ui,
        p: &Palette,
        actions: &mut ProcessDetailActions,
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

                let Some(process) = self.processes.selected() else {
                    ui.add_space(22.0);
                    ui.vertical_centered(|ui| {
                        icon_tile(ui, p, IC_PROCESSES, 42.0);
                        ui.add_space(8.0);
                        ui.add(Label::new(
                            RichText::new("Select a process")
                                .font(semibold(15.0))
                                .color(p.text),
                        ));
                        ui.add(
                            Label::new(
                                RichText::new("Choose a row in the table to inspect its path, SHA-256 hash, and VirusTotal status.")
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
                        RichText::new(&process.name)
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
                        &format!("PID {}", process.pid),
                        p.info,
                        p.info_bg,
                    );
                    pill(
                        ui,
                        p,
                        None,
                        &format!("Parent PID {}", process.parent_pid),
                        p.muted,
                        p.inset,
                    );
                });
                ui.add_space(12.0);

                detail_caption(ui, p, "EXECUTABLE PATH");
                match &process.path {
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
                detail_caption(ui, p, "SHA-256");
                match &process.hash {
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
            });
    }

    fn page_uninstaller(&mut self, ui: &mut Ui, _ctx: &egui::Context, p: &Palette) {
        let total = self.apps.apps.len();
        let mut refresh_clicked = false;

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.apps.search)
                    .hint_text("Search name, publisher, version, or location")
                    .desired_width(310.0),
            );
            ui.checkbox(
                &mut self.apps.show_hidden,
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

        if refresh_clicked {
            self.refresh_apps();
        }
        if let Some(notice) = self.apps.notice.clone() {
            ui.add_space(10.0);
            banner(ui, p, notice.tone, &notice.text);
        }
        ui.add_space(10.0);

        let indices = filtered_app_indices(
            &self.apps.apps,
            &self.apps.search,
            self.apps.show_hidden,
        );
        let selected_app = self
            .apps
            .selected_key
            .as_ref()
            .and_then(|key| self.apps.apps.iter().find(|app| &app.identity() == key))
            .cloned();

        let mut uninstall_clicked: Option<String> = None;
        let mut clicked_identity: Option<String> = None;

        egui::SidePanel::right("app_detail_panel")
            .resizable(false)
            .exact_width(316.0)
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(14.0)),
            )
            .show_inside(ui, |ui| {
                app_detail_panel(ui, p, selected_app.as_ref(), &mut uninstall_clicked);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(12.0)),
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
                    clicked_identity = app_table_ui(
                        ui,
                        p,
                        &self.apps.apps,
                        &indices,
                        self.apps.selected_key.as_deref(),
                    );
                }
            });

        if let Some(identity) = clicked_identity {
            self.apps.selected_key = Some(identity);
        }
        if let Some(identity) = uninstall_clicked {
            self.apps.confirm_key = Some(identity);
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

        let mut open = true;
        let mut cancel = false;
        let mut launch = false;
        egui::Window::new("Confirm uninstall")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .default_width(490.0)
            .show(ctx, |ui| {
                ui.set_max_width(490.0);
                ui.add(
                    Label::new(
                        RichText::new(format!("Uninstall {}?", app.name))
                            .font(semibold(18.0))
                            .color(p.text),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new(format!(
                            "Ferrite will launch the official uninstaller for {} ({}).",
                            app.name,
                            app.publisher_display()
                        ))
                        .size(13.0)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                inset_frame(ui, p, |ui| {
                    ui.set_min_width(ui.available_width());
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
                });
                ui.add_space(8.0);
                ui.add(
                    Label::new(
                        RichText::new("Ferrite does not remove files itself. Follow the uninstaller's prompts; Windows may ask for administrator permission. Press Refresh when it finishes.")
                            .size(12.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(ui, p, "Launch uninstaller", ButtonKind::Danger, true).clicked() {
                        launch = true;
                    }
                    if action_button(ui, p, "Cancel", ButtonKind::Secondary, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if launch {
            self.apps.confirm_key = None;
            self.apps.notice = Some(match uninstaller::launch_uninstaller(&app) {
                Ok(()) => Notice::info(format!(
                    "The uninstaller for {} was launched. Follow its prompts, then press Refresh.",
                    app.name
                )),
                Err(message) => Notice::error(message),
            });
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

fn nav_item(ui: &mut Ui, p: &Palette, selected: bool, icon: &str, label: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            p.selection
        } else if response.hovered() {
            p.card_hover
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, Rounding::same(7.0), bg);
        }
        if selected {
            let bar = Rect::from_min_size(
                rect.min + egui::vec2(0.0, 9.0),
                egui::vec2(3.0, rect.height() - 18.0),
            );
            ui.painter()
                .rect_filled(bar, Rounding::same(2.0), p.accent);
        }
        let icon_color = if selected { p.accent } else { p.muted };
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
                semibold(14.0)
            } else {
                FontId::proportional(14.0)
            },
            if selected { p.text } else { p.muted },
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn overview_tool_card(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    title: &str,
    description: &str,
    cta: &str,
) -> bool {
    let mut clicked = false;
    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(18.0))
        .show(ui, |ui| {
            ui.set_min_height(158.0);
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                icon_tile(ui, p, icon, 36.0);
                ui.add_space(2.0);
                ui.add(Label::new(
                    RichText::new(title)
                        .font(semibold(16.0))
                        .color(p.text),
                ));
            });
            ui.add_space(8.0);
            ui.add(Label::new(RichText::new(description).size(12.5).color(p.muted)).wrap());
            ui.add_space(10.0);
            if action_button(ui, p, cta, ButtonKind::Tonal, true).clicked() {
                clicked = true;
            }
        });
    clicked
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
        let dark = ctx.style().visuals.dark_mode;
        if self.applied_dark != Some(dark) {
            apply_theme(ctx, dark);
            self.applied_dark = Some(dark);
        }

        self.poll_diag();
        self.poll_cleaner();
        self.poll_processes();
        self.poll_vt();
        self.poll_apps();

        if let Some((_, at)) = &self.global_notice {
            if at.elapsed() > Duration::from_secs(14) {
                self.global_notice = None;
            }
        }

        if let Some(kind) = self.pending_startup_task.take() {
            self.section = Section::Diagnostics;
            self.start_diag(kind, ctx);
        }

        let p = Palette::for_dark(dark);
        self.sidebar(ctx, &p);
        self.central(ctx, &p);
        self.cleaner_confirm_window(ctx, &p);
        self.uninstall_confirm_window(ctx, &p);

        if self.needs_repaint() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

#[derive(Default)]
struct ProcessDetailActions {
    toggle_key_settings: bool,
    check_hash: Option<String>,
    open_url: Option<String>,
}

fn cleaner_card(ui: &mut Ui, p: &Palette, row: &mut CleanerRow, is_admin: bool, can_edit: bool) {
    let locked_admin = row.category.requires_admin() && !is_admin;
    let can_toggle = can_edit && !locked_admin;

    card(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let before = row.selected;
            let response = ui.add_enabled(
                can_toggle,
                egui::Checkbox::without_text(&mut row.selected),
            );
            if locked_admin {
                row.selected = false;
            }
            if response.changed() && before != row.selected && row.selected {
                row.scan = None;
                row.clean_result = None;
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

fn table_header(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        Label::new(RichText::new(text).font(semibold(11.0)).color(p.muted))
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

fn vt_stat(ui: &mut Ui, p: &Palette, label: &str, count: u32, value_color: Color32) {
    ui.horizontal(|ui| {
        ui.add(Label::new(RichText::new(label).size(11.5).color(p.muted)));
        ui.add(Label::new(
            RichText::new(count.to_string())
                .font(semibold(12.0))
                .color(value_color),
        ));
    });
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
        .rounding(Rounding::same(8.0))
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
                egui::Grid::new("vt_stats_grid")
                    .num_columns(2)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        vt_stat(
                            ui,
                            p,
                            "Malicious",
                            report.malicious,
                            if report.malicious > 0 { p.danger } else { p.text },
                        );
                        vt_stat(
                            ui,
                            p,
                            "Suspicious",
                            report.suspicious,
                            if report.suspicious > 0 { p.warning } else { p.text },
                        );
                        ui.end_row();
                        vt_stat(ui, p, "Undetected", report.undetected, p.text);
                        vt_stat(ui, p, "Harmless", report.harmless, p.text);
                        ui.end_row();
                    });
                if report.timeout > 0 {
                    ui.add(Label::new(
                        RichText::new(format!("{} engine(s) timed out", report.timeout))
                            .size(11.0)
                            .color(p.muted),
                    ));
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

fn app_table_ui(
    ui: &mut Ui,
    p: &Palette,
    apps: &[InstalledApp],
    indices: &[usize],
    selected_key: Option<&str>,
) -> Option<String> {
    let body_height = (ui.available_height() - 30.0).max(100.0);
    let mut clicked = None;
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
            header.col(|ui| table_header(ui, p, "Name"));
            header.col(|ui| table_header(ui, p, "Publisher"));
            header.col(|ui| table_header(ui, p, "Version"));
            header.col(|ui| table_header(ui, p, "Installed"));
            header.col(|ui| table_header(ui, p, "Size"));
        });

    table.body(|body| {
        body.rows(31.0, indices.len(), |mut row| {
            let app = &apps[indices[row.index()]];
            let identity = app.identity();
            row.set_selected(selected_key == Some(identity.as_str()));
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
            if row.response().clicked() {
                clicked = Some(identity);
            }
        });
    });
    clicked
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
