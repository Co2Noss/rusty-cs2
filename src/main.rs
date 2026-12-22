//! RustRPC - Counter-Strike 2 Rich Presence Controller.
//!
//! A dark control panel for the CS2 -> Discord Rich Presence engine. The game
//! mode, map, score and stats are detected from CS2 GSI automatically. The
//! display options change the timer, images, tooltips and buttons. The Route
//! Options page blocks far Valve relay regions with Windows Firewall rules so
//! CS2 matchmaking uses closer servers, and compares ping with and without
//! NordVPN.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod route;
mod tray;

use eframe::egui;
use egui::Color32;
use engine::{
    apply_live_options, ButtonInfo, Config, Engine, ImageOverride, LiveOptions, Presence,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const APP_TITLE: &str = tray::MAIN_TITLE;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TOP_BAR_H: f32 = 64.0;
const WIN_BUTTON_W: f32 = 46.0;
const WIN_BUTTONS_W: f32 = WIN_BUTTON_W * 3.0;

const BG: Color32 = Color32::from_rgb(13, 15, 19);
const PANEL: Color32 = Color32::from_rgb(17, 19, 24);
const CARD: Color32 = Color32::from_rgb(22, 25, 31);
const FIELD: Color32 = Color32::from_rgb(20, 23, 29);
const BORDER: Color32 = Color32::from_rgb(42, 47, 57);
const TEXT: Color32 = Color32::from_rgb(232, 235, 240);
const MUTED: Color32 = Color32::from_rgb(138, 146, 160);
const FAINT: Color32 = Color32::from_rgb(94, 102, 116);
const ACCENT: Color32 = Color32::from_rgb(240, 166, 62);
const ACCENT_DARK: Color32 = Color32::from_rgb(28, 20, 8);
const GREEN: Color32 = Color32::from_rgb(62, 207, 142);
const AMBER: Color32 = Color32::from_rgb(240, 184, 76);
const RED: Color32 = Color32::from_rgb(235, 105, 105);
const DISCORD_CARD: Color32 = Color32::from_rgb(35, 39, 47);

// ---------------------------------------------------------------------------
// Display options
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
struct ButtonForm {
    #[serde(default)]
    label: String,
    #[serde(default)]
    url: String,
}

fn default_true() -> bool {
    true
}

/// Display options applied on top of the detected game state. They are saved
/// to options.json. They never change the detected mode, map, score or stats.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Options {
    #[serde(default = "default_true")]
    show_timer: bool,
    /// "" = auto (use the detected image), "none" = no image, else an asset key.
    #[serde(default)]
    large_image: String,
    /// Empty = auto (keep the detected tooltip for auto images).
    #[serde(default)]
    large_text: String,
    #[serde(default)]
    small_image: String,
    #[serde(default)]
    small_text: String,
    #[serde(default)]
    buttons: [ButtonForm; 2],
    /// Checked parts for the Details line. None = default set from PART_SPECS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details_parts: Option<Vec<String>>,
    /// Checked parts for the State line. None = default set from PART_SPECS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state_parts: Option<Vec<String>>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            show_timer: true,
            large_image: String::new(),
            large_text: String::new(),
            small_image: String::new(),
            small_text: String::new(),
            buttons: [ButtonForm::default(), ButtonForm::default()],
            details_parts: None,
            state_parts: None,
        }
    }
}

fn option_image_choice(value: &str) -> ImageOverride {
    let v = value.trim().to_lowercase();
    if v.is_empty() {
        ImageOverride::Auto
    } else if v == "none" {
        ImageOverride::None
    } else {
        ImageOverride::Key(v)
    }
}

fn option_buttons(buttons: &[ButtonForm; 2]) -> Vec<ButtonInfo> {
    let mut out = Vec::new();
    for b in buttons {
        let label = b.label.trim();
        let url = b.url.trim();
        if label.is_empty() || url.is_empty() {
            continue;
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            continue;
        }
        out.push(ButtonInfo {
            label: engine::clip_chars(label, engine::MAX_BUTTON_LABEL),
            url: url.to_string(),
        });
    }
    out
}

/// Checked part ids for a line: the stored pick, or the default set.
fn selected_parts(selection: &Option<Vec<String>>, line: engine::CardLine) -> Vec<String> {
    match selection {
        Some(ids) => ids.clone(),
        None => engine::default_parts(line),
    }
}

/// Checks or unchecks one part. The first pick stores the full list.
fn set_part(selection: &mut Option<Vec<String>>, line: engine::CardLine, id: &str, on: bool) {
    let mut ids = selected_parts(selection, line);
    ids.retain(|existing| existing != id);
    if on {
        ids.push(id.to_string());
    }
    *selection = Some(ids);
}

/// Quick picks for a line: 0 = all parts, 1 = default set, 2 = no parts.
fn set_all_parts(selection: &mut Option<Vec<String>>, line: engine::CardLine, mode: u8) {
    *selection = match mode {
        0 => Some(
            engine::PART_SPECS
                .iter()
                .filter(|spec| spec.line == line)
                .map(|spec| spec.id.to_string())
                .collect(),
        ),
        2 => Some(Vec::new()),
        _ => None,
    };
}

/// Checkbox list for one card line. Shows the current value of each part from
/// the live (detected) presence, so a pick is easy to judge. Row label width
/// is fixed so values line up; long values are cut with the full text on
/// hover. Two columns keep the list short. Returns true when the selection
/// changed.
fn parts_picker(
    ui: &mut egui::Ui,
    line: engine::CardLine,
    selection: &mut Option<Vec<String>>,
    live: Option<&Presence>,
    show_stats: bool,
) -> bool {
    const LABEL_W: f32 = 130.0;
    let mut changed = false;
    let specs: Vec<&engine::PartSpec> = engine::PART_SPECS
        .iter()
        .filter(|spec| spec.line == line)
        .collect();
    let live_parts: &[engine::CardPart] = match (line, live) {
        (engine::CardLine::Details, Some(presence)) => &presence.details_parts,
        (engine::CardLine::State, Some(presence)) => &presence.state_parts,
        _ => &[],
    };
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(match line {
                engine::CardLine::Details => "Details line",
                engine::CardLine::State => "State line",
            })
            .size(12.0)
            .strong()
            .color(TEXT),
        );
        ui.add_space(4.0);
        for (text, mode, hint) in [
            ("All", 0u8, "Show every part that has data."),
            ("Default", 1, "Back to the standard set."),
            ("None", 2, "Show no parts from this line."),
        ] {
            if ui.small_button(text).on_hover_text(hint).clicked() {
                set_all_parts(selection, line, mode);
                changed = true;
            }
        }
    });
    // Read the picks after the quick picks so the boxes match them at once.
    let mut selected = selected_parts(selection, line);
    let mut row = |ui: &mut egui::Ui, spec: &engine::PartSpec| {
        let mut on = selected.iter().any(|id| id == spec.id);
        let mut label = spec.label.to_string();
        if spec.needs_spectator {
            label.push_str(" *");
        }
        let toggled = ui
            .allocate_ui_with_layout(
                egui::vec2(LABEL_W, 18.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add(egui::Checkbox::new(
                        &mut on,
                        egui::RichText::new(label).size(12.5).color(TEXT),
                    ))
                    .on_hover_text(spec.hint)
                    .changed()
                },
            )
            .inner;
        if toggled {
            set_part(selection, line, spec.id, on);
            selected = selected_parts(selection, line);
            changed = true;
        }
        let sample = if spec.id == "kda" && !show_stats {
            "Off: Show KDA stats is off in Settings".to_string()
        } else if let Some(part) = live_parts.iter().find(|part| part.id == spec.id) {
            part.text.clone()
        } else if live.is_some() {
            "no data now".to_string()
        } else {
            String::new()
        };
        if !sample.is_empty() {
            ui.add(
                egui::Label::new(egui::RichText::new(&sample).size(11.0).color(FAINT)).truncate(),
            )
            .on_hover_text(&sample);
        }
    };
    if ui.available_width() >= 420.0 {
        let half = specs.len().div_ceil(2);
        let (left, right) = specs.split_at(half);
        ui.columns(2, |cols| {
            for (col, group) in cols.iter_mut().zip([left, right]) {
                for spec in group {
                    row(col, spec);
                }
            }
        });
    } else {
        for spec in &specs {
            row(ui, spec);
        }
    }
    changed
}

fn load_options(path: &Path) -> Options {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Options>(&text).ok())
        .unwrap_or_default()
}

fn save_options(path: &Path, options: &Options) -> Result<(), String> {
    let text = serde_json::to_string_pretty(options).map_err(|e| e.to_string())? + "\n";
    fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct EngineSnap {
    connected: bool,
    last_error: Option<String>,
    live_active: bool,
    live_follow: bool,
    live_presence: Option<Presence>,
    last_gsi_age: Option<f64>,
}

enum Action {
    ToggleActive(bool),
    EditOptions,
    EditText,
    SyncLive,
    TestConnection,
    SaveClientId,
    ApplySettings,
    InstallCfg,
}

struct SettingsDraft {
    port: String,
    show_stats: bool,
    use_art_assets: bool,
    large_image: String,
    close_to_tray: bool,
    minimize_to_tray: bool,
    start_minimized: bool,
}

impl SettingsDraft {
    fn from_config(config: &Config) -> Self {
        SettingsDraft {
            port: config.port.to_string(),
            show_stats: config.show_stats,
            use_art_assets: config.use_art_assets,
            large_image: config.large_image.clone(),
            close_to_tray: config.close_to_tray,
            minimize_to_tray: config.minimize_to_tray,
            start_minimized: config.start_minimized,
        }
    }
}

fn format_elapsed(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m:02}:{sec:02}")
    }
}

fn find_first_dir(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_dir()).cloned()
}

fn find_first_file(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

/// Data blocks the shipped `gamestate_integration_rpc.cfg` asks CS2 for.
const REQUIRED_GSI_BLOCKS: [&str; 15] = [
    "provider",
    "map",
    "map_round_wins",
    "round",
    "player_id",
    "player_state",
    "player_weapons",
    "player_match_stats",
    "tournamentdraft",
    "bomb",
    "phase_countdowns",
    "allplayers_id",
    "allplayers_state",
    "allplayers_match_stats",
    "allplayers_weapons",
];

/// True when an installed GSI cfg uses this port and asks for every data
/// block the app reads. Older cfg files keep working, but without the new
/// fields, so the GUI asks the user to install the current cfg again.
fn cfg_is_current(text: &str, port: u16) -> bool {
    text.contains(&format!("127.0.0.1:{port}"))
        && REQUIRED_GSI_BLOCKS
            .iter()
            .all(|block| text.contains(&format!("\"{block}\"")))
}

/// Find the CS2 `csgo\cfg` folder by checking common Steam library folders.
fn find_cs2_cfg_dir() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86).join("Steam"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        roots.push(PathBuf::from(pf).join("Steam"));
    }
    for letter in ["C", "D", "E", "F", "G"] {
        roots.push(PathBuf::from(format!("{letter}:\\Steam")));
        roots.push(PathBuf::from(format!("{letter}:\\SteamLibrary")));
        roots.push(PathBuf::from(format!(
            "{letter}:\\Program Files (x86)\\Steam"
        )));
    }

    let mut libs: Vec<PathBuf> = Vec::new();
    for root in &roots {
        libs.push(root.clone());
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = fs::read_to_string(&vdf) {
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("\"path\"") {
                    if let Some(start) = rest.find('"') {
                        let rest = &rest[start + 1..];
                        if let Some(end) = rest.find('"') {
                            libs.push(PathBuf::from(rest[..end].replace("\\\\", "\\")));
                        }
                    }
                }
            }
        }
    }
    libs.sort();
    libs.dedup();

    for lib in libs {
        let cfg_dir = lib
            .join("steamapps")
            .join("common")
            .join("Counter-Strike Global Offensive")
            .join("game")
            .join("csgo")
            .join("cfg");
        if cfg_dir.is_dir() {
            return Some(cfg_dir);
        }
    }
    None
}

#[cfg(windows)]
fn memory_mb() -> Option<f64> {
    use std::ffi::c_void;
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        Some(counters.working_set_size as f64 / (1024.0 * 1024.0))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn memory_mb() -> Option<f64> {
    let statm = fs::read_to_string("/proc/self/statm").ok()?;
    let resident: f64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * 4096.0 / (1024.0 * 1024.0))
}

// ---------------------------------------------------------------------------
// Small egui widgets
// ---------------------------------------------------------------------------

fn dot(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(42.0, 24.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    let bg = if *on {
        ACCENT
    } else {
        Color32::from_rgb(52, 58, 68)
    };
    let painter = ui.painter().clone();
    painter.rect_filled(rect, egui::CornerRadius::same(12), bg);
    let r = rect.height() / 2.0 - 3.0;
    let cx = egui::lerp((rect.left() + 3.0 + r)..=(rect.right() - 3.0 - r), t);
    let knob = if *on {
        ACCENT_DARK
    } else {
        Color32::from_rgb(205, 210, 219)
    };
    painter.circle_filled(egui::pos2(cx, rect.center().y), r, knob);
    resp
}

fn accent_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(text)
                .size(13.5)
                .strong()
                .color(ACCENT_DARK),
        )
        .fill(ACCENT)
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(0.0, 34.0)),
    )
}

fn ghost_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(13.0).color(TEXT))
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .corner_radius(egui::CornerRadius::same(8))
            .min_size(egui::vec2(0.0, 34.0)),
    )
}

fn text_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    egui::Frame::new()
        .fill(FIELD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(value)
                    .frame(false)
                    .hint_text(egui::RichText::new(hint).color(FAINT))
                    .desired_width(f32::INFINITY)
                    .text_color(TEXT)
                    .font(egui::FontId::proportional(13.5)),
            )
        })
        .inner
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(1.0);
    ui.label(egui::RichText::new(text).size(12.0).color(MUTED));
}

fn asset_choices() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = Vec::new();
    keys.extend(engine::UI_ASSETS);
    keys.extend(engine::MAP_ASSETS);
    keys
}

/// Image option picker: "(auto)" follows the detected game image, "(none)"
/// hides the image, or pick a fixed asset key.
fn image_option_combo(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut String,
    width: f32,
    auto_label: &str,
) -> bool {
    let mut changed = false;
    let current = match value.trim().to_lowercase().as_str() {
        "" => auto_label.to_string(),
        "none" => "(none)".to_string(),
        other => other.to_string(),
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(egui::RichText::new(current).size(13.0).color(TEXT))
        .width(width)
        .show_ui(ui, |ui| {
            if ui
                .selectable_value(value, String::new(), format!("({auto_label})"))
                .changed()
            {
                changed = true;
            }
            if ui
                .selectable_value(value, "none".to_string(), "(none)")
                .changed()
            {
                changed = true;
            }
            for key in asset_choices() {
                if ui.selectable_value(value, key.to_string(), key).changed() {
                    changed = true;
                }
            }
        });
    changed
}

fn image_placeholder(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    radius: u8,
    label: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(radius),
        Color32::from_rgb(29, 33, 41),
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(radius),
        egui::Stroke::new(1.0_f32, BORDER),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.0),
        FAINT,
    );
    resp
}

