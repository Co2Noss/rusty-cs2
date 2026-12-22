//! CS2 route options: Steam SDR relay list, relay pings, firewall rules and
//! NordVPN comparison.
//!
//! Like Steam Route Tool, this module blocks Valve relay regions with
//! outbound Windows Firewall rules so CS2 matchmaking uses the servers you
//! allow. Only Valve relay traffic is blocked; Discord traffic is not
//! changed. Rules are named `RustRPC-<PROTOCOL>-<pop code>` and grouped under
//! "RustRPC Route". Changing rules needs administrator rights: the app starts
//! itself again with `--apply-route-plan <file>` and the "runas" verb, which
//! shows the normal Windows permission prompt. The elevated helper checks
//! the plan, then runs one PowerShell script with Remove-NetFirewallRule and
//! New-NetFirewallRule, and writes the result for the main window.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub const ROUTE_GROUP: &str = "RustRPC Route";
pub const RULE_PREFIX: &str = "RustRPC-";
/// Auto select keeps this many fastest routes and blocks the rest.
pub const AUTO_KEEP: usize = 5;
pub const REGIONS: [&str; 8] = [
    "Europe",
    "North America",
    "South America",
    "Asia",
    "Middle East",
    "Africa",
    "Oceania",
    "Other",
];

const SDR_CONFIG_URL: &str = "https://api.steampowered.com/ISteamApps/GetSDRConfig/v1?appid=730";
const NORDVPN_COUNTRIES_URL: &str = "https://api.nordvpn.com/v1/servers/countries";
const QUICK_TIMEOUT_MS: u32 = 800;
const CAREFUL_TIMEOUT_MS: u32 = 1000;
const QUICK_THREADS: usize = 8;

// ---------------------------------------------------------------------------
// Models and parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Relay {
    pub ip: String,
    pub min_port: u16,
    pub max_port: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pop {
    pub code: String,
    pub desc: String,
    pub region: String,
    pub relays: Vec<Relay>,
}

impl Pop {
    pub fn first_ip(&self) -> Option<&str> {
        self.relays.first().map(|r| r.ip.as_str())
    }

    pub fn min_port(&self) -> u16 {
        self.relays.iter().map(|r| r.min_port).min().unwrap_or(0)
    }

    pub fn max_port(&self) -> u16 {
        self.relays.iter().map(|r| r.max_port).max().unwrap_or(0)
    }

    pub fn remote_ips(&self) -> String {
        let mut ips: Vec<&str> = self.relays.iter().map(|r| r.ip.as_str()).collect();
        ips.sort_unstable();
        ips.dedup();
        ips.join(",")
    }
}

/// Downloads the CS2 relay list from Steam. Runs on a background thread.
pub fn fetch_pops() -> Result<Vec<Pop>, String> {
    let text = http_get(SDR_CONFIG_URL)?;
    parse_pops(&text)
}

/// Parses Steam's SDR config JSON. Routes without relays cannot be blocked,
/// so they are skipped.
pub fn parse_pops(json: &str) -> Result<Vec<Pop>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid Steam route list: {e}"))?;
    let entries = value
        .get("pops")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "The Steam route list has no \"pops\" section.".to_string())?;
    let mut pops = Vec::new();
    for (code, entry) in entries {
        let Some(relays) = entry.get("relays").and_then(|v| v.as_array()) else {
            continue;
        };
        let mut parsed = Vec::new();
        for relay in relays {
            let Some(ip) = relay
                .get("ipv4")
                .and_then(|v| v.as_str())
                .filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
            else {
                continue;
            };
            let Some(range) = relay.get("port_range").and_then(|v| v.as_array()) else {
                continue;
            };
            if range.len() != 2 {
                continue;
            }
            let (Some(min), Some(max)) = (range[0].as_u64(), range[1].as_u64()) else {
                continue;
            };
            if min > max || max > u16::MAX as u64 {
                continue;
            }
            parsed.push(Relay {
                ip: ip.to_string(),
                min_port: min as u16,
                max_port: max as u16,
            });
        }
        if parsed.is_empty() {
            continue;
        }
        let desc = entry
            .get("desc")
            .and_then(|v| v.as_str())
            .unwrap_or(code)
            .to_string();
        let geo = entry.get("geo").and_then(|v| v.as_array());
        let lon = geo.and_then(|g| g.first()).and_then(|v| v.as_f64());
        let lat = geo.and_then(|g| g.get(1)).and_then(|v| v.as_f64());
        let region = classify_region(&desc, lon, lat);
        pops.push(Pop {
            code: code.clone(),
            desc,
            region,
            relays: parsed,
        });
    }
    if pops.is_empty() {
        return Err("The Steam route list has no routes with relays.".to_string());
    }
    pops.sort_by(|a, b| {
        a.desc
            .to_lowercase()
            .cmp(&b.desc.to_lowercase())
            .then_with(|| a.code.cmp(&b.code))
    });
    Ok(pops)
}

/// Assigns a route to a region from its description, like Steam Route Tool.
/// Coordinates are only used when the description names nothing known.
pub fn classify_region(desc: &str, lon: Option<f64>, lat: Option<f64>) -> String {
    const PLACES: [(&str, &[&str]); 7] = [
        (
            "Africa",
            &["South Africa", "Egypt", "Nigeria", "Kenya", "Morocco"],
        ),
        (
            "Europe",
            &[
                "Netherlands",
                "Germany",
                "Austria",
                "Sweden",
                "Poland",
                "England",
                "United Kingdom",
                "France",
                "Spain",
                "Finland",
                "Norway",
                "Denmark",
                "Italy",
                "Ireland",
                "Portugal",
                "Czech",
                "Romania",
                "Hungary",
                "Switzerland",
                "Belgium",
                "Luxembourg",
                "Bulgaria",
                "Greece",
                "Russia",
                "Turkey",
                "Ukraine",
            ],
        ),
        // Checked before Asia, so e.g. "Indiana" does not match "India".
        (
            "North America",
            &[
                "Washington",
                "California",
                "Texas",
                "Illinois",
                "Indiana",
                "Georgia",
                "Virginia",
                "New York",
                "Florida",
                "Oregon",
                "Colorado",
                "Arizona",
                "Canada",
                "Mexico",
                "United States",
                "USA",
            ],
        ),
        (
            "South America",
            &[
                "Peru",
                "Chile",
                "Argentina",
                "Brazil",
                "Colombia",
                "Uruguay",
            ],
        ),
        (
            "Middle East",
            &[
                "United Arab Emirates",
                "UAE",
                "Bahrain",
                "Israel",
                "Saudi",
                "Qatar",
            ],
        ),
        ("Oceania", &["Australia", "New Zealand", "Guam"]),
        (
            "Asia",
            &[
                "India",
                "China",
                "Japan",
                "Korea",
                "Hong Kong",
                "Singapore",
                "Taiwan",
                "Philippines",
                "Thailand",
                "Malaysia",
                "Indonesia",
                "Vietnam",
            ],
        ),
    ];
    let lower = desc.to_lowercase();
    for (region, places) in PLACES {
        if places
            .iter()
            .any(|place| lower.contains(&place.to_lowercase()))
        {
            return region.to_string();
        }
    }
    match (lon, lat) {
        (Some(lon), Some(lat)) => classify_by_coordinates(lon, lat).to_string(),
        _ => "Other".to_string(),
    }
}

