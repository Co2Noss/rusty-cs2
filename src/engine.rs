//! Core engine: config, GSI HTTP server, CS2 -> presence rules and the
//! Discord IPC worker. The GUI in `main.rs` drives this module.
//!
//! CS2 sends match data to a local HTTP endpoint that you enable with a
//! gamestate_integration_*.cfg file. This app reads that data and sets your
//! Discord Rich Presence. It never touches the CS2 process: no memory reads,
//! no injection, no hooks.

use discord_rich_presence::{activity, DiscordIpc, DiscordIpcClient};
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 30120;
pub const MIN_UPDATE_GAP: Duration = Duration::from_secs(5); // Discord allows about 5 updates per 20 s.
pub const IDLE_CLEAR_AFTER: Duration = Duration::from_secs(35); // CS2 sends a heartbeat every 10 s.
const RECONNECT_DELAY: Duration = Duration::from_secs(5);
const SHUTDOWN_WAIT: Duration = Duration::from_millis(600);
pub const MAX_TEXT: usize = 128;
pub const MAX_BUTTON_LABEL: usize = 32;
const MAX_BODY: usize = 1_000_000;

pub const MAP_ASSETS: [&str; 8] = [
    "de_mirage",
    "de_inferno",
    "de_dust2",
    "de_nuke",
    "de_ancient",
    "de_anubis",
    "de_vertigo",
    "rush_001",
];
pub const UI_ASSETS: [&str; 5] = ["cs2_menu", "team_ct", "team_t", "team_spec", "mode_premier"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub discord_client_id: String,
    pub port: u16,
    pub show_stats: bool,
    pub use_art_assets: bool,
    pub large_image: String,
    /// The close button (and Alt+F4) hides the window to the tray.
    pub close_to_tray: bool,
    /// The minimize button hides the window to the tray.
    pub minimize_to_tray: bool,
    /// The app starts minimized (to the tray when a tray option is on).
    pub start_minimized: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            discord_client_id: String::new(),
            port: DEFAULT_PORT,
            show_stats: true,
            use_art_assets: true,
            large_image: String::new(),
            close_to_tray: false,
            minimize_to_tray: false,
            start_minimized: false,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        let id = self.discord_client_id.trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(
                "Set the Discord Application ID to the number from https://discord.com/developers/applications"
                    .to_string(),
            );
        }
        if self.port == 0 {
            return Err("Port must be between 1 and 65535.".to_string());
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let value = serde_json::json!({
            "discord_client_id": self.discord_client_id.trim(),
            "port": self.port,
            "show_stats": self.show_stats,
            "use_art_assets": self.use_art_assets,
            "large_image": self.large_image.trim(),
            "close_to_tray": self.close_to_tray,
            "minimize_to_tray": self.minimize_to_tray,
            "start_minimized": self.start_minimized,
        });
        let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())? + "\n";
        fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }
}

/// Reads config.json without failing on a placeholder or bad values. Returns
/// the parsed config (defaults for missing parts) and an error message if the
/// config is not ready to use yet.
pub fn load_config_lenient(path: &Path) -> (Config, Option<String>) {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) => {
            return (
                Config::default(),
                Some(format!("Config file not found: {} ({e})", path.display())),
            )
        }
    };
    let value: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return (
                Config::default(),
                Some(format!(
                    "Config file is not valid JSON: {} ({e})",
                    path.display()
                )),
            )
        }
    };
    let Some(obj) = value.as_object() else {
        return (
            Config::default(),
            Some(format!(
                "Config file must contain a JSON object: {}",
                path.display()
            )),
        );
    };

    let client_id = match obj.get("discord_client_id") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let mut error: Option<String> = None;
    let port = match obj.get("port") {
        None => DEFAULT_PORT,
        Some(v) => match v.as_u64() {
            Some(p) if (1..=65535).contains(&p) => p as u16,
            _ => {
                error =
                    Some("\"port\" in config.json must be a number between 1 and 65535.".into());
                DEFAULT_PORT
            }
        },
    };
    let show_stats = obj
        .get("show_stats")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let use_art_assets = obj
        .get("use_art_assets")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let large_image = obj
        .get("large_image")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let close_to_tray = obj
        .get("close_to_tray")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let minimize_to_tray = obj
        .get("minimize_to_tray")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let start_minimized = obj
        .get("start_minimized")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let config = Config {
        discord_client_id: client_id,
        port,
        show_stats,
        use_art_assets,
        large_image,
        close_to_tray,
        minimize_to_tray,
        start_minimized,
    };
    if error.is_none() {
        if let Err(e) = config.validate() {
            error = Some(e);
        }
    }
    (config, error)
}

#[allow(dead_code)] // used by the tests; the GUI uses load_config_lenient
pub fn load_config(path: &Path) -> Result<Config, String> {
    let (config, error) = load_config_lenient(path);
    match error {
        Some(e) => Err(e),
        None => Ok(config),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonInfo {
    pub label: String,
    pub url: String,
}

/// One selectable piece of card text. The id is stored in options.json
/// (`details_parts` / `state_parts`); the text is the current value from CS2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardPart {
    pub id: &'static str,
    pub text: String,
}

/// The two text lines of a Discord Rich Presence card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardLine {
    Details,
    State,
}

/// Describes one selectable card part for the GUI picker.
#[derive(Clone, Copy, Debug)]
pub struct PartSpec {
    pub id: &'static str,
    pub line: CardLine,
    pub label: &'static str,
    pub hint: &'static str,
    pub default_on: bool,
    pub needs_spectator: bool,
}

/// Every card part the app can show, in display order per line.
pub const PART_SPECS: &[PartSpec] = &[
    PartSpec { id: "map", line: CardLine::Details, label: "Map name", hint: "Map name from CS2. Also picks the map art.", default_on: true, needs_spectator: false },
    PartSpec { id: "round", line: CardLine::Details, label: "Round number", hint: "Current round, for example Round 14. Hidden in warmup and game over.", default_on: true, needs_spectator: false },
    PartSpec { id: "score", line: CardLine::Details, label: "Team score", hint: "Round score: CT on the left, T on the right.", default_on: true, needs_spectator: false },
    PartSpec { id: "team_names", line: CardLine::Details, label: "Team names and flags", hint: "Custom team names and country flags, when CS2 sends them.", default_on: false, needs_spectator: false },
    PartSpec { id: "series", line: CardLine::Details, label: "Series score", hint: "Maps won in the series (matches_won_this_series), when above 0.", default_on: false, needs_spectator: false },
    PartSpec { id: "timeouts", line: CardLine::Details, label: "Timeouts left", hint: "Tactical timeouts left for each team, when above 0.", default_on: false, needs_spectator: false },
    PartSpec { id: "spectated", line: CardLine::State, label: "Spectated player", hint: "The player you watch in spectator or GOTV mode.", default_on: true, needs_spectator: true },
    PartSpec { id: "side", line: CardLine::State, label: "Side", hint: "CT or T. In spectator mode, the side of the player you watch.", default_on: true, needs_spectator: false },
    PartSpec { id: "mode", line: CardLine::State, label: "Game mode", hint: "Premier, Competitive, Wingman, and so on.", default_on: true, needs_spectator: false },
    PartSpec { id: "phase", line: CardLine::State, label: "Round phase", hint: "Live, Freeze time, Round over, and so on.", default_on: true, needs_spectator: false },
    PartSpec { id: "round_winner", line: CardLine::State, label: "Round winner", hint: "CT or T win the round, when a round ends.", default_on: true, needs_spectator: false },
    PartSpec { id: "bomb", line: CardLine::State, label: "Bomb state", hint: "Bomb planted, defused or exploded. Adds the timer and carrier when spectator data is available.", default_on: true, needs_spectator: false },
    PartSpec { id: "health", line: CardLine::State, label: "Health (HP)", hint: "HP while alive, or Dead when a live round has no health data.", default_on: true, needs_spectator: false },
    PartSpec { id: "armor", line: CardLine::State, label: "Armor and helmet", hint: "Armor value and helmet from player_state.", default_on: false, needs_spectator: false },
    PartSpec { id: "kit", line: CardLine::State, label: "Defuse kit", hint: "Shows Defuse kit when you carry one.", default_on: false, needs_spectator: false },
    PartSpec { id: "weapon", line: CardLine::State, label: "Active weapon", hint: "The weapon in your hands, for example AK-47.", default_on: true, needs_spectator: false },
    PartSpec { id: "ammo", line: CardLine::State, label: "Ammo", hint: "Clip and reserve ammo of the active weapon.", default_on: false, needs_spectator: false },
    PartSpec { id: "round_kills", line: CardLine::State, label: "Kills this round", hint: "Kills in the current round, when above 0. Adds headshots.", default_on: false, needs_spectator: false },
    PartSpec { id: "round_damage", line: CardLine::State, label: "Damage this round", hint: "Damage dealt in the current round, when above 0.", default_on: false, needs_spectator: false },
    PartSpec { id: "kda", line: CardLine::State, label: "Match KDA", hint: "Kills / deaths / assists. Also needs Show KDA stats in Settings.", default_on: true, needs_spectator: false },
    PartSpec { id: "mvp", line: CardLine::State, label: "MVP count", hint: "Round MVPs this match, when above 0.", default_on: true, needs_spectator: false },
    PartSpec { id: "match_score", line: CardLine::State, label: "Match score", hint: "Score points from player_match_stats, when above 0.", default_on: false, needs_spectator: false },
    PartSpec { id: "money", line: CardLine::State, label: "Money", hint: "Cash on hand from player_state.", default_on: false, needs_spectator: false },
    PartSpec { id: "equip", line: CardLine::State, label: "Equipment value", hint: "Value of your gear this round, when above 0.", default_on: false, needs_spectator: false },
    PartSpec { id: "time_left", line: CardLine::State, label: "Phase timer", hint: "Time left in the current phase. Needs phase_countdowns (spectator or GOTV).", default_on: false, needs_spectator: true },
    PartSpec { id: "round_history", line: CardLine::State, label: "Round history", hint: "Winners of the last 5 rounds from map.round_wins.", default_on: false, needs_spectator: false },
    PartSpec { id: "tournament", line: CardLine::State, label: "Tournament event", hint: "Event and stage names from tournamentdraft.", default_on: false, needs_spectator: false },
];

/// The default checked part ids for one line.
pub fn default_parts(line: CardLine) -> Vec<String> {
    PART_SPECS
        .iter()
        .filter(|spec| spec.line == line && spec.default_on)
        .map(|spec| spec.id.to_string())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presence {
    pub details: String,
    pub state: Option<String>,
    pub start: Option<i64>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
    pub buttons: Vec<ButtonInfo>,
    /// Text parts for the Details line, in display order (live GSI only).
    pub details_parts: Vec<CardPart>,
    /// Text parts for the State line, in display order (live GSI only).
    pub state_parts: Vec<CardPart>,
}

impl Presence {
    pub fn label(&self) -> String {
        match &self.state {
            Some(state) => format!("{} | {}", self.details, state),
            None => self.details.clone(),
        }
    }
}

/// How a live (auto-detected) image should be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageOverride {
    /// Use the image CS2 GSI selects (map art, team badge).
    Auto,
    /// Show no image.
    None,
    /// Show this asset key instead of the detected one.
    Key(String),
}

/// Display options that the GUI applies on top of the auto-detected presence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveOptions {
    pub show_timer: bool,
    pub large_image: ImageOverride,
    /// Empty = keep the detected tooltip for auto images.
    pub large_text: String,
    pub small_image: ImageOverride,
    pub small_text: String,
    pub buttons: Vec<ButtonInfo>,
    /// None = default parts. Some(ids) = show only these parts, in card order.
    pub details_parts: Option<Vec<String>>,
    /// None = default parts. Some(ids) = show only these parts, in card order.
    pub state_parts: Option<Vec<String>>,
}