fn asset_image(
    ui: &mut egui::Ui,
    tex: &egui::TextureHandle,
    size: egui::Vec2,
    radius: u8,
    crop_cover: bool,
) -> egui::Response {
    let tex_size = tex.size();
    let mut image = egui::Image::new(egui::load::SizedTexture::new(
        tex.id(),
        egui::vec2(tex_size[0] as f32, tex_size[1] as f32),
    ))
    .fit_to_exact_size(size)
    .corner_radius(egui::CornerRadius::same(radius));
    if crop_cover {
        let tex_ratio = tex_size[0] as f32 / tex_size[1].max(1) as f32;
        let target_ratio = size.x / size.y.max(1.0);
        let uv = if target_ratio > tex_ratio {
            let frac = tex_ratio / target_ratio * 0.5;
            egui::Rect::from_min_max(egui::pos2(0.0, 0.5 - frac), egui::pos2(1.0, 0.5 + frac))
        } else {
            let frac = target_ratio / tex_ratio * 0.5;
            egui::Rect::from_min_max(egui::pos2(0.5 - frac, 0.0), egui::pos2(0.5 + frac, 1.0))
        };
        image = image.uv(uv);
    }
    ui.add(image)
}

fn sidebar_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    dot_color: Option<Color32>,
    interactive: bool,
) -> egui::Response {
    let width = ui.available_width();
    let sense = if interactive {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 44.0), sense);
    let painter = ui.painter().clone();
    if interactive && resp.hovered() {
        painter.rect_filled(rect, egui::CornerRadius::same(8), CARD);
    }
    if let Some(color) = dot_color {
        painter.circle_filled(
            egui::pos2(rect.left() + 10.0, rect.top() + 14.0),
            3.5,
            color,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 22.0, rect.top() + 14.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.0),
        Color32::from_rgb(208, 213, 222),
    );
    painter.text(
        egui::pos2(rect.left() + 22.0, rect.top() + 31.0),
        egui::Align2::LEFT_CENTER,
        subtitle,
        egui::FontId::proportional(11.0),
        MUTED,
    );
    resp
}

/// A sidebar page row with a logo, a title and a subtitle.
fn nav_row(
    ui: &mut egui::Ui,
    logo: &egui::TextureHandle,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 50.0), egui::Sense::click());
    let painter = ui.painter().clone();
    if selected {
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(8),
            Color32::from_rgb(33, 37, 45),
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, egui::CornerRadius::same(8), CARD);
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 3.0, rect.top() + 10.0),
            egui::vec2(3.0, rect.height() - 20.0),
        );
        painter.rect_filled(bar, egui::CornerRadius::same(2), ACCENT);
    }
    let logo_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 12.0, rect.center().y - 13.0),
        egui::vec2(26.0, 26.0),
    );
    paint_logo(&painter, logo_rect, logo);
    painter.text(
        egui::pos2(rect.left() + 46.0, rect.top() + 17.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.5),
        if selected {
            TEXT
        } else {
            Color32::from_rgb(198, 203, 213)
        },
    );
    painter.text(
        egui::pos2(rect.left() + 46.0, rect.top() + 34.0),
        egui::Align2::LEFT_CENTER,
        subtitle,
        egui::FontId::proportional(10.5),
        MUTED,
    );
    resp
}

/// Uploads an embedded logo PNG to the GPU as a 256 px texture. The logos
/// are drawn at 26-46 pt, so 256 px stays sharp at 200% display scaling.
fn load_logo(ctx: &egui::Context, name: &'static str, bytes: &'static [u8]) -> egui::TextureHandle {
    let decoded = image::load_from_memory(bytes)
        .unwrap_or_else(|err| panic!("embedded logo {name} is not a valid PNG: {err}"))
        .to_rgba8();
    let img = if decoded.width() > 256 || decoded.height() > 256 {
        image::imageops::resize(&decoded, 256, 256, image::imageops::FilterType::Lanczos3)
    } else {
        decoded
    };
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    // Mipmaps keep the logo clean when it is drawn smaller than 256 px.
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    ctx.load_texture(name, color, options)
}