fn classify_by_coordinates(lon: f64, lat: f64) -> &'static str {
    if lon < -30.0 {
        return if lat >= 13.0 {
            "North America"
        } else {
            "South America"
        };
    }
    if (lon >= 110.0 && lat < 0.0) || (lon >= 140.0 && lat < 25.0) {
        return "Oceania";
    }
    if lat >= 35.0 && lon < 45.0 {
        return "Europe";
    }
    if (34.0..60.0).contains(&lon) && (12.0..42.0).contains(&lat) {
        return "Middle East";
    }
    if lon < 52.0 && lat < 35.0 {
        return "Africa";
    }
    "Asia"
}

// ---------------------------------------------------------------------------
// Ping
// ---------------------------------------------------------------------------

/// Pings every route and returns `(pop code, round-trip ms)` pairs. Runs
/// several pings at once for speed, then retries the silent hosts one at a
/// time (some routers drop parallel pings).
pub fn ping_all(pops: &[Pop]) -> Vec<(String, Option<u32>)> {
    let targets: Vec<(String, String)> = pops
        .iter()
        .filter_map(|p| p.first_ip().map(|ip| (p.code.clone(), ip.to_string())))
        .collect();
    let n = targets.len();
    let results: Vec<AtomicU32> = (0..n).map(|_| AtomicU32::new(u32::MAX)).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers = QUICK_THREADS.min(n.max(1));
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                if let Some(ms) = ping_once(&targets[i].1, QUICK_TIMEOUT_MS) {
                    results[i].store(ms, Ordering::Relaxed);
                }
            });
        }
    });
    for i in 0..n {
        if results[i].load(Ordering::Relaxed) == u32::MAX {
            if let Some(ms) = ping_once(&targets[i].1, CAREFUL_TIMEOUT_MS) {
                results[i].store(ms, Ordering::Relaxed);
            }
        }
    }
    targets
        .iter()
        .enumerate()
        .map(|(i, (code, _))| {
            let ms = results[i].load(Ordering::Relaxed);
            (code.clone(), if ms == u32::MAX { None } else { Some(ms) })
        })
        .collect()
}