impl Default for LiveOptions {
    fn default() -> Self {
        LiveOptions {
            show_timer: true,
            large_image: ImageOverride::Auto,
            large_text: String::new(),
            small_image: ImageOverride::Auto,
            small_text: String::new(),
            buttons: Vec::new(),
            details_parts: None,
            state_parts: None,
        }
    }
}

/// Merges the detected presence (details, state, timer, map art, team badge)
/// with the user's display options. Details and state always stay detected.
pub fn apply_live_options(detected: &Presence, options: &LiveOptions) -> Presence {
    fn resolve(
        choice: &ImageOverride,
        auto_image: &Option<String>,
        auto_text: &Option<String>,
        custom_text: &str,
    ) -> (Option<String>, Option<String>) {
        let custom = custom_text.trim();
        match choice {
            ImageOverride::Auto => {
                let image = auto_image.clone();
                let text = if image.is_some() {
                    if custom.is_empty() {
                        auto_text.clone()
                    } else {
                        Some(clip(custom))
                    }
                } else {
                    None
                };
                (image, text)
            }
            ImageOverride::None => (None, None),
            ImageOverride::Key(key) => {
                let text = if custom.is_empty() {
                    None
                } else {
                    Some(clip(custom))
                };
                (Some(key.clone()), text)
            }
        }
    }

    let (large_image, large_text) = resolve(
        &options.large_image,
        &detected.large_image,
        &detected.large_text,
        &options.large_text,
    );
    let (mut small_image, mut small_text) = resolve(
        &options.small_image,
        &detected.small_image,
        &detected.small_text,
        &options.small_text,
    );
    if large_image.is_none() {
        small_image = None;
    }
    if small_image.is_none() {
        small_text = None;
    }

    let buttons = options
        .buttons
        .iter()
        .filter(|b| {
            !b.label.trim().is_empty()
                && (b.url.starts_with("https://") || b.url.starts_with("http://"))
        })
        .take(2)
        .map(|b| ButtonInfo {
            label: clip_chars(&b.label, MAX_BUTTON_LABEL),
            url: b.url.clone(),
        })
        .collect();

    let (details, state) = compose_detected_lines(detected, options);
    Presence {
        details,
        state,
        start: if options.show_timer {
            detected.start
        } else {
            None
        },
        large_image,
        large_text,
        small_image,
        small_text,
        buttons,
        // Only the composed text goes to Discord; the parts stay on the
        // detected presence so unchanged text does not cause a new update.
        details_parts: Vec::new(),
        state_parts: Vec::new(),
    }
}