/// Draws a logo texture in `rect`.
fn paint_logo(painter: &egui::Painter, rect: egui::Rect, logo: &egui::TextureHandle) {
    painter.image(
        logo.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Draws a logo texture in a square of `size` points. The logo PNG has a
/// small transparent margin, so the visible tile is slightly smaller.
fn draw_logo(ui: &mut egui::Ui, logo: &egui::TextureHandle, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint_logo(ui.painter(), rect, logo);
}

/// True when two lists hold the same route codes, ignoring order and repeats.
fn same_codes(a: &[String], b: &[String]) -> bool {
    let mut a: Vec<&String> = a.iter().collect();
    let mut b: Vec<&String> = b.iter().collect();
    a.sort();
    a.dedup();
    b.sort();
    b.dedup();
    a == b
}

fn ping_color(ms: u32) -> Color32 {
    if ms < 60 {
        GREEN
    } else if ms < 120 {
        AMBER
    } else {
        RED
    }
}

/// Text for the NordVPN card while a tunnel is connected. `target` is the
/// location RustRPC asked for: None when RustRPC does not know it (for
/// example a tunnel started in the NordVPN app), Some("") when NordVPN
/// picked the server, Some(group) for a country.
fn vpn_connected_label(tunnel: &str, target: Option<&str>) -> String {
    match target {
        Some("") => format!("Connected · {tunnel} · NordVPN picked the server"),
        Some(group) => format!("Connected · {tunnel} · asked for {group}"),
        None => format!("Connected · {tunnel}"),
    }
}

/// Text for the other measurement beside a ping: how much faster (negative)
/// or slower (positive) the current measurement is compared with it.
fn ping_compare(
    current: Option<u32>,
    other: Option<u32>,
    other_name: &str,
) -> Option<(String, Color32)> {
    let other = other?;
    match current {
        Some(cur) => {
            let diff = cur as i64 - other as i64;
            let color = if diff <= -3 {
                GREEN
            } else if diff >= 3 {
                RED
            } else {
                MUTED
            };
            let sign = if diff > 0 { "+" } else { "" };
            Some((format!("{other_name} {other} ms ({sign}{diff})"), color))
        }
        None => Some((format!("{other_name} {other} ms"), FAINT)),
    }
}

fn preview_button(ui: &mut egui::Ui, label: &str) {
    let w = ((ui.available_width() - 8.0) / 2.0).max(90.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 34.0), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(8),
        Color32::from_rgb(46, 51, 61),
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        engine::clip_chars(label, 22),
        egui::FontId::proportional(12.5),
        TEXT,
    );
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Rpc,
    Route,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteShow {
    All,
    Allowed,
    Blocked,
}

enum RouteEvent {
    Fetched(Result<Vec<route::Pop>, String>),
    Pinged {
        results: Vec<(String, Option<u32>)>,
        via_vpn: bool,
    },
    Applied(Result<Vec<String>, String>),
    VpnCountries(Result<Vec<String>, String>),
}

/// A NordVPN connect or disconnect command that waits for the tunnel state
/// to change.
#[derive(Clone)]
struct VpnPending {
    connect: bool,
    started: Instant,
    target: String,
    /// Country asked for (empty = NordVPN picks the server).
    group: String,
}

/// Runtime state of the Route Options page. The selection, applied rules and
/// cached pings live in `route::RouteFile` (routes.json).
struct RouteView {
    pops: Vec<route::Pop>,
    loading: bool,
    loaded_once: bool,
    pinging: bool,
    applying: bool,
    error: Option<String>,
    message: Option<(String, bool)>,
    region: Option<String>,
    show: RouteShow,
    sort_by_ping: bool,
    vpn: route::VpnState,
    vpn_countries: Vec<String>,
    countries_loading: bool,
    countries_loaded: bool,
    countries_error: Option<String>,
    vpn_group: String,
    vpn_pending: Option<VpnPending>,
    vpn_message: Option<(String, bool)>,
    /// Tunnel state seen on the last poll, to detect connect and disconnect.
    vpn_was_connected: bool,
    /// Location RustRPC asked for on the current tunnel, when known.
    vpn_target: Option<String>,
}

impl Default for RouteView {
    fn default() -> Self {
        RouteView {
            pops: Vec::new(),
            loading: false,
            loaded_once: false,
            pinging: false,
            applying: false,
            error: None,
            message: None,
            region: None,
            show: RouteShow::All,
            sort_by_ping: true,
            vpn: route::VpnState::default(),
            vpn_countries: Vec::new(),
            countries_loading: false,
            countries_loaded: false,
            countries_error: None,
            vpn_group: String::new(),
            vpn_pending: None,
            vpn_message: None,
            vpn_was_connected: false,
            vpn_target: None,
        }
    }
}

struct RpcApp {
    instance_key: String,
    config_path: PathBuf,
    options_path: PathBuf,
    routes_path: PathBuf,
    assets_dir: PathBuf,
    cfg_template: Option<PathBuf>,
    cs2_cfg_dir: Option<PathBuf>,
    gsi_present: bool,
    gsi_installed: bool,

    config: Config,
    config_error: Option<String>,
    saved_client_id: String,
    engine: Option<Engine>,
    shared: Option<std::sync::Arc<std::sync::Mutex<engine::Shared>>>,
    engine_error: Option<String>,
    tray: Option<tray::Tray>,

    options: Options,
    manual_details: String,
    manual_state: String,
    /// Detected presence saved when manual text mode starts; "auto" images
    /// resolve from this, so they stay if CS2 stops sending data.
    manual_base: Option<Presence>,
    live_follow: bool,
    enabled: bool,
    manual_start: i64,

    page: Page,
    route_view: RouteView,
    route_state: route::RouteFile,
    route_tx: mpsc::Sender<RouteEvent>,
    route_rx: mpsc::Receiver<RouteEvent>,
    nordvpn_exe: Option<PathBuf>,
    vpn_last_check: Instant,

    textures: HashMap<String, Option<egui::TextureHandle>>,
    logo_app: egui::TextureHandle,
    logo_rpc: egui::TextureHandle,
    logo_route: egui::TextureHandle,
    toast: Option<(String, Instant)>,
    show_settings: bool,
    settings_draft: SettingsDraft,
    settings_error: Option<String>,
    show_gsi: bool,
    gsi_message: Option<String>,
    memory_mb: Option<f64>,
    last_mem_check: Instant,
}

impl RpcApp {
    fn new(cc: &eframe::CreationContext<'_>, instance_key: String) -> Self {
        setup_style(&cc.egui_ctx);

        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let config_path = resolve_config_path();
        let base_dir = config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let home_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

        let mut asset_candidates = vec![base_dir.join("assets").join("cs2_rpc")];
        if let Some(dir) = &exe_dir {
            asset_candidates.push(dir.join("assets").join("cs2_rpc"));
        }
        asset_candidates.push(home_dir.join("assets").join("cs2_rpc"));
        let assets_dir = find_first_dir(&asset_candidates)
            .unwrap_or_else(|| base_dir.join("assets").join("cs2_rpc"));

        let mut cfg_candidates = vec![base_dir.join("gamestate_integration_rpc.cfg")];
        if let Some(dir) = &exe_dir {
            cfg_candidates.push(dir.join("gamestate_integration_rpc.cfg"));
        }
        cfg_candidates.push(home_dir.join("gamestate_integration_rpc.cfg"));
        let cfg_template = find_first_file(&cfg_candidates);

        let (config, config_error) = engine::load_config_lenient(&config_path);
        let options_path = base_dir.join("options.json");
        let routes_path = base_dir.join("routes.json");
        let options = load_options(&options_path);
        let route_state = route::load_state(&routes_path);
        let (route_tx, route_rx) = mpsc::channel();
        let nordvpn_exe = route::find_nordvpn();
        let mut route_view = RouteView::default();
        route_view.vpn = route::vpn_state();
        route_view.vpn_was_connected = route_view.vpn.tunnel.is_some();

        let cs2_cfg_dir = find_cs2_cfg_dir();

        let now = engine::unix_now();
        let settings_draft = SettingsDraft::from_config(&config);
        let logo_app = load_logo(
            &cc.egui_ctx,
            "logo_app",
            include_bytes!("../assets/logos/rustrpc-app.png"),
        );
        let logo_rpc = load_logo(
            &cc.egui_ctx,
            "logo_rpc",
            include_bytes!("../assets/logos/rpc-presence.png"),
        );
        let logo_route = load_logo(
            &cc.egui_ctx,
            "logo_route",
            include_bytes!("../assets/logos/route-options.png"),
        );

        let mut app = RpcApp {
            instance_key,
            config_path,
            options_path,
            routes_path,
            assets_dir,
            cfg_template,
            cs2_cfg_dir,
            gsi_present: false,
            gsi_installed: false,
            saved_client_id: config.discord_client_id.clone(),
            config,
            config_error,
            engine: None,
            shared: None,
            engine_error: None,
            tray: None,
            options,
            manual_details: String::new(),
            manual_state: String::new(),
            manual_base: None,
            live_follow: true,
            enabled: true,
            manual_start: now,
            page: Page::Rpc,
            route_view,
            route_state,
            route_tx,
            route_rx,
            nordvpn_exe,
            vpn_last_check: Instant::now(),
            textures: HashMap::new(),
            logo_app,
            logo_rpc,
            logo_route,
            toast: None,
            show_settings: false,
            settings_draft,
            settings_error: None,
            show_gsi: false,
            gsi_message: None,
            memory_mb: memory_mb(),
            last_mem_check: Instant::now(),
        };
        app.refresh_gsi_state();
        app.sync_tray();
        if app.config.start_minimized {
            // eframe shows the window after the first frame; these commands
            // run after that, so the window ends the frame hidden or minimized.
            if app.tray.is_some() {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        if app.config_error.is_none() {
            app.start_engine();
        }
        app
    }

    /// Re-checks the installed CS2 cfg file: current port and all data blocks.
    fn refresh_gsi_state(&mut self) {
        let mut present = false;
        let mut matches = false;
        if let Some(dir) = &self.cs2_cfg_dir {
            if let Ok(text) = fs::read_to_string(dir.join("gamestate_integration_rpc.cfg")) {
                present = true;
                matches = cfg_is_current(&text, self.config.port);
            }
        }
        self.gsi_present = present;
        self.gsi_installed = matches;
    }

    fn live_timer_start(&self) -> Option<i64> {
        self.shared.as_ref().and_then(|sh| {
            sh.lock()
                .ok()
                .and_then(|s| s.live_presence.as_ref().and_then(|p| p.start))
        })
    }

    fn start_engine(&mut self) {
        let opts = self.live_options();
        let manual = if self.live_follow {
            None
        } else {
            Some(self.build_manual_presence())
        };
        match Engine::start(&self.config) {
            Ok(engine) => {
                engine.set_enabled(self.enabled);
                engine.set_live_options(opts);
                if let Some(presence) = manual {
                    engine.set_live_follow(false);
                    engine.set_manual(Some(presence));
                }
                self.shared = Some(engine.shared());
                self.engine = Some(engine);
                self.engine_error = None;
            }
            Err(err) => {
                self.engine = None;
                self.shared = None;
                self.engine_error = Some(err);
            }
        }
    }

    fn snapshot(&self) -> Option<EngineSnap> {
        let shared = self.shared.as_ref()?;
        let s = shared.lock().unwrap();
        Some(EngineSnap {
            connected: s.connected,
            last_error: s.last_error.clone(),
            live_active: s.live_active,
            live_follow: s.live_follow,
            live_presence: s.live_presence.clone(),
            last_gsi_age: s.last_gsi.map(|t| t.elapsed().as_secs_f64()),
        })
    }

    fn set_toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    fn texture(&mut self, ctx: &egui::Context, key: &str) -> Option<egui::TextureHandle> {
        let key = key.trim().to_lowercase();
        if key.is_empty() {
            return None;
        }
        if !self.textures.contains_key(&key) {
            let path = self.assets_dir.join(format!("{key}.png"));
            let tex = image::open(&path).ok().map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                ctx.load_texture(format!("asset_{key}"), color, egui::TextureOptions::LINEAR)
            });
            self.textures.insert(key.clone(), tex);
        }
        self.textures.get(&key).and_then(|t| t.clone())
    }

    /// The detected (auto) presence, when CS2 data is live.
    fn detected_now(&self) -> Option<Presence> {
        let shared = self.shared.as_ref()?;
        let s = shared.lock().unwrap();
        if s.live_active {
            s.live_presence.clone()
        } else {
            None
        }
    }

    fn live_options(&self) -> LiveOptions {
        LiveOptions {
            show_timer: self.options.show_timer,
            large_image: option_image_choice(&self.options.large_image),
            large_text: self.options.large_text.trim().to_string(),
            small_image: option_image_choice(&self.options.small_image),
            small_text: self.options.small_text.trim().to_string(),
            buttons: option_buttons(&self.options.buttons),
            details_parts: self.options.details_parts.clone(),
            state_parts: self.options.state_parts.clone(),
        }
    }

    /// Builds the manual presence: custom Details/State from the form, with
    /// the same display options ("auto" images follow the detected game art).
    fn build_manual_presence(&self) -> Presence {
        // "Auto" images use the detected art saved when manual mode started,
        // so they stay even if CS2 stops sending data.
        let detected = self.manual_base.as_ref();
        let base = Presence {
            details: String::new(),
            state: None,
            start: None,
            large_image: detected.and_then(|d| d.large_image.clone()),
            large_text: detected.and_then(|d| d.large_text.clone()),
            small_image: detected.and_then(|d| d.small_image.clone()),
            small_text: detected.and_then(|d| d.small_text.clone()),
            buttons: Vec::new(),
            details_parts: Vec::new(),
            state_parts: Vec::new(),
        };
        let mut presence = apply_live_options(&base, &self.live_options());
        let details = self.manual_details.trim();
        presence.details = if details.is_empty() {
            "Counter-Strike 2".to_string()
        } else {
            engine::clip(details)
        };
        let state = self.manual_state.trim();
        presence.state = if state.is_empty() {
            None
        } else {
            Some(engine::clip(state))
        };
        presence.start = if self.options.show_timer {
            Some(self.manual_start)
        } else {
            None
        };
        presence
    }

    fn push_options(&mut self) {
        if let Some(engine) = &self.engine {
            engine.set_live_options(self.live_options());
        }
    }

    fn push_manual(&mut self) {
        let presence = self.build_manual_presence();
        if let Some(engine) = &self.engine {
            engine.set_live_follow(false);
            engine.set_manual(Some(presence));
        }
    }

    fn process_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::ToggleActive(on) => {
                    self.enabled = on;
                    if let Some(engine) = &self.engine {
                        engine.set_enabled(on);
                    }
                }
                Action::EditOptions => {
                    self.push_options();
                    if !self.live_follow {
                        self.push_manual();
                    }
                    let _ = save_options(&self.options_path, &self.options);
                }
                Action::EditText => {
                    if self.live_follow {
                        self.manual_base = self.detected_now();
                        self.live_follow = false;
                        self.manual_start =
                            self.live_timer_start().unwrap_or_else(engine::unix_now);
                    }
                    self.push_manual();
                }
                Action::SyncLive => {
                    self.live_follow = true;
                    self.manual_base = None;
                    self.push_options();
                    let live = self.detected_now();
                    if let Some(live) = &live {
                        self.manual_start = live.start.unwrap_or_else(engine::unix_now);
                        self.manual_details = live.details.clone();
                        self.manual_state = live.state.clone().unwrap_or_default();
                    }
                    if let Some(engine) = &self.engine {
                        engine.set_live_follow(true);
                        if live.is_some() {
                            self.set_toast("Live GSI sync enabled.");
                        } else {
                            self.set_toast("Live GSI sync enabled. Waiting for CS2 data.");
                        }
                    } else {
                        self.set_toast("Live sync selected. Fix the config to start the engine.");
                    }
                }
                Action::TestConnection => {
                    if let Err(e) = self.config.validate() {
                        self.config_error = Some(e);
                        self.set_toast("Set a valid Discord Application ID first.");
                    } else {
                        match self.config.save(&self.config_path) {
                            Ok(()) => self.config_error = None,
                            Err(e) => self.config_error = Some(e),
                        }
                        if self.engine.is_none() {
                            self.start_engine();
                        }
                        self.enabled = true;
                        if self.live_follow {
                            // Live mode: test the connection and resend the live
                            // presence. Stay live, even before CS2 sends data.
                            self.push_options();
                            if let Some(engine) = &self.engine {
                                engine.set_enabled(true);
                                engine.set_live_follow(true);
                                engine.request_reconnect();
                                if self.detected_now().is_some() {
                                    self.set_toast(
                                        "Reconnecting to Discord and sending the live presence...",
                                    );
                                } else {
                                    self.set_toast(
                                        "Reconnecting to Discord. The live presence starts when CS2 data arrives.",
                                    );
                                }
                            } else {
                                self.set_toast("Cannot send yet: fix the error shown above.");
                            }
                        } else if let Some(engine) = &self.engine {
                            let presence = self.build_manual_presence();
                            engine.set_enabled(true);
                            engine.set_live_follow(false);
                            engine.set_manual(Some(presence));
                            engine.request_reconnect();
                            self.set_toast(
                                "Reconnecting to Discord and sending the form presence...",
                            );
                        } else {
                            self.set_toast("Cannot send yet: fix the error shown above.");
                        }
                    }
                }
                Action::SaveClientId => {
                    let id = self.config.discord_client_id.trim().to_string();
                    self.config.discord_client_id = id.clone();
                    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
                        self.config_error = Some(
                            "Application ID must be numbers only (from the Discord Developer Portal)."
                                .to_string(),
                        );
                    } else if id == self.saved_client_id && self.engine.is_some() {
                        self.config_error = None;
                    } else {
                        match self.config.save(&self.config_path) {
                            Ok(()) => {
                                self.config_error = None;
                                self.saved_client_id = id.clone();
                                if let Some(engine) = &self.engine {
                                    engine.set_client_id(id);
                                } else {
                                    self.start_engine();
                                }
                                self.set_toast("Application ID saved to config.json.");
                            }
                            Err(e) => self.config_error = Some(e),
                        }
                    }
                }
                Action::ApplySettings => match self.settings_draft.port.trim().parse::<u16>() {
                    Ok(port) if port > 0 => {
                        let port_changed = port != self.config.port;
                        self.config.port = port;
                        self.config.show_stats = self.settings_draft.show_stats;
                        self.config.use_art_assets = self.settings_draft.use_art_assets;
                        self.config.large_image =
                            self.settings_draft.large_image.trim().to_string();
                        self.config.close_to_tray = self.settings_draft.close_to_tray;
                        self.config.minimize_to_tray = self.settings_draft.minimize_to_tray;
                        self.config.start_minimized = self.settings_draft.start_minimized;
                        match self.config.save(&self.config_path) {
                            Ok(()) => {
                                self.settings_error = None;
                                self.show_settings = false;
                                if port_changed {
                                    self.engine = None;
                                    self.shared = None;
                                    self.start_engine();
                                    if self.engine_error.is_some() {
                                        self.set_toast(format!(
                                                "Settings saved, but the GSI listener on port {port} could not start. See the error banner."
                                            ));
                                    } else {
                                        self.set_toast(format!(
                                                "Settings saved. GSI endpoint is now http://127.0.0.1:{port}. Install the GSI config again to use the new port."
                                            ));
                                    }
                                } else {
                                    if let Some(engine) = &self.engine {
                                        engine.apply_settings(
                                            self.config.show_stats,
                                            self.config.use_art_assets,
                                            self.config.large_image.clone(),
                                        );
                                    } else if self.config_error.is_none() {
                                        self.start_engine();
                                    }
                                    self.set_toast("Settings saved.");
                                }
                                self.sync_tray();
                                self.refresh_gsi_state();
                            }
                            Err(e) => self.settings_error = Some(e),
                        }
                    }
                    _ => {
                        self.settings_error =
                            Some("Port must be a number between 1 and 65535.".to_string())
                    }
                },
                Action::InstallCfg => {
                    self.install_gsi_cfg();
                }
            }
        }
    }

    fn install_gsi_cfg(&mut self) {
        let Some(cfg_dir) = self.cs2_cfg_dir.clone() else {
            self.gsi_message = Some(
                "CS2 cfg folder not found automatically. Copy the file manually (see steps)."
                    .to_string(),
            );
            return;
        };
        let Some(template) = self.cfg_template.clone() else {
            self.gsi_message = Some(
                "gamestate_integration_rpc.cfg was not found next to the app. Copy it from the project folder."
                    .to_string(),
            );
            return;
        };
        let content = match fs::read_to_string(&template) {
            Ok(text) => text.replace("30120", &self.config.port.to_string()),
            Err(e) => {
                self.gsi_message = Some(format!("Cannot read {}: {e}", template.display()));
                return;
            }
        };
        let dest = cfg_dir.join("gamestate_integration_rpc.cfg");
        match fs::write(&dest, content) {
            Ok(()) => {
                self.refresh_gsi_state();
                self.gsi_message = Some(format!(
                    "Installed into {} (port {}). Restart CS2 to load the new data blocks.",
                    cfg_dir.display(),
                    self.config.port
                ));
            }
            Err(e) => {
                self.gsi_message = Some(format!("Cannot write {}: {e}", dest.display()));
            }
        }
    }

    // -----------------------------------------------------------------------
    // Window controls and tray
    // -----------------------------------------------------------------------

    /// Starts the tray icon when a tray option is on. Returns true if the
    /// icon is running: a window that hides without a tray icon could not be
    /// opened again.
    fn ensure_tray(&mut self) -> bool {
        if self.tray.is_none() && (self.config.close_to_tray || self.config.minimize_to_tray) {
            self.tray = tray::Tray::start(include_bytes!("../assets/icon.ico"));
        }
        self.tray.is_some()
    }

    /// Adds or removes the tray icon after the tray settings change.
    fn sync_tray(&mut self) {
        if self.config.close_to_tray || self.config.minimize_to_tray {
            self.ensure_tray();
        } else {
            self.tray = None;
        }
    }

    fn minimize_window(&mut self, ctx: &egui::Context) {
        if self.config.minimize_to_tray && self.ensure_tray() {
            tray::hide_main_window();
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    fn toggle_maximize(&mut self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }

    fn close_window(&mut self, ctx: &egui::Context) {
        if self.config.close_to_tray && self.ensure_tray() {
            tray::hide_main_window();
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The OS title bar is off, so resize from the window edges ourselves.
    fn handle_resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let screen = ctx.screen_rect();
        let border = 6.0;
        let left = pos.x <= screen.left() + border;
        let right = pos.x >= screen.right() - border;
        let top = pos.y <= screen.top() + border;
        let bottom = pos.y >= screen.bottom() - border;
        let dir = match (left, right, top, bottom) {
            (true, _, true, _) => egui::viewport::ResizeDirection::NorthWest,
            (_, true, true, _) => egui::viewport::ResizeDirection::NorthEast,
            (true, _, _, true) => egui::viewport::ResizeDirection::SouthWest,
            (_, true, _, true) => egui::viewport::ResizeDirection::SouthEast,
            (true, _, _, _) => egui::viewport::ResizeDirection::West,
            (_, true, _, _) => egui::viewport::ResizeDirection::East,
            (_, _, true, _) => egui::viewport::ResizeDirection::North,
            (_, _, _, true) => egui::viewport::ResizeDirection::South,
            _ => return,
        };
        ctx.set_cursor_icon(match dir {
            egui::viewport::ResizeDirection::NorthWest
            | egui::viewport::ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
            egui::viewport::ResizeDirection::NorthEast
            | egui::viewport::ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
            egui::viewport::ResizeDirection::East | egui::viewport::ResizeDirection::West => {
                egui::CursorIcon::ResizeHorizontal
            }
            _ => egui::CursorIcon::ResizeVertical,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn draw_top_bar(
        &mut self,
        ctx: &egui::Context,
        snap: &Option<EngineSnap>,
        actions: &mut Vec<Action>,
    ) {
        let bar_h = TOP_BAR_H;
        let frame = egui::Frame::new().fill(PANEL);
        egui::TopBottomPanel::top("top_bar")
            .exact_height(bar_h)
            .frame(frame)
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                // The empty parts of the title bar drag the window. A double
                // click toggles maximize, like a normal Windows title bar.
                let drag = ui.interact(
                    bar_rect,
                    ui.id().with("title_bar_drag"),
                    egui::Sense::click_and_drag(),
                );
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag.double_clicked() {
                    self.toggle_maximize(ctx);
                }
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(bar_rect.left(), bar_rect.bottom() - 1.0),
                        egui::vec2(bar_rect.width(), 1.0),
                    ),
                    egui::CornerRadius::same(0),
                    BORDER,
                );
                let buttons_w = WIN_BUTTONS_W + 6.0;
                let show_subtitle = bar_rect.width() >= 1200.0;
                ui.horizontal_centered(|ui| {
                    ui.add_space(16.0);
                    // Logo
                    draw_logo(ui, &self.logo_app, 38.0);
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("RustRPC")
                            .size(19.0)
                            .strong()
                            .color(TEXT),
                    );
                    if show_subtitle {
                        ui.label(
                            egui::RichText::new(format!(
                                "— CS2 Rich Presence Controller · v{VERSION}"
                            ))
                            .size(13.0)
                            .color(MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(buttons_w);
                        let mut enabled = self.enabled;
                        if toggle_switch(ui, &mut enabled).changed() {
                            actions.push(Action::ToggleActive(enabled));
                        }
                        ui.label(egui::RichText::new("Active").size(13.0).color(TEXT));
                        ui.add_space(10.0);

                        let (connected, last_error) = match snap {
                            Some(s) => (s.connected, s.last_error.clone()),
                            None => (false, None),
                        };
                        let live_active = snap.as_ref().map(|s| s.live_active).unwrap_or(false);
                        cs2_detect_widget(ui, live_active);
                        ui.add_space(10.0);

                        status_pill(ui, connected, last_error);
                    });
                });

                // Minimize, maximize/restore and close buttons, flush with the
                // window edge (the OS title bar is off).
                let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                let close_rect = egui::Rect::from_min_size(
                    egui::pos2(bar_rect.right() - WIN_BUTTON_W, bar_rect.top()),
                    egui::vec2(WIN_BUTTON_W, bar_rect.height()),
                );
                let max_rect = close_rect.translate(egui::vec2(-WIN_BUTTON_W, 0.0));
                let min_rect = max_rect.translate(egui::vec2(-WIN_BUTTON_W, 0.0));
                let close_resp = window_button(ui, close_rect, ui.id().with("win_close"), 2, false);
                let max_resp = window_button(ui, max_rect, ui.id().with("win_max"), 1, maximized);
                let min_resp = window_button(ui, min_rect, ui.id().with("win_min"), 0, false);
                if close_resp.clicked() {
                    self.close_window(ctx);
                }
                if max_resp.clicked() {
                    self.toggle_maximize(ctx);
                }
                if min_resp.clicked() {
                    self.minimize_window(ctx);
                }
                close_resp.on_hover_text("Close");
                max_resp.on_hover_text(if maximized { "Restore" } else { "Maximize" });
                min_resp.on_hover_text("Minimize");
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, snap: &Option<EngineSnap>) {
        let frame = egui::Frame::new()
            .fill(PANEL)
            .inner_margin(egui::Margin::symmetric(12, 14));
        egui::SidePanel::left("sidebar")
            .exact_width(252.0)
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("PAGES")
                        .size(11.0)
                        .strong()
                        .color(MUTED),
                );
                ui.add_space(5.0);
                if nav_row(
                    ui,
                    &self.logo_rpc,
                    "RPC Presence",
                    "Discord card, timer & preview",
                    self.page == Page::Rpc,
                )
                .clicked()
                {
                    self.page = Page::Rpc;
                }
                ui.add_space(2.0);
                if nav_row(
                    ui,
                    &self.logo_route,
                    "Route Options",
                    "CS2 relays, NordVPN & firewall",
                    self.page == Page::Route,
                )
                .clicked()
                {
                    self.page = Page::Route;
                }
                ui.add_space(10.0);
                let blocked = self.route_state.blocked.len();
                let applied = self.route_state.applied.len();
                let (route_color, route_text) = if blocked == 0 && applied == 0 {
                    (FAINT, "No routes blocked".to_string())
                } else if blocked == applied {
                    (GREEN, format!("{blocked} blocked · rules applied"))
                } else {
                    (AMBER, format!("{blocked} blocked · {applied} applied"))
                };
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("CS2 ROUTE")
                                .size(10.0)
                                .strong()
                                .color(MUTED),
                        );
                        ui.horizontal(|ui| {
                            dot(ui, route_color, 7.0);
                            ui.label(egui::RichText::new(route_text).size(11.5).color(TEXT));
                        });
                    });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    let mem = match self.memory_mb {
                        Some(mb) => format!("Memory: {mb:.1} MB (Rust Core)"),
                        None => "Memory: n/a (Rust Core)".to_string(),
                    };
                    ui.label(egui::RichText::new(mem).size(11.0).color(FAINT));
                    ui.add_space(4.0);
                    if sidebar_row(ui, "Settings", "Port, stats and art options", None, true)
                        .clicked()
                    {
                        self.settings_draft = SettingsDraft::from_config(&self.config);
                        self.settings_error = None;
                        self.show_settings = true;
                    }
                    ui.add_space(2.0);
                    let (cfg_dot, cfg_sub) = if self.gsi_installed {
                        (GREEN, "gamestate_integration_rpc.cfg ready".to_string())
                    } else if self.gsi_present {
                        (
                            AMBER,
                            "CFG is old or uses another port — click to fix".to_string(),
                        )
                    } else if self.cs2_cfg_dir.is_some() {
                        (AMBER, "CFG not installed — click to set up".to_string())
                    } else {
                        (AMBER, "CFG not found — click to set up".to_string())
                    };
                    if sidebar_row(ui, "Steam API & CFG Sync", &cfg_sub, Some(cfg_dot), true)
                        .clicked()
                    {
                        self.gsi_message = None;
                        self.show_gsi = true;
                    }
                    ui.add_space(2.0);

                    let (dot_color, subtitle) = if let Some(err) = &self.engine_error {
                        let short: String = err.chars().take(30).collect();
                        (RED, short)
                    } else if let Some(s) = snap {
                        let port = self
                            .engine
                            .as_ref()
                            .map(|e| e.port)
                            .unwrap_or(self.config.port);
                        if s.live_active {
                            (
                                GREEN,
                                format!("GSI :{port} · {:.1} s ago", s.last_gsi_age.unwrap_or(0.0)),
                            )
                        } else {
                            (AMBER, format!("Listening on :{port} — waiting for CS2"))
                        }
                    } else {
                        (AMBER, "Engine not started".to_string())
                    };
                    sidebar_row(
                        ui,
                        "Game Telemetry Integration",
                        &subtitle,
                        Some(dot_color),
                        false,
                    );
                });
            });
    }

    fn draw_central(
        &mut self,
        ctx: &egui::Context,
        snap: &Option<EngineSnap>,
        actions: &mut Vec<Action>,
    ) {
        match self.page {
            Page::Rpc => self.draw_rpc_page(ctx, snap, actions),
            Page::Route => self.draw_route_page(ctx),
        }
    }

    fn draw_rpc_page(
        &mut self,
        ctx: &egui::Context,
        snap: &Option<EngineSnap>,
        actions: &mut Vec<Action>,
    ) {
        let frame = egui::Frame::new()
            .fill(BG)
            .inner_margin(egui::Margin::symmetric(20, 16));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let avail = ui.available_size();
            let preview_w = 400.0_f32.min(avail.x * 0.40);
            let form_w = (avail.x - preview_w - 16.0).max(360.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(form_w, avail.y),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        self.draw_form(ui, snap, actions);
                    },
                );
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(preview_w, avail.y),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        self.draw_preview(ui, snap);
                    },
                );
            });
        });
    }

    // -----------------------------------------------------------------------
    // Route options page
    // -----------------------------------------------------------------------

    fn poll_route(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.route_rx.try_recv() {
            match event {
                RouteEvent::Fetched(Ok(pops)) => {
                    self.route_view.loading = false;
                    let codes: Vec<&str> = pops.iter().map(|p| p.code.as_str()).collect();
                    self.route_state
                        .blocked
                        .retain(|c| codes.contains(&c.as_str()));
                    self.route_state
                        .direct_pings
                        .retain(|c, _| codes.contains(&c.as_str()));
                    self.route_state
                        .vpn_pings
                        .retain(|c, _| codes.contains(&c.as_str()));
                    self.route_view.pops = pops;
                    self.route_view.error = None;
                    self.save_route_state();
                    self.set_toast(format!(
                        "Loaded {} CS2 routes from Steam.",
                        self.route_view.pops.len()
                    ));
                    self.start_pings(ctx);
                }
                RouteEvent::Fetched(Err(err)) => {
                    self.route_view.loading = false;
                    self.route_view.error = Some(err);
                }
                RouteEvent::Pinged { results, via_vpn } => {
                    self.route_view.pinging = false;
                    // The connect/disconnect tip is stale after a new ping run.
                    if let Some((msg, ok)) = self.route_view.vpn_message.clone() {
                        if ok
                            && (msg.starts_with("Connected through")
                                || msg.starts_with("Disconnected from")
                                || msg.starts_with("Location change sent"))
                        {
                            self.route_view.vpn_message = None;
                        }
                    }
                    // Each mode keeps its own readings. A ping run never
                    // overwrites the readings of the other connection mode.
                    let target = if via_vpn {
                        &mut self.route_state.vpn_pings
                    } else {
                        &mut self.route_state.direct_pings
                    };
                    for (code, ms) in results {
                        match ms {
                            Some(ms) => {
                                target.insert(code, ms);
                            }
                            None => {
                                target.remove(&code);
                            }
                        }
                    }
                    self.save_route_state();
                }
                RouteEvent::Applied(Ok(applied)) => {
                    self.route_view.applying = false;
                    self.route_state.applied = applied;
                    self.save_route_state();
                    let msg = if self.route_state.applied.is_empty() {
                        "Firewall rules removed.".to_string()
                    } else {
                        format!(
                            "Firewall rules applied: {} routes blocked.",
                            self.route_state.applied.len()
                        )
                    };
                    self.route_view.message = Some((msg, true));
                }
                RouteEvent::Applied(Err(err)) => {
                    self.route_view.applying = false;
                    self.route_view.message = Some((err, false));
                }
                RouteEvent::VpnCountries(Ok(list)) => {
                    self.route_view.countries_loading = false;
                    self.route_view.countries_loaded = true;
                    self.route_view.countries_error = None;
                    self.route_view.vpn_countries = list;
                }
                RouteEvent::VpnCountries(Err(err)) => {
                    self.route_view.countries_loading = false;
                    self.route_view.countries_loaded = true;
                    self.route_view.countries_error = Some(err);
                }
            }
        }
    }

    fn save_route_state(&mut self) {
        if let Err(e) = route::save_state(&self.routes_path, &self.route_state) {
            self.route_view.error = Some(e);
        }
    }

    fn start_fetch(&mut self, ctx: &egui::Context) {
        if self.route_view.loading {
            return;
        }
        self.route_view.loading = true;
        self.route_view.loaded_once = true;
        self.route_view.error = None;
        let tx = self.route_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = route::fetch_pops();
            let _ = tx.send(RouteEvent::Fetched(result));
            ctx.request_repaint();
        });
    }

    fn start_pings(&mut self, ctx: &egui::Context) {
        if self.route_view.pinging || self.route_view.pops.is_empty() {
            return;
        }
        self.route_view.pinging = true;
        self.route_view.message = None;
        // Pings follow the Windows default route. When NordVPN is split
        // tunneled for selected apps only, this stays direct.
        let via_vpn = self.route_view.vpn.default_route;
        let pops = self.route_view.pops.clone();
        let tx = self.route_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let results = route::ping_all(&pops);
            let _ = tx.send(RouteEvent::Pinged { results, via_vpn });
            ctx.request_repaint();
        });
    }

    fn start_vpn_countries(&mut self, ctx: &egui::Context) {
        if self.route_view.countries_loading || self.route_view.countries_loaded {
            return;
        }
        self.route_view.countries_loading = true;
        self.route_view.countries_error = None;
        let tx = self.route_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = route::fetch_nordvpn_countries();
            let _ = tx.send(RouteEvent::VpnCountries(result));
            ctx.request_repaint();
        });
    }

    /// Re-reads the NordVPN tunnel state (about once a second) and reacts to
    /// tunnel changes: finishes a pending connect or disconnect, replaces old
    /// messages (also a timeout error when the tunnel comes up later) and
    /// drops VPN pings that belong to an older tunnel.
    fn refresh_vpn(&mut self) {
        if self.vpn_last_check.elapsed() < Duration::from_millis(700) {
            return;
        }
        self.vpn_last_check = Instant::now();
        let state = route::vpn_state();
        let connected = state.tunnel.is_some();
        let tunnel = state.tunnel.clone().unwrap_or_default();
        let was_connected = self.route_view.vpn_was_connected;
        self.route_view.vpn = state;
        if connected != was_connected {
            self.route_view.vpn_was_connected = connected;
            let pending = self.route_view.vpn_pending.take();
            if connected {
                // A new tunnel can use a new exit server, so VPN readings
                // from an older tunnel are not shown for it.
                self.route_view.vpn_target = pending.filter(|p| p.connect).map(|p| p.group);
                if !self.route_state.vpn_pings.is_empty() {
                    self.route_state.vpn_pings.clear();
                    self.save_route_state();
                }
                self.route_view.vpn_message = Some((
                    format!(
                        "Connected through NordVPN ({tunnel}). Click Ping All to measure the VPN route."
                    ),
                    true,
                ));
            } else {
                self.route_view.vpn_target = None;
                self.route_view.vpn_message = Some((
                    "Disconnected from NordVPN. Click Ping All to measure the Direct route."
                        .to_string(),
                    true,
                ));
            }
            return;
        }
        let Some(pending) = self.route_view.vpn_pending.clone() else {
            return;
        };
        if pending.started.elapsed() >= Duration::from_secs(if pending.connect { 45 } else { 15 }) {
            self.route_view.vpn_pending = None;
            self.route_view.vpn_message = Some(if pending.connect {
                (
                    "NordVPN did not connect in time. Open the NordVPN app and connect there."
                        .to_string(),
                    false,
                )
            } else {
                (
                    "NordVPN is still connected. Disconnect it in the NordVPN app.".to_string(),
                    false,
                )
            });
        }
    }

    fn vpn_connect(&mut self) {
        let Some(exe) = self.nordvpn_exe.clone() else {
            self.route_view.vpn_message = Some((
                "The NordVPN app was not found on this PC.".to_string(),
                false,
            ));
            return;
        };
        let group = self.route_view.vpn_group.trim().to_string();
        let args = route::connect_args(if group.is_empty() { None } else { Some(&group) });
        let target = if group.is_empty() {
            "best server".to_string()
        } else {
            group.clone()
        };
        match route::run_nordvpn(&exe, &args) {
            Ok(()) => {
                if self.route_view.vpn.tunnel.is_some() {
                    // NordVPN can pick another exit server, so VPN readings
                    // from the old location are no longer shown.
                    self.route_view.vpn_target = Some(group);
                    if !self.route_state.vpn_pings.is_empty() {
                        self.route_state.vpn_pings.clear();
                        self.save_route_state();
                    }
                    self.route_view.vpn_message = Some((
                        format!(
                            "Location change sent to NordVPN ({target}). Wait for it to reconnect, then run Ping All."
                        ),
                        true,
                    ));
                } else {
                    self.route_view.vpn_pending = Some(VpnPending {
                        connect: true,
                        started: Instant::now(),
                        target: target.clone(),
                        group,
                    });
                    self.route_view.vpn_message =
                        Some((format!("Connecting through NordVPN ({target})..."), true));
                }
            }
            Err(err) => self.route_view.vpn_message = Some((err, false)),
        }
    }

    fn vpn_disconnect(&mut self) {
        let Some(exe) = self.nordvpn_exe.clone() else {
            self.route_view.vpn_message = Some((
                "The NordVPN app was not found on this PC.".to_string(),
                false,
            ));
            return;
        };
        match route::run_nordvpn(&exe, &route::disconnect_args()) {
            Ok(()) => {
                self.route_view.vpn_pending = Some(VpnPending {
                    connect: false,
                    started: Instant::now(),
                    target: String::new(),
                    group: String::new(),
                });
                self.route_view.vpn_message =
                    Some(("Disconnecting from NordVPN...".to_string(), true));
            }
            Err(err) => self.route_view.vpn_message = Some((err, false)),
        }
    }

    fn start_apply(&mut self, ctx: &egui::Context) {
        if self.route_view.applying || self.route_view.pops.is_empty() {
            return;
        }
        let plan = route::build_plan(&self.route_view.pops, &self.route_state.blocked);
        let blocked: Vec<String> = self
            .route_view
            .pops
            .iter()
            .filter(|p| self.route_state.blocked.iter().any(|c| c == &p.code))
            .map(|p| p.code.clone())
            .collect();
        self.route_view.applying = true;
        self.route_view.message = None;
        let tx = self.route_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = route::apply_plan(&plan).map(|()| blocked);
            let _ = tx.send(RouteEvent::Applied(result));
            ctx.request_repaint();
        });
    }

    fn auto_select_routes(&mut self) {
        let on_vpn = self.route_view.vpn.default_route;
        match route::auto_select_blocked(
            &self.route_view.pops,
            self.route_state.current_pings(on_vpn),
            route::AUTO_KEEP,
        ) {
            Some(blocked) => {
                let kept = self.route_view.pops.len().saturating_sub(blocked.len());
                self.route_state.blocked = blocked;
                self.save_route_state();
                self.route_view.message = None;
                self.set_toast(format!(
                    "Auto select: kept the {kept} fastest routes and blocked the rest. Click Apply to use them."
                ));
            }
            None => {
                self.route_view.message = Some((
                    "Run Ping All first so Auto select knows which routes are fastest.".to_string(),
                    false,
                ));
            }
        }
    }

    fn draw_route_page(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new()
            .fill(BG)
            .inner_margin(egui::Margin::symmetric(20, 16));
        let mut want_fetch = false;
        let mut want_ping = false;
        let mut want_apply = false;
        let mut want_auto = false;
        let mut want_unblock = false;
        let mut want_vpn_connect = false;
        let mut want_vpn_disconnect = false;
        let mut want_vpn_countries = false;
        let mut state_changed = false;

        self.refresh_vpn();

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                draw_logo(ui, &self.logo_route, 46.0);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("CS2 Route Options")
                            .size(19.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Block far Valve relay regions and compare ping with NordVPN. Firewall blocking and pings touch Valve relay traffic only; Discord traffic is not changed.",
                        )
                        .size(12.0)
                        .color(MUTED),
                    );
                });
            });
            ui.add_space(6.0);

            let total = self.route_view.pops.len();
            let blocked_count = self.route_state.blocked.len();
            let applied_count = self.route_state.applied.len();
            ui.horizontal(|ui| {
                if self.route_view.loading {
                    dot(ui, AMBER, 7.0);
                    ui.label(
                        egui::RichText::new("Loading the CS2 relay list from Steam...")
                            .size(12.0)
                            .color(MUTED),
                    );
                } else if let Some(err) = &self.route_view.error {
                    dot(ui, RED, 7.0);
                    ui.label(
                        egui::RichText::new(format!("Route list error: {err}"))
                            .size(12.0)
                            .color(RED),
                    );
                } else if total > 0 {
                    dot(ui, GREEN, 7.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "{total} routes · {blocked_count} blocked · {applied_count} applied in Windows Firewall"
                        ))
                        .size(12.0)
                        .color(MUTED),
                    );
                } else {
                    dot(ui, FAINT, 7.0);
                    ui.label(
                        egui::RichText::new("Route list not loaded yet")
                            .size(12.0)
                            .color(FAINT),
                    );
                }
            });
            ui.add_space(5.0);

            // NordVPN card
            let vpn = self.route_view.vpn.clone();
            let installed = self.nordvpn_exe.is_some();
            let connected = vpn.tunnel.is_some();
            let pending = self.route_view.vpn_pending.clone();
            let countries = self.route_view.vpn_countries.clone();
            let countries_loading = self.route_view.countries_loading;
            let (vpn_dot, vpn_text) = if !installed {
                (FAINT, "NordVPN app not found".to_string())
            } else if let Some(p) = &pending {
                (
                    AMBER,
                    if p.connect {
                        format!("Connecting through NordVPN ({})...", p.target)
                    } else {
                        "Disconnecting from NordVPN...".to_string()
                    },
                )
            } else if connected {
                (
                    GREEN,
                    vpn_connected_label(
                        vpn.tunnel.as_deref().unwrap_or_default(),
                        self.route_view.vpn_target.as_deref(),
                    ),
                )
            } else {
                (FAINT, "Not connected".to_string())
            };
            egui::Frame::new()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("NORDVPN")
                                .size(10.0)
                                .strong()
                                .color(MUTED),
                        );
                        dot(ui, vpn_dot, 7.0);
                        ui.label(egui::RichText::new(vpn_text).size(12.5).color(TEXT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled_ui(installed && connected && pending.is_none(), |ui| {
                                if ghost_button(ui, "Disconnect").clicked() {
                                    want_vpn_disconnect = true;
                                }
                            });
                            ui.add_space(2.0);
                            ui.add_enabled_ui(installed && pending.is_none(), |ui| {
                                if ghost_button(
                                    ui,
                                    if connected { "Change location" } else { "Connect" },
                                )
                                .clicked()
                                {
                                    want_vpn_connect = true;
                                }
                            });
                            ui.add_space(4.0);
                            ui.add_enabled_ui(installed && pending.is_none(), |ui| {
                                let combo = egui::ComboBox::from_id_salt("nordvpn_country")
                                    .selected_text(
                                        egui::RichText::new(if self.route_view.vpn_group.is_empty() {
                                            "Auto (NordVPN picks)".to_string()
                                        } else {
                                            self.route_view.vpn_group.clone()
                                        })
                                        .size(12.0)
                                        .color(TEXT),
                                    )
                                    .width(160.0)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.route_view.vpn_group,
                                            String::new(),
                                            "Auto (NordVPN picks)",
                                        );
                                        if countries.is_empty() {
                                            ui.label(
                                                egui::RichText::new(if countries_loading {
                                                    "Loading countries..."
                                                } else {
                                                    "Country list not available"
                                                })
                                                .size(11.0)
                                                .color(FAINT),
                                            );
                                        } else {
                                            egui::ScrollArea::vertical()
                                                .max_height(240.0)
                                                .show(ui, |ui| {
                                                    for name in &countries {
                                                        ui.selectable_value(
                                                            &mut self.route_view.vpn_group,
                                                            name.clone(),
                                                            name,
                                                        );
                                                    }
                                                });
                                        }
                                    });
                                if let Some(err) = &self.route_view.countries_error {
                                    combo.response.on_hover_text(format!(
                                        "NordVPN country list not loaded: {err}"
                                    ));
                                } else {
                                    combo.response.on_hover_text(
                                        "Location to ask NordVPN for. RustRPC cannot see the exact server or city NordVPN uses.",
                                    );
                                }
                            });
                            ui.label(
                                egui::RichText::new(if connected { "New location" } else { "Location" })
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        });
                    });
                    ui.add_space(2.0);
                    let (hint, hint_color) = if let Some((msg, ok)) = &self.route_view.vpn_message {
                        (msg.clone(), if *ok { GREEN } else { RED })
                    } else if !installed {
                        (
                            "Install the NordVPN app for Windows to connect from here.".to_string(),
                            FAINT,
                        )
                    } else if pending.is_some() {
                        (
                            "Waiting for NordVPN. Use the NordVPN app if nothing changes."
                                .to_string(),
                            MUTED,
                        )
                    } else if connected && vpn.default_route {
                        if self.route_state.vpn_pings.is_empty() {
                            (
                                "Pings now go through NordVPN. Click Ping All to measure the VPN route."
                                    .to_string(),
                                MUTED,
                            )
                        } else {
                            (
                                "Pings go through NordVPN. Each route shows the difference from Direct."
                                    .to_string(),
                                MUTED,
                            )
                        }
                    } else if connected {
                        (
                            "NordVPN split tunneling is on, so RustRPC pings stay direct. Add cs2-rpc.exe in NordVPN split tunneling to measure VPN pings."
                                .to_string(),
                            AMBER,
                        )
                    } else if self.route_state.direct_pings.is_empty() {
                        (
                            "Click Ping All to measure Direct. Connect NordVPN, then Ping All again to compare."
                                .to_string(),
                            FAINT,
                        )
                    } else {
                        (
                            "Direct pings saved. Connect NordVPN, then click Ping All to compare the VPN route."
                                .to_string(),
                            FAINT,
                        )
                    };
                    ui.label(egui::RichText::new(hint).size(11.0).color(hint_color));
                });
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                let busy = self.route_view.loading || self.route_view.applying;
                let no_routes = total == 0;
                ui.add_enabled_ui(!busy && !no_routes && !self.route_view.pinging, |ui| {
                    if ghost_button(
                        ui,
                        if self.route_view.pinging {
                            "Pinging..."
                        } else {
                            "Ping All"
                        },
                    )
                    .clicked()
                    {
                        want_ping = true;
                    }
                });
                ui.add_enabled_ui(!busy && !no_routes && !self.route_view.pinging, |ui| {
                    if ghost_button(ui, "Auto select 5 fastest").clicked() {
                        want_auto = true;
                    }
                });
                ui.add_enabled_ui(!busy && blocked_count > 0, |ui| {
                    if ghost_button(ui, "Unblock all").clicked() {
                        want_unblock = true;
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if ghost_button(
                            ui,
                            if self.route_view.loading {
                                "Loading..."
                            } else {
                                "Reload route list"
                            },
                        )
                        .clicked()
                        {
                            want_fetch = true;
                        }
                    });
                });
            });
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Region").size(12.0).color(MUTED));
                let region_label = self
                    .route_view
                    .region
                    .clone()
                    .unwrap_or_else(|| "All regions".to_string());
                egui::ComboBox::from_id_salt("route_region_filter")
                    .selected_text(egui::RichText::new(region_label).size(12.5).color(TEXT))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.route_view.region, None, "All regions");
                        for region in route::REGIONS {
                            ui.selectable_value(
                                &mut self.route_view.region,
                                Some(region.to_string()),
                                region,
                            );
                        }
                    });
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Show").size(12.0).color(MUTED));
                egui::ComboBox::from_id_salt("route_show_filter")
                    .selected_text(
                        egui::RichText::new(match self.route_view.show {
                            RouteShow::All => "All routes",
                            RouteShow::Allowed => "Allowed only",
                            RouteShow::Blocked => "Blocked only",
                        })
                        .size(12.5)
                        .color(TEXT),
                    )
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.route_view.show, RouteShow::All, "All routes");
                        ui.selectable_value(
                            &mut self.route_view.show,
                            RouteShow::Allowed,
                            "Allowed only",
                        );
                        ui.selectable_value(
                            &mut self.route_view.show,
                            RouteShow::Blocked,
                            "Blocked only",
                        );
                    });
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Sort").size(12.0).color(MUTED));
                egui::ComboBox::from_id_salt("route_sort")
                    .selected_text(
                        egui::RichText::new(if self.route_view.sort_by_ping {
                            "Fastest ping first"
                        } else {
                            "Name (A-Z)"
                        })
                        .size(12.5)
                        .color(TEXT),
                    )
                    .width(145.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.route_view.sort_by_ping,
                            true,
                            "Fastest ping first",
                        );
                        ui.selectable_value(
                            &mut self.route_view.sort_by_ping,
                            false,
                            "Name (A-Z)",
                        );
                    });
            });
            ui.add_space(4.0);

            let list_h = (ui.available_height() - 118.0).max(140.0);
            let on_vpn = self.route_view.vpn.default_route;
            let mut rows: Vec<(String, String, String, usize, Option<u32>, Option<u32>)> = self
                .route_view
                .pops
                .iter()
                .filter(|p| {
                    let region_ok = self
                        .route_view
                        .region
                        .as_ref()
                        .map(|r| r == &p.region)
                        .unwrap_or(true);
                    let blocked = self.route_state.blocked.iter().any(|c| c == &p.code);
                    let show_ok = match self.route_view.show {
                        RouteShow::All => true,
                        RouteShow::Allowed => !blocked,
                        RouteShow::Blocked => blocked,
                    };
                    region_ok && show_ok
                })
                .map(|p| {
                    (
                        p.code.clone(),
                        p.desc.clone(),
                        p.region.clone(),
                        p.relays.len(),
                        self.route_state
                            .current_pings(on_vpn)
                            .get(&p.code)
                            .copied(),
                        self.route_state
                            .other_pings(on_vpn)
                            .get(&p.code)
                            .copied(),
                    )
                })
                .collect();
            rows.sort_by(|a, b| {
                if self.route_view.sort_by_ping {
                    let pa = a.4.unwrap_or(u32::MAX);
                    let pb = b.4.unwrap_or(u32::MAX);
                    pa.cmp(&pb)
                        .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                } else {
                    a.1.to_lowercase()
                        .cmp(&b.1.to_lowercase())
                        .then_with(|| a.0.cmp(&b.0))
                }
            });
            let mut toggle_code: Option<String> = None;
            egui::ScrollArea::vertical()
                .id_salt("route_scroll")
                .auto_shrink([false, false])
                .max_height(list_h)
                .show(ui, |ui| {
                    if self.route_view.loading && rows.is_empty() {
                        ui.add_space(20.0);
                        ui.label(
                            egui::RichText::new("Fetching the list of Valve relay regions...")
                                .size(12.5)
                                .color(MUTED),
                        );
                        return;
                    }
                    if rows.is_empty() {
                        if !self.route_view.pops.is_empty() {
                            ui.label(
                                egui::RichText::new("No routes match the filter.")
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        }
                        return;
                    }
                    for (code, desc, region, relay_count, ping, other) in &rows {
                        let blocked = self.route_state.blocked.iter().any(|c| c == code);
                        egui::Frame::new()
                            .fill(CARD)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .corner_radius(egui::CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(desc)
                                                .size(13.0)
                                                .strong()
                                                .color(TEXT),
                                        );
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{code} · {region} · {relay_count} relays"
                                            ))
                                            .size(11.0)
                                            .color(FAINT),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let (label, fg, bg, border) = if blocked {
                                                (
                                                    "Blocked",
                                                    RED,
                                                    Color32::from_rgb(48, 24, 26),
                                                    Color32::from_rgb(110, 50, 52),
                                                )
                                            } else {
                                                (
                                                    "Allowed",
                                                    GREEN,
                                                    Color32::from_rgb(18, 40, 32),
                                                    Color32::from_rgb(40, 90, 72),
                                                )
                                            };
                                            let pill = egui::Button::new(
                                                egui::RichText::new(label)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(fg),
                                            )
                                            .fill(bg)
                                            .stroke(egui::Stroke::new(1.0_f32, border))
                                            .corner_radius(egui::CornerRadius::same(14))
                                            .min_size(egui::vec2(84.0, 28.0));
                                            if ui
                                                .add_enabled(!self.route_view.applying, pill)
                                                .on_hover_text("Click to allow or block this route.")
                                                .clicked()
                                            {
                                                toggle_code = Some(code.clone());
                                            }
                                            ui.add_space(10.0);
                                            let (ping_text, ping_col) = match ping {
                                                Some(ms) => {
                                                    (format!("{ms} ms"), ping_color(*ms))
                                                }
                                                None => ("— ms".to_string(), FAINT),
                                            };
                                            ui.label(
                                                egui::RichText::new(ping_text)
                                                    .size(12.5)
                                                    .strong()
                                                    .color(ping_col)
                                                    .monospace(),
                                            );
                                            if let Some((text, col)) = ping_compare(
                                                *ping,
                                                *other,
                                                if on_vpn { "Direct" } else { "VPN" },
                                            ) {
                                                ui.add_space(8.0);
                                                ui.label(
                                                    egui::RichText::new(text)
                                                        .size(11.0)
                                                        .color(col),
                                                )
                                                .on_hover_text(
                                                    "Difference between the current ping and the other measurement. Negative means the current route is faster.",
                                                );
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
            if let Some(code) = toggle_code {
                if let Some(i) = self.route_state.blocked.iter().position(|c| c == &code) {
                    self.route_state.blocked.remove(i);
                } else {
                    self.route_state.blocked.push(code);
                }
                state_changed = true;
            }

            ui.add_space(4.0);
            let pending = !same_codes(&self.route_state.blocked, &self.route_state.applied);
            let (status_color, status_text) = if self.route_view.applying {
                (AMBER, "Waiting for administrator permission...".to_string())
            } else if pending {
                (
                    AMBER,
                    "Pending changes — click Apply firewall rules to update Windows Firewall."
                        .to_string(),
                )
            } else if applied_count == 0 {
                (
                    MUTED,
                    "No RustRPC firewall rules are applied. CS2 can use every relay region."
                        .to_string(),
                )
            } else {
                (
                    GREEN,
                    format!("Firewall rules applied: {applied_count} routes blocked."),
                )
            };
            ui.horizontal(|ui| {
                dot(ui, status_color, 7.0);
                ui.label(
                    egui::RichText::new(status_text)
                        .size(12.0)
                        .color(if pending || self.route_view.applying {
                            AMBER
                        } else {
                            MUTED
                        }),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let can_apply = !self.route_view.loading
                    && !self.route_view.applying
                    && !self.route_view.pops.is_empty()
                    && (pending || applied_count > 0);
                ui.add_enabled_ui(can_apply, |ui| {
                    let label = if self.route_view.applying {
                        "Applying..."
                    } else if blocked_count == 0 && applied_count > 0 {
                        "Remove firewall rules (admin)"
                    } else if !pending && applied_count > 0 {
                        "Re-apply firewall rules (admin)"
                    } else {
                        "Apply firewall rules (admin)"
                    };
                    if accent_button(ui, label).clicked() {
                        want_apply = true;
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Windows asks for administrator permission. Rules are in the \"RustRPC Route\" firewall group.",
                    )
                    .size(11.0)
                    .color(FAINT),
                );
            });
            if let Some((msg, ok)) = &self.route_view.message {
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(12.0)
                        .color(if *ok { GREEN } else { RED }),
                );
            }
            if !self.route_view.loaded_once {
                want_fetch = true;
            }
            if self.nordvpn_exe.is_some()
                && !self.route_view.countries_loaded
                && !self.route_view.countries_loading
            {
                want_vpn_countries = true;
            }
        });

        if want_vpn_countries {
            self.start_vpn_countries(ctx);
        }
        if want_vpn_connect {
            self.vpn_connect();
        }
        if want_vpn_disconnect {
            self.vpn_disconnect();
        }
        if state_changed {
            self.route_view.message = None;
            self.save_route_state();
        }
        if want_fetch && !self.route_view.loading {
            // Reload also retries the NordVPN country list when it failed.
            if self.route_view.vpn_countries.is_empty() && !self.route_view.countries_loading {
                self.route_view.countries_loaded = false;
                self.route_view.countries_error = None;
            }
            self.start_fetch(ctx);
        }
        if want_ping {
            self.start_pings(ctx);
        }
        if want_auto {
            self.auto_select_routes();
        }
        if want_unblock {
            self.route_state.blocked.clear();
            self.route_view.message = None;
            self.save_route_state();
        }
        if want_apply {
            self.start_apply(ctx);
        }
    }

    fn draw_form(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Option<EngineSnap>,
        actions: &mut Vec<Action>,
    ) {
        let mut options_edited = false;
        let mut text_edited = false;
        let live_active = snap.as_ref().map(|s| s.live_active).unwrap_or(false);
        let live_detected = snap
            .as_ref()
            .filter(|s| s.live_active)
            .and_then(|s| s.live_presence.as_ref());

        ui.horizontal(|ui| {
            draw_logo(ui, &self.logo_rpc, 46.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Counter-Strike 2 Telemetry & Presence")
                        .size(19.0)
                        .strong()
                        .color(TEXT),
                );
                ui.horizontal(|ui| {
                    let (color, text) = if self.live_follow {
                        if live_active {
                            (GREEN, "Live — mode, map, score and stats detected from CS2")
                        } else {
                            (AMBER, "Live GSI sync on — waiting for CS2 data")
                        }
                    } else {
                        (AMBER, "Manual text — Details and State come from the form")
                    };
                    dot(ui, color, 7.0);
                    ui.label(egui::RichText::new(text).size(12.0).color(MUTED));
                });
            });
        });
        if self.live_follow {
            if let Some(live) = live_detected {
                let shown = apply_live_options(live, &self.live_options());
                let summary = match &shown.state {
                    Some(state) => format!("{} · {}", shown.details, state),
                    None => shown.details.clone(),
                };
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("DETECTED")
                                    .size(10.5)
                                    .strong()
                                    .color(GREEN),
                            );
                            ui.label(
                                egui::RichText::new(engine::clip_chars(&summary, 82))
                                    .size(12.0)
                                    .color(TEXT),
                            );
                        });
                    });
            }
        }
        if let Some(err) = &self.engine_error {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(Color32::from_rgb(45, 24, 24))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 45, 45)))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(err).size(12.0).color(RED));
                });
        }
        ui.add_space(4.0);

        let footer_h = 52.0;
        let scroll_h = (ui.available_height() - footer_h).max(160.0);
        egui::ScrollArea::vertical()
            .id_salt("form_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_h)
            .show(ui, |ui| {
                field_label(ui, "Client Application ID (press Enter or click away to save)");
                let resp = text_field(
                    ui,
                    &mut self.config.discord_client_id,
                    "Discord Application ID (numbers only)",
                );
                if resp.changed() {
                    self.config_error = None;
                }
                if resp.lost_focus() {
                    actions.push(Action::SaveClientId);
                }
                if let Some(err) = &self.config_error {
                    ui.label(egui::RichText::new(err).size(11.5).color(AMBER));
                }

                field_label(ui, "Details");
                let details_hint = if self.live_follow {
                    "Detected from CS2 (edit to use custom text)"
                } else {
                    "First line of the card"
                };
                if text_field(ui, &mut self.manual_details, details_hint).changed() {
                    text_edited = true;
                }

                field_label(ui, "State");
                let state_hint = if self.live_follow {
                    "Detected from CS2 (edit to use custom text)"
                } else {
                    "Second line (optional)"
                };
                if text_field(ui, &mut self.manual_state, state_hint).changed() {
                    text_edited = true;
                }

                ui.add_space(2.0);
                egui::CollapsingHeader::new(
                    egui::RichText::new("Card content — pick what shows on the live card")
                        .size(13.0)
                        .strong()
                        .color(TEXT),
                )
                .default_open(true)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(
                            "Each line joins the checked parts with ·. Values come from CS2 GSI. * = spectator / GOTV data only.",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                    if !self.live_follow {
                        ui.label(
                            egui::RichText::new(
                                "These picks apply when Live GSI sync is on. Manual text comes from the fields above.",
                            )
                            .size(11.0)
                            .color(AMBER),
                        );
                    }
                    ui.add_space(2.0);
                    if parts_picker(
                        ui,
                        engine::CardLine::Details,
                        &mut self.options.details_parts,
                        live_detected,
                        self.config.show_stats,
                    ) {
                        options_edited = true;
                    }
                    ui.add_space(4.0);
                    if parts_picker(
                        ui,
                        engine::CardLine::State,
                        &mut self.options.state_parts,
                        live_detected,
                        self.config.show_stats,
                    ) {
                        options_edited = true;
                    }
                });
                ui.add_space(4.0);

                field_label(ui, "Timestamps");
                ui.horizontal(|ui| {
                    let before = self.options.show_timer;
                    egui::ComboBox::from_id_salt("timestamp_mode")
                        .selected_text(if self.options.show_timer {
                            "Match Time (Elapsed)"
                        } else {
                            "None"
                        })
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.options.show_timer,
                                true,
                                "Match Time (Elapsed)",
                            );
                            ui.selectable_value(&mut self.options.show_timer, false, "None");
                        });
                    if self.options.show_timer != before {
                        options_edited = true;
                    }
                    ui.add_space(6.0);
                    let elapsed_text = if !self.options.show_timer {
                        "No timer".to_string()
                    } else if self.live_follow {
                        match live_detected.and_then(|l| l.start) {
                            Some(start) => {
                                format!("{} elapsed", format_elapsed(engine::unix_now() - start))
                            }
                            None => "Waiting for CS2".to_string(),
                        }
                    } else {
                        format!(
                            "{} elapsed",
                            format_elapsed(engine::unix_now() - self.manual_start)
                        )
                    };
                    egui::Frame::new()
                        .fill(CARD)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(elapsed_text)
                                    .size(12.0)
                                    .color(MUTED)
                                    .monospace(),
                            );
                        });
                });

                ui.add_space(4.0);
                let avail_w = ui.available_width();
                let gap = 14.0;
                let large_w = ((avail_w - gap) * 0.60).max(170.0);
                let small_w = (avail_w - gap - large_w).max(120.0);
                let auto_large = match live_detected.and_then(|l| l.large_image.as_deref()) {
                    Some(key) => format!("Auto — {key}"),
                    None => "Auto".to_string(),
                };
                let auto_small = match live_detected.and_then(|l| l.small_image.as_deref()) {
                    Some(key) => format!("Auto — {key}"),
                    None => "Auto".to_string(),
                };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(large_w, 210.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(large_w);
                            ui.label(egui::RichText::new("Large Image").size(12.0).color(MUTED));
                            if image_option_combo(
                                ui,
                                "large_image_choice",
                                &mut self.options.large_image,
                                large_w - 6.0,
                                &auto_large,
                            ) {
                                options_edited = true;
                            }
                            ui.add_space(3.0);
                            let choice = option_image_choice(&self.options.large_image);
                            let auto_image = live_detected.and_then(|l| l.large_image.clone());
                            let auto_text = live_detected.and_then(|l| l.large_text.clone());
                            let preview_key = match &choice {
                                ImageOverride::Auto => auto_image,
                                ImageOverride::None => None,
                                ImageOverride::Key(key) => Some(key.clone()),
                            };
                            let custom = self.options.large_text.trim();
                            let hover_preview = if preview_key.is_some() {
                                if !custom.is_empty() {
                                    Some(engine::clip(custom))
                                } else if matches!(choice, ImageOverride::Auto) {
                                    auto_text.clone()
                                } else {
                                    None
                                }
                            } else {
                                None
                            };
                            let hint = if custom.is_empty() && matches!(choice, ImageOverride::Auto) {
                                match &auto_text {
                                    Some(t) => format!("Auto: {}", engine::clip_chars(t, 44)),
                                    None => "Auto (from game)".to_string(),
                                }
                            } else {
                                "Optional hover text".to_string()
                            };
                            let tex = match &preview_key {
                                Some(key) => self.texture(ui.ctx(), key),
                                None => None,
                            };
                            let size = egui::vec2(large_w - 6.0, 96.0);
                            let resp = match (&preview_key, &tex) {
                                (Some(_), Some(t)) => asset_image(ui, t, size, 10, true),
                                (Some(_), None) => image_placeholder(
                                    ui,
                                    size,
                                    10,
                                    "Preview PNG not found in assets/cs2_rpc",
                                ),
                                (None, _) => image_placeholder(ui, size, 10, "No large image"),
                            };
                            if let Some(text) = hover_preview {
                                resp.on_hover_text(text);
                            }
                            ui.add_space(2.0);
                            field_label(ui, "Large image tooltip");
                            if text_field(ui, &mut self.options.large_text, &hint).changed() {
                                options_edited = true;
                            }
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        egui::vec2(small_w, 210.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(small_w);
                            ui.label(egui::RichText::new("Small Image").size(12.0).color(MUTED));
                            if image_option_combo(
                                ui,
                                "small_image_choice",
                                &mut self.options.small_image,
                                small_w - 6.0,
                                &auto_small,
                            ) {
                                options_edited = true;
                            }
                            ui.add_space(3.0);
                            let choice = option_image_choice(&self.options.small_image);
                            let auto_image = live_detected.and_then(|l| l.small_image.clone());
                            let auto_text = live_detected.and_then(|l| l.small_text.clone());
                            let preview_key = match &choice {
                                ImageOverride::Auto => auto_image,
                                ImageOverride::None => None,
                                ImageOverride::Key(key) => Some(key.clone()),
                            };
                            let custom = self.options.small_text.trim();
                            let hover_preview = if preview_key.is_some() {
                                if !custom.is_empty() {
                                    Some(engine::clip(custom))
                                } else if matches!(choice, ImageOverride::Auto) {
                                    auto_text.clone()
                                } else {
                                    None
                                }
                            } else {
                                None
                            };
                            let hint = if custom.is_empty() && matches!(choice, ImageOverride::Auto) {
                                match &auto_text {
                                    Some(t) => format!("Auto: {}", engine::clip_chars(t, 24)),
                                    None => "Auto (from game)".to_string(),
                                }
                            } else {
                                "Optional hover text".to_string()
                            };
                            let tex = match &preview_key {
                                Some(key) => self.texture(ui.ctx(), key),
                                None => None,
                            };
                            let size = egui::vec2(84.0, 84.0);
                            let resp = match (&preview_key, &tex) {
                                (Some(_), Some(t)) => asset_image(ui, t, size, 16, false),
                                (Some(_), None) => image_placeholder(ui, size, 16, "No PNG"),
                                (None, _) => image_placeholder(ui, size, 16, "No small image"),
                            };
                            if let Some(text) = hover_preview {
                                resp.on_hover_text(text);
                            }
                            ui.add_space(2.0);
                            field_label(ui, "Small image tooltip");
                            if text_field(ui, &mut self.options.small_text, &hint).changed() {
                                options_edited = true;
                            }
                        },
                    );
                });

                ui.add_space(6.0);
                field_label(ui, "Buttons (optional, max 2)");
                let bad_url = self
                    .options
                    .buttons
                    .iter()
                    .any(|b| {
                        let url = b.url.trim();
                        !url.is_empty()
                            && !(url.starts_with("https://") || url.starts_with("http://"))
                    });
                for idx in 0..2 {
                    ui.horizontal(|ui| {
                        let total = ui.available_width();
                        let label_w = (total * 0.36 - 6.0).max(90.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_w, 34.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if text_field(
                                    ui,
                                    &mut self.options.buttons[idx].label,
                                    if idx == 0 { "Button 1 label" } else { "Button 2 label" },
                                )
                                .changed()
                                {
                                    options_edited = true;
                                }
                            },
                        );
                        ui.add_space(6.0);
                        if text_field(ui, &mut self.options.buttons[idx].url, "https://...").changed() {
                            options_edited = true;
                        }
                    });
                }
                if bad_url {
                    ui.label(
                        egui::RichText::new("Button URLs must start with http:// or https:// to show on Discord.")
                            .size(11.5)
                            .color(AMBER),
                    );
                }
            });

        if options_edited {
            actions.push(Action::EditOptions);
        }
        if text_edited {
            actions.push(Action::EditText);
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, "Test Connection").clicked() {
                    actions.push(Action::TestConnection);
                }
                ui.add_space(6.0);
                if accent_button(ui, "Sync Live Game State").clicked() {
                    actions.push(Action::SyncLive);
                }
            });
        });
    }

    fn draw_preview(&mut self, ui: &mut egui::Ui, snap: &Option<EngineSnap>) {
        ui.label(
            egui::RichText::new("Live Preview")
                .size(15.0)
                .strong()
                .color(TEXT),
        );
        ui.add_space(8.0);

        let live_active = snap.as_ref().map(|s| s.live_active).unwrap_or(false);
        let live_waiting = self.live_follow && self.engine.is_some() && !live_active;
        let preview = if self.live_follow {
            snap.as_ref()
                .filter(|s| s.live_active)
                .and_then(|s| s.live_presence.as_ref())
                .map(|live| apply_live_options(live, &self.live_options()))
        } else {
            Some(self.build_manual_presence())
        };
        let card_w = ui.available_width().min(410.0);

        egui::Frame::new()
            .fill(DISCORD_CARD)
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                ui.set_width((card_w - 32.0).max(200.0));
                ui.label(
                    egui::RichText::new("PLAYING A GAME")
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(160, 167, 178)),
                );
                ui.add_space(6.0);

                if live_waiting || preview.is_none() {
                    image_placeholder(
                        ui,
                        egui::vec2(ui.available_width(), 170.0),
                        10,
                        "Waiting for CS2 GSI data...",
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Counter-Strike 2")
                            .size(15.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Start CS2 with gamestate_integration_rpc.cfg installed. The card fills in when GSI data arrives.",
                        )
                        .size(12.0)
                        .color(MUTED),
                    );
                } else {
                    let preview = preview.as_ref().unwrap();
                    let img_w = ui.available_width();
                    let img_h = (img_w * 0.52).clamp(140.0, 190.0);
                    let large_key = preview.large_image.clone().unwrap_or_default();
                    let large_tex = self.texture(ui.ctx(), &large_key);
                    let resp = match &large_tex {
                        Some(tex) => asset_image(ui, tex, egui::vec2(img_w, img_h), 10, true),
                        None => image_placeholder(
                            ui,
                            egui::vec2(img_w, img_h),
                            10,
                            if preview.large_image.is_none() {
                                "No large image"
                            } else {
                                "Preview PNG not found"
                            },
                        ),
                    };
                    let img_rect = resp.rect;
                    if let Some(text) = &preview.large_text {
                        resp.on_hover_text(text.clone());
                    }
                    if let Some(small_key) = &preview.small_image {
                        let small_tex = self.texture(ui.ctx(), small_key.clone().as_str());
                        let badge = 56.0;
                        let badge_rect = egui::Rect::from_min_size(
                            img_rect.right_bottom() - egui::vec2(badge + 10.0, badge + 10.0),
                            egui::vec2(badge, badge),
                        );
                        match &small_tex {
                            Some(tex) => {
                                let ts = tex.size();
                                ui.put(
                                    badge_rect,
                                    egui::Image::new(egui::load::SizedTexture::new(
                                        tex.id(),
                                        egui::vec2(ts[0] as f32, ts[1] as f32),
                                    ))
                                    .fit_to_exact_size(egui::vec2(badge, badge))
                                    .corner_radius(egui::CornerRadius::same(28)),
                                );
                            }
                            None => {
                                ui.painter().rect_filled(
                                    badge_rect,
                                    egui::CornerRadius::same(28),
                                    Color32::from_rgb(28, 32, 40),
                                );
                                ui.painter().text(
                                    badge_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    engine::clip_chars(
                                        preview.small_text.as_deref().unwrap_or("?"),
                                        2,
                                    ),
                                    egui::FontId::proportional(14.0),
                                    MUTED,
                                );
                            }
                        }
                        ui.painter().rect_stroke(
                            badge_rect.expand(2.0),
                            egui::CornerRadius::same(30),
                            egui::Stroke::new(2.0_f32, DISCORD_CARD),
                            egui::StrokeKind::Outside,
                        );
                    }

                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("Counter-Strike 2")
                            .size(15.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(&preview.details)
                            .size(13.0)
                            .color(Color32::from_rgb(205, 211, 220)),
                    );
                    if let Some(state) = &preview.state {
                        ui.label(
                            egui::RichText::new(state)
                                .size(13.0)
                                .color(Color32::from_rgb(205, 211, 220)),
                        );
                    }
                    if let Some(start) = preview.start {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} elapsed",
                                format_elapsed(engine::unix_now() - start)
                            ))
                            .size(12.0)
                            .color(MUTED),
                        );
                    }
                    if !preview.buttons.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            for b in &preview.buttons {
                                preview_button(ui, &b.label);
                            }
                        });
                    }
                }

                ui.add_space(10.0);
                let sep_rect = ui.available_rect_before_wrap();
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(sep_rect.left(), sep_rect.top()),
                        egui::vec2(sep_rect.width(), 1.0),
                    ),
                    egui::CornerRadius::same(0),
                    Color32::from_rgb(52, 57, 68),
                );
                ui.add_space(8.0);
                let footer = if !self.enabled {
                    "Presence is off — turn on Active to send it."
                } else if self.live_follow {
                    "Auto-updating via CS2 Game State Integration (GSI)."
                } else {
                    "Manual presence — click Sync Live Game State to follow CS2 again."
                };
                ui.label(egui::RichText::new(footer).size(11.5).color(MUTED));
                ui.label(
                    egui::RichText::new("Update limit: 1 per 5 s · Auto-reconnect every 5 s")
                        .size(11.5)
                        .color(FAINT),
                );
            });
    }

    fn draw_modals(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.show_settings {
            let mut open = true;
            let mut cancel = false;
            egui::Window::new("Settings")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(18)),
                )
                .show(ctx, |ui| {
                    ui.set_width(360.0);
                    field_label(ui, "GSI port");
                    if text_field(ui, &mut self.settings_draft.port, "30120").changed() {
                        self.settings_error = None;
                    }
                    ui.label(
                        egui::RichText::new(
                            "The .cfg file must use the same port: http://127.0.0.1:<port>",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                    ui.add_space(8.0);
                    ui.checkbox(
                        &mut self.settings_draft.show_stats,
                        egui::RichText::new("Show KDA stats (kills / deaths / assists) in the state line")
                            .size(13.0)
                            .color(TEXT),
                    );
                    ui.checkbox(
                        &mut self.settings_draft.use_art_assets,
                        egui::RichText::new("Use map and team art assets").size(13.0).color(TEXT),
                    );
                    ui.add_space(8.0);
                    field_label(ui, "Window buttons and tray");
                    ui.checkbox(
                        &mut self.settings_draft.close_to_tray,
                        egui::RichText::new("Close button goes to the tray").size(13.0).color(TEXT),
                    );
                    ui.checkbox(
                        &mut self.settings_draft.minimize_to_tray,
                        egui::RichText::new("Minimize button goes to the tray").size(13.0).color(TEXT),
                    );
                    ui.checkbox(
                        &mut self.settings_draft.start_minimized,
                        egui::RichText::new("Open minimized").size(13.0).color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(
                            "The tray icon opens the app on click. Right-click it and pick Quit to exit.",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                    ui.label(
                        egui::RichText::new(
                            "On launch: hides to the tray when a tray option is on, else minimizes to the taskbar.",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                    ui.add_space(8.0);
                    field_label(ui, "Fallback large image key (for maps without art)");
                    text_field(ui, &mut self.settings_draft.large_image, "Leave empty for none");
                    if let Some(err) = &self.settings_error {
                        ui.label(egui::RichText::new(err).size(12.0).color(RED));
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if accent_button(ui, "Save & Apply").clicked() {
                            actions.push(Action::ApplySettings);
                        }
                        if ghost_button(ui, "Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if cancel {
                open = false;
            }
            self.show_settings = open;
        }

        if self.show_gsi {
            let mut open = true;
            egui::Window::new("GSI Setup").open(&mut open).collapsible(false).resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(18)),
                )
                .show(ctx, |ui| {
                    ui.set_width(430.0);
                    ui.label(
                        egui::RichText::new("1. Put gamestate_integration_rpc.cfg in the CS2 cfg folder")
                            .size(13.5)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(
                            "...\\steamapps\\common\\Counter-Strike Global Offensive\\game\\csgo\\cfg\\",
                        )
                        .size(12.0)
                        .color(MUTED)
                        .monospace(),
                    );
                    ui.add_space(6.0);
                    match &self.cs2_cfg_dir {
                        Some(dir) => {
                            ui.label(
                                egui::RichText::new(format!("CS2 cfg folder found: {}", dir.display()))
                                    .size(12.0)
                                    .color(GREEN),
                            );
                            let (color, status) = if self.gsi_installed {
                                (GREEN, "gamestate_integration_rpc.cfg is installed.")
                            } else if self.gsi_present {
                                (
                                    AMBER,
                                    "gamestate_integration_rpc.cfg is installed, but old (missing data blocks) or not for your current port.",
                                )
                            } else {
                                (AMBER, "gamestate_integration_rpc.cfg is not installed.")
                            };
                            ui.horizontal(|ui| {
                                dot(ui, color, 7.0);
                                ui.label(egui::RichText::new(status).size(12.5).color(TEXT));
                            });
                            ui.add_space(6.0);
                            if self.cfg_template.is_some() {
                                if accent_button(ui, "Install GSI config file").clicked() {
                                    actions.push(Action::InstallCfg);
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new(
                                        "gamestate_integration_rpc.cfg was not found next to the app.",
                                    )
                                    .size(11.5)
                                    .color(AMBER),
                                );
                            }
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(
                                    "CS2 cfg folder not found automatically. Copy the file manually from the app folder to the path above.",
                                )
                                .size(12.0)
                                .color(AMBER),
                            );
                        }
                    }
                    if let Some(msg) = &self.gsi_message {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(msg).size(12.0).color(GREEN));
                    }
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("2. Restart CS2 if it is open")
                            .size(13.5)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "CS2 sends match, player, bomb and spectator data to http://127.0.0.1:{}. You can open that address in a browser to check the status.",
                            self.config.port
                        ))
                        .size(12.0)
                        .color(MUTED),
                    );
                    ui.label(
                        egui::RichText::new(
                            "After you install or update the cfg, restart CS2. Without a restart, CS2 sends only the old fields (no HP, weapon, bomb or player state).",
                        )
                        .size(11.5)
                        .color(FAINT),
                    );
                    if self.config.port != engine::DEFAULT_PORT {
                        ui.label(
                            egui::RichText::new(format!(
                                "Your port is {}: use Install above, or change the uri line in the .cfg file to port {}.",
                                self.config.port, self.config.port
                            ))
                            .size(11.5)
                            .color(AMBER),
                        );
                    }
                });
            self.show_gsi = open;
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((message, at)) = &self.toast else {
            return;
        };
        if at.elapsed() > Duration::from_millis(4500) {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::new("toast"))
            .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -18.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(28, 32, 40))
                    .stroke(egui::Stroke::new(1.0_f32, ACCENT))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(message).size(12.5).color(TEXT));
                    });
            });
    }
}