#[cfg(windows)]
fn ping_once(ip: &str, timeout_ms: u32) -> Option<u32> {
    use std::net::Ipv4Addr;
    let ipv4: Ipv4Addr = ip.parse().ok()?;
    // Network byte order, as IcmpSendEcho expects (same layout as inet_addr).
    let dest = u32::from_ne_bytes(ipv4.octets());
    unsafe {
        let handle = win::IcmpCreateFile();
        if handle.is_null() || handle == win::INVALID_HANDLE_VALUE {
            return None;
        }
        let mut buffer = [0u64; 16];
        let request = *b"RustRPC!";
        let sent = win::IcmpSendEcho(
            handle,
            dest,
            request.as_ptr() as *const std::ffi::c_void,
            request.len() as u16,
            std::ptr::null(),
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            (buffer.len() * 8) as u32,
            timeout_ms,
        );
        win::IcmpCloseHandle(handle);
        if sent == 0 {
            return None;
        }
        let reply = &*(buffer.as_ptr() as *const win::IcmpEchoReply);
        if reply.status == 0 {
            Some(reply.round_trip_time)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn ping_once(_ip: &str, _timeout_ms: u32) -> Option<u32> {
    None
}

// ---------------------------------------------------------------------------
// Saved state (routes.json)
// ---------------------------------------------------------------------------

/// `blocked` is the route selection. `applied` lists the routes whose
/// firewall rules are in place. `direct_pings` holds the last pings measured
/// without NordVPN; `vpn_pings` holds the last pings measured with NordVPN on
/// the default route. The page shows only the readings of the active mode, so
/// cached pings of the other mode are never shown as current.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RouteFile {
    #[serde(default)]
    pub blocked: Vec<String>,
    #[serde(default)]
    pub applied: Vec<String>,
    #[serde(default)]
    pub direct_pings: HashMap<String, u32>,
    #[serde(default)]
    pub vpn_pings: HashMap<String, u32>,
    /// Older versions saved one ping map with no connection mode. It is read
    /// as Direct pings and is not written again.
    #[serde(default, rename = "pings", skip_serializing)]
    pub legacy_pings: HashMap<String, u32>,
}

impl RouteFile {
    /// The pings measured on the connection mode that is active now.
    pub fn current_pings(&self, via_vpn: bool) -> &HashMap<String, u32> {
        if via_vpn {
            &self.vpn_pings
        } else {
            &self.direct_pings
        }
    }

    /// The pings of the other connection mode, for the comparison text.
    pub fn other_pings(&self, via_vpn: bool) -> &HashMap<String, u32> {
        if via_vpn {
            &self.direct_pings
        } else {
            &self.vpn_pings
        }
    }
}

pub fn load_state(path: &Path) -> RouteFile {
    let mut state = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<RouteFile>(&text).ok())
        .unwrap_or_default();
    if state.direct_pings.is_empty() && state.vpn_pings.is_empty() && !state.legacy_pings.is_empty()
    {
        state.direct_pings = std::mem::take(&mut state.legacy_pings);
    }
    state
}

pub fn save_state(path: &Path, state: &RouteFile) -> Result<(), String> {
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())? + "\n";
    fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Returns the routes to block so only the `keep` fastest routes with a known
/// ping stay allowed. Returns `None` when no ping is known yet.
pub fn auto_select_blocked(
    pops: &[Pop],
    pings: &HashMap<String, u32>,
    keep: usize,
) -> Option<Vec<String>> {
    let mut known: Vec<(&str, u32)> = pops
        .iter()
        .filter_map(|p| pings.get(&p.code).map(|ms| (p.code.as_str(), *ms)))
        .collect();
    if known.is_empty() {
        return None;
    }
    known.sort_by_key(|(_, ms)| *ms);
    let keep: Vec<&str> = known.into_iter().take(keep).map(|(c, _)| c).collect();
    Some(
        pops.iter()
            .filter(|p| !keep.contains(&p.code.as_str()))
            .map(|p| p.code.clone())
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// NordVPN
// ---------------------------------------------------------------------------

/// State of the NordVPN app on this PC. Detection uses the network adapters
/// and the Windows default route; it never reads NordVPN account data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VpnState {
    /// Tunnel type when a NordVPN adapter is up, for example "NordLynx".
    pub tunnel: Option<String>,
    /// True when Windows sends the default route through that tunnel, so
    /// pings from this app go through NordVPN too. False when the tunnel is
    /// up in split-tunnel mode that only redirects selected apps.
    pub default_route: bool,
}

/// Finds the installed NordVPN app launcher. Its built-in flags control the
/// app: `--connect [--group-name <country>]` and `--disconnect`.
pub fn find_nordvpn() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = std::env::var_os(var) {
            candidates.push(PathBuf::from(base).join("NordVPN").join("NordVPN.exe"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Programs")
                .join("NordVPN")
                .join("NordVPN.exe"),
        );
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// A NordVPN country or group name that is safe to pass to the app.
pub fn valid_group_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.chars().count() <= 80
        && !name.starts_with('-')
        && !name.chars().any(|c| c.is_control())
}

/// Arguments for the NordVPN launcher. `None` or an empty group connects to
/// the best server. Args go straight to the process, never through a shell.
pub fn connect_args(group: Option<&str>) -> Vec<String> {
    let mut args = vec!["--connect".to_string()];
    let name = group.map(str::trim).filter(|name| valid_group_name(name));
    if let Some(name) = name {
        args.push("--group-name".to_string());
        args.push(name.to_string());
    }
    args
}

pub fn disconnect_args() -> Vec<String> {
    vec!["--disconnect".to_string()]
}

/// Sends one command to the NordVPN app and returns at once. The app is a GUI
/// program, so the result is read from the tunnel state, not from output.
#[cfg(windows)]
pub fn run_nordvpn(exe: &Path, args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Cannot start the NordVPN app: {e}"))
}

#[cfg(not(windows))]
pub fn run_nordvpn(_exe: &Path, _args: &[String]) -> Result<(), String> {
    Err("Route options need Windows.".to_string())
}

/// Parses the public NordVPN country list. Countries without servers are left
/// out; names are trimmed, sorted and de-duplicated.
pub fn parse_nordvpn_countries(json: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid NordVPN country list: {e}"))?;
    let list = value
        .as_array()
        .ok_or_else(|| "The NordVPN country list is not a list.".to_string())?;
    let mut names: Vec<String> = list
        .iter()
        .filter(|country| {
            country
                .get("serverCount")
                .and_then(|n| n.as_u64())
                .map(|n| n > 0)
                .unwrap_or(true)
        })
        .filter_map(|country| country.get("name").and_then(|n| n.as_str()))
        .map(str::trim)
        .filter(|name| valid_group_name(name))
        .map(|name| name.to_string())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    if names.is_empty() {
        return Err("The NordVPN country list is empty.".to_string());
    }
    Ok(names)
}

/// Downloads the NordVPN country list. Runs on a background thread.
pub fn fetch_nordvpn_countries() -> Result<Vec<String>, String> {
    let text = http_get(NORDVPN_COUNTRIES_URL)?;
    parse_nordvpn_countries(&text)
}

/// True when an adapter name or description belongs to NordVPN (NordLynx,
/// NordWhisper, OpenVPN or TAP). Only called for adapters that are up.
pub fn is_nordvpn_adapter(name: &str, description: &str) -> bool {
    let text = format!("{name} {description}").to_ascii_lowercase();
    text.contains("nordlynx") || text.contains("nordwhisper") || text.contains("nordvpn")
}

/// Short tunnel label for an adapter that `is_nordvpn_adapter` accepts.
pub fn nordvpn_protocol(name: &str, description: &str) -> &'static str {
    let text = format!("{name} {description}").to_ascii_lowercase();
    if text.contains("nordlynx") || text.contains("wireguard") {
        "NordLynx"
    } else if text.contains("nordwhisper") {
        "NordWhisper"
    } else if text.contains("openvpn") || text.contains("tap-") {
        "OpenVPN"
    } else {
        "NordVPN"
    }
}

#[cfg(windows)]
struct UpAdapter {
    if_index: u32,
    name: String,
    description: String,
}

#[cfg(windows)]
unsafe fn wide_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

/// Lists the network adapters that are up, with their IPv4 interface index.
#[cfg(windows)]
fn up_adapters() -> Vec<UpAdapter> {
    const AF_INET: u32 = 2;
    // Skip unicast, anycast, multicast and DNS server lists.
    const FLAGS: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0008;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    let mut size: u32 = 0;
    let first = unsafe {
        win::GetAdaptersAddresses(
            AF_INET,
            FLAGS,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if first != ERROR_BUFFER_OVERFLOW || size == 0 {
        return Vec::new();
    }
    let mut buffer: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
    let ret = unsafe {
        win::GetAdaptersAddresses(
            AF_INET,
            FLAGS,
            std::ptr::null_mut(),
            buffer.as_mut_ptr() as *mut win::IpAdapterAddresses,
            &mut size,
        )
    };
    if ret != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut ptr = buffer.as_ptr() as *const win::IpAdapterAddresses;
    unsafe {
        while !ptr.is_null() {
            let adapter = &*ptr;
            if adapter.oper_status == 1 {
                out.push(UpAdapter {
                    if_index: adapter.if_index,
                    name: wide_to_string(adapter.friendly_name),
                    description: wide_to_string(adapter.description),
                });
            }
            ptr = adapter.next;
        }
    }
    out
}

/// Interface index of the route Windows uses for internet addresses.
#[cfg(windows)]
fn default_route_if_index() -> Option<u32> {
    unsafe {
        let mut row: win::MibIpforwardRow = std::mem::zeroed();
        // 1.1.1.1 has the same bytes in both byte orders.
        let dest = u32::from_ne_bytes([1, 1, 1, 1]);
        if win::GetBestRoute(dest, 0, &mut row) == 0 {
            Some(row.forward_if_index)
        } else {
            None
        }
    }
}

/// Picks the NordVPN tunnel among up adapters. The adapter that owns the
/// default route wins; without one, the first NordVPN adapter is used with
/// `default_route = false` (split tunneling for selected apps only).
pub fn pick_vpn_state(adapters: &[(u32, &str, &str)], default_if_index: Option<u32>) -> VpnState {
    let mut found: Option<VpnState> = None;
    for (if_index, name, description) in adapters {
        if !is_nordvpn_adapter(name, description) {
            continue;
        }
        let state = VpnState {
            tunnel: Some(nordvpn_protocol(name, description).to_string()),
            default_route: default_if_index == Some(*if_index),
        };
        if state.default_route {
            return state;
        }
        if found.is_none() {
            found = Some(state);
        }
    }
    found.unwrap_or_default()
}

/// Reads the NordVPN state from Windows. Runs on the UI thread but takes only
/// a few microseconds; callers check it about once a second.
#[cfg(windows)]
pub fn vpn_state() -> VpnState {
    let adapters = up_adapters();
    if adapters.is_empty() {
        return VpnState::default();
    }
    let list: Vec<(u32, &str, &str)> = adapters
        .iter()
        .map(|a| (a.if_index, a.name.as_str(), a.description.as_str()))
        .collect();
    pick_vpn_state(&list, default_route_if_index())
}

#[cfg(not(windows))]
pub fn vpn_state() -> VpnState {
    VpnState::default()
}

// ---------------------------------------------------------------------------
// Windows Firewall rules
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRule {
    pub name: String,
    /// "UDP" or "TCP".
    pub protocol: String,
    pub remote_ips: String,
    pub remote_ports: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallPlan {
    /// Rules to create. Every apply first removes all rules in the
    /// "RustRPC Route" group, so stale rules are cleaned up too.
    #[serde(default)]
    pub rules: Vec<FirewallRule>,
}

fn sanitize_code(code: &str) -> String {
    code.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn rule_name(protocol: &str, code: &str) -> String {
    format!("{RULE_PREFIX}{protocol}-{}", sanitize_code(code))
}

/// Builds the rules for the blocked routes: one UDP rule and one TCP rule
/// per route. All relays of a route share one rule that covers their
/// combined address list and port range. Ping (ICMP) is not blocked, so
/// Ping All can still measure blocked routes.
pub fn build_plan(pops: &[Pop], blocked: &[String]) -> FirewallPlan {
    let mut rules = Vec::new();
    for pop in pops {
        if !blocked.iter().any(|code| code == &pop.code) {
            continue;
        }
        let remote_ips = pop.remote_ips();
        let ports = format!("{}-{}", pop.min_port(), pop.max_port());
        rules.push(FirewallRule {
            name: rule_name("UDP", &pop.code),
            protocol: "UDP".to_string(),
            remote_ips: remote_ips.clone(),
            remote_ports: Some(ports.clone()),
        });
        rules.push(FirewallRule {
            name: rule_name("TCP", &pop.code),
            protocol: "TCP".to_string(),
            remote_ips,
            remote_ports: Some(ports),
        });
    }
    FirewallPlan { rules }
}

fn valid_ipv4_list(text: &str) -> bool {
    let parts: Vec<&str> = text.split(',').collect();
    (1..=64).contains(&parts.len())
        && parts
            .iter()
            .all(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
}

fn valid_port_range(text: &str) -> bool {
    let Some((min, max)) = text.split_once('-') else {
        return false;
    };
    match (min.parse::<u16>(), max.parse::<u16>()) {
        (Ok(min), Ok(max)) => min > 0 && min <= max,
        _ => false,
    }
}

/// Checks a plan before the elevated helper turns it into firewall rules.
/// The plan file lives in the temp folder, so the helper never trusts it.
pub fn validate_plan(plan: &FirewallPlan) -> Result<(), String> {
    if plan.rules.len() > 400 {
        return Err("The route plan has too many rules.".to_string());
    }
    for rule in &plan.rules {
        let valid_name = rule.name.starts_with(RULE_PREFIX)
            && rule.name.len() <= 64
            && rule
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid_name {
            return Err(format!(
                "Invalid rule name in the route plan: {}",
                rule.name
            ));
        }
        if !valid_ipv4_list(&rule.remote_ips) {
            return Err(format!(
                "Invalid relay address in the route plan for {}.",
                rule.name
            ));
        }
        match rule.protocol.as_str() {
            "UDP" | "TCP" => {
                let ok = rule
                    .remote_ports
                    .as_deref()
                    .map(valid_port_range)
                    .unwrap_or(false);
                if !ok {
                    return Err(format!(
                        "Invalid port range in the route plan for {}.",
                        rule.name
                    ));
                }
            }
            other => {
                return Err(format!("Invalid protocol in the route plan: {other}"));
            }
        }
    }
    Ok(())
}

/// The PowerShell script that the elevated helper runs: it removes all rules
/// in the RustRPC Route group (also stale ones), then adds the planned rules.
/// Values are checked by `validate_plan` before they are put in the script.
pub fn powershell_script(plan: &FirewallPlan) -> String {
    let mut script = String::new();
    script.push_str("$ErrorActionPreference = 'Stop'\n");
    script.push_str(&format!(
        "Remove-NetFirewallRule -Group '{ROUTE_GROUP}' -ErrorAction SilentlyContinue\n"
    ));
    for rule in &plan.rules {
        let protocol = rule.protocol.as_str();
        let ips = rule
            .remote_ips
            .split(',')
            .map(|ip| format!("'{ip}'"))
            .collect::<Vec<_>>()
            .join(",");
        script.push_str(&format!(
            "New-NetFirewallRule -DisplayName '{}' -Group '{ROUTE_GROUP}' -Direction Outbound -Action Block -Protocol {protocol} -RemoteAddress {ips}",
            rule.name
        ));
        if let Some(ports) = &rule.remote_ports {
            script.push_str(&format!(" -RemotePort '{ports}'"));
        }
        script.push_str(" -Profile Any -Enabled True | Out-Null\n");
    }
    script
}

/// Runs the plan with administrator rights and waits for the result. Shows
/// the normal Windows permission prompt.
pub fn apply_plan(plan: &FirewallPlan) -> Result<(), String> {
    validate_plan(plan)?;
    let exe = std::env::current_exe().map_err(|e| format!("Cannot find the app path: {e}"))?;
    let stamp = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let plan_path = std::env::temp_dir().join(format!("rustrpc-route-plan-{stamp}-{nanos}.json"));
    let result_path = result_path_for(&plan_path);
    let text = serde_json::to_string(plan).map_err(|e| e.to_string())?;
    fs::write(&plan_path, text).map_err(|e| format!("Cannot write the route plan: {e}"))?;
    let params = format!("--apply-route-plan \"{}\"", plan_path.display());
    let run = shell_execute_runas_wait(&exe, &params, 60_000);
    let outcome = (|| -> Result<(), String> {
        // Read the helper's result file even when the helper exits non-zero:
        // it holds the real error message from Windows Firewall.
        let exit_code = run?;
        let text = fs::read_to_string(&result_path).map_err(|_| {
            format!("The administrator helper did not return a result (exit code {exit_code}).")
        })?;
        #[derive(Deserialize)]
        struct HelperResult {
            #[serde(default)]
            ok: bool,
            #[serde(default)]
            error: Option<String>,
        }
        let result: HelperResult = serde_json::from_str(&text).map_err(|_| {
            format!(
                "The administrator helper returned an unreadable result (exit code {exit_code})."
            )
        })?;
        if result.ok {
            Ok(())
        } else {
            Err(result
                .error
                .unwrap_or_else(|| "The firewall rules could not be applied.".to_string()))
        }
    })();
    let _ = fs::remove_file(&plan_path);
    let _ = fs::remove_file(&result_path);
    outcome
}

fn result_path_for(plan_path: &Path) -> PathBuf {
    let mut name = plan_path.as_os_str().to_os_string();
    name.push(".result");
    PathBuf::from(name)
}

fn script_path_for(plan_path: &Path) -> PathBuf {
    let mut name = plan_path.as_os_str().to_os_string();
    name.push(".ps1");
    PathBuf::from(name)
}

/// Entry point for `cs2-rpc.exe --apply-route-plan <file>`: runs the
/// PowerShell firewall commands from the plan and writes `<file>.result` for
/// the main window.
pub fn run_apply_plan_cli(plan_path: &Path) -> i32 {
    let result = apply_plan_commands(plan_path);
    let json = match &result {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(err) => serde_json::json!({ "ok": false, "error": err }),
    };
    let _ = fs::write(result_path_for(plan_path), json.to_string());
    if result.is_ok() {
        0
    } else {
        1
    }
}

#[cfg(windows)]
fn apply_plan_commands(plan_path: &Path) -> Result<(), String> {
    let text =
        fs::read_to_string(plan_path).map_err(|e| format!("Cannot read the route plan: {e}"))?;
    let plan: FirewallPlan =
        serde_json::from_str(&text).map_err(|e| format!("Invalid route plan: {e}"))?;
    validate_plan(&plan)?;
    let script_path = script_path_for(plan_path);
    fs::write(&script_path, powershell_script(&plan))
        .map_err(|e| format!("Cannot write the firewall script: {e}"))?;
    let result = run_powershell_script(&script_path);
    let _ = fs::remove_file(&script_path);
    result
}

#[cfg(windows)]
fn run_powershell_script(script_path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Cannot run PowerShell: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let mut text = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        text = out;
    } else if !out.is_empty() {
        text.push(' ');
        text.push_str(&out);
    }
    // Error records span many lines; keep the message short.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().take(300).collect();
    if text.is_empty() {
        Err("Windows Firewall rejected the rules.".to_string())
    } else {
        Err(format!("Windows Firewall rejected the rules: {text}"))
    }
}

#[cfg(not(windows))]
fn apply_plan_commands(_plan_path: &Path) -> Result<(), String> {
    Err("Route options need Windows.".to_string())
}

// ---------------------------------------------------------------------------
// Windows API
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[repr(C)]
    pub struct IpOptionInformation {
        pub ttl: u8,
        pub tos: u8,
        pub flags: u8,
        pub options_size: u8,
        pub options_data: u32,
    }

    #[repr(C)]
    pub struct IcmpEchoReply {
        pub address: u32,
        pub status: u32,
        pub round_trip_time: u32,
        pub data_size: u16,
        pub reserved: u16,
        pub data: *const c_void,
        pub options: IpOptionInformation,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        pub fn IcmpCreateFile() -> Handle;
        pub fn IcmpSendEcho(
            handle: Handle,
            dest: u32,
            request_data: *const c_void,
            request_size: u16,
            request_options: *const IpOptionInformation,
            reply_buffer: *mut c_void,
            reply_size: u32,
            timeout: u32,
        ) -> u32;
        pub fn IcmpCloseHandle(handle: Handle) -> i32;
    }

    #[link(name = "winhttp")]
    extern "system" {
        pub fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            bypass: *const u16,
            flags: u32,
        ) -> Handle;
        pub fn WinHttpConnect(
            session: Handle,
            server: *const u16,
            port: u16,
            reserved: u32,
        ) -> Handle;
        pub fn WinHttpOpenRequest(
            connect: Handle,
            verb: *const u16,
            object: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const u16,
            flags: u32,
        ) -> Handle;
        pub fn WinHttpSendRequest(
            request: Handle,
            headers: *const u16,
            headers_len: u32,
            optional: *mut c_void,
            optional_len: u32,
            total_len: u32,
            context: usize,
        ) -> i32;
        pub fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
        pub fn WinHttpQueryHeaders(
            request: Handle,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_len: *mut u32,
            index: *mut u32,
        ) -> i32;
        pub fn WinHttpQueryDataAvailable(request: Handle, available: *mut u32) -> i32;
        pub fn WinHttpReadData(
            request: Handle,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        pub fn WinHttpCloseHandle(handle: Handle) -> i32;
        pub fn WinHttpSetTimeouts(
            session: Handle,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
    }

    /// IPv4 part of IP_ADAPTER_ADDRESSES_LH. Only the fields up to
    /// OperStatus are declared; they keep the Windows layout.
    #[repr(C)]
    pub struct IpAdapterAddresses {
        pub length: u32,
        pub if_index: u32,
        pub next: *const IpAdapterAddresses,
        pub adapter_name: *const u8,
        pub first_unicast: *const c_void,
        pub first_anycast: *const c_void,
        pub first_multicast: *const c_void,
        pub first_dns_server: *const c_void,
        pub dns_suffix: *const u16,
        pub description: *const u16,
        pub friendly_name: *const u16,
        pub physical_address: [u8; 8],
        pub physical_address_length: u32,
        pub flags: u32,
        pub mtu: u32,
        pub if_type: u32,
        pub oper_status: u32,
    }

    #[repr(C)]
    pub struct MibIpforwardRow {
        pub forward_dest: u32,
        pub forward_mask: u32,
        pub forward_policy: u32,
        pub forward_next_hop: u32,
        pub forward_if_index: u32,
        pub forward_type: u32,
        pub forward_proto: u32,
        pub forward_age: u32,
        pub forward_next_hop_as: u32,
        pub forward_metric1: u32,
        pub forward_metric2: u32,
        pub forward_metric3: u32,
        pub forward_metric4: u32,
        pub forward_metric5: u32,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        pub fn GetAdaptersAddresses(
            family: u32,
            flags: u32,
            reserved: *mut c_void,
            addresses: *mut IpAdapterAddresses,
            size: *mut u32,
        ) -> u32;
        pub fn GetBestRoute(
            dest_addr: u32,
            source_addr: u32,
            best_route: *mut MibIpforwardRow,
        ) -> u32;
    }

    #[repr(C)]
    pub struct ShellExecuteInfoW {
        pub cb_size: u32,
        pub f_mask: u32,
        pub hwnd: *mut c_void,
        pub lp_verb: *const u16,
        pub lp_file: *const u16,
        pub lp_parameters: *const u16,
        pub lp_directory: *const u16,
        pub n_show: i32,
        pub h_inst_app: *mut c_void,
        pub lp_id_list: *mut c_void,
        pub lp_class: *const u16,
        pub hkey_class: *mut c_void,
        pub dw_hot_key: u32,
        pub h_icon_or_monitor: *mut c_void,
        pub h_process: *mut c_void,
    }

    #[link(name = "shell32")]
    extern "system" {
        pub fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        pub fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn GetLastError() -> u32;
    }

    #[link(name = "ole32")]
    extern "system" {
        pub fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        pub fn CoUninitialize();
    }
}

#[cfg(windows)]
fn http_get(url: &str) -> Result<String, String> {
    use std::ffi::c_void;
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only https addresses are supported.".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let host_w = wide(host);
    let path_w = wide(path);
    let verb_w = wide("GET");
    let agent_w = wide(concat!("RustRPC/", env!("CARGO_PKG_VERSION")));
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
    const STATUS_CODE_NUMBER: u32 = 0x2000_0013;
    unsafe {
        let session = win::WinHttpOpen(agent_w.as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        if session.is_null() {
            return Err("Cannot start WinHTTP.".to_string());
        }
        win::WinHttpSetTimeouts(session, 8000, 8000, 12000, 12000);
        let connect = win::WinHttpConnect(session, host_w.as_ptr(), 443, 0);
        if connect.is_null() {
            win::WinHttpCloseHandle(session);
            return Err("Cannot connect to the server.".to_string());
        }
        let request = win::WinHttpOpenRequest(
            connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            win::WinHttpCloseHandle(connect);
            win::WinHttpCloseHandle(session);
            return Err("Cannot create the web request.".to_string());
        }
        let fetched = (|| -> Result<String, String> {
            if win::WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0)
                == 0
            {
                return Err("Cannot send the web request.".to_string());
            }
            if win::WinHttpReceiveResponse(request, std::ptr::null_mut()) == 0 {
                return Err("The server did not answer.".to_string());
            }
            let mut status: u32 = 0;
            let mut len = std::mem::size_of::<u32>() as u32;
            let ok = win::WinHttpQueryHeaders(
                request,
                STATUS_CODE_NUMBER,
                std::ptr::null(),
                &mut status as *mut u32 as *mut c_void,
                &mut len,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                return Err("Cannot read the answer from the server.".to_string());
            }
            if status != 200 {
                return Err(format!("The server returned HTTP status {status}."));
            }
            let mut body: Vec<u8> = Vec::new();
            loop {
                let mut available: u32 = 0;
                if win::WinHttpQueryDataAvailable(request, &mut available) == 0 {
                    return Err("Cannot read the answer from the server.".to_string());
                }
                if available == 0 {
                    break;
                }
                let chunk = available.min(64 * 1024) as usize;
                let start = body.len();
                body.resize(start + chunk, 0);
                let mut read: u32 = 0;
                if win::WinHttpReadData(
                    request,
                    body[start..].as_mut_ptr() as *mut c_void,
                    chunk as u32,
                    &mut read,
                ) == 0
                {
                    return Err("Cannot read the answer from the server.".to_string());
                }
                body.truncate(start + read as usize);
                if body.len() > 4_000_000 {
                    return Err("The answer is too large.".to_string());
                }
            }
            String::from_utf8(body).map_err(|_| "The answer is not valid text.".to_string())
        })();
        win::WinHttpCloseHandle(request);
        win::WinHttpCloseHandle(connect);
        win::WinHttpCloseHandle(session);
        fetched
    }
}

#[cfg(not(windows))]
fn http_get(_url: &str) -> Result<String, String> {
    Err("Route options need Windows.".to_string())
}

/// Starts this exe again with the "runas" verb and waits for it to exit.
/// Returns the helper's exit code.
#[cfg(windows)]
fn shell_execute_runas_wait(exe: &Path, params: &str, timeout_ms: u32) -> Result<u32, String> {
    use std::os::windows::ffi::OsStrExt;
    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }
    let verb = wide(std::ffi::OsStr::new("runas"));
    let file = wide(exe.as_os_str());
    let params_w = wide(std::ffi::OsStr::new(params));
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
    const SEE_MASK_FLAG_NO_UI: u32 = 0x0000_0400;
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    unsafe {
        // ShellExecuteEx asks for COM; initialize it on this worker thread.
        let com = win::CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let result = (|| -> Result<u32, String> {
            let mut info = win::ShellExecuteInfoW {
                cb_size: std::mem::size_of::<win::ShellExecuteInfoW>() as u32,
                f_mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                hwnd: std::ptr::null_mut(),
                lp_verb: verb.as_ptr(),
                lp_file: file.as_ptr(),
                lp_parameters: params_w.as_ptr(),
                lp_directory: std::ptr::null(),
                n_show: 0,
                h_inst_app: std::ptr::null_mut(),
                lp_id_list: std::ptr::null_mut(),
                lp_class: std::ptr::null(),
                hkey_class: std::ptr::null_mut(),
                dw_hot_key: 0,
                h_icon_or_monitor: std::ptr::null_mut(),
                h_process: std::ptr::null_mut(),
            };
            if win::ShellExecuteExW(&mut info) == 0 {
                let code = win::GetLastError();
                return Err(if code == 1223 {
                    "Administrator permission was cancelled.".to_string()
                } else {
                    format!("Cannot start the administrator helper (Windows error {code}).")
                });
            }
            let handle = info.h_process;
            if handle.is_null() {
                return Err("The administrator helper did not start.".to_string());
            }
            let wait = win::WaitForSingleObject(handle, timeout_ms);
            if wait != 0 {
                win::CloseHandle(handle);
                return Err("Timed out waiting for the administrator helper.".to_string());
            }
            let mut exit_code: u32 = 0;
            win::GetExitCodeProcess(handle, &mut exit_code);
            win::CloseHandle(handle);
            Ok(exit_code)
        })();
        if com >= 0 {
            win::CoUninitialize();
        }
        result
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn pop(code: &str, desc: &str, region: &str, relays: &[(&str, u16, u16)]) -> Pop {
        Pop {
            code: code.to_string(),
            desc: desc.to_string(),
            region: region.to_string(),
            relays: relays
                .iter()
                .map(|(ip, min, max)| Relay {
                    ip: ip.to_string(),
                    min_port: *min,
                    max_port: *max,
                })
                .collect(),
        }
    }

    #[test]
    fn parses_pops_and_skips_routes_without_relays() {
        let json = r#"{
            "pops": {
                "fra": {"desc": "Frankfurt (Germany)", "geo": [8.68, 50.11], "relays": [
                    {"ipv4": "155.133.248.36", "port_range": [27015, 27060]},
                    {"ipv4": "155.133.248.37", "port_range": [27015, 27060]}
                ]},
                "ctu": {"desc": "Alibaba Cloud Chengdu (China)", "geo": [103.7, 30.7]},
                "iad": {"desc": "Washington (Virginia)", "geo": [-77.5, 38.9], "relays": [
                    {"ipv4": "162.254.199.170", "port_range": [27015, 27140]}
                ]}
            }
        }"#;
        let pops = parse_pops(json).unwrap();
        assert_eq!(pops.len(), 2);
        assert!(pops.iter().all(|p| p.code != "ctu"));
        let fra = pops.iter().find(|p| p.code == "fra").unwrap();
        assert_eq!(fra.desc, "Frankfurt (Germany)");
        assert_eq!(fra.region, "Europe");
        assert_eq!(fra.first_ip(), Some("155.133.248.36"));
        assert_eq!(fra.min_port(), 27015);
        assert_eq!(fra.max_port(), 27060);
        assert_eq!(fra.remote_ips(), "155.133.248.36,155.133.248.37");
        let iad = pops.iter().find(|p| p.code == "iad").unwrap();
        assert_eq!(iad.region, "North America");

        assert!(parse_pops("not json").is_err());
        assert!(parse_pops(r#"{"pops":{}}"#).is_err());
        assert!(parse_pops(r#"{"pops":{"ams":{"desc":"x","relays":[]}}}"#).is_err());
        // A relay with an invalid address is skipped.
        let bad = r#"{"pops":{"fra":{"desc":"Frankfurt (Germany)","relays":[
            {"ipv4":"not-an-ip","port_range":[27015,27060]},
            {"ipv4":"1.2.3.4","port_range":[27015,27060]}
        ]}}}"#;
        assert_eq!(parse_pops(bad).unwrap()[0].relays.len(), 1);
    }

    #[test]
    fn classifies_regions_from_places_then_coordinates() {
        assert_eq!(
            classify_region("Dallas (Texas)", None, None),
            "North America"
        );
        assert_eq!(classify_region("Warsaw (Poland)", None, None), "Europe");
        assert_eq!(classify_region("Mumbai (India)", None, None), "Asia");
        // "Indiana" must not match "India".
        assert_eq!(
            classify_region("Indianapolis (Indiana)", None, None),
            "North America"
        );
        assert_eq!(classify_region("Sydney (Australia)", None, None), "Oceania");
        assert_eq!(
            classify_region("Dubai (United Arab Emirates)", None, None),
            "Middle East"
        );
        assert_eq!(
            classify_region("Sao Paulo (Brazil)", None, None),
            "South America"
        );
        assert_eq!(
            classify_region("Johannesburg (South Africa)", None, None),
            "Africa"
        );
        // Unknown name: fall back to coordinates, or Other without them.
        assert_eq!(
            classify_region("Mystery POP", Some(4.9), Some(52.37)),
            "Europe"
        );
        assert_eq!(classify_region("Mystery POP", None, None), "Other");
    }

    #[test]
    fn firewall_plan_builds_rules_and_powershell_script() {
        let pops = vec![
            pop(
                "fra",
                "Frankfurt (Germany)",
                "Europe",
                &[("1.2.3.4", 27015, 27060), ("1.2.3.5", 27015, 27080)],
            ),
            pop(
                "atl",
                "Atlanta (Georgia)",
                "North America",
                &[("9.9.9.9", 27015, 27140)],
            ),
        ];
        let plan = build_plan(&pops, &["fra".to_string()]);
        assert_eq!(plan.rules.len(), 2);
        let udp = plan.rules.iter().find(|r| r.protocol == "UDP").unwrap();
        assert_eq!(udp.name, "RustRPC-UDP-fra");
        assert_eq!(udp.remote_ips, "1.2.3.4,1.2.3.5");
        assert_eq!(udp.remote_ports.as_deref(), Some("27015-27080"));
        let tcp = plan.rules.iter().find(|r| r.protocol == "TCP").unwrap();
        assert_eq!(tcp.name, "RustRPC-TCP-fra");
        assert_eq!(tcp.remote_ips, "1.2.3.4,1.2.3.5");
        assert_eq!(tcp.remote_ports.as_deref(), Some("27015-27080"));
        // Ping (ICMP) is not blocked, so Ping All still measures blocked routes.
        assert!(plan.rules.iter().all(|r| r.protocol != "ICMP"));

        let script = powershell_script(&plan);
        assert!(script.starts_with("$ErrorActionPreference = 'Stop'\n"));
        assert!(script.contains(
            "Remove-NetFirewallRule -Group 'RustRPC Route' -ErrorAction SilentlyContinue\n"
        ));
        assert!(script.contains("New-NetFirewallRule -DisplayName 'RustRPC-UDP-fra' -Group 'RustRPC Route' -Direction Outbound -Action Block -Protocol UDP -RemoteAddress '1.2.3.4','1.2.3.5' -RemotePort '27015-27080' -Profile Any -Enabled True | Out-Null\n"));
        assert!(script.contains("New-NetFirewallRule -DisplayName 'RustRPC-TCP-fra' -Group 'RustRPC Route' -Direction Outbound -Action Block -Protocol TCP -RemoteAddress '1.2.3.4','1.2.3.5' -RemotePort '27015-27080' -Profile Any -Enabled True | Out-Null\n"));
        assert!(!script.contains("ICMP"));
        assert!(!script.contains("'atl'"));
        assert!(validate_plan(&plan).is_ok());

        // Unblocking everything: the script only removes the group's rules.
        let clear = build_plan(&pops, &[]);
        assert!(clear.rules.is_empty());
        let clear_script = powershell_script(&clear);
        assert!(clear_script.contains("Remove-NetFirewallRule -Group 'RustRPC Route'"));
        assert!(!clear_script.contains("New-NetFirewallRule"));
        assert!(validate_plan(&clear).is_ok());

        // Unknown route codes are never added.
        assert!(build_plan(&pops, &["zzz".to_string()]).rules.is_empty());
    }

    #[test]
    fn validates_plans_before_elevated_apply() {
        let rule = |name: &str, protocol: &str, ips: &str, ports: Option<&str>| FirewallRule {
            name: name.to_string(),
            protocol: protocol.to_string(),
            remote_ips: ips.to_string(),
            remote_ports: ports.map(|p| p.to_string()),
        };
        let check = |rules: Vec<FirewallRule>| validate_plan(&FirewallPlan { rules });
        assert!(check(vec![rule(
            "RustRPC-UDP-fra",
            "UDP",
            "1.2.3.4,5.6.7.8",
            Some("27015-27060")
        )])
        .is_ok());
        for bad in [
            rule("Other-rule", "UDP", "1.2.3.4", Some("1-2")),
            rule("RustRPC-UDP-x'; calc", "UDP", "1.2.3.4", Some("1-2")),
            rule("RustRPC-UDP-fra", "UDP", "1.2.3.4; calc", Some("1-2")),
            rule("RustRPC-UDP-fra", "UDP", "999.1.1.1", Some("1-2")),
            rule("RustRPC-UDP-fra", "UDP", "1.2.3.4", Some("abc")),
            rule("RustRPC-UDP-fra", "UDP", "1.2.3.4", Some("27060-27015")),
            rule("RustRPC-UDP-fra", "UDP", "1.2.3.4", Some("0-100")),
            rule("RustRPC-UDP-fra", "UDP", "1.2.3.4", None),
            rule("RustRPC-ICMP-fra", "ICMP", "1.2.3.4", None),
            rule("RustRPC-ICMP-fra", "ICMP", "1.2.3.4", Some("1-2")),
            rule("RustRPC-IPV6-fra", "IPV6", "1.2.3.4", None),
        ] {
            assert!(check(vec![bad.clone()]).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn rule_names_keep_codes_safe() {
        assert_eq!(rule_name("UDP", "fra"), "RustRPC-UDP-fra");
        assert_eq!(rule_name("UDP", "a b/c"), "RustRPC-UDP-a_b_c");
    }

    #[test]
    fn auto_select_keeps_fastest_and_blocks_the_rest() {
        let pops = vec![
            pop("a", "A", "Europe", &[("1.1.1.1", 27015, 27060)]),
            pop("b", "B", "Europe", &[("1.1.1.2", 27015, 27060)]),
            pop("c", "C", "Europe", &[("1.1.1.3", 27015, 27060)]),
            pop("d", "D", "Europe", &[("1.1.1.4", 27015, 27060)]),
        ];
        let mut pings = HashMap::new();
        assert!(auto_select_blocked(&pops, &pings, 2).is_none());
        pings.insert("a".to_string(), 90);
        pings.insert("b".to_string(), 10);
        pings.insert("c".to_string(), 40);
        // "d" has no ping: it is blocked.
        let blocked = auto_select_blocked(&pops, &pings, 2).unwrap();
        assert_eq!(blocked, vec!["a".to_string(), "d".to_string()]);
    }

    #[test]
    fn state_roundtrip() {
        let path = std::env::temp_dir().join("rustrpc_route_test_state.json");
        let mut state = RouteFile::default();
        state.blocked = vec!["fra".to_string(), "atl".to_string()];
        state.applied = vec!["fra".to_string()];
        state.direct_pings.insert("fra".to_string(), 31);
        state.vpn_pings.insert("fra".to_string(), 45);
        state.direct_pings.insert("atl".to_string(), 90);
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.blocked, state.blocked);
        assert_eq!(loaded.applied, state.applied);
        assert_eq!(loaded.direct_pings.get("fra"), Some(&31));
        assert_eq!(loaded.vpn_pings.get("fra"), Some(&45));
        // Each connection mode has its own readings; nothing is shared.
        assert_eq!(loaded.current_pings(false).get("atl"), Some(&90));
        assert_eq!(loaded.current_pings(true).get("fra"), Some(&45));
        assert!(loaded.current_pings(true).get("atl").is_none());
        assert_eq!(loaded.other_pings(true).get("fra"), Some(&31));
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("\"pings\""));
        let _ = fs::remove_file(&path);
        assert_eq!(
            load_state(Path::new("missing_route_state.json"))
                .blocked
                .len(),
            0
        );
        // Files from older versions stored one ping map with no mode; it is
        // read as Direct pings and is not written back.
        let old = std::env::temp_dir().join("rustrpc_route_test_old_state.json");
        fs::write(
            &old,
            r#"{"blocked":["fra"],"applied":[],"pings":{"fra":23}}"#,
        )
        .unwrap();
        let loaded = load_state(&old);
        assert_eq!(loaded.blocked, vec!["fra".to_string()]);
        assert_eq!(loaded.direct_pings.get("fra"), Some(&23));
        assert!(loaded.vpn_pings.is_empty());
        assert!(loaded.legacy_pings.is_empty());
        let _ = fs::remove_file(&old);
    }

    #[test]
    fn picks_vpn_state_from_adapters() {
        let none = pick_vpn_state(
            &[
                (5, "Ethernet", "Intel(R) Ethernet Controller (3) I225-V"),
                (
                    1,
                    "Loopback Pseudo-Interface 1",
                    "Software Loopback Interface 1",
                ),
            ],
            Some(5),
        );
        assert_eq!(none, VpnState::default());
        // The tunnel owns the default route: pings go through NordVPN.
        let full = pick_vpn_state(
            &[
                (5, "Ethernet", "Intel(R) Ethernet Controller (3) I225-V"),
                (12, "NordLynx", "NordLynx Tunnel"),
            ],
            Some(12),
        );
        assert_eq!(full.tunnel.as_deref(), Some("NordLynx"));
        assert!(full.default_route);
        // Split tunneling: the tunnel is up, the default route stays physical.
        let split = pick_vpn_state(
            &[
                (5, "Ethernet", "Intel(R) Ethernet Controller (3) I225-V"),
                (12, "NordLynx", "NordLynx Tunnel"),
            ],
            Some(5),
        );
        assert_eq!(split.tunnel.as_deref(), Some("NordLynx"));
        assert!(!split.default_route);
        // A stale OpenVPN adapter does not hide the tunnel that owns the
        // default route.
        let picked = pick_vpn_state(
            &[
                (
                    9,
                    "Local Area Connection 3",
                    "TAP-NordVPN Windows Adapter V9",
                ),
                (12, "NordLynx", "NordLynx Tunnel"),
            ],
            Some(12),
        );
        assert_eq!(picked.tunnel.as_deref(), Some("NordLynx"));
        assert!(picked.default_route);
    }

    #[test]
    fn parses_nordvpn_countries() {
        let json = r#"[
            {"id":1,"name":"United States","serverCount":5000},
            {"id":2,"name":"Germany","serverCount":300},
            {"id":3,"name":"Empty Place","serverCount":0},
            {"id":4,"name":" Afghanistan ","serverCount":2},
            {"id":5,"name":""},
            {"id":6}
        ]"#;
        let list = parse_nordvpn_countries(json).unwrap();
        assert_eq!(
            list,
            vec![
                "Afghanistan".to_string(),
                "Germany".to_string(),
                "United States".to_string()
            ]
        );
        assert!(parse_nordvpn_countries("{}").is_err());
        assert!(parse_nordvpn_countries("[]").is_err());
        assert!(parse_nordvpn_countries("not json").is_err());
    }

    #[test]
    fn nordvpn_connect_args_are_safe() {
        assert_eq!(connect_args(None), vec!["--connect".to_string()]);
        assert_eq!(connect_args(Some("  ")), vec!["--connect".to_string()]);
        assert_eq!(
            connect_args(Some("United States")),
            vec![
                "--connect".to_string(),
                "--group-name".to_string(),
                "United States".to_string()
            ]
        );
        assert_eq!(connect_args(Some("--evil")), vec!["--connect".to_string()]);
        assert_eq!(connect_args(Some("Côte d'Ivoire")).len(), 3);
        assert_eq!(connect_args(Some(&"x".repeat(81))).len(), 1);
        assert_eq!(connect_args(Some("bad\nname")).len(), 1);
        assert_eq!(disconnect_args(), vec!["--disconnect".to_string()]);
    }

    #[test]
    fn recognizes_nordvpn_adapters() {
        assert!(is_nordvpn_adapter("NordLynx", "NordLynx Tunnel"));
        assert!(is_nordvpn_adapter(
            "Local Area Connection 3",
            "TAP-NordVPN Windows Adapter V9"
        ));
        assert!(is_nordvpn_adapter(
            "Ethernet 4",
            "OpenVPN Data Channel Offload for NordVPN"
        ));
        assert!(is_nordvpn_adapter("NordWhisper", "NordWhisper"));
        assert!(!is_nordvpn_adapter(
            "Ethernet",
            "Intel(R) Ethernet Controller (3) I225-V"
        ));
        assert!(!is_nordvpn_adapter(
            "Wi-Fi",
            "Intel(R) Wi-Fi 6E AX211 160MHz"
        ));
        assert_eq!(nordvpn_protocol("NordLynx", "WireGuard Tunnel"), "NordLynx");
        assert_eq!(
            nordvpn_protocol("x", "TAP-NordVPN Windows Adapter V9"),
            "OpenVPN"
        );
        assert_eq!(
            nordvpn_protocol("x", "OpenVPN Data Channel Offload for NordVPN"),
            "OpenVPN"
        );
        assert_eq!(nordvpn_protocol("NordWhisper", ""), "NordWhisper");
        assert_eq!(nordvpn_protocol("NordVPN Adapter", ""), "NordVPN");
    }

    #[cfg(windows)]
    #[test]
    fn pings_localhost() {
        assert!(ping_once("127.0.0.1", 1000).is_some());
        assert!(ping_once("not-an-ip", 1000).is_none());
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_vpn_detection() {
        let exe = find_nordvpn();
        println!("NordVPN exe: {exe:?}");
        let adapters = up_adapters();
        for adapter in &adapters {
            println!(
                "  adapter {}: {:?} / {:?} (nord={})",
                adapter.if_index,
                adapter.name,
                adapter.description,
                is_nordvpn_adapter(&adapter.name, &adapter.description)
            );
        }
        println!("default route if_index: {:?}", default_route_if_index());
        println!("VPN state: {:?}", vpn_state());
        let countries = fetch_nordvpn_countries().expect("fetch NordVPN countries");
        println!(
            "NordVPN countries: {} (first: {:?})",
            countries.len(),
            &countries[..3.min(countries.len())]
        );
        assert!(
            countries.len() > 50,
            "too few countries: {}",
            countries.len()
        );
        assert!(exe.is_some(), "NordVPN app not found");
        assert!(!adapters.is_empty(), "no up adapters were listed");
        assert!(
            adapters
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case("Ethernet")),
            "the Ethernet adapter was not listed"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_fetch_and_ping() {
        let pops = fetch_pops().expect("fetch CS2 route list from Steam");
        println!("fetched {} routes with relays", pops.len());
        assert!(pops.len() >= 20, "too few routes: {}", pops.len());
        // First check the ICMP call itself with a host that answers ping
        // (4.2.2.1 has no symmetric address bytes, so it checks byte order).
        let quick = ping_once("4.2.2.1", 1000);
        println!("4.2.2.1: {quick:?} ms");
        assert!(quick.is_some(), "ICMP echo to 4.2.2.1 failed");
        let results = ping_all(&pops);
        let replies = results.iter().filter(|(_, ms)| ms.is_some()).count();
        println!("{replies} of {} routes answered", results.len());
        for (code, ms) in results.iter().filter(|(_, ms)| ms.is_some()).take(5) {
            println!("  {code}: {ms:?} ms");
        }
        assert!(
            results.iter().any(|(_, ms)| ms.is_some()),
            "no reply from any relay"
        );
    }
}