/// Joins the checked part texts in card order.
fn join_selected(parts: &[CardPart], selected: &[String]) -> String {
    parts
        .iter()
        .filter(|part| selected.iter().any(|id| id == part.id))
        .map(|part| part.text.as_str())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Details and State for the live card. `None` part picks keep the detected
/// default text. A manual presence has no parts, so its text stays as given.
fn compose_detected_lines(detected: &Presence, options: &LiveOptions) -> (String, Option<String>) {
    let details = match &options.details_parts {
        Some(selected) if !detected.details_parts.is_empty() => {
            let text = join_selected(&detected.details_parts, selected);
            if text.is_empty() {
                "Counter-Strike 2".to_string()
            } else {
                clip(&text)
            }
        }
        _ => detected.details.clone(),
    };
    let state = match &options.state_parts {
        Some(selected) if !detected.state_parts.is_empty() => {
            let text = join_selected(&detected.state_parts, selected);
            if text.is_empty() {
                None
            } else {
                Some(clip(&text))
            }
        }
        _ => detected.state.clone(),
    };
    (details, state)
}

pub struct PresenceState {
    large_image: String,
    show_stats: bool,
    use_art_assets: bool,
    map_name: Option<String>,
    started_at: Option<i64>,
    /// True after CS2 has sent a player.state block in this session, so a
    /// missing state means the player is dead, not that the cfg is old.
    saw_state: bool,
}

impl PresenceState {
    pub fn new(large_image: String, show_stats: bool, use_art_assets: bool) -> Self {
        PresenceState {
            large_image,
            show_stats,
            use_art_assets,
            map_name: None,
            started_at: None,
            saw_state: false,
        }
    }

    pub fn set_options(&mut self, show_stats: bool, use_art_assets: bool, large_image: String) {
        self.show_stats = show_stats;
        self.use_art_assets = use_art_assets;
        self.large_image = large_image;
    }

    pub fn reset(&mut self) {
        self.map_name = None;
        self.started_at = None;
        self.saw_state = false;
    }

    pub fn from_gsi(&mut self, data: &Value) -> Presence {
        let map_info = object_at(data, "map");
        let round_info = object_at(data, "round");
        let player = object_at(data, "player");
        let bomb_info = object_at(data, "bomb");
        let countdowns = object_at(data, "phase_countdowns");
        let allplayers = object_at(data, "allplayers")
            .filter(|v| v.as_object().map(|o| !o.is_empty()).unwrap_or(false));

        let map_name = str_at(map_info, "name").unwrap_or("").to_string();
        let display_name = display_map_name(&map_name);
        if self.map_name.as_deref() != Some(map_name.as_str()) {
            self.started_at = if map_name.is_empty() {
                None
            } else {
                Some(unix_now())
            };
            self.map_name = Some(map_name.clone());
        }

        // Spectator / GOTV: `allplayers` holds the players you can watch and
        // `player.spectarget` is the SteamID (or "free") you watch now.
        let spectarget = str_at(player, "spectarget")
            .unwrap_or("")
            .trim()
            .to_string();
        let spectating = allplayers.is_some() && !spectarget.is_empty();
        let observed = if spectating && spectarget != "free" {
            allplayers
                .and_then(|a| a.get(&spectarget))
                .filter(|v| v.is_object())
        } else {
            None
        };
        // When the watched SteamID is not in `allplayers`, some GSI builds
        // put the watched player in the raw `player` block instead. Use it
        // only when its steamid matches the target, never the observer.
        let target = observed.or_else(|| {
            let raw_is_target = !spectarget.is_empty()
                && str_at(player, "steamid")
                    .map(|id| id.trim() == spectarget)
                    .unwrap_or(false);
            if spectating && spectarget != "free" && raw_is_target {
                player
            } else {
                None
            }
        });
        // The player the card describes: the watched player in spectator mode,
        // else the local player.
        let focus = target.or(player);
        let focus_state = child_at(focus, "state");
        let focus_activity = str_at(focus, "activity").unwrap_or("");
        let any_allplayers_state = allplayers
            .and_then(|a| a.as_object())
            .map(|o| o.values().any(|p| child_at(Some(p), "state").is_some()))
            .unwrap_or(false);
        if child_at(player, "state").is_some() || any_allplayers_state {
            self.saw_state = true;
        }

        let map_phase = str_at(map_info, "phase").unwrap_or("").to_lowercase();
        let phase_raw = str_at(round_info, "phase")
            .or_else(|| str_at(map_info, "phase"))
            .unwrap_or("")
            .to_lowercase();
        let mode = str_at(map_info, "mode").unwrap_or("").to_lowercase();
        let map_key = map_name.to_lowercase();

        // Your side. In spectator mode this is the side of the player you watch.
        let side = str_at(focus, "team")
            .filter(|t| *t == "CT" || *t == "T")
            .or_else(|| str_at(player, "team").filter(|t| *t == "CT" || *t == "T"));

        let team_ct = child_at(map_info, "team_ct");
        let team_t = child_at(map_info, "team_t");
        let ct_score = num_at(team_ct, "score");
        let t_score = num_at(team_t, "score");
        let ct_raw_name = str_at(team_ct, "name").unwrap_or("").trim();
        let t_raw_name = str_at(team_t, "name").unwrap_or("").trim();
        let ct_flag = str_at(team_ct, "flag").unwrap_or("").trim();
        let t_flag = str_at(team_t, "flag").unwrap_or("").trim();
        let ct_custom = !ct_flag.is_empty()
            || (!ct_raw_name.is_empty() && !ct_raw_name.eq_ignore_ascii_case("CT"));
        let t_custom =
            !t_flag.is_empty() || (!t_raw_name.is_empty() && !t_raw_name.eq_ignore_ascii_case("T"));
        let ct_name = if !ct_raw_name.is_empty() && !ct_raw_name.eq_ignore_ascii_case("CT") {
            ct_raw_name
        } else {
            "CT"
        };
        let t_name = if !t_raw_name.is_empty() && !t_raw_name.eq_ignore_ascii_case("T") {
            t_raw_name
        } else {
            "T"
        };
        let ct_tag = if ct_flag.is_empty() {
            ct_name.to_string()
        } else {
            format!("{ct_name} ({ct_flag})")
        };
        let t_tag = if t_flag.is_empty() {
            t_name.to_string()
        } else {
            format!("{t_name} ({t_flag})")
        };

        // ---- Details line parts ----
        let mut detail_defs: Vec<(&'static str, String)> = Vec::new();
        if !map_name.is_empty() {
            detail_defs.push(("map", display_name.to_string()));
            // map.round counts finished rounds; the round in play is +1.
            // During round over CS2 already moved it to the finished round.
            if let Some(rounds_done) = num_at(map_info, "round") {
                if rounds_done >= 0.0 && map_phase != "warmup" && map_phase != "gameover" {
                    let round_no = if phase_raw == "over" {
                        rounds_done.max(1.0)
                    } else {
                        rounds_done + 1.0
                    };
                    detail_defs.push(("round", format!("Round {}", fmt_score(round_no))));
                }
            }
            if let (Some(ct), Some(t)) = (ct_score, t_score) {
                detail_defs.push((
                    "score",
                    format!("CT {} - {} T", fmt_score(ct), fmt_score(t)),
                ));
            }
            if ct_custom || t_custom {
                detail_defs.push(("team_names", format!("{ct_tag} vs {t_tag}")));
            }
            if let (Some(sc), Some(st)) = (
                num_at(team_ct, "matches_won_this_series"),
                num_at(team_t, "matches_won_this_series"),
            ) {
                if sc > 0.0 || st > 0.0 {
                    detail_defs.push((
                        "series",
                        format!(
                            "Series {} {} - {} {}",
                            ct_name,
                            fmt_score(sc),
                            fmt_score(st),
                            t_name
                        ),
                    ));
                }
            }
            if let (Some(a), Some(b)) = (
                num_at(team_ct, "timeouts_remaining"),
                num_at(team_t, "timeouts_remaining"),
            ) {
                if a > 0.0 || b > 0.0 {
                    detail_defs.push((
                        "timeouts",
                        format!(
                            "Timeouts left: {} {}, {} {}",
                            ct_name,
                            fmt_score(a),
                            t_name,
                            fmt_score(b)
                        ),
                    ));
                }
            }
        }

        // ---- State line parts ----
        let mut state_defs: Vec<(&'static str, String)> = Vec::new();
        if spectating {
            if spectarget == "free" {
                state_defs.push(("spectated", "Free camera".to_string()));
            } else if let Some(name) = str_at(target, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                state_defs.push(("spectated", format!("Spectating {name}")));
            }
        }
        if let Some(side) = side {
            state_defs.push(("side", side.to_string()));
        }
        let mode_text = mode_label(&mode, &map_key);
        if !mode_text.is_empty() {
            state_defs.push(("mode", mode_text));
        }
        if !phase_raw.is_empty() {
            let label = phase_label(&phase_raw);
            if !label.is_empty() {
                state_defs.push(("phase", label));
            }
        }
        let round_over = phase_raw == "over"
            || (map_phase == "gameover" && phase_raw != "freezetime" && phase_raw != "live");
        if round_over {
            let winner = str_at(round_info, "win_team").unwrap_or("");
            if winner.eq_ignore_ascii_case("CT") {
                state_defs.push(("round_winner", "CT win the round".to_string()));
            } else if winner.eq_ignore_ascii_case("T") {
                state_defs.push(("round_winner", "T win the round".to_string()));
            }
        }
        if let Some(text) = bomb_text(bomb_info, round_info, allplayers, &phase_raw, &map_phase) {
            state_defs.push(("bomb", text));
        }

        let live_round = map_phase == "live"
            && matches!(
                phase_raw.as_str(),
                "" | "freezetime" | "live" | "over" | "timeout_ct" | "timeout_t"
            );
        let health_text = match focus_state.and_then(|st| num_at(Some(st), "health")) {
            Some(health) if health <= 0.0 => Some("Dead".to_string()),
            Some(health) => Some(format!("HP {}", fmt_score(health))),
            // CS2 drops player.state when a player dies. Only read a
            // missing state as Dead after CS2 has sent one in this session
            // (old cfg never shows Dead), and in spectator mode only for a
            // known watched player (never the free camera).
            None if self.saw_state
                && focus_activity == "playing"
                && !map_name.is_empty()
                && live_round
                && (!spectating || target.is_some()) =>
            {
                Some("Dead".to_string())
            }
            None => None,
        };
        if let Some(text) = health_text {
            state_defs.push(("health", text));
        }
        if let Some(st) = focus_state {
            if let Some(armor) = num_at(Some(st), "armor") {
                let helmet = st.get("helmet").and_then(|v| v.as_bool()).unwrap_or(false);
                let text = if armor <= 0.0 {
                    "No armor".to_string()
                } else if helmet {
                    format!("Armor {} + helmet", fmt_score(armor))
                } else {
                    format!("Armor {}", fmt_score(armor))
                };
                state_defs.push(("armor", text));
            }
            if st
                .get("defusekit")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                state_defs.push(("kit", "Defuse kit".to_string()));
            }
        }
        let weapons = focus
            .and_then(|p| p.get("weapons"))
            .filter(|v| v.is_object());
        if let Some(active) = active_weapon(weapons) {
            if let Some(raw) = str_at(Some(active), "name") {
                let name = weapon_display_name(raw);
                if !name.is_empty() {
                    state_defs.push(("weapon", name));
                }
            }
            if let Some(clip) = num_at(Some(active), "ammo_clip").filter(|n| *n >= 0.0) {
                let text = match num_at(Some(active), "ammo_reserve").filter(|n| *n >= 0.0) {
                    Some(reserve) => format!("{}/{}", fmt_score(clip), fmt_score(reserve)),
                    None => fmt_score(clip),
                };
                state_defs.push(("ammo", text));
            }
        }
        if let Some(st) = focus_state {
            let kills = num_at(Some(st), "round_kills").unwrap_or(0.0);
            if kills > 0.0 {
                let headshots = num_at(Some(st), "round_killhs").unwrap_or(0.0);
                let mut text = format!(
                    "{} kill{}",
                    fmt_score(kills),
                    if kills == 1.0 { "" } else { "s" }
                );
                if headshots > 0.0 {
                    text.push_str(&format!(" ({} HS)", fmt_score(headshots)));
                }
                text.push_str(" this round");
                state_defs.push(("round_kills", text));
            }
            let damage = num_at(Some(st), "round_totaldmg").unwrap_or(0.0);
            if damage > 0.0 {
                state_defs.push((
                    "round_damage",
                    format!("{} dmg this round", fmt_score(damage)),
                ));
            }
        }

        let stats = child_at(focus, "match_stats");
        let has_stats = stats
            .and_then(|s| s.get("kills"))
            .map(|k| !k.is_null())
            .unwrap_or(false);
        if has_stats {
            if self.show_stats {
                let kills = num_at(stats, "kills").unwrap_or(0.0);
                let deaths = num_at(stats, "deaths").unwrap_or(0.0);
                let assists = num_at(stats, "assists").unwrap_or(0.0);
                // KDA order: kills, deaths, assists.
                state_defs.push((
                    "kda",
                    format!(
                        "{}K / {}D / {}A",
                        fmt_score(kills),
                        fmt_score(deaths),
                        fmt_score(assists)
                    ),
                ));
            }
            let mvps = num_at(stats, "mvps").unwrap_or(0.0);
            if mvps > 0.0 {
                state_defs.push(("mvp", format!("{} MVP", fmt_score(mvps))));
            }
            let score = num_at(stats, "score").unwrap_or(0.0);
            if score > 0.0 {
                state_defs.push(("match_score", format!("Score {}", fmt_score(score))));
            }
        }
        if let Some(st) = focus_state {
            if let Some(money) = num_at(Some(st), "money") {
                state_defs.push(("money", format!("${}", fmt_score(money))));
            }
            let equip = num_at(Some(st), "equip_value").unwrap_or(0.0);
            if equip > 0.0 {
                state_defs.push(("equip", format!("Equipment ${}", fmt_score(equip))));
            }
        }
        if let Some(cd) = countdowns {
            if let Some(ends_in) = num_at(Some(cd), "phase_ends_in").filter(|n| *n >= 0.0) {
                let clock = secs_text(ends_in);
                let cd_phase = str_at(Some(cd), "phase").unwrap_or("").to_lowercase();
                let text = match cd_phase.as_str() {
                    "bomb" => format!("Bomb timer {clock}"),
                    "defuse" => format!("Defuse timer {clock}"),
                    _ => format!("{clock} left"),
                };
                state_defs.push(("time_left", text));
            }
        }
        if let Some(wins) = map_info
            .and_then(|m| m.get("round_wins"))
            .and_then(|v| v.as_object())
        {
            let mut rounds: Vec<(u32, &str)> = Vec::new();
            for (key, value) in wins {
                let Ok(index) = key.parse::<u32>() else {
                    continue;
                };
                let Some(outcome) = value.as_str() else {
                    continue;
                };
                let winner = if outcome.starts_with("ct_win") {
                    "CT"
                } else if outcome.starts_with("t_win") {
                    "T"
                } else {
                    continue;
                };
                rounds.push((index, winner));
            }
            rounds.sort_by_key(|(index, _)| *index);
            if !rounds.is_empty() {
                let start = rounds.len().saturating_sub(5);
                let recent = rounds[start..]
                    .iter()
                    .map(|(_, winner)| *winner)
                    .collect::<Vec<_>>()
                    .join(" ");
                state_defs.push(("round_history", format!("Last rounds: {recent}")));
            }
        }
        let tournament =
            object_at(data, "tournamentdraft").or_else(|| object_at(data, "tournament_draft"));
        if let Some(draft) = tournament {
            let event = str_at(Some(draft), "event").unwrap_or("").trim();
            let stage = str_at(Some(draft), "stage").unwrap_or("").trim();
            let text = match (event.is_empty(), stage.is_empty()) {
                (false, false) => format!("{event} · {stage}"),
                (false, true) => event.to_string(),
                (true, false) => stage.to_string(),
                (true, true) => String::new(),
            };
            if !text.is_empty() {
                state_defs.push(("tournament", text));
            }
        }

        let details_parts: Vec<CardPart> = detail_defs
            .into_iter()
            .map(|(id, text)| CardPart { id, text })
            .collect();
        let state_parts: Vec<CardPart> = state_defs
            .into_iter()
            .map(|(id, text)| CardPart { id, text })
            .collect();

        let details_default = default_parts(CardLine::Details);
        let state_default = default_parts(CardLine::State);
        let details = if map_name.is_empty() {
            "In main menu".to_string()
        } else {
            let joined = join_selected(&details_parts, &details_default);
            if joined.is_empty() {
                display_name.to_string()
            } else {
                joined
            }
        };
        let state_joined = join_selected(&state_parts, &state_default);
        let state = if state_joined.is_empty() {
            None
        } else {
            Some(clip(&state_joined))
        };

        let mut large_image: Option<String> = None;
        let mut large_text: Option<String> = None;
        let mut small_image: Option<String> = None;
        let mut small_text: Option<String> = None;

        if self.use_art_assets {
            if map_name.is_empty() {
                large_image = Some("cs2_menu".to_string());
                large_text = Some("Counter-Strike 2 · Main menu".to_string());
            } else if MAP_ASSETS.contains(&map_key.as_str()) {
                large_image = Some(map_key.clone());
                large_text = Some(format!("Counter-Strike 2 · {}", display_map_name(&map_key)));
            } else if !self.large_image.is_empty() {
                large_image = Some(self.large_image.clone());
                large_text = Some("Counter-Strike 2".to_string());
            }
            if !map_name.is_empty() {
                let (key, text) = match side {
                    Some("CT") => ("team_ct", "CT side"),
                    Some("T") => ("team_t", "T side"),
                    _ if mode == "premier" => ("mode_premier", "Premier mode"),
                    _ => ("team_spec", "Spectating"),
                };
                small_image = Some(key.to_string());
                small_text = Some(text.to_string());
            }
        } else if !self.large_image.is_empty() {
            large_image = Some(self.large_image.clone());
            large_text = Some("Counter-Strike 2".to_string());
        }

        if small_image.is_some() && large_image.is_none() {
            small_image = None;
            small_text = None;
        }

        Presence {
            details: clip(&details),
            state,
            start: self.started_at,
            large_image,
            large_text,
            small_image,
            small_text,
            buttons: Vec::new(),
            details_parts,
            state_parts,
        }
    }
}

/// The weapon in hand: state "active", or "reloading" (still in hand).
fn active_weapon(weapons: Option<&Value>) -> Option<&Value> {
    let weapons = weapons?.as_object()?;
    let mut reloading = None;
    for weapon in weapons.values() {
        if !weapon.is_object() {
            continue;
        }
        let state = str_at(Some(weapon), "state").unwrap_or("");
        if state.eq_ignore_ascii_case("active") {
            return Some(weapon);
        }
        if state.eq_ignore_ascii_case("reloading") && reloading.is_none() {
            reloading = Some(weapon);
        }
    }
    reloading
}

/// Friendly weapon name for a GSI weapon key such as `weapon_ak47`.
pub fn weapon_display_name(raw: &str) -> String {
    let key = raw.trim().to_lowercase();
    let key = key.strip_prefix("weapon_").unwrap_or(&key);
    let known = match key {
        "ak47" => Some("AK-47"),
        "m4a1" => Some("M4A4"),
        "m4a1_silencer" => Some("M4A1-S"),
        "famas" => Some("FAMAS"),
        "galilar" => Some("Galil AR"),
        "aug" => Some("AUG"),
        "sg556" => Some("SG 553"),
        "ssg08" => Some("SSG 08"),
        "awp" => Some("AWP"),
        "g3sg1" => Some("G3SG1"),
        "scar20" => Some("SCAR-20"),
        "glock" => Some("Glock-18"),
        "usp_silencer" => Some("USP-S"),
        "hkp2000" => Some("P2000"),
        "p250" => Some("P250"),
        "fiveseven" => Some("Five-SeveN"),
        "tec9" => Some("Tec-9"),
        "deagle" => Some("Desert Eagle"),
        "elite" => Some("Dual Berettas"),
        "revolver" => Some("R8 Revolver"),
        "cz75a" => Some("CZ75-Auto"),
        "mp9" => Some("MP9"),
        "mac10" => Some("MAC-10"),
        "mp7" => Some("MP7"),
        "mp5sd" => Some("MP5-SD"),
        "ump45" => Some("UMP-45"),
        "p90" => Some("P90"),
        "bizon" => Some("PP-Bizon"),
        "nova" => Some("Nova"),
        "xm1014" => Some("XM1014"),
        "mag7" => Some("MAG-7"),
        "sawedoff" => Some("Sawed-Off"),
        "m249" => Some("M249"),
        "negev" => Some("Negev"),
        "taser" => Some("Zeus x27"),
        "hegrenade" => Some("HE Grenade"),
        "flashbang" => Some("Flashbang"),
        "smokegrenade" => Some("Smoke Grenade"),
        "molotov" => Some("Molotov"),
        "incgrenade" => Some("Incendiary Grenade"),
        "decoy" => Some("Decoy Grenade"),
        "c4" => Some("C4 Explosive"),
        "healthshot" => Some("Healthshot"),
        "knife" | "knife_t" => Some("Knife"),
        "knife_karambit" => Some("Karambit"),
        "knife_m9_bayonet" => Some("M9 Bayonet"),
        "knife_bayonet" => Some("Bayonet"),
        "knife_butterfly" => Some("Butterfly Knife"),
        "knife_flip" => Some("Flip Knife"),
        "knife_gut" => Some("Gut Knife"),
        "knife_huntsman" => Some("Huntsman Knife"),
        "knife_falchion" => Some("Falchion Knife"),
        "knife_bowie" => Some("Bowie Knife"),
        "knife_push" => Some("Shadow Daggers"),
        "knife_ursus" => Some("Ursus Knife"),
        "knife_navaja" => Some("Navaja Knife"),
        "knife_stiletto" => Some("Stiletto Knife"),
        "knife_talon" => Some("Talon Knife"),
        "knife_skeleton" => Some("Skeleton Knife"),
        "knife_kukri" => Some("Kukri Knife"),
        _ if key.starts_with("knife_") => Some("Knife"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    let spaced = key.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Seconds as short text: `35s`, or `1:55` from 60 seconds up.
fn secs_text(seconds: f64) -> String {
    let secs = seconds.max(0.0).ceil() as i64;
    if secs >= 60 {
        format!("{}:{:02}", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// Bomb state for the State line. Prefers the detailed `bomb` block
/// (spectator / GOTV) and falls back to `round.bomb` (all players).
fn bomb_text(
    bomb_info: Option<&Value>,
    round_info: Option<&Value>,
    allplayers: Option<&Value>,
    phase_raw: &str,
    map_phase: &str,
) -> Option<String> {
    let round_over = phase_raw == "over" || map_phase == "gameover";
    let between_rounds = matches!(phase_raw, "freezetime" | "warmup" | "intermission");
    let bomb_state = str_at(bomb_info, "state").unwrap_or("").to_lowercase();
    let countdown = num_at(bomb_info, "countdown")
        .filter(|c| *c >= 0.0)
        .map(secs_text);
    let actor = str_at(bomb_info, "player").and_then(|id| {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        if let Some(name) = allplayers
            .and_then(|a| a.get(id))
            .and_then(|p| str_at(Some(p), "name"))
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return Some(name.to_string());
        }
        // Usually a SteamID. Keep a plain name if CS2 sent one instead.
        if id.chars().all(|c| c.is_ascii_digit()) {
            None
        } else {
            Some(id.to_string())
        }
    });
    let with_actor = |base: &str| match &actor {
        Some(name) => format!("{base} by {name}"),
        None => base.to_string(),
    };
    let with_countdown = |base: String| match &countdown {
        Some(cd) => format!("{base} · {cd}"),
        None => base,
    };
    match bomb_state.as_str() {
        "planted" if !round_over && !between_rounds => {
            return Some(with_countdown(with_actor("Bomb planted")));
        }
        "planting" if !round_over && !between_rounds => {
            return Some(with_actor("Bomb planting"));
        }
        "defusing" if !round_over && !between_rounds => {
            return Some(with_countdown(with_actor("Bomb defusing")));
        }
        "defused" if !between_rounds || round_over => {
            return Some("Bomb defused".to_string());
        }
        "exploded" if !between_rounds || round_over => {
            return Some("Bomb exploded".to_string());
        }
        _ => {}
    }
    let round_bomb = str_at(round_info, "bomb").unwrap_or("").to_lowercase();
    match round_bomb.as_str() {
        "planted" if !round_over && !between_rounds => Some("Bomb planted".to_string()),
        "defused" if round_over => Some("Bomb defused".to_string()),
        "exploded" if round_over => Some("Bomb exploded".to_string()),
        _ => None,
    }
}

pub struct Shared {
    pub presence_state: PresenceState,
    pub client_id: String,
    /// Master switch (the "Active" toggle). Off clears the presence.
    pub enabled: bool,
    /// True: the presence follows CS2 GSI data. False: `manual` is shown.
    pub live_follow: bool,
    /// Display options applied on top of the live (detected) presence.
    pub live_options: LiveOptions,
    pub manual: Option<Presence>,
    pub live_presence: Option<Presence>,
    pub last_gsi: Option<Instant>,
    pub live_active: bool,
    pub desired: Option<Presence>,
    pub last_error: Option<String>,
    pub connected: bool,
    pub force_reconnect: bool,
}

fn recompute_desired(s: &mut Shared) {
    let desired = if !s.enabled {
        None
    } else if s.live_follow {
        if s.live_active {
            s.live_presence
                .as_ref()
                .map(|live| apply_live_options(live, &s.live_options))
        } else {
            None
        }
    } else {
        s.manual.clone()
    };
    s.desired = desired;
}

/// Runs the GSI HTTP server and the Discord worker in background threads.
pub struct Engine {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
    worker_done: mpsc::Receiver<()>,
    server_done: mpsc::Receiver<()>,
    pub port: u16,
}

impl Engine {
    pub fn start(config: &Config) -> Result<Engine, String> {
        config.validate()?;
        let listener = TcpListener::bind(("127.0.0.1", config.port)).map_err(|err| {
            format!(
                "Cannot listen on 127.0.0.1:{}: {err}. Is another copy of this app running, or is the port in use?",
                config.port
            )
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Cannot configure the GSI listener: {e}"))?;

        let shared = Arc::new(Mutex::new(Shared {
            presence_state: PresenceState::new(
                config.large_image.clone(),
                config.show_stats,
                config.use_art_assets,
            ),
            client_id: config.discord_client_id.trim().to_string(),
            enabled: true,
            live_follow: true,
            live_options: LiveOptions::default(),
            manual: None,
            live_presence: None,
            last_gsi: None,
            live_active: false,
            desired: None,
            last_error: None,
            connected: false,
            force_reconnect: false,
        }));

        let stop = Arc::new(AtomicBool::new(false));
        let worker_shared = Arc::clone(&shared);
        let worker_stop = Arc::clone(&stop);
        let (worker_done_tx, worker_done) = mpsc::channel::<()>();
        let worker = thread::spawn(move || {
            worker_loop(worker_shared, worker_stop);
            let _ = worker_done_tx.send(());
        });
        let server_shared = Arc::clone(&shared);
        let server_stop = Arc::clone(&stop);
        let (server_done_tx, server_done) = mpsc::channel::<()>();
        let server = thread::spawn(move || {
            server_loop(listener, server_shared, server_stop);
            let _ = server_done_tx.send(());
        });

        Ok(Engine {
            shared,
            stop,
            worker: Some(worker),
            server: Some(server),
            worker_done,
            server_done,
            port: config.port,
        })
    }

    pub fn shared(&self) -> Arc<Mutex<Shared>> {
        Arc::clone(&self.shared)
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut s = self.shared.lock().unwrap();
        s.enabled = enabled;
        recompute_desired(&mut s);
    }

    pub fn set_client_id(&self, client_id: String) {
        let mut s = self.shared.lock().unwrap();
        s.client_id = client_id;
    }

    pub fn set_live_follow(&self, follow: bool) {
        let mut s = self.shared.lock().unwrap();
        s.live_follow = follow;
        recompute_desired(&mut s);
    }

    pub fn set_manual(&self, presence: Option<Presence>) {
        let mut s = self.shared.lock().unwrap();
        s.manual = presence;
        recompute_desired(&mut s);
    }

    pub fn set_live_options(&self, options: LiveOptions) {
        let mut s = self.shared.lock().unwrap();
        s.live_options = options;
        recompute_desired(&mut s);
    }

    pub fn apply_settings(&self, show_stats: bool, use_art_assets: bool, large_image: String) {
        let mut s = self.shared.lock().unwrap();
        s.presence_state
            .set_options(show_stats, use_art_assets, large_image);
        recompute_desired(&mut s);
    }

    pub fn request_reconnect(&self) {
        self.shared.lock().unwrap().force_reconnect = true;
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Discord IPC calls can block (for example the handshake while
        // Discord is slow to answer). Give each thread a short time to
        // finish, then let the process exit without it instead of hanging.
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        let server_done = self.server_done.recv_timeout(SHUTDOWN_WAIT).is_ok();
        if server_done {
            if let Some(handle) = self.server.take() {
                let _ = handle.join();
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let worker_done = self.worker_done.recv_timeout(remaining).is_ok();
        if worker_done {
            if let Some(handle) = self.worker.take() {
                let _ = handle.join();
            }
        }
    }
}

fn build_activity<'a>(presence: &'a Presence) -> activity::Activity<'a> {
    let mut act = activity::Activity::new().details(presence.details.as_str());
    if let Some(state) = &presence.state {
        act = act.state(state.as_str());
    }
    if let Some(start) = presence.start {
        act = act.timestamps(activity::Timestamps::new().start(start));
    }
    if presence.large_image.is_some() || presence.small_image.is_some() {
        let mut assets = activity::Assets::new();
        if let Some(image) = &presence.large_image {
            assets = assets.large_image(image.as_str());
        }
        if let Some(text) = &presence.large_text {
            assets = assets.large_text(text.as_str());
        }
        if let Some(image) = &presence.small_image {
            assets = assets.small_image(image.as_str());
        }
        if let Some(text) = &presence.small_text {
            assets = assets.small_text(text.as_str());
        }
        act = act.assets(assets);
    }
    if !presence.buttons.is_empty() {
        let buttons: Vec<activity::Button> = presence
            .buttons
            .iter()
            .take(2)
            .map(|b| activity::Button::new(b.label.as_str(), b.url.as_str()))
            .collect();
        act = act.buttons(buttons);
    }
    act
}

fn connect(client_id: &str) -> Result<DiscordIpcClient, String> {
    let mut client = DiscordIpcClient::new(client_id);
    client.connect().map_err(|e| e.to_string())?;
    Ok(client)
}

fn disconnect(client: &mut Option<DiscordIpcClient>, shared: &Arc<Mutex<Shared>>) {
    if let Some(mut c) = client.take() {
        let _ = c.close();
    }
    shared.lock().unwrap().connected = false;
}

fn worker_loop(shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    let mut client: Option<DiscordIpcClient> = None;
    // None = unknown (must resend); Some(None) = cleared; Some(Some(p)) = set.
    let mut applied: Option<Option<Presence>> = None;
    let mut connected_for: Option<String> = None;
    let mut last_sent: Option<Instant> = None;
    let mut next_try: Option<Instant> = None;

    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(100));
        if stop.load(Ordering::Relaxed) {
            break;
        }

        // Idle timeout: clear presence when CS2 stops sending data.
        let (client_id, desired, force_reconnect) = {
            let mut s = shared.lock().unwrap();
            if s.live_active
                && s.last_gsi
                    .map(|t| t.elapsed() >= IDLE_CLEAR_AFTER)
                    .unwrap_or(false)
            {
                s.live_active = false;
                s.live_presence = None;
                s.presence_state.reset();
                recompute_desired(&mut s);
            }
            let force = s.force_reconnect;
            s.force_reconnect = false;
            (s.client_id.clone(), s.desired.clone(), force)
        };

        if force_reconnect && client.is_some() {
            disconnect(&mut client, &shared);
            applied = None;
            connected_for = None;
            next_try = None;
            last_sent = None;
        }

        // A new Application ID needs a fresh IPC handshake.
        if client.is_some() && connected_for.as_deref() != Some(client_id.as_str()) {
            disconnect(&mut client, &shared);
            applied = None;
            connected_for = None;
            next_try = None;
        }

        if client_id.is_empty() {
            if client.is_some() {
                disconnect(&mut client, &shared);
            }
            applied = None;
            connected_for = None;
            continue;
        }

        match &desired {
            None => {
                // Stay connected even when there is nothing to show, so the
                // GUI can report the Discord connection right away.
                if client.is_none() {
                    if next_try.map(|t| Instant::now() < t).unwrap_or(false) {
                        continue;
                    }
                    match connect(&client_id) {
                        Ok(new_client) => {
                            client = Some(new_client);
                            applied = None;
                            connected_for = Some(client_id.clone());
                            let mut s = shared.lock().unwrap();
                            s.connected = true;
                            s.last_error = None;
                            eprintln!("[rpc] Connected to Discord.");
                        }
                        Err(err) => {
                            let mut s = shared.lock().unwrap();
                            s.connected = false;
                            s.last_error = Some(format!(
                                "Waiting for Discord ({err}). Retrying every {} s.",
                                RECONNECT_DELAY.as_secs()
                            ));
                            next_try = Some(Instant::now() + RECONNECT_DELAY);
                            continue;
                        }
                    }
                }
                if applied.is_none() || applied == Some(None) {
                    applied = Some(None);
                    continue;
                }
                let Some(rpc) = client.as_mut() else { continue };
                match rpc.clear_activity() {
                    Ok(()) => {
                        applied = Some(None);
                        shared.lock().unwrap().last_error = None;
                        eprintln!("[rpc] Presence cleared.");
                    }
                    Err(err) => {
                        let mut s = shared.lock().unwrap();
                        s.last_error = Some(err.to_string());
                        drop(s);
                        disconnect(&mut client, &shared);
                        applied = None;
                        connected_for = None;
                        next_try = Some(Instant::now() + RECONNECT_DELAY);
                    }
                }
            }
            Some(presence) => {
                if client.is_none() {
                    if next_try.map(|t| Instant::now() < t).unwrap_or(false) {
                        continue;
                    }
                    match connect(&client_id) {
                        Ok(new_client) => {
                            client = Some(new_client);
                            applied = None;
                            connected_for = Some(client_id.clone());
                            let mut s = shared.lock().unwrap();
                            s.connected = true;
                            s.last_error = None;
                            eprintln!("[rpc] Connected to Discord.");
                        }
                        Err(err) => {
                            let mut s = shared.lock().unwrap();
                            s.connected = false;
                            s.last_error = Some(format!(
                                "Waiting for Discord ({err}). Retrying every {} s.",
                                RECONNECT_DELAY.as_secs()
                            ));
                            next_try = Some(Instant::now() + RECONNECT_DELAY);
                            continue;
                        }
                    }
                }

                if applied.as_ref().and_then(|a| a.as_ref()) == Some(presence) {
                    continue;
                }
                if last_sent
                    .map(|t| t.elapsed() < MIN_UPDATE_GAP)
                    .unwrap_or(false)
                {
                    continue;
                }

                let Some(rpc) = client.as_mut() else { continue };
                match rpc.set_activity(build_activity(presence)) {
                    Ok(()) => {
                        applied = Some(Some(presence.clone()));
                        last_sent = Some(Instant::now());
                        shared.lock().unwrap().last_error = None;
                        eprintln!("[rpc] Presence set: {}", presence.label());
                    }
                    Err(err) => {
                        {
                            let mut s = shared.lock().unwrap();
                            s.last_error = Some(format!("Discord IPC error: {err}"));
                        }
                        disconnect(&mut client, &shared);
                        applied = None;
                        connected_for = None;
                        next_try = Some(Instant::now() + RECONNECT_DELAY);
                        eprintln!("[rpc] Discord IPC error: {err}. Reconnecting...");
                    }
                }
            }
        }
    }

    // Leaving: clear our presence and close the IPC connection.
    if let Some(mut rpc) = client.take() {
        let _ = rpc.clear_activity();
        let _ = rpc.close();
    }
}

/// Real CS2 GSI posts have `provider`, `map`, `round` and `player` at the top
/// level. Some tools wrap that object in a `data` field; accept both shapes.
fn extract_gsi_data(payload: &Value) -> Option<&Value> {
    if !payload.is_object() {
        return None;
    }
    if let Some(data) = payload.get("data").filter(|d| d.is_object()) {
        return Some(data);
    }
    if ["provider", "map", "round", "player"]
        .iter()
        .any(|key| payload.get(*key).is_some_and(|v| v.is_object()))
    {
        return Some(payload);
    }
    None
}

fn handle_gsi(shared: &Arc<Mutex<Shared>>, payload: &Value) {
    let Some(data) = extract_gsi_data(payload) else {
        return;
    };
    let mut s = shared.lock().unwrap();
    let presence = s.presence_state.from_gsi(data);
    s.last_gsi = Some(Instant::now());
    s.live_active = true;
    s.live_presence = Some(presence);
    recompute_desired(&mut s);
}

fn server_loop(listener: TcpListener, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let shared = Arc::clone(&shared);
                thread::spawn(move || handle_conn(stream, shared));
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn write_response(stream: &mut TcpStream, code: u16, text: &str) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        text.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

fn status_text(shared: &Arc<Mutex<Shared>>) -> String {
    let s = shared.lock().unwrap();
    let last = match s.last_gsi {
        None => "none yet".to_string(),
        Some(t) => format!("{:.1} s ago", t.elapsed().as_secs_f64()),
    };
    let presence = match &s.desired {
        Some(p) => p.label(),
        None => "none".to_string(),
    };
    format!(
        "CS2 Discord RPC\nDiscord connected: {}\nLast GSI data: {}\nPresence: {}\n",
        if s.connected { "yes" } else { "no" },
        last,
        presence
    )
}

fn handle_conn(mut stream: TcpStream, shared: Arc<Mutex<Shared>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let mut tmp = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return;
        }
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return,
        }
    };

    let header = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let method = request_line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = buf[(header_end + 4).min(buf.len())..].to_vec();

    match method.as_str() {
        "POST" => {
            if content_length == 0 || content_length > MAX_BODY {
                let _ = write_response(&mut stream, 400, "Bad request\n");
                return;
            }
            while body.len() < content_length {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => body.extend_from_slice(&tmp[..n]),
                    Err(_) => return,
                }
            }
            body.truncate(content_length);
            let text = String::from_utf8_lossy(&body);
            let text: &str = text.strip_prefix('\u{feff}').unwrap_or(&text);
            match serde_json::from_str::<Value>(text) {
                Ok(payload) => {
                    if payload.is_object() {
                        handle_gsi(&shared, &payload);
                    }
                    let _ = write_response(&mut stream, 200, "OK\n");
                }
                Err(_) => {
                    let _ = write_response(&mut stream, 400, "Bad JSON\n");
                }
            }
        }
        "GET" => {
            let text = status_text(&shared);
            let _ = write_response(&mut stream, 200, &text);
        }
        _ => {
            let _ = write_response(&mut stream, 405, "Method not allowed\n");
        }
    }
}

fn object_at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| v.is_object())
}

fn child_at<'a>(parent: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    parent.and_then(|p| p.get(key)).filter(|v| v.is_object())
}

fn str_at<'a>(parent: Option<&'a Value>, key: &str) -> Option<&'a str> {
    parent.and_then(|p| p.get(key)).and_then(|v| v.as_str())
}