/// A Windows-style title bar button: 0 = minimize, 1 = maximize/restore,
/// 2 = close.
fn window_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    kind: u8,
    restore: bool,
) -> egui::Response {
    let resp = ui.interact(rect, id, egui::Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let close = kind == 2;
    let fill = if close && (hovered || pressed) {
        if pressed {
            Color32::from_rgb(150, 30, 22)
        } else {
            Color32::from_rgb(196, 43, 28)
        }
    } else if hovered || pressed {
        if pressed {
            Color32::from_rgb(52, 58, 68)
        } else {
            Color32::from_rgb(38, 43, 52)
        }
    } else {
        PANEL
    };
    let painter = ui.painter().clone();
    if hovered || pressed {
        painter.rect_filled(rect, egui::CornerRadius::same(0), fill);
    }
    let fg = if close && (hovered || pressed) {
        Color32::WHITE
    } else {
        TEXT
    };
    let stroke = egui::Stroke::new(1.3_f32, fg);
    let c = rect.center();
    match kind {
        0 => {
            painter.line_segment(
                [egui::pos2(c.x - 5.0, c.y), egui::pos2(c.x + 5.0, c.y)],
                stroke,
            );
        }
        1 if restore => {
            let back =
                egui::Rect::from_min_size(egui::pos2(c.x - 2.0, c.y - 5.0), egui::vec2(7.0, 7.0));
            let front =
                egui::Rect::from_min_size(egui::pos2(c.x - 5.0, c.y - 2.0), egui::vec2(7.0, 7.0));
            painter.rect_stroke(
                back,
                egui::CornerRadius::same(0),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(front, egui::CornerRadius::same(0), fill);
            painter.rect_stroke(
                front,
                egui::CornerRadius::same(0),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        1 => {
            let r = egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0));
            painter.rect_stroke(
                r,
                egui::CornerRadius::same(0),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        _ => {
            painter.line_segment(
                [
                    egui::pos2(c.x - 4.5, c.y - 4.5),
                    egui::pos2(c.x + 4.5, c.y + 4.5),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 4.5, c.y - 4.5),
                    egui::pos2(c.x - 4.5, c.y + 4.5),
                ],
                stroke,
            );
        }
    }
    resp
}

fn status_pill(ui: &mut egui::Ui, connected: bool, last_error: Option<String>) {
    let (bg, fg, label) = if connected {
        (
            Color32::from_rgb(18, 43, 33),
            GREEN,
            "Connected to Discord (IPC-0)",
        )
    } else {
        (Color32::from_rgb(45, 36, 18), AMBER, "Waiting for Discord")
    };
    let font = egui::FontId::proportional(12.5);
    let text_w = ui.fonts(|f| {
        f.layout_no_wrap(label.to_string(), font.clone(), fg)
            .size()
            .x
    });
    let width = text_w + 12.0 + 8.0 + 6.0 + 12.0 + 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, egui::CornerRadius::same(16), bg);
    painter.circle_filled(egui::pos2(rect.left() + 16.0, rect.center().y), 4.0, fg);
    painter.text(
        egui::pos2(rect.left() + 28.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    if let Some(err) = last_error {
        resp.on_hover_text(err);
    }
}

fn cs2_detect_widget(ui: &mut egui::Ui, live_active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(170.0, 36.0), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.text(
        egui::pos2(rect.left(), rect.top() + 3.0),
        egui::Align2::LEFT_TOP,
        "Auto-Detect CS2",
        egui::FontId::proportional(11.0),
        MUTED,
    );
    let (color, text) = if live_active {
        (GREEN, "Game Running (GSI)")
    } else {
        (FAINT, "Waiting for CS2")
    };
    painter.circle_filled(egui::pos2(rect.left() + 4.0, rect.top() + 23.0), 3.5, color);
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.top() + 23.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(12.5),
        Color32::from_rgb(205, 210, 220),
    );
    resp
}

fn setup_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = FIELD;
    visuals.faint_bg_color = CARD;
    visuals.window_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, TEXT);
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    visuals.widgets.inactive.bg_fill = CARD;
    visuals.widgets.inactive.weak_bg_fill = CARD;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 43, 52);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(38, 43, 52);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(70, 78, 92));
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    visuals.widgets.active.bg_fill = Color32::from_rgb(46, 52, 63);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(46, 52, 63);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    visuals.widgets.open.bg_fill = CARD;
    visuals.widgets.open.weak_bg_fill = CARD;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.window_margin = egui::Margin::same(16);
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(13.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
    ctx.set_style(style);
}

