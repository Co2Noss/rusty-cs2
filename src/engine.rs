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
pub const UI_ASSETS: [&str; 5] = [
    "cs2_menu",
    "team_ct",
    "team_t",
    "team_spec",
    "mode_premier",
];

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
                Some(format!("Config file is not valid JSON: {} ({e})", path.display())),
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
    let show_stats = obj.get("show_stats").and_then(|v| v.as_bool()).unwrap_or(true);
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

    Presence {
        details: detected.details.clone(),
        state: detected.state.clone(),
        start: if options.show_timer { detected.start } else { None },
        large_image,
        large_text,
        small_image,
        small_text,
        buttons,
    }
}

pub struct PresenceState {
    large_image: String,
    show_stats: bool,
    use_art_assets: bool,
    map_name: Option<String>,
    started_at: Option<i64>,
}

impl PresenceState {
    pub fn new(large_image: String, show_stats: bool, use_art_assets: bool) -> Self {
        PresenceState {
            large_image,
            show_stats,
            use_art_assets,
            map_name: None,
            started_at: None,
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
    }

    pub fn from_gsi(&mut self, data: &Value) -> Presence {
        let map_info = object_at(data, "map");
        let round_info = object_at(data, "round");
        let player = object_at(data, "player");

        let map_name = str_at(map_info, "name").unwrap_or("").to_string();
        let display_name = display_map_name(&map_name);
        if self.map_name.as_deref() != Some(map_name.as_str()) {
            self.started_at = if map_name.is_empty() { None } else { Some(unix_now()) };
            self.map_name = Some(map_name.clone());
        }

        let details = if map_name.is_empty() {
            "In main menu".to_string()
        } else {
            let ct_score = num_at(child_at(map_info, "team_ct"), "score");
            let t_score = num_at(child_at(map_info, "team_t"), "score");
            match (ct_score, t_score) {
                (Some(ct), Some(t)) => {
                    format!("{} · CT {} - {} T", display_name, fmt_score(ct), fmt_score(t))
                }
                _ => display_name.to_string(),
            }
        };

        let mode = str_at(map_info, "mode").unwrap_or("").to_lowercase();
        let team = str_at(player, "team");
        let map_key = map_name.to_lowercase();

        let mut parts: Vec<String> = Vec::new();
        if let Some(side) = team {
            if side == "CT" || side == "T" {
                parts.push(side.to_string());
            }
        }
        let mode_text = mode_label(&mode, &map_key);
        if !mode_text.is_empty() {
            parts.push(mode_text);
        }

        let phase_raw = str_at(round_info, "phase")
            .or_else(|| str_at(map_info, "phase"))
            .unwrap_or("")
            .to_lowercase();
        if !phase_raw.is_empty() {
            parts.push(phase_label(&phase_raw));
        }

        let stats = child_at(player, "match_stats");
        let has_stats = stats
            .and_then(|s| s.get("kills"))
            .map(|k| !k.is_null())
            .unwrap_or(false);
        if self.show_stats && has_stats {
            let kills = num_at(stats, "kills").unwrap_or(0.0) as i64;
            let deaths = num_at(stats, "deaths").unwrap_or(0.0) as i64;
            let assists = num_at(stats, "assists").unwrap_or(0.0) as i64;
            // KDA order: kills, deaths, assists.
            parts.push(format!("{kills}K / {deaths}D / {assists}A"));
        }

        let state_text = clip(&parts.join(" · "));
        let state = if state_text.is_empty() {
            None
        } else {
            Some(state_text)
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
                let (key, text) = match team {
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
        }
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
                if last_sent.map(|t| t.elapsed() < MIN_UPDATE_GAP).unwrap_or(false) {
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
    let method = request_line.split_whitespace().next().unwrap_or("").to_string();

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

fn num_at(parent: Option<&Value>, key: &str) -> Option<f64> {
    parent.and_then(|p| p.get(key)).and_then(|v| v.as_f64())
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
        assert_eq!(p.large_text.as_deref(), Some("Counter-Strike 2 · de_mirage"));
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
        assert_eq!(p.details, "de_dust2 · CT 10 - 10 T");
        assert_eq!(
            p.state.as_deref(),
            Some("CT · Competitive · Freeze time · 19K / 17D / 2A")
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
                    assert_eq!(p.details, "de_dust2 · CT 10 - 12 T");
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
}