/// Reads a number that CS2 may send as a JSON number or a numeric string
/// (for example `countdown` and `phase_ends_in`).
fn num_at(parent: Option<&Value>, key: &str) -> Option<f64> {
    match parent.and_then(|p| p.get(key))? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// GSI map file names that need a friendlier name on the card.
pub fn display_map_name(map_name: &str) -> &str {
    if map_name.eq_ignore_ascii_case("rush_001") {
        "Complex (Rush)"
    } else {
        map_name
    }
}

fn fmt_score(score: f64) -> String {
    if score.fract() == 0.0 {
        format!("{}", score as i64)
    } else {
        format!("{score}")
    }
}

fn title_words(raw: &str) -> String {
    raw.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Friendly name for the `map.mode` value CS2 sends in GSI. This is how the
/// mode (Premier, Competitive, Wingman, Rush, ...) shows up on the card.
fn mode_label(mode: &str, map_key: &str) -> String {
    match mode {
        "" => String::new(),
        "premier" => "Premier".to_string(),
        "competitive" => "Competitive".to_string(),
        "scrimcomp2v2" | "wingman" => {
            // Rush is a Wingman-style map; CS2 can report it with a wingman mode.
            if map_key == "rush_001" {
                "Rush".to_string()
            } else {
                "Wingman".to_string()
            }
        }
        "casual" => "Casual".to_string(),
        "deathmatch" => "Deathmatch".to_string(),
        "training" => "Practice".to_string(),
        "custom" => "Custom".to_string(),
        "cooperative" => "Co-op".to_string(),
        "gungameprogressive" => "Arms Race".to_string(),
        "gungametrbrown" => "Demolition".to_string(),
        "retakes" => "Retakes".to_string(),
        "survival" => "Danger Zone".to_string(),
        other => {
            if other.contains("rush") {
                "Rush".to_string()
            } else {
                title_words(other)
            }
        }
    }
}

fn phase_label(raw: &str) -> String {
    match raw {
        "warmup" => "Warmup".to_string(),
        "freezetime" => "Freeze time".to_string(),
        "live" => "Live".to_string(),
        "over" => "Round over".to_string(),
        "intermission" => "Halftime".to_string(),
        "gameover" => "Game over".to_string(),
        "teamselect" => "Team select".to_string(),
        "pistolround" => "Pistol round".to_string(),
        "timeout_ct" => "CT timeout".to_string(),
        "timeout_t" => "T timeout".to_string(),
        other => {
            let joined = other
                .split('_')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let mut chars = joined.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Collapse whitespace and cut to Discord's 128-character text limit.
pub fn clip(text: &str) -> String {
    clip_chars(text, MAX_TEXT)
}

/// Collapse whitespace and cut to `max` characters, adding "..." if cut.
pub fn clip_chars(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    if max <= 3 {
        return collapsed.chars().take(max).collect();
    }
    let mut cut: String = collapsed.chars().take(max - 3).collect();
    cut.push_str("...");
    cut
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MENU: &str = include_str!("../tests/fixtures/menu.json");
    const WARMUP: &str = include_str!("../tests/fixtures/warmup.json");
    const MATCH_LIVE: &str = include_str!("../tests/fixtures/match_live.json");
    const MATCH_BOMB_PLANTED: &str = include_str!("../tests/fixtures/match_bomb_planted.json");
    const ROUND_OVER: &str = include_str!("../tests/fixtures/round_over.json");
    const SPECTATOR_GOTV: &str = include_str!("../tests/fixtures/spectator_gotv.json");

    fn fixture(text: &str) -> Value {
        let value: Value = serde_json::from_str(text).expect("fixture is valid JSON");
        extract_gsi_data(&value)
            .expect("fixture has GSI blocks")
            .clone()
    }

    fn part<'a>(presence: &'a Presence, id: &str) -> Option<&'a str> {
        presence
            .details_parts
            .iter()
            .chain(presence.state_parts.iter())
            .find(|part| part.id == id)
            .map(|part| part.text.as_str())
    }

    fn selected(ids: &[&str]) -> Option<Vec<String>> {
        Some(ids.iter().map(|id| id.to_string()).collect())
    }

    #[test]
    fn map_score_and_team_assets() {
        let mut state = PresenceState::new(String::new(), true, true);
        let data = json!({
            "map": {"name": "de_mirage", "mode": "competitive",
                     "team_ct": {"score": 7}, "team_t": {"score": 5}},
            "round": {"phase": "live"},
            "player": {"team": "CT", "match_stats": {"kills": 12, "assists": 4, "deaths": 9}}
        });
        let p = state.from_gsi(&data);
        assert_eq!(p.details, "de_mirage · CT 7 - 5 T");
        assert_eq!(
            p.state.as_deref(),
            Some("CT · Competitive · Live · 12K / 9D / 4A")
        );
        assert_eq!(p.large_image.as_deref(), Some("de_mirage"));
        assert_eq!(
            p.large_text.as_deref(),
            Some("Counter-Strike 2 · de_mirage")
        );
        assert_eq!(p.small_image.as_deref(), Some("team_ct"));
        assert_eq!(p.small_text.as_deref(), Some("CT side"));
        assert!(p.start.is_some());
        assert!(p.buttons.is_empty());
    }

    #[test]
    fn rush_map_uses_rush_asset() {
        let mut state = PresenceState::new(String::new(), true, true);
        let data = json!({
            "map": {"name": "rush_001", "team_ct": {"score": 2}, "team_t": {"score": 1}},
            "round": {"phase": "live"},
            "player": {"team": "CT"}
        });
        let p = state.from_gsi(&data);
        assert_eq!(p.details, "Complex (Rush) · CT 2 - 1 T");
        assert_eq!(p.large_image.as_deref(), Some("rush_001"));
        assert_eq!(
            p.large_text.as_deref(),
            Some("Counter-Strike 2 · Complex (Rush)")
        );
        assert_eq!(p.small_image.as_deref(), Some("team_ct"));
        assert_eq!(p.small_text.as_deref(), Some("CT side"));
    }

    #[test]
    fn menu_uses_menu_asset_and_no_timer() {
        let mut state = PresenceState::new(String::new(), true, true);
        let data = json!({"provider": {"name": "CS2"}});
        let p = state.from_gsi(&data);
        assert_eq!(p.details, "In main menu");
        assert_eq!(p.large_image.as_deref(), Some("cs2_menu"));
        assert!(p.small_image.is_none() && p.start.is_none());
    }

    #[test]
    fn premier_unknown_side_uses_premier_badge() {
        let mut state = PresenceState::new(String::new(), true, true);
        let data = json!({
            "map": {"name": "de_inferno", "mode": "premier"},
            "round": {"phase": "freezetime"},
            "player": {}
        });
        let p = state.from_gsi(&data);
        assert_eq!(p.small_image.as_deref(), Some("mode_premier"));
        assert_eq!(p.small_text.as_deref(), Some("Premier mode"));
        let state_text = p.state.clone().unwrap();
        assert!(state_text.contains("Premier") && state_text.contains("Freeze time"));
    }

    #[test]
    fn fallback_image_and_disabled_art_assets() {
        let data = json!({
            "map": {"name": "de_train", "mode": "premier"},
            "player": {"team": "T"}
        });
        let mut state = PresenceState::new("cs2".to_string(), false, true);
        let p = state.from_gsi(&data);
        assert_eq!(p.large_image.as_deref(), Some("cs2"));
        assert_eq!(p.small_image.as_deref(), Some("team_t"));
        assert_eq!(p.state.as_deref(), Some("T · Premier"));

        let mut plain = PresenceState::new("cs2".to_string(), false, false);
        let p = plain.from_gsi(&data);
        assert_eq!(p.large_image.as_deref(), Some("cs2"));
        assert!(p.small_image.is_none());

        assert_eq!(phase_label("some_new_phase"), "Some new phase");

        let mut no_fallback = PresenceState::new(String::new(), true, true);
        let p = no_fallback.from_gsi(&json!({
            "map": {"name": "de_cache"},
            "player": {"team": "CT"}
        }));
        assert!(p.large_image.is_none() && p.small_image.is_none());
    }

    #[test]
    fn detects_game_modes() {
        let mut state = PresenceState::new(String::new(), true, true);
        let wingman = state.from_gsi(&json!({
            "map": {"name": "de_nuke", "mode": "scrimcomp2v2"},
            "round": {"phase": "live"},
            "player": {"team": "T"}
        }));
        assert_eq!(wingman.state.as_deref(), Some("T · Wingman · Live"));
        assert_eq!(wingman.large_image.as_deref(), Some("de_nuke"));
        assert_eq!(wingman.small_image.as_deref(), Some("team_t"));

        let rush = state.from_gsi(&json!({
            "map": {"name": "rush_001", "mode": "wingman",
                     "team_ct": {"score": 2}, "team_t": {"score": 1}},
            "round": {"phase": "live"},
            "player": {"team": "CT"}
        }));
        assert_eq!(rush.details, "Complex (Rush) · CT 2 - 1 T");
        assert_eq!(rush.state.as_deref(), Some("CT · Rush · Live"));
        assert_eq!(rush.large_image.as_deref(), Some("rush_001"));

        let dm = state.from_gsi(&json!({
            "map": {"name": "de_dust2", "mode": "deathmatch"},
            "player": {}
        }));
        assert_eq!(dm.state.as_deref(), Some("Deathmatch"));

        let practice = state.from_gsi(&json!({
            "map": {"name": "de_mirage", "mode": "training"},
            "player": {"team": "CT"}
        }));
        assert_eq!(practice.state.as_deref(), Some("CT · Practice"));

        let unknown = state.from_gsi(&json!({
            "map": {"name": "de_ancient", "mode": "some_new_mode"},
            "player": {"team": "CT"}
        }));
        assert_eq!(unknown.state.as_deref(), Some("CT · Some New Mode"));
    }

    #[test]
    fn live_options_merge_with_detected_presence() {
        let base = Presence {
            details: "Complex (Rush) · CT 2 - 1 T".into(),
            state: Some("CT · Rush · Live".into()),
            start: Some(1000),
            large_image: Some("rush_001".into()),
            large_text: Some("Counter-Strike 2 · Complex (Rush)".into()),
            small_image: Some("team_ct".into()),
            small_text: Some("CT side".into()),
            buttons: vec![],
            details_parts: vec![],
            state_parts: vec![],
        };
        // Default options keep everything detected.
        assert_eq!(apply_live_options(&base, &LiveOptions::default()), base);

        let opts = LiveOptions {
            show_timer: false,
            large_image: ImageOverride::Auto,
            large_text: "My map".into(),
            small_image: ImageOverride::None,
            small_text: String::new(),
            buttons: vec![
                ButtonInfo {
                    label: "Watch".into(),
                    url: "https://example.com/watch".into(),
                },
                ButtonInfo {
                    label: "Bad".into(),
                    url: "not-a-url".into(),
                },
                ButtonInfo {
                    label: "Extra".into(),
                    url: "https://example.com/3".into(),
                },
            ],
            ..LiveOptions::default()
        };
        let p = apply_live_options(&base, &opts);
        assert_eq!(p.details, base.details);
        assert_eq!(p.state, base.state);
        assert!(p.start.is_none());
        assert_eq!(p.large_image.as_deref(), Some("rush_001"));
        assert_eq!(p.large_text.as_deref(), Some("My map"));
        assert!(p.small_image.is_none() && p.small_text.is_none());
        assert_eq!(p.buttons.len(), 2);
        assert_eq!(p.buttons[0].label, "Watch");
        assert_eq!(p.buttons[1].label, "Extra");
        assert_eq!(p.buttons[1].url, "https://example.com/3");

        let override_opts = LiveOptions {
            large_image: ImageOverride::Key("de_mirage".into()),
            ..LiveOptions::default()
        };
        let p = apply_live_options(&base, &override_opts);
        assert_eq!(p.large_image.as_deref(), Some("de_mirage"));
        assert!(p.large_text.is_none());
        assert_eq!(p.small_image.as_deref(), Some("team_ct"));
        assert_eq!(p.small_text.as_deref(), Some("CT side"));

        let none_opts = LiveOptions {
            large_image: ImageOverride::None,
            ..LiveOptions::default()
        };
        let p = apply_live_options(&base, &none_opts);
        assert!(p.large_image.is_none() && p.large_text.is_none());
        assert!(p.small_image.is_none() && p.small_text.is_none());
    }

    #[test]
    fn accepts_real_cs2_payload_and_wrapped_payload() {
        // Shape of a real payload captured from CS2 (top level, no wrapper).
        let real = json!({
            "provider": {"name": "Counter-Strike: Global Offensive", "appid": 730},
            "map": {"mode": "competitive", "name": "de_dust2", "phase": "live", "round": 20,
                    "team_ct": {"score": 10}, "team_t": {"score": 10}},
            "round": {"phase": "freezetime"},
            "player": {"team": "CT", "activity": "playing",
                       "match_stats": {"kills": 19, "assists": 2, "deaths": 17, "mvps": 3}}
        });
        let data = extract_gsi_data(&real).expect("top-level CS2 payload must be accepted");
        let mut state = PresenceState::new(String::new(), true, true);
        let p = state.from_gsi(data);
        assert_eq!(p.details, "de_dust2 · Round 21 · CT 10 - 10 T");
        assert_eq!(
            p.state.as_deref(),
            Some("CT · Competitive · Freeze time · 19K / 17D / 2A · 3 MVP")
        );
        assert_eq!(p.large_image.as_deref(), Some("de_dust2"));
        assert_eq!(p.small_image.as_deref(), Some("team_ct"));

        let wrapped = json!({"data": {"map": {"name": "de_mirage"}}});
        let wrapped_data = extract_gsi_data(&wrapped).expect("wrapped payload still accepted");
        assert_eq!(wrapped_data["map"]["name"], "de_mirage");

        assert!(extract_gsi_data(&json!({"hello": 1})).is_none());
        assert!(extract_gsi_data(&json!("text")).is_none());
        assert!(extract_gsi_data(&json!([1, 2])).is_none());
    }

    #[test]
    fn http_post_with_real_payload_updates_live_presence() {
        let shared = Arc::new(Mutex::new(Shared {
            presence_state: PresenceState::new(String::new(), true, true),
            client_id: String::new(),
            enabled: true,
            live_follow: true,
            live_options: LiveOptions::default(),
            manual: None,
            live_presence: None,
            last_gsi: None,
            live_active: false,
            desired: None,
            last_error: None,
            connected: false,
            force_reconnect: false,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server = {
            let shared = Arc::clone(&shared);
            let stop = Arc::clone(&stop);
            thread::spawn(move || server_loop(listener, shared, stop))
        };

        // Real CS2 shape: provider/map/round/player at the top level.
        let body = r#"{"provider":{"name":"Counter-Strike: Global Offensive","appid":730},"map":{"mode":"competitive","name":"de_dust2","phase":"live","round":20,"team_ct":{"score":10},"team_t":{"score":12}},"round":{"phase":"freezetime"},"player":{"team":"CT","activity":"playing","match_stats":{"kills":21,"assists":2,"deaths":19}}}"#;
        let mut stream = TcpStream::connect(addr).unwrap();
        let request = format!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(
            response.starts_with("HTTP/1.1 200 OK"),
            "response was: {response}"
        );

        let mut updated = false;
        for _ in 0..100 {
            {
                let s = shared.lock().unwrap();
                if s.live_active {
                    let p = s.live_presence.clone().unwrap();
                    assert_eq!(p.details, "de_dust2 · Round 21 · CT 10 - 12 T");
                    assert_eq!(
                        p.state.as_deref(),
                        Some("CT · Competitive · Freeze time · 21K / 19D / 2A")
                    );
                    assert_eq!(p.large_image.as_deref(), Some("de_dust2"));
                    assert_eq!(p.small_image.as_deref(), Some("team_ct"));
                    let desired = s.desired.clone().unwrap();
                    assert_eq!(desired.details, p.details);
                    updated = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
        assert!(updated, "real CS2 POST must set the live presence");
    }

    #[test]
    fn config_roundtrip_and_validation() {
        let mut cfg = Config::default();
        assert!(cfg.validate().is_err());
        cfg.discord_client_id = "123456789012345678".into();
        cfg.large_image = "cs2".into();
        cfg.close_to_tray = true;
        cfg.minimize_to_tray = false;
        cfg.start_minimized = true;
        assert!(cfg.validate().is_ok());
        let path = std::env::temp_dir().join("cs2_rpc_test_config.json");
        cfg.save(&path).unwrap();
        let loaded = load_config(&path).unwrap();
        assert_eq!(loaded, cfg);
        assert!(loaded.close_to_tray && !loaded.minimize_to_tray && loaded.start_minimized);

        // Old config files without the tray keys load with tray options off.
        fs::write(
            &path,
            r#"{"discord_client_id":"123456789012345678","port":30120,"show_stats":true,"use_art_assets":true,"large_image":""}"#,
        )
        .unwrap();
        let old = load_config(&path).unwrap();
        assert!(!old.close_to_tray && !old.minimize_to_tray && !old.start_minimized);
        let _ = fs::remove_file(path);

        let (_, err) = load_config_lenient(Path::new("does_not_exist.json"));
        assert!(err.is_some());
    }

    #[test]
    fn clip_limits_text() {
        assert_eq!(clip("  a   b  "), "a b");
        assert_eq!(clip_chars("abcdefghij", 8), "abcde...");
        assert!(clip(&"x".repeat(300)).chars().count() <= MAX_TEXT);
    }

    #[test]
    fn fixtures_match_live_bomb_and_round_over() {
        let mut state = PresenceState::new(String::new(), true, true);

        let menu = state.from_gsi(&fixture(MENU));
        assert_eq!(menu.details, "In main menu");
        assert!(menu.state.is_none());
        assert_eq!(menu.large_image.as_deref(), Some("cs2_menu"));

        let warmup = state.from_gsi(&fixture(WARMUP));
        assert_eq!(warmup.details, "de_ancient · CT 0 - 0 T");
        assert_eq!(
            warmup.state.as_deref(),
            Some("CT · Casual · Warmup · HP 100 · AK-47 · 0K / 0D / 0A")
        );
        assert_eq!(part(&warmup, "round"), None, "warmup has no round number");

        let live = state.from_gsi(&fixture(MATCH_LIVE));
        assert_eq!(live.details, "de_mirage · Round 14 · CT 7 - 6 T");
        assert_eq!(
            live.state.as_deref(),
            Some("CT · Competitive · Live · HP 87 · M4A1-S · 14K / 10D / 3A · 2 MVP")
        );
        assert_eq!(live.large_image.as_deref(), Some("de_mirage"));
        assert_eq!(live.small_image.as_deref(), Some("team_ct"));
        assert_eq!(part(&live, "armor"), Some("Armor 92 + helmet"));
        assert_eq!(part(&live, "kit"), Some("Defuse kit"));
        assert_eq!(part(&live, "ammo"), Some("17/40"));
        assert_eq!(
            part(&live, "round_kills"),
            Some("2 kills (1 HS) this round")
        );
        assert_eq!(part(&live, "round_damage"), Some("187 dmg this round"));
        assert_eq!(part(&live, "match_score"), Some("Score 41"));
        assert_eq!(part(&live, "money"), Some("$4250"));
        assert_eq!(part(&live, "equip"), Some("Equipment $5200"));
        assert_eq!(
            part(&live, "round_history"),
            Some("Last rounds: T CT T CT T")
        );
        assert_eq!(part(&live, "team_names"), None, "CT/T are not custom names");
        assert_eq!(part(&live, "series"), None);
        assert_eq!(part(&live, "timeouts"), Some("Timeouts left: CT 3, T 4"));

        let planted = state.from_gsi(&fixture(MATCH_BOMB_PLANTED));
        assert_eq!(planted.details, "de_dust2 · Round 21 · CT 10 - 10 T");
        assert_eq!(
            planted.state.as_deref(),
            Some("T · Premier · Live · Bomb planted · HP 34 · AK-47 · 21K / 15D / 4A · 3 MVP")
        );
        assert_eq!(part(&planted, "armor"), Some("Armor 61 + helmet"));
        assert_eq!(part(&planted, "round_kills"), Some("1 kill this round"));
        assert_eq!(part(&planted, "money"), Some("$250"));
        assert_eq!(part(&planted, "equip"), Some("Equipment $4700"));
        assert_eq!(planted.small_image.as_deref(), Some("team_t"));

        // When the player is dead, CS2 drops player.state. After the state
        // machine has seen a state block, a missing one means Dead.
        let over = state.from_gsi(&fixture(ROUND_OVER));
        assert_eq!(over.details, "de_dust2 · Round 21 · CT 10 - 11 T");
        assert_eq!(
            over.state.as_deref(),
            Some("T · Premier · Round over · T win the round · Bomb exploded · Dead · 21K / 16D / 4A · 3 MVP")
        );
        assert_eq!(part(&over, "weapon"), None);
        assert_eq!(part(&over, "health"), Some("Dead"));
    }

    #[test]
    fn fixture_spectator_gotv_exposes_spectator_parts() {
        let mut state = PresenceState::new(String::new(), true, true);
        let p = state.from_gsi(&fixture(SPECTATOR_GOTV));
        assert_eq!(p.details, "de_nuke · Round 6 · CT 3 - 2 T");
        assert_eq!(
            p.state.as_deref(),
            Some("Spectating donk · CT · Competitive · Live · Bomb planted by karrigan · 35s · HP 64 · M4A1-S · 8K / 4D / 1A · 2 MVP")
        );
        assert_eq!(p.small_image.as_deref(), Some("team_ct"));
        assert_eq!(part(&p, "armor"), Some("Armor 100 + helmet"));
        assert_eq!(part(&p, "kit"), Some("Defuse kit"));
        assert_eq!(part(&p, "ammo"), Some("17/40"));
        assert_eq!(part(&p, "round_kills"), Some("1 kill (1 HS) this round"));
        assert_eq!(part(&p, "round_damage"), Some("100 dmg this round"));
        assert_eq!(part(&p, "match_score"), Some("Score 19"));
        assert_eq!(part(&p, "money"), Some("$150"));
        assert_eq!(part(&p, "equip"), Some("Equipment $6300"));
        assert_eq!(part(&p, "time_left"), Some("Bomb timer 35s"));
        assert_eq!(part(&p, "round_history"), Some("Last rounds: CT T CT T CT"));
        assert_eq!(part(&p, "tournament"), Some("IEM Cologne · Group Stage"));
        assert_eq!(
            part(&p, "team_names"),
            Some("Team Spirit (RU) vs FaZe Clan (DE)")
        );
        assert_eq!(
            part(&p, "series"),
            Some("Series Team Spirit 1 - 0 FaZe Clan")
        );
        assert_eq!(
            part(&p, "timeouts"),
            Some("Timeouts left: Team Spirit 2, FaZe Clan 3")
        );

        // Custom picks: Details extras and a few State extras.
        let opts = LiveOptions {
            details_parts: selected(&["team_names", "series", "map"]),
            state_parts: selected(&["spectated", "health", "time_left", "tournament"]),
            ..LiveOptions::default()
        };
        let shown = apply_live_options(&p, &opts);
        assert_eq!(
            shown.details,
            "de_nuke · Team Spirit (RU) vs FaZe Clan (DE) · Series Team Spirit 1 - 0 FaZe Clan"
        );
        assert_eq!(
            shown.state.as_deref(),
            Some("Spectating donk · HP 64 · Bomb timer 35s · IEM Cologne · Group Stage")
        );
    }

    #[test]
    fn spectator_free_camera_is_not_dead() {
        let mut state = PresenceState::new(String::new(), true, true);
        let data = json!({
            "map": {"name": "de_mirage", "mode": "competitive", "phase": "live", "round": 3,
                    "team_ct": {"score": 2}, "team_t": {"score": 1}},
            "round": {"phase": "live"},
            "player": {"activity": "playing", "spectarget": "free"},
            "allplayers": {"76561198000000001": {"name": "donk", "team": "CT"}}
        });
        let p = state.from_gsi(&data);
        assert_eq!(p.state.as_deref(), Some("Free camera · Competitive · Live"));
        assert_eq!(part(&p, "health"), None, "spectating never guesses Dead");
    }

    #[test]
    fn spectator_dead_watched_player_shows_dead() {
        let mut state = PresenceState::new(String::new(), true, true);
        let mut data: Value = fixture(SPECTATOR_GOTV);
        data["allplayers"]["76561198000000001"]
            .as_object_mut()
            .unwrap()
            .remove("state");
        let p = state.from_gsi(&data);
        assert_eq!(
            p.state.as_deref(),
            Some("Spectating donk · CT · Competitive · Live · Bomb planted by karrigan · 35s · Dead · M4A1-S · 8K / 4D / 1A · 2 MVP")
        );
        assert_eq!(part(&p, "health"), Some("Dead"));
        assert_eq!(part(&p, "armor"), None);
        assert_eq!(part(&p, "weapon"), Some("M4A1-S"));
        assert_eq!(part(&p, "kda"), Some("8K / 4D / 1A"));
    }

    #[test]
    fn spectator_target_falls_back_to_raw_player_with_matching_steamid() {
        let mut state = PresenceState::new(String::new(), true, true);
        let mut data: Value = fixture(SPECTATOR_GOTV);
        data["allplayers"]
            .as_object_mut()
            .unwrap()
            .remove("76561198000000001");
        data["player"]["steamid"] = json!("76561198000000001");
        data["player"]["name"] = json!("donk");
        data["player"]["team"] = json!("CT");
        data["player"]["state"] = json!({"health": 64});
        data["player"]["weapons"] = json!({
            "weapon_0": {"name": "weapon_m4a1_silencer", "state": "active", "ammo_clip": 17, "ammo_reserve": 40}
        });
        let p = state.from_gsi(&data);
        assert_eq!(part(&p, "spectated"), Some("Spectating donk"));
        assert_eq!(part(&p, "side"), Some("CT"));
        assert_eq!(part(&p, "health"), Some("HP 64"));
        assert_eq!(part(&p, "weapon"), Some("M4A1-S"));
        assert_eq!(part(&p, "ammo"), Some("17/40"));
        assert_eq!(part(&p, "kda"), None, "no match stats in this block");
    }

    #[test]
    fn spectator_does_not_guess_name_from_observer_player_block() {
        let mut state = PresenceState::new(String::new(), true, true);
        let mut data: Value = fixture(SPECTATOR_GOTV);
        data["allplayers"]
            .as_object_mut()
            .unwrap()
            .remove("76561198000000001");
        let p = state.from_gsi(&data);
        // The raw player block is the observer (steamid ...000), not the target.
        assert_eq!(part(&p, "spectated"), None);
        assert_eq!(part(&p, "health"), None);
        assert_eq!(part(&p, "kda"), None);
    }

    #[test]
    fn round_number_hides_in_warmup_and_gameover() {
        let mut state = PresenceState::new(String::new(), true, true);
        let live = json!({
            "map": {"name": "de_mirage", "phase": "live", "round": 4, "team_ct": {"score": 2}, "team_t": {"score": 2}},
            "round": {"phase": "freezetime"}
        });
        assert_eq!(
            state.from_gsi(&live).details,
            "de_mirage · Round 5 · CT 2 - 2 T"
        );
        let warmup = json!({
            "map": {"name": "de_mirage", "phase": "warmup", "round": 0, "team_ct": {"score": 0}, "team_t": {"score": 0}}
        });
        assert_eq!(state.from_gsi(&warmup).details, "de_mirage · CT 0 - 0 T");
        let over = json!({
            "map": {"name": "de_mirage", "phase": "gameover", "round": 24, "team_ct": {"score": 13}, "team_t": {"score": 11}}
        });
        assert_eq!(state.from_gsi(&over).details, "de_mirage · CT 13 - 11 T");
        // At round over CS2 already moved map.round to the finished round.
        let round_over = json!({
            "map": {"name": "de_mirage", "phase": "live", "round": 21, "team_ct": {"score": 11}, "team_t": {"score": 10}},
            "round": {"phase": "over", "win_team": "CT"}
        });
        assert_eq!(
            state.from_gsi(&round_over).details,
            "de_mirage · Round 21 · CT 11 - 10 T"
        );
        // The next freezetime still has map.round 21: the next round is 22.
        let next_round = json!({
            "map": {"name": "de_mirage", "phase": "live", "round": 21, "team_ct": {"score": 11}, "team_t": {"score": 10}},
            "round": {"phase": "freezetime"}
        });
        assert_eq!(
            state.from_gsi(&next_round).details,
            "de_mirage · Round 22 · CT 11 - 10 T"
        );
    }

    #[test]
    fn bomb_and_round_winner_follow_round_phase() {
        let mut state = PresenceState::new(String::new(), true, true);
        let base = |round: Value| {
            json!({
                "map": {"name": "de_inferno", "mode": "competitive", "phase": "live", "round": 9,
                        "team_ct": {"score": 5}, "team_t": {"score": 4}},
                "round": round,
                "player": {"team": "CT"}
            })
        };
        let live = state.from_gsi(&base(json!({"phase": "live", "bomb": "planted"})));
        assert_eq!(part(&live, "bomb"), Some("Bomb planted"));
        assert_eq!(part(&live, "round_winner"), None);

        // A stale win_team during live play does not show.
        let stale = state.from_gsi(&base(json!({"phase": "live", "win_team": "CT"})));
        assert_eq!(part(&stale, "round_winner"), None);

        let defused = state.from_gsi(&base(
            json!({"phase": "over", "bomb": "defused", "win_team": "CT"}),
        ));
        assert_eq!(part(&defused, "bomb"), Some("Bomb defused"));
        assert_eq!(part(&defused, "round_winner"), Some("CT win the round"));

        // round.bomb stays in the payload between rounds: hide it there.
        let freeze = state.from_gsi(&base(json!({"phase": "freezetime", "bomb": "planted"})));
        assert_eq!(part(&freeze, "bomb"), None);
        let over_stale = state.from_gsi(&base(
            json!({"phase": "over", "bomb": "planted", "win_team": "T"}),
        ));
        assert_eq!(part(&over_stale, "bomb"), None);
        assert_eq!(part(&over_stale, "round_winner"), Some("T win the round"));
    }

    #[test]
    fn missing_state_is_dead_only_after_state_was_seen() {
        let dead_shape = json!({
            "map": {"name": "de_dust2", "mode": "competitive", "phase": "live", "round": 6,
                    "team_ct": {"score": 4}, "team_t": {"score": 2}},
            "round": {"phase": "live"},
            "player": {"team": "CT", "activity": "playing", "weapons": {},
                       "match_stats": {"kills": 3, "assists": 0, "deaths": 1}}
        });
        // Old cfg: no player.state has ever arrived, so do not guess Dead.
        let mut fresh = PresenceState::new(String::new(), true, true);
        let p = fresh.from_gsi(&dead_shape);
        assert_eq!(part(&p, "health"), None);
        assert!(!p.state.unwrap_or_default().contains("Dead"));

        // New cfg: CS2 sends state while alive; its absence later means Dead.
        let mut state = PresenceState::new(String::new(), true, true);
        let alive = json!({
            "map": {"name": "de_dust2", "mode": "competitive", "phase": "live", "round": 6,
                    "team_ct": {"score": 4}, "team_t": {"score": 2}},
            "round": {"phase": "live"},
            "player": {"team": "CT", "activity": "playing", "state": {"health": 100, "armor": 100, "helmet": true}}
        });
        assert_eq!(part(&state.from_gsi(&alive), "health"), Some("HP 100"));
        assert_eq!(part(&state.from_gsi(&dead_shape), "health"), Some("Dead"));

        // health 0 is Dead too.
        let zero = json!({
            "map": {"name": "de_dust2", "mode": "competitive", "phase": "live"},
            "round": {"phase": "live"},
            "player": {"team": "CT", "activity": "playing", "state": {"health": 0, "armor": 0}}
        });
        let p = state.from_gsi(&zero);
        assert_eq!(part(&p, "health"), Some("Dead"));
        assert_eq!(part(&p, "armor"), Some("No armor"));

        // In the menu, a missing state is not Dead.
        let menu = state.from_gsi(&json!({"player": {"activity": "menu"}}));
        assert_eq!(part(&menu, "health"), None);
    }

    #[test]
    fn weapon_names_and_active_slot() {
        assert_eq!(weapon_display_name("weapon_ak47"), "AK-47");
        assert_eq!(weapon_display_name("weapon_m4a1_silencer"), "M4A1-S");
        assert_eq!(weapon_display_name("weapon_usp_silencer"), "USP-S");
        assert_eq!(weapon_display_name("weapon_knife_karambit"), "Karambit");
        assert_eq!(weapon_display_name("weapon_unknown_gun"), "Unknown gun");
        assert_eq!(weapon_display_name(""), "");

        let mut state = PresenceState::new(String::new(), true, true);
        // A weapon that is reloading is still the weapon in hand.
        let data = json!({
            "map": {"name": "de_nuke", "mode": "competitive", "phase": "live"},
            "round": {"phase": "live"},
            "player": {"team": "T", "activity": "playing",
                       "state": {"health": 50, "armor": 0},
                       "weapons": {
                           "weapon_1": {"name": "weapon_glock", "state": "holstered", "ammo_clip": 20, "ammo_reserve": 120},
                           "weapon_2": {"name": "weapon_awp", "state": "reloading", "ammo_clip": 0, "ammo_clip_max": 5, "ammo_reserve": 25}
                       }}
        });
        let p = state.from_gsi(&data);
        assert_eq!(part(&p, "weapon"), Some("AWP"));
        assert_eq!(part(&p, "ammo"), Some("0/25"));

        // Knives have no clip: ammo_clip -1 must not show.
        let knife = json!({
            "map": {"name": "de_nuke", "mode": "competitive", "phase": "live"},
            "round": {"phase": "live"},
            "player": {"team": "T", "activity": "playing",
                       "state": {"health": 50, "armor": 0},
                       "weapons": {"weapon_0": {"name": "weapon_knife", "state": "active", "ammo_clip": -1}}}
        });
        let p = state.from_gsi(&knife);
        assert_eq!(part(&p, "weapon"), Some("Knife"));
        assert_eq!(part(&p, "ammo"), None);
    }

    #[test]
    fn part_selection_builds_custom_lines() {
        let mut state = PresenceState::new(String::new(), true, true);
        let p = state.from_gsi(&json!({
            "map": {"name": "de_mirage", "mode": "competitive", "phase": "live", "round": 13,
                    "team_ct": {"score": 7}, "team_t": {"score": 5}},
            "round": {"phase": "live"},
            "player": {"team": "CT", "activity": "playing",
                       "state": {"health": 87},
                       "weapons": {"weapon_0": {"name": "weapon_ak47", "state": "active"}},
                       "match_stats": {"kills": 12, "assists": 4, "deaths": 9}}
        }));
        // None = default picks.
        let default_shown = apply_live_options(&p, &LiveOptions::default());
        assert_eq!(default_shown.details, p.details);
        assert_eq!(default_shown.state, p.state);
        assert_eq!(default_shown.large_image, p.large_image);
        assert_eq!(default_shown.start, p.start);
        assert!(default_shown.details_parts.is_empty());
        assert!(default_shown.state_parts.is_empty());

        // Picked ids show in card order, not in the order of the list.
        let picked = LiveOptions {
            details_parts: selected(&["score", "map"]),
            state_parts: selected(&["kda", "weapon", "health"]),
            ..LiveOptions::default()
        };
        let shown = apply_live_options(&p, &picked);
        assert_eq!(shown.details, "de_mirage · CT 7 - 5 T");
        assert_eq!(
            shown.state.as_deref(),
            Some("HP 87 · AK-47 · 12K / 9D / 4A")
        );

        // Unknown ids are ignored; empty picks fall back safely.
        let unknown = LiveOptions {
            details_parts: selected(&["map", "not_a_part"]),
            state_parts: selected(&["not_a_part"]),
            ..LiveOptions::default()
        };
        let shown = apply_live_options(&p, &unknown);
        assert_eq!(shown.details, "de_mirage");
        assert!(shown.state.is_none());

        let none = LiveOptions {
            details_parts: Some(Vec::new()),
            state_parts: Some(Vec::new()),
            ..LiveOptions::default()
        };
        let shown = apply_live_options(&p, &none);
        assert_eq!(shown.details, "Counter-Strike 2");
        assert!(shown.state.is_none());
    }

    #[test]
    fn part_catalog_is_consistent_and_ordered() {
        let mut ids: Vec<&str> = PART_SPECS.iter().map(|spec| spec.id).collect();
        let total = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), total, "part ids must be unique");

        for line in [CardLine::Details, CardLine::State] {
            let line_ids: Vec<&str> = PART_SPECS
                .iter()
                .filter(|spec| spec.line == line)
                .map(|spec| spec.id)
                .collect();
            let defaults = default_parts(line);
            assert!(!defaults.is_empty(), "each line needs default parts");
            assert!(defaults.iter().all(|id| line_ids.contains(&id.as_str())));
        }

        // The order the engine builds parts in follows the catalog order.
        let mut state = PresenceState::new(String::new(), true, true);
        let p = state.from_gsi(&fixture(SPECTATOR_GOTV));
        for (line, parts) in [
            (CardLine::Details, &p.details_parts),
            (CardLine::State, &p.state_parts),
        ] {
            let order: Vec<&str> = PART_SPECS
                .iter()
                .filter(|spec| spec.line == line)
                .map(|spec| spec.id)
                .collect();
            let positions: Vec<usize> = parts
                .iter()
                .map(|part| {
                    order
                        .iter()
                        .position(|id| *id == part.id)
                        .unwrap_or_else(|| panic!("part {} is not in the catalog", part.id))
                })
                .collect();
            assert!(
                positions.windows(2).all(|pair| pair[0] < pair[1]),
                "{line:?} parts are out of catalog order: {parts:?}"
            );
        }
    }

    #[test]
    fn show_stats_only_hides_kda() {
        let mut state = PresenceState::new(String::new(), false, true);
        let p = state.from_gsi(&fixture(MATCH_BOMB_PLANTED));
        assert_eq!(part(&p, "kda"), None);
        assert_eq!(part(&p, "mvp"), Some("3 MVP"));
        assert_eq!(part(&p, "health"), Some("HP 34"));
        // A checked kda part does not bring it back while show_stats is off.
        let opts = LiveOptions {
            state_parts: selected(&["kda", "mvp"]),
            ..LiveOptions::default()
        };
        assert_eq!(
            apply_live_options(&p, &opts).state.as_deref(),
            Some("3 MVP")
        );
    }
}