impl eframe::App for RpcApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(250));
        tray::watch_main_window(&self.instance_key);

        // Close button (Alt+F4, taskbar close): hide to the tray when enabled,
        // unless the tray menu itself asked the app to quit.
        if ctx.input(|i| i.viewport().close_requested())
            && !tray::quit_requested()
            && self.config.close_to_tray
            && self.ensure_tray()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray::hide_main_window();
        }

        if self.last_mem_check.elapsed() > Duration::from_secs(2) {
            self.memory_mb = memory_mb();
            self.last_mem_check = Instant::now();
        }

        self.poll_route(ctx);
        let snap = self.snapshot();
        if self.live_follow {
            let live_options = self.live_options();
            if let Some(s) = &snap {
                if s.live_follow && s.live_active {
                    if let Some(live) = &s.live_presence {
                        // Details and State show what CS2 detects, with the picked parts.
                        let shown = apply_live_options(live, &live_options);
                        if self.manual_details != shown.details {
                            self.manual_details = shown.details.clone();
                        }
                        let state = shown.state.clone().unwrap_or_default();
                        if self.manual_state != state {
                            self.manual_state = state;
                        }
                    }
                }
            }
        }

        let mut actions: Vec<Action> = Vec::new();
        self.draw_top_bar(ctx, &snap, &mut actions);
        self.draw_sidebar(ctx, &snap);
        self.draw_central(ctx, &snap, &mut actions);
        self.draw_modals(ctx, &mut actions);
        self.process_actions(actions);
        self.draw_toast(ctx);
        self.handle_resize_edges(ctx);
    }
}

impl Drop for RpcApp {
    fn drop(&mut self) {
        // Stops the tray thread and removes the tray icon.
        self.tray = None;
    }
}

fn app_icon() -> std::sync::Arc<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            std::sync::Arc::new(egui::IconData {
                rgba: rgba.as_raw().clone(),
                width: rgba.width(),
                height: rgba.height(),
            })
        }
        Err(_) => std::sync::Arc::new(egui::IconData {
            rgba: vec![0, 0, 0, 0],
            width: 1,
            height: 1,
        }),
    }
}

/// Finds the config file: the path argument, else `config.json` in the
/// current folder, else `config.json` next to the exe, else `config.json`
/// in the current folder.
fn resolve_config_path() -> PathBuf {
    let cwd_cfg = PathBuf::from("config.json");
    if let Some(arg) = std::env::args().nth(1) {
        return PathBuf::from(arg);
    }
    if cwd_cfg.exists() {
        return cwd_cfg;
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        let next_to_exe = dir.join("config.json");
        if next_to_exe.exists() {
            return next_to_exe;
        }
    }
    cwd_cfg
}

/// Makes a stable key for a config file, so a start from the project folder
/// and a start with the file path as argument find the same running copy.
/// It names the single-instance mutex and the window property.
fn instance_key(config_path: &Path) -> String {
    let full = fs::canonicalize(config_path).unwrap_or_else(|_| {
        if config_path.is_absolute() {
            config_path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_default()
                .join(config_path)
        }
    });
    // FNV-1a hash of the lowercased path: Windows paths ignore case, and
    // the hash is short and has no path characters.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in full.to_string_lossy().to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn main() -> eframe::Result {
    // Elevated helper mode: apply firewall rules from a plan file, then exit.
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--apply-route-plan" {
        std::process::exit(route::run_apply_plan_cli(Path::new(&args[2])));
    }
    // One RustRPC per config file: a second start opens the window of the
    // running copy instead of failing on the busy port. The key is the
    // config file, so this also holds after a port change in Settings.
    let config_path = resolve_config_path();
    let key = instance_key(&config_path);
    let mut instance = tray::claim_instance(&key);
    if instance.is_none() {
        if tray::show_running_instance(&key) {
            return Ok(());
        }
        // No window appeared: the running copy may be exiting. Take the
        // slot if it is free now and start normally.
        instance = tray::claim_instance(&key);
    }
    let _instance = instance;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_decorations(false)
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([1120.0, 720.0])
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "RustRPC",
        options,
        Box::new(move |cc| Ok(Box::new(RpcApp::new(cc, key)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_key_is_stable_for_a_config_path() {
        let path = std::env::temp_dir().join("rustrpc_instance_key_test.json");
        fs::write(&path, "{}").unwrap();
        let key = instance_key(&path);
        assert_eq!(key.len(), 16);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(key, instance_key(&path));
        // The same file written with a "." folder part gives the same key.
        let dotted = std::env::temp_dir()
            .join(".")
            .join("rustrpc_instance_key_test.json");
        assert_eq!(key, instance_key(&dotted));
        // A missing config file still gives a stable key, different from
        // the existing file.
        let missing = std::env::temp_dir().join("rustrpc_missing_key_test.json");
        let _ = fs::remove_file(&missing);
        assert_eq!(instance_key(&missing), instance_key(&missing));
        assert_ne!(key, instance_key(&missing));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn embedded_logos_load_as_256px_textures() {
        let ctx = egui::Context::default();
        for (name, bytes) in [
            (
                "logo_app",
                &include_bytes!("../assets/logos/rustrpc-app.png")[..],
            ),
            (
                "logo_rpc",
                &include_bytes!("../assets/logos/rpc-presence.png")[..],
            ),
            (
                "logo_route",
                &include_bytes!("../assets/logos/route-options.png")[..],
            ),
        ] {
            let tex = load_logo(&ctx, name, bytes);
            assert_eq!(tex.size(), [256, 256], "{name}");
        }
    }

    #[test]
    fn option_buttons_and_image_choices() {
        let buttons = [
            ButtonForm {
                label: "  Watch   the  match  ".into(),
                url: "https://example.com/watch".into(),
            },
            ButtonForm {
                label: "Bad".into(),
                url: "not-a-url".into(),
            },
        ];
        let out = option_buttons(&buttons);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].label, "Watch the match");
        assert_eq!(out[0].url, "https://example.com/watch");

        assert_eq!(
            option_image_choice(" DE_Mirage "),
            ImageOverride::Key("de_mirage".into())
        );
        assert_eq!(option_image_choice(""), ImageOverride::Auto);
        assert_eq!(option_image_choice("none"), ImageOverride::None);
    }

    #[test]
    fn options_roundtrip() {
        let options = Options {
            show_timer: false,
            large_image: "none".into(),
            small_image: "none".into(),
            large_text: "Hover".into(),
            buttons: [
                ButtonForm {
                    label: "Watch".into(),
                    url: "https://example.com".into(),
                },
                ButtonForm::default(),
            ],
            ..Options::default()
        };
        let path = std::env::temp_dir().join("cs2_rpc_test_options.json");
        save_options(&path, &options).unwrap();
        assert_eq!(load_options(&path), options);
        let _ = fs::remove_file(path);
        // Missing or bad files fall back to the defaults.
        assert_eq!(
            load_options(Path::new("missing_options.json")),
            Options::default()
        );
        let bad = std::env::temp_dir().join("cs2_rpc_test_bad_options.json");
        fs::write(&bad, "not json").unwrap();
        assert_eq!(load_options(&bad), Options::default());
        let _ = fs::remove_file(bad);
    }

    #[test]
    fn route_code_helpers() {
        assert!(same_codes(&[], &[]));
        assert!(same_codes(
            &["fra".to_string(), "atl".to_string()],
            &["atl".to_string(), "fra".to_string(), "fra".to_string()]
        ));
        assert!(!same_codes(&["fra".to_string()], &[]));
        assert_eq!(ping_color(10), GREEN);
        assert_eq!(ping_color(80), AMBER);
        assert_eq!(ping_color(200), RED);

        // Ping comparison beside the other measurement.
        assert_eq!(ping_compare(Some(38), None, "VPN"), None);
        assert_eq!(ping_compare(None, None, "VPN"), None);
        let (text, color) = ping_compare(Some(55), Some(38), "Direct").unwrap();
        assert_eq!(text, "Direct 38 ms (+17)");
        assert_eq!(color, RED);
        let (text, color) = ping_compare(Some(38), Some(55), "VPN").unwrap();
        assert_eq!(text, "VPN 55 ms (-17)");
        assert_eq!(color, GREEN);
        let (text, color) = ping_compare(Some(38), Some(39), "VPN").unwrap();
        assert_eq!(text, "VPN 39 ms (-1)");
        assert_eq!(color, MUTED);
        let (text, color) = ping_compare(None, Some(50), "Direct").unwrap();
        assert_eq!(text, "Direct 50 ms");
        assert_eq!(color, FAINT);

        // NordVPN status text with a known, auto or unknown requested location.
        assert_eq!(
            vpn_connected_label("NordLynx", None),
            "Connected · NordLynx"
        );
        assert_eq!(
            vpn_connected_label("NordLynx", Some("")),
            "Connected · NordLynx · NordVPN picked the server"
        );
        assert_eq!(
            vpn_connected_label("OpenVPN", Some("United States")),
            "Connected · OpenVPN · asked for United States"
        );
    }

    #[test]
    fn elapsed_format() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(2058), "34:18");
        assert_eq!(format_elapsed(3725), "1:02:05");
    }

    #[test]
    fn options_parts_are_backward_compatible() {
        let path = std::env::temp_dir().join("cs2_rpc_test_options_parts.json");
        // An old options.json has no parts keys: both stay on the defaults.
        fs::write(
            &path,
            r#"{"show_timer":true,"large_image":"","large_text":"","small_image":"","small_text":"","buttons":[{"label":"","url":""},{"label":"","url":""}]}"#,
        )
        .unwrap();
        let old = load_options(&path);
        assert_eq!(old.details_parts, None);
        assert_eq!(old.state_parts, None);

        let mut options = Options::default();
        options.state_parts = Some(vec!["health".into(), "weapon".into()]);
        save_options(&path, &options).unwrap();
        let loaded = load_options(&path);
        assert_eq!(loaded, options);
        assert_eq!(
            loaded.state_parts,
            Some(vec!["health".to_string(), "weapon".to_string()])
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn part_pick_helpers() {
        let mut details = None;
        // None shows the default parts.
        assert_eq!(
            selected_parts(&details, engine::CardLine::Details),
            engine::default_parts(engine::CardLine::Details)
        );
        // Turning one part off stores an explicit list.
        set_part(&mut details, engine::CardLine::Details, "round", false);
        let picked = selected_parts(&details, engine::CardLine::Details);
        assert!(!picked.iter().any(|id| id == "round"));
        assert!(picked.iter().any(|id| id == "map"));
        assert!(picked.iter().any(|id| id == "score"));
        // Turning it on again adds it back.
        set_part(&mut details, engine::CardLine::Details, "round", true);
        assert!(selected_parts(&details, engine::CardLine::Details)
            .iter()
            .any(|id| id == "round"));
        // All / None / Default.
        set_all_parts(&mut details, engine::CardLine::Details, 2);
        assert_eq!(details, Some(Vec::new()));
        set_all_parts(&mut details, engine::CardLine::Details, 0);
        let all = selected_parts(&details, engine::CardLine::Details);
        assert_eq!(
            all.len(),
            engine::PART_SPECS
                .iter()
                .filter(|spec| spec.line == engine::CardLine::Details)
                .count()
        );
        assert!(all.iter().any(|id| id == "team_names"));
        set_all_parts(&mut details, engine::CardLine::Details, 1);
        assert_eq!(details, None);
    }

    #[test]
    fn gsi_cfg_has_every_required_block_and_port() {
        let template = include_str!("../gamestate_integration_rpc.cfg");
        assert!(cfg_is_current(template, 30120));
        assert!(!cfg_is_current(template, 30121));
        // The older short cfg (5 blocks) is reported as not current.
        let old = r#""uri" "http://127.0.0.1:30120"
            "data" { "provider" "1" "map" "1" "round" "1" "player_id" "1" "player_match_stats" "1" }"#;
        assert!(!cfg_is_current(old, 30120));
        // Missing one new block is enough to report it.
        let without_weapons = template.replace("\"player_weapons\"", "\"something_else\"");
        assert!(!cfg_is_current(&without_weapons, 30120));
    }
}
