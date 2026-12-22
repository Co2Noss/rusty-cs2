<div align="center">

<img src="assets/icon.png" width="150" alt="RustRPC logo">

# RustRPC

<h2>Discord Rich Presence for Counter-Strike 2.</h2>

[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-green)](LICENSE)
[![Windows 10/11 x64](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D4)](#-requirements)
[![Website](https://img.shields.io/badge/website-Pages%20pending-lightgrey)](#-website)

Shows your Counter-Strike 2 map, round, score, side, bomb, HP, weapon, and match stats in Discord, with map art and a team badge. One small Rust `.exe`: no installer, no ads, no telemetry, and no memory reading.

</div>

## 🗺️ Map

- [<code>🎯 What RustRPC does</code>](#-what-rustrpc-does)
- [<code>🧲 Why the Name RustRPC?</code>](#-why-the-name-rustrpc)
- [<code>🛡️ Why the CS2 config file is safe</code>](#-why-the-cs2-config-file-is-safe)
- [<code>📥 Download</code>](#-download)
- [<code>🛡️ VirusTotal</code>](#-virustotal)
- [<code>🧰 Features</code>](#-features)
- [<code>📋 Card parts reference</code>](#-card-parts-reference)
- [<code>🎨 Discord art assets</code>](#-discord-art-assets)
- [<code>🚀 Setup</code>](#-setup)
- [<code>⚙️ Requirements</code>](#-requirements)
- [<code>🔨 Build and run</code>](#-build-and-run)
- [<code>🌐 Website</code>](#-website)
- [<code>🧪 Testing</code>](#-testing)
- [<code>🩺 Troubleshooting</code>](#-troubleshooting)
- [<code>🔐 Safety notes</code>](#-safety-notes)
- [<code>📝 License</code>](#-license)

RustRPC reads Counter-Strike 2's Game State Integration (GSI), a Valve feature that sends game data to a local address. The app never touches the CS2 process: no memory reading, no injection, no hooks.

There are two versions that share the same `config.json` and the same GSI `.cfg` file:

- **Rust** (`Cargo.toml`, `src/main.rs`, `src/engine.rs`, `src/route.rs`, `src/tray.rs`): a desktop control panel (GUI) with live preview, a card content picker (choose which game data shows), CS2 route options, up to two buttons, a manual text mode, and art thumbnails. Built into one native `.exe`, no runtime.
- **Python** (`cs2_rpc.py`): command-line version, live GSI only; needs Python and `pypresence`. It shows the older, shorter lines (map, score, side, `Premier`, phase and KDA), and it has no card content picker, buttons, or route options. The new GSI fields do not change its output.

Use one of them, not both at the same time. Both use port 30120.

## 🎯 What RustRPC does

| Part | What it does |
| --- | --- |
| **Live presence** | Shows the map, round, score, side, mode, round phase, bomb state, HP, weapon, and match stats on your Discord card. |
| **Card content picker** | 27 pickable parts for the Details and State lines, with the current CS2 value beside each part. |
| **GSI config installer** | Copies `gamestate_integration_rpc.cfg` into the CS2 `cfg` folder for you and sets your port. Flags an old or missing `.cfg`. |
| **Route Options** | Lists Valve relay regions, pings them, and blocks far relays with outbound Windows Firewall rules to get closer matchmaking servers. |
| **NordVPN comparison** | Uses your installed NordVPN app to compare Direct and VPN pings for each relay. |
| **Art and badges** | 13 Discord art assets for maps, team sides, and the Premier mode, with a Live Preview in the app. |
| **Python CLI** | A small command-line version that shares `config.json` and the `.cfg` file. |

## 🧲 Why the Name RustRPC?

RPC stands for Remote Procedure Call. Discord Rich Presence uses a local RPC connection: an app on your PC sends a small message to the Discord desktop app, and Discord shows it as "Playing …" on your profile. That is the whole trick behind the card.

We picked the name RustRPC for two reasons:

- **The Rust connection:** the main app is built from the ground up in Rust, a language known for speed, memory safety, and small native executables. One `.exe`, no runtime, no installer.
- **A clean signal, not a hack:** RustRPC does not touch the CS2 process. It listens on `127.0.0.1` for Valve's own Game State Integration feed, picks the parts you want, and passes the card text to Discord. Nothing is injected, hooked, or patched.

## 🛡️ Why the CS2 config file is safe

RustRPC uses **Game State Integration (GSI)**, a Valve feature that lets CS2 send JSON snapshots of the game to an HTTP address. You turn it on with a text file, `gamestate_integration_rpc.cfg`, in the CS2 `cfg` folder (`...\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg\`). CS2 reads that file when the game starts and sends `HTTP POST` updates to the address written in it. In our file, that address is `http://127.0.0.1:30120` — your own PC, loopback only.

Valve documents GSI and the data blocks it can send on the Valve Developer Community wiki:

> "The game client by default can expose all game state, and send an update notification as soon as the client game state changes, to any local or remote HTTP POST endpoint using JSON as the game state structure." — [Counter-Strike: Global Offensive Game State Integration, Valve Developer Community](https://developer.valvesoftware.com/wiki/Counter-Strike:_Global_Offensive_Game_State_Integration)

Valve added and extended GSI for tournament and broadcast tools. The official release notes list GSI output "for use by tournament organizers" ([CS:GO release notes, 4/12/2017](https://blog.counter-strike.net/2017/04/18527/)), and later added `bomb`, `map_round_wins`, and observer data to the same system ([CS:GO release notes, 8/8/2018](https://blog.counter-strike.net/2018/08/20825/)). CS2 still ships GSI updates, such as new `player_state` values ([Counter-Strike 2 update notes](https://store.steampowered.com/news/app/730/view/687522235410286587)).

**Why it will not get you banned**

- **It is a read-only, outbound feed.** CS2 sends the data; RustRPC only listens on `127.0.0.1` and reads it. The app does not open the CS2 process, read game memory, inject DLLs, hook functions, patch files, or change anything in the game folder. Only the `.cfg` text file is added, and CS2 itself reads it.
- **Valve's anti-cheat rules target tampering, not GSI.** Valve's VAC FAQ says third-party "modifications to a game" and "modifications to a game's core executable files and dynamic link libraries" are cheats ([Valve Anti-Cheat System, Steam Support](https://help.steampowered.com/en/faqs/view/571A-97DA-70E9-FF74)). The CS2 Trusted Mode FAQ explains that "any injections that occur are not accidental and therefore subject to a VAC ban", and that running outside Trusted mode with injected software can lower Trust Factor ([CS2 - Trusted Mode, Steam Support](https://help.steampowered.com/en/faqs/view/09A0-4879-4353-EF95)). GSI is none of those things: it is Valve's documented HTTP interface, meant for overlays, broadcasts, and tournament tools.
- **No launch flags.** RustRPC needs no `-allow_third_party_software` or `-insecure` launch option. Valve's Trusted Mode FAQ says that option exists for third-party software that interacts with the game process by injection, which this app does not do. Keep Trusted Mode on.
- **Nothing risky is requested.** The `.cfg` asks only for the documented data blocks listed in the table below. It does **not** ask for world positions (`player_position`, `allplayers_position`) or grenade data (`allgrenades`). The `.cfg` switches whole blocks on or off; CS2 then sends every field inside each requested block, and RustRPC reads only the fields it needs.
- **Spectator blocks stay local.** `bomb`, `phase_countdowns`, and the `allplayers_*` blocks are only sent while you spectate or watch GOTV ([Valve Developer Community GSI](https://developer.valvesoftware.com/wiki/Counter-Strike:_Global_Offensive_Game_State_Integration) lists them under "Below this line must be spectating or observing"). While you play, they stay empty.
- **The data does not leave your PC.** The GSI listener binds to `127.0.0.1` only. Game data goes into the Discord card text through the local Discord IPC connection; RustRPC has no analytics, telemetry, or cloud service.

**Honest limits of this claim:** Valve does not publish the full list of Trust Factor factors ([CS2 - Trust Factor Matchmaking, Steam Support](https://help.steampowered.com/en/faqs/view/00EF-D679-C76A-C185)) and does not publish a page that says "GSI readers are exempt from bans". The safety case rests on the facts above: GSI is an official Valve interface, the app uses it exactly as documented, and Valve's published VAC and Trusted Mode warnings are about injection, process tampering, and modified game files. Valve can change GSI or its policies at any time.

### What the cfg file requests and what RustRPC uses

The file `gamestate_integration_rpc.cfg` is plain text. It sets `"uri" "http://127.0.0.1:30120"`, a 0.5 s throttle, a 10 s heartbeat, and these blocks. Sources for each block: **Valve Developer Community (VDC)**, the Valve release notes linked above, and community CS2 GSI libraries where Valve gives no public field list.

| Block | What CS2 sends | What RustRPC uses from it | Source |
| --- | --- | --- | --- |
| `provider` | Game name, app ID, client SteamID, timestamp | Nothing on the card; standard GSI header | VDC: "info about the game providing info" |
| `map` | Map name, mode, phase, round, team scores, team names and flags, timeouts, series score, matches to win the series | Map art and name, mode, phase, round number, score, team names and flags, series score, timeouts | VDC: "mode, map, phase, team scores". `team_ct` / `team_t` fields follow the [community CS2 model](https://docs.rs/cs2-gsi/latest/cs2_gsi/model/index.html) |
| `map_round_wins` | Round win history (one entry per finished round) | `Last rounds: CT T CT T CT` | VDC: "history of round wins"; [release notes 8/8/2018](https://blog.counter-strike.net/2018/08/20825/) |
| `round` | Round phase, bomb state, winning team | Round phase, round winner, bomb planted / defused / exploded | VDC: "round phase and the winning team"; `win_team` key per the [community model](https://github.com/osztenkurden/csgogsi/blob/master/docs/api.md) |
| `player_id` | SteamID, name, clan, observer slot, team, activity, spectator target | Your side (or the watched player's side), activity check for `Dead`, spectator target | VDC: "steamid" and the sample fields; `spectarget` for observers per the community model |
| `player_state` | Health, armor, helmet, defuse kit, money, equipment value, round kills, round headshots, round damage, status effects | `HP`, `Armor`, `Defuse kit`, `$money`, `Equipment $`, kills and damage this round | VDC: "armor, flashed, equip_value, health, etc."; [CS2 update notes](https://store.steampowered.com/news/app/730/view/687522235410286587) |
| `player_weapons` | Equipped weapons, active weapon, ammo | Active weapon name and `clip/reserve` ammo | VDC: "list of player weapons and weapon state" |
| `player_match_stats` | Kills, deaths, assists, MVPs, score | KDA, `MVP` count, match score | VDC: "scoreboard info" |
| `bomb` | Bomb state, position, carrier, countdown | Bomb state, carrier, bomb timer (spectator / GOTV only) | VDC observer-only group; [release notes 8/8/2018](https://blog.counter-strike.net/2018/08/20825/) |
| `phase_countdowns` | Current phase and seconds left | Phase timer (spectator / GOTV only) | VDC: "time remaining in tenths of a second, which phase" (GOTV / spectators only) |
| `allplayers_id`, `allplayers_state`, `allplayers_weapons`, `allplayers_match_stats` | The player blocks above for every player in the match | Side, HP, armor, weapon, KDA and other parts for the player you watch (spectator / GOTV only) | VDC: "the player_state for each player", "the player_weapons for each player", "the scoreboard info for each player" (spectator / observer group) |
| `tournamentdraft` | Event name, stage name, team names, draft state | `Event · Stage` line (spectator / GOTV only) | **Not listed on the VDC GSI page.** CS2 sends it to spectators; described by [community CS2 GSI libraries](https://github.com/antonpup/CounterStrike2GSI). RustRPC reads only the event and stage text |

**Not requested by the `.cfg`:** `player_position` (forward direction and position), `allplayers_position` (position of every player), and `allgrenades` (grenade type, owner, position, velocity, effect time). RustRPC displays no world positions and no grenade data, so it does not ask for them.

**Sources**

- Valve Developer Community — [Counter-Strike: Global Offensive Game State Integration](https://developer.valvesoftware.com/wiki/Counter-Strike:_Global_Offensive_Game_State_Integration) (components list, cfg file placement, localhost URI sample)
- Counter-Strike blog — [Release Notes for 4/12/2017](https://blog.counter-strike.net/2017/04/18527/) ("Game State Integration output for use by tournament organizers")
- Counter-Strike blog — [Release Notes for 8/8/2018](https://blog.counter-strike.net/2018/08/20825/) (`bomb`, observer free camera, `map_round_wins` in GSI)
- Steam — [Counter-Strike 2 Update notes](https://store.steampowered.com/news/app/730/view/687522235410286587) (`player_state` GSI output in CS2)
- Steam Support — [CS2 - Trusted Mode](https://help.steampowered.com/en/faqs/view/09A0-4879-4353-EF95) (injections are subject to VAC bans; Trust Factor note)
- Steam Support — [Valve Anti-Cheat System (VAC)](https://help.steampowered.com/en/faqs/view/571A-97DA-70E9-FF74) (what counts as a cheat)
- Steam Support — [CS2 - Trust Factor Matchmaking](https://help.steampowered.com/en/faqs/view/00EF-D679-C76A-C185) (Trust Factor factors are not fully published)
- Valve Developer Community — [Valve Anti-Cheat](https://developer.valvesoftware.com/wiki/Valve_Anti-Cheat) (which injection modes need third-party flags)
- Community field references: [`cs2-gsi` model docs](https://docs.rs/cs2-gsi/latest/cs2_gsi/model/index.html), [`csgogsi` API notes](https://github.com/osztenkurden/csgogsi/blob/master/docs/api.md), [`CounterStrike2GSI`](https://github.com/antonpup/CounterStrike2GSI) (`tournamentdraft` is spectator-only in community libraries)

## 📥 Download

```powershell
Invoke-WebRequest https://github.com/Co2Noss/rusty-cs2/releases/latest/download/cs2-rpc.exe -OutFile cs2-rpc.exe -UseBasicParsing # saves cs2-rpc.exe to the current folder
```

Or grab the latest `cs2-rpc.exe` from the [Releases page](https://github.com/Co2Noss/rusty-cs2/releases/latest). Each release also attaches `gamestate_integration_rpc.cfg` and `config.example.json`. Every release is built from source by the workflow in `.github/workflows/windows-build.yml`. Put the `.exe` next to `config.json` and follow the setup steps below.

> The repository is private at this time. Release downloads work for accounts with repository access. The website is built from this repository; see [Website](#-website).

## 🛡️ VirusTotal

The release workflow uploads each new `cs2-rpc.exe` to VirusTotal and updates the result, chart, and engine table below. If the executable hash has not changed, it keeps the recorded result and only updates the release tag.

<!-- virustotal:start -->
Latest release **v0.3.0**: VirusTotal reports **1 malicious and 0 suspicious detections out of 74 engines** for `cs2-rpc.exe` (69 undetected, 4 type-unsupported; scanned 2026-12-22). [View the VirusTotal report](https://www.virustotal.com/gui/file/49df916d01e48feb0eda23f0d2554eb984238c0ae6e83d6ac74e9e673e53e766).

```mermaid
pie showData
    title VirusTotal engine results
    "Undetected" : 69
    "Type unsupported" : 4
    "Malicious" : 1
```

| Engine | Verdict | Finding label |
| --- | --- | --- |
| APEX | Malicious | `Malicious` |

Finding labels are copied from VirusTotal. A label is that engine's own finding name, not a confirmed malware family.
<!-- virustotal:end -->

The chart counts every engine report VirusTotal returned. The table lists the engines that marked the file malicious or suspicious, and the finding label each one used. A finding label is that engine's own name for the file, not a confirmed malware family. Some engines flag small unsigned Rust executables without a code-signing certificate; check the report link for the current result.

## 🧰 Features

### Live CS2 presence

- RustRPC reads CS2 Game State Integration data on `http://127.0.0.1:30120`, detects the map, mode, score, side, round phase, timer, and stats automatically, and sends the card to Discord through the local Discord app (Rich Presence IPC). No bot, token, webhook, or server is needed.
- **Auto-Detect CS2** shows `Game Running (GSI)` when CS2 data arrives. It uses GSI data only and never looks for or reads the CS2 process.
- **Live Preview** on the right shows the card as Discord shows it. Before CS2 sends data, the card shows `Waiting for CS2 GSI data`.
- The app sends at most one presence update every 5 seconds. In live sync mode it clears the presence 35 seconds after the last CS2 data. A manual presence stays until you turn it off or close the app.
- Type in the **Details** or **State** field to switch to manual text mode. **Sync Live Game State** returns to live GSI data. The **Active** switch turns the presence off and on.
- Two buttons (label and `http://` or `https://` link), a match timer, and fixed or auto image picks are available in the form.

### Card content picker

- On **RPC Presence**, the collapsible **Card content — pick what shows on the live card** section under the State field lists 27 parts: 6 for the Details line and 21 for the State line.
- Each row shows a checkbox, the part name, and the current value from CS2 (or `no data now`), so you can see what a part would add before you check it. **All**, **Default**, and **None** set a whole line at once.
- Checked parts join with `·` in a fixed order. Picks apply in live mode and save to `options.json` as `details_parts` and `state_parts`. Files from older versions load with the default set.
- If you uncheck every Details part, the line shows `Counter-Strike 2`. If you uncheck every State part, the card has no State line. Manual text never uses the parts.
- See [Card parts reference](#-card-parts-reference) for every part, the defaults, and sample text.

### One-click GSI config install

- **Steam API & CFG Sync** in the sidebar finds your CS2 `cfg` folder and copies `gamestate_integration_rpc.cfg` into it with your configured port. Restart CS2 after you install the file; CS2 reads it only at start.
- The app checks the installed file against the 15 data blocks it needs. If the file is old or uses another port, the sidebar and the GSI dialog show **CFG is old or uses another port — click to fix**.
- The **Game Telemetry Integration** dialog shows the GSI port and the age of the last CS2 data. The local status page at <http://127.0.0.1:30120> shows the Discord connection state, last GSI data age, and current presence text.
- See [Why the CS2 config file is safe](#-why-the-cs2-config-file-is-safe) for the block list and sources.

### Route Options

- The **Route Options** page blocks Valve relay regions that are far from you, so CS2 matchmaking picks closer servers. It works like Steam Route Tool.
- The route list comes live from Steam (`ISteamApps/GetSDRConfig` for CS2). Each route shows its region and ping. **Ping All** measures all routes, also blocked ones: the firewall rules block only UDP and TCP, not ping.
- Click **Allowed** or **Blocked** on a route to choose it. **Auto select 5 fastest** keeps the 5 routes with the lowest ping and blocks the rest. **Unblock all** clears the selection. Use the Region, Show, and Sort lists to find routes.
- **Apply firewall rules (admin)** writes the rules to Windows Firewall. Windows asks for administrator permission each time. Rules are named `RustRPC-UDP-<route>` and `RustRPC-TCP-<route>`, grouped under **RustRPC Route**. Each apply first removes the whole group, so old RustRPC rules are cleaned up.
- A blocked route blocks its Valve relay addresses for all apps, not only CS2 (the same as Steam Route Tool). Discord traffic is not changed. To remove the rules, click **Unblock all**, then **Apply firewall rules**. A change applies to new connections; restart CS2 if it is open.
- The selection, applied rules, and pings are saved to `routes.json` next to `config.json`.

### NordVPN comparison

- The app does not carry a VPN. It uses your installed NordVPN app for Windows. The **NORDVPN** card shows if the app is installed and if a tunnel is connected (NordLynx, NordWhisper, or OpenVPN). It reads the Windows network adapters and default route only; it never asks for your NordVPN login.
- **Connect** sends NordVPN's own `--connect` flag to the app, with the country you pick under **Location** (`--group-name`), or **Auto (NordVPN picks)**. **Change location** does the same while connected. **Disconnect** sends `--disconnect`. The NordVPN app must be signed in.
- Location shows what you ask NordVPN for. RustRPC cannot see the exact server or city NordVPN uses; the NordVPN app shows that. If the tunnel comes up later, the status and message update on their own.
- To compare routes: click **Ping All** before you connect (saved as Direct), connect NordVPN, then click **Ping All** again (saved as VPN). Each route then shows the other reading and the difference, for example `Direct 38 ms (+17)`. Negative means the current route is faster. **Auto select 5 fastest** uses the current pings. Each mode keeps its own readings.
- A VPN adds an extra hop. It only helps when your internet provider's path to Valve is worse than NordVPN's path; the ping numbers show if it helps. Direct is often faster because CS2 already uses Valve's own relay network.
- **Split tunneling:** `Ping All` measures the connection this app uses. If NordVPN split tunneling sends only selected apps through the VPN, add `cs2-rpc.exe` (this app) as well as `cs2.exe`, so the VPN pings go through the tunnel. If the tunnel is up but the default route stays direct, the card says so. Do not exclude `cs2-rpc.exe` in the other mode (all apps through the VPN, selected apps excluded). To send only CS2 through NordVPN while you play, open NordVPN > Settings > Split tunneling, add Counter-Strike 2 (`cs2.exe`), and choose the mode that sends only selected apps through the VPN. Discord then stays on your normal connection.
- Discord: this page does not route Discord. Discord voice picks its own server. With split tunneling as above, Discord stays direct.
- Direct pings, VPN pings, the selection, and applied rules are saved to `routes.json`. Files from older versions with a single ping list are read as Direct pings.

### Map art and team badges

- **Large image**: the map art, or `cs2_menu` in the main menu. **Small image**: your side (`team_ct` or `team_t`), `team_spec` when the side is not known, or `mode_premier` when the side is not known and the mode is premier.
- The form has **Large Image** and **Small Image** pickers: `Auto` follows the detected map art and team badge; you can also pick `(none)` or a fixed image. Optional hover text fields override the auto text.
- The GUI loads the 13 PNG files from `assets/cs2_rpc/` to show thumbnails in the form and in the Live Preview. Discord itself only shows an image after you upload it to your Discord application (see [Discord art assets](#-discord-art-assets)).
- In spectator or GOTV mode with `allplayers` data, the badge uses the side of the player you watch.

### Settings, tray, and single instance

- **Settings** holds the GSI port, **Show KDA stats**, **Use Discord art assets**, the fallback `large_image` key, and the tray options: **Close button goes to the tray**, **Minimize button goes to the tray**, and **Open minimized**.
- When either tray option is on, a tray icon shows while the app runs. Click it to open the window; right-click it and pick **Quit RustRPC** to exit (this clears the Discord presence). The window has its own title bar: drag the empty part to move it, double-click to maximize or restore, and drag the edges to resize.
- Only one RustRPC runs for each config file. Start `cs2-rpc.exe` again while it is running, and the new copy opens the window of the running copy (also from the tray) and then closes. A second copy with another config file (pass its path) has its own window and needs its own `port`.
- The exe looks for `config.json` in the current folder first, then next to the exe. To use another config file, pass its path: `cs2-rpc.exe path\to\config.json`.
- The **Client Application ID** is saved to `config.json` when you press Enter or click away. Display options (timer, images, hover texts, buttons, and the `details_parts` / `state_parts` card picks) are saved to `options.json` in the same folder.

### Python command-line version

- `cs2_rpc.py` is a small command-line client that uses the same `config.json`, the same port, and the same GSI `.cfg` file. It needs Python 3.10 or newer and `pypresence`.
- It shows the classic short lines (map and score; side, `Premier`, phase and KDA), prints `[rpc] Presence set: ...` in the console, and waits for Discord. It ignores the card content picks in `options.json` and the new `.cfg` fields. Use the Rust GUI for the full card.
- Use one version at a time, not both: they share port 30120.

### Privacy and network use

- The app's only network access: the Steam SDR config API (route list), the NordVPN country list API (location picker), ICMP echo to Valve relays (ping), localhost GSI (`127.0.0.1:30120`), and the local Discord IPC connection.
- No analytics, telemetry, crash reporting, ads, auto-update, or extra network calls. No cookies, no accounts, no cloud storage.
- Saved files stay next to `config.json`: `config.json`, `options.json`, and `routes.json`. See [Safety notes](#-safety-notes).

## 📋 Card parts reference

The default card for a live match:

- **Details**: `de_mirage · Round 14 · CT 7 - 6 T` (or `In main menu`)
- **State**: `CT · Competitive · Live · HP 87 · M4A1-S · 14K / 10D / 3A · 2 MVP`

More parts appear when the data is there: `T · Premier · Live · Bomb planted · HP 34 · AK-47 · 21K / 15D / 4A · 3 MVP`, and after a round ends `T · Premier · Round over · T win the round · Bomb exploded · Dead · 21K / 16D / 4A · 3 MVP`. The card has only two lines of up to 128 characters, so you pick which parts show. The Python version shows the older, shorter lines (map and score; side, `Premier`, phase and KDA).

Parts on the **Details** line (default parts first):

| Part (options id) | Default | Shows |
| --- | --- | --- |
| Map name (`map`) | on | `de_mirage`, or `Complex (Rush)` for map `rush_001` |
| Round number (`round`) | on | `Round 14` from `map.round`. Hidden in warmup and game over. CS2 moves `map.round` when a round ends, so `Round over` shows the round that just ended. |
| Team score (`score`) | on | `CT 7 - 6 T` |
| Team names and flags (`team_names`) | off | `Team Spirit (RU) vs FaZe Clan (DE)`, when CS2 sends custom names or flags |
| Series score (`series`) | off | `Series Team Spirit 1 - 0 FaZe Clan` from `matches_won_this_series`, when above 0 |
| Timeouts left (`timeouts`) | off | `Timeouts left: CT 3, T 4`, when above 0 |

Parts on the **State** line (default parts first):

| Part (options id) | Default | Shows |
| --- | --- | --- |
| Spectated player (`spectated`) | on | `Spectating donk`, or `Free camera` (spectator / GOTV data only) |
| Side (`side`) | on | `CT` or `T`. In spectator mode: the side of the player you watch. |
| Game mode (`mode`) | on | `Premier`, `Competitive`, `Wingman` (`scrimcomp2v2` or `wingman`), `Rush` (map `rush_001` with a wingman mode, or a mode with `rush` in its name), `Casual`, `Deathmatch`, `Practice` (`training`), `Custom`, `Co-op`, `Arms Race`, `Demolition`, `Retakes` or `Danger Zone`. Other values are shown with the words capitalized. |
| Round phase (`phase`) | on | `Live`, `Freeze time`, `Round over`, `Warmup`, `Halftime`, `Game over`, `CT timeout`, ... |
| Round winner (`round_winner`) | on | `CT win the round` or `T win the round`, while a round is over |
| Bomb state (`bomb`) | on | `Bomb planted` during a live round; `Bomb defused` or `Bomb exploded` when the round is over. With spectator / GOTV data: `Bomb planted by karrigan · 35s` (timer and carrier from the `bomb` block). |
| Health (HP) (`health`) | on | `HP 87`, or `Dead` when you (or the player you watch) have no health data in a live round. CS2 drops `player.state` when a player dies; the app only reads a missing state as `Dead` after CS2 has sent one in this session, so an old `.cfg` never shows `Dead`. |
| Armor and helmet (`armor`) | off | `Armor 92 + helmet`, `Armor 61` or `No armor` |
| Defuse kit (`kit`) | off | `Defuse kit` when you carry one |
| Active weapon (`weapon`) | on | `M4A1-S`, `AK-47`, `AWP`, ... (the weapon in hand, also while reloading) |
| Ammo (`ammo`) | off | `17/40` (clip / reserve) |
| Kills this round (`round_kills`) | off | `2 kills (1 HS) this round`, when above 0 |
| Damage this round (`round_damage`) | off | `187 dmg this round`, when above 0 |
| Match KDA (`kda`) | on | `14K / 10D / 3A` in kills, deaths, assists order. Also needs `show_stats` / **Show KDA stats** in Settings. |
| MVP count (`mvp`) | on | `2 MVP`, when above 0 |
| Match score (`match_score`) | off | `Score 41` from `player_match_stats`, when above 0 |
| Money (`money`) | off | `$4250` |
| Equipment value (`equip`) | off | `Equipment $5200`, when above 0 |
| Phase timer (`time_left`) | off | `1:42 left`, `Bomb timer 35s`, `Defuse timer 5s` (spectator / GOTV data only) |
| Round history (`round_history`) | off | `Last rounds: CT T CT T CT` (last 5 rounds from `map.round_wins`) |
| Tournament event (`tournament`) | off | `IEM Cologne · Group Stage` (from `tournamentdraft`) |

- **Picker:** open **Card content — pick what shows on the live card** under the State field on **RPC Presence**. Each line has a two-column checklist with the current value from CS2 beside each part, cut short when long (hover it for the full text), plus **All**, **Default**, and **None**. Details and State join the checked parts with `·` in the order shown above.
- **Saved picks:** `options.json` holds `details_parts` and `state_parts` as lists of part ids. No keys means the default set. Unknown ids are ignored. If you uncheck every Details part, the line shows `Counter-Strike 2`; if you uncheck every State part, the card has no State line. Picks apply in live mode; manual text comes from the Details and State fields.
- **Spectator and GOTV:** CS2 sends `bomb`, `phase_countdowns`, and the `allplayers_*` blocks only to spectators and GOTV viewers. In that mode the card follows the player you watch (`player.spectarget` in `allplayers`, or the `player` block when CS2 puts the watched player there and its `steamid` matches): name, side, HP, weapon, ammo, KDA and the other player parts come from that player. A watched player without state data in a live round shows `Dead`, the same as your own player; `Free camera` never shows `Dead`. While you play, these blocks stay empty and the app uses your own `player` data. All spectator parts are optional picks; the default card shows `Spectating <name>` when this data is present.
- **Matchmaking:** CS2 GSI does not report matchmaking. In the main menu CS2 sends only the provider and player blocks (`player.activity` is `menu`), also while you search for a match. So the card shows `In main menu` during the search, and the map and mode appear when the match loads.
- **Old `.cfg`:** HP, armor, weapon, ammo, money, round kills and damage need `player_state` / `player_weapons`; the bomb timer, spectated player, phase timer, tournament event and round history need the spectator blocks or `map_round_wins` / `tournamentdraft`. Round number, score, bomb state (planted / defused / exploded), round winner, and MVP count work with the old 5-block `.cfg` too.

## 🎨 Discord art assets

The 13 art images are extracted to `assets/cs2_rpc/` as 1024x1024 PNG files. Each file name is the Discord asset key. `rush_001` is the Rush mode map (Complex) in CS2; its game file name is `rush_001`.

| Asset key | File | Shown when |
| --- | --- | --- |
| `de_mirage` | `assets/cs2_rpc/de_mirage.png` | playing on Mirage |
| `de_inferno` | `assets/cs2_rpc/de_inferno.png` | playing on Inferno |
| `de_dust2` | `assets/cs2_rpc/de_dust2.png` | playing on Dust 2 |
| `de_nuke` | `assets/cs2_rpc/de_nuke.png` | playing on Nuke |
| `de_ancient` | `assets/cs2_rpc/de_ancient.png` | playing on Ancient |
| `de_anubis` | `assets/cs2_rpc/de_anubis.png` | playing on Anubis |
| `de_vertigo` | `assets/cs2_rpc/de_vertigo.png` | playing on Vertigo |
| `rush_001` | `assets/cs2_rpc/rush_001.png` | playing Rush (map Complex) |
| `cs2_menu` | `assets/cs2_rpc/cs2_menu.png` | in the main menu |
| `team_ct` | `assets/cs2_rpc/team_ct.png` | your side is CT |
| `team_t` | `assets/cs2_rpc/team_t.png` | your side is T |
| `team_spec` | `assets/cs2_rpc/team_spec.png` | in a match, side not known (best guess for spectating) |
| `mode_premier` | `assets/cs2_rpc/mode_premier.png` | `map.mode` is premier, side not known |

To upload them:

1. Open your application in the Discord Developer Portal.
2. Click **Rich Presence** > **Art Assets**.
3. Click **Add Image(s)** and select all 13 PNG files in `assets/cs2_rpc/`.
4. Give each asset the key shown in the table (the file name without `.png`). Discord changes keys to lowercase; the names are already lowercase.
5. Click **Save Changes**.

If you do not want images, set `"use_art_assets": false` in `config.json` (or in the GUI **Settings**). Then only text is shown. `large_image` is a fallback asset key for maps that have no art in the table above (for example workshop maps); leave it empty for no fallback.

Notes:

- A config file without `use_art_assets` is treated as `true`.
- `team_spec` is a best guess: CS2 does not always say that you spectate, so a spectator who still has a team shows `team_ct` or `team_t`. With `allplayers` data (spectator / GOTV), the badge uses the side of the player you watch.
- CS2 docs list `map.mode` values such as `competitive` and `casual`. The `mode_premier` badge only appears when CS2 sends `premier` and your side is not known; otherwise the team badge is used.
- `rush_001` is the CS2 game file name for the Rush map Complex. If a game update changes the name that CS2 sends in GSI, the Rush art is not shown and the `large_image` fallback is used instead.
- CS2 does not document a separate Rush value for `map.mode`. So the `Rush` mode label is a best guess: map `rush_001` with a wingman mode, or a mode name that contains `rush`.
- Re-extract the tiles from the source images (`assets/source/cs2_rich_presence_sheet.webp` and `assets/source/rush_001.webp`):

  ```bash
  python -m pip install pillow numpy
  python tools/extract_assets.py
  ```

## 🚀 Setup

### 1. Create your Discord application

1. Open <https://discord.com/developers/applications> and sign in.
2. Click **New Application**. Name it `Counter-Strike 2`. Discord shows this name as "Playing Counter-Strike 2".
3. On the **General Information** page, copy the **Application ID** (a long number).
4. Copy `config.example.json` to `config.json` (if you do not have one yet) and put that number in `discord_client_id`. The example file lists all settings with their default values.

You do not need a bot, a token, or to invite the app to a server. In the Rust GUI you can also paste the Application ID into the **Client Application ID** field; it is saved to `config.json` for you.

### Config options

| Key | Meaning |
| --- | --- |
| `discord_client_id` | Discord Application ID (numbers only) |
| `port` | Local port for GSI. Must match the `.cfg` file. |
| `show_stats` | `true` lets the Match KDA part show kills / deaths / assists. The KDA part is also in the card content picker. |
| `use_art_assets` | `true` uses the uploaded map/team assets above. |
| `large_image` | Fallback asset key for maps without art, or `""` for none. |
| `close_to_tray` | `true`: the close button and Alt+F4 hide the window to the tray. |
| `minimize_to_tray` | `true`: the minimize button hides the window to the tray. |
| `start_minimized` | `true`: the app starts minimized. It hides to the tray when a tray option is on; with both off, it starts minimized on the taskbar. |

`options.json` (next to `config.json`) holds the display options from the GUI: the timer, image picks and hover texts, buttons, and the card content picks `details_parts` and `state_parts`. Those two lists hold the checked part ids; when a key is absent, the default parts are used. Files from older versions load as they are.

### 2. Install the GSI config file

Copy `gamestate_integration_rpc.cfg` into the CS2 `cfg` folder:

```text
...\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg\
```

To find the folder: in Steam, right-click **Counter-Strike 2** > **Manage** > **Browse local files**, then open `game\csgo\cfg`.

In the Rust GUI you can skip the manual copy: click **Steam API & CFG Sync** in the left sidebar, then **Install GSI config file**. The app finds the CS2 `cfg` folder, copies `gamestate_integration_rpc.cfg`, and sets the port in the file to your configured port.

If CS2 is open, restart it. CS2 reads this file only at start. The file asks CS2 to send these data blocks to `http://127.0.0.1:30120` (loopback only): `provider`, `map`, `map_round_wins`, `round`, `player_id`, `player_state`, `player_weapons`, `player_match_stats`, `tournamentdraft`, and the spectator / GOTV blocks `bomb`, `phase_countdowns`, `allplayers_id`, `allplayers_state`, `allplayers_match_stats`, and `allplayers_weapons`. It does not ask for world positions (`player_position`, `allplayers_position`) or grenades (`allgrenades`). See [what each block is used for and the sources](#what-the-cfg-file-requests-and-what-rustrpc-uses).

Versions 0.2 and older shipped a smaller `.cfg` (5 blocks). If the installed file is old, the sidebar shows **CFG is old or uses another port — click to fix**. Open **Steam API & CFG Sync** > **Install GSI config file** to update it, then restart CS2. The old `.cfg` still works, but without the new data (no HP, weapon, ammo, money, round kills, spectator parts, or round history).

### 3. Run the Rust version (recommended)

Rust is installed in `%USERPROFILE%\.cargo\bin`. If `cargo` is not found in a new terminal, add that folder to your PATH, or call `%USERPROFILE%\.cargo\bin\cargo.exe` directly.

The repository holds the source and the assets. `cs2-rpc.exe`, `target/`, `config.json`, `options.json`, and `routes.json` are local files and are not in it. If you have a built `cs2-rpc.exe` and `config.json` in the project folder, double-click the exe to open the **RustRPC — CS2 Rich Presence Controller** window. No console window opens.

```powershell
git clone https://github.com/Co2Noss/rusty-cs2.git
cd rusty-cs2
Copy-Item config.example.json config.json
cargo build --release
Copy-Item target\release\cs2-rpc.exe cs2-rpc.exe
```

Then put your Discord Application ID in the new `config.json` (section 1). For details on the window, the pages, settings, and local files, see [Features](#-features).

### 4. Run the Python version (command line)

Requirements: Python 3.10 or newer.

```bash
python -m pip install -r requirements.txt
python cs2_rpc.py
```

### 5. Test it

1. Upload the art assets ([Discord art assets](#-discord-art-assets)).
2. Start Discord, then start the app. The top pill shows `Connected to Discord (IPC-0)`.
3. Start CS2 and join a match.
4. The form and the Live Preview fill in with the mode, map, score and stats, and **Auto-Detect CS2** shows `Game Running (GSI)`. (The Python version prints `[rpc] Presence set: ...` lines in the console.)
5. Discord shows "Playing Counter-Strike 2" with the map art, team badge, map, score and stats.

To try the card without CS2, send a sample payload from `tests/fixtures/` to the running app:

```bash
curl -X POST -H "Content-Type: application/json" --data-binary @tests/fixtures/match_bomb_planted.json http://127.0.0.1:30120/
```

The Live Preview, the form and Discord show the sample, then the presence clears after 35 seconds like real CS2 data. Other samples: `menu.json`, `warmup.json`, `match_live.json`, `round_over.json` and `spectator_gotv.json` (spectator / GOTV data: watched player, bomb timer, phase timer, tournament event). Change the port in the URL if you changed `port`. The tests use the same files.

When CS2 closes, CS2 stops sending data. In live sync mode, the app clears the presence about 35 seconds later. A manual presence stays until you turn it off or close the app.

## ⚙️ Requirements

- Windows 10 or 11 (64-bit).
- A working OpenGL driver for the `glow` renderer (eframe default).
- Internet access for the Steam relay list, ping tests, and optional NordVPN country list. Discord desktop must be running for Rich Presence.
- For building: Rust stable with the MSVC toolchain (`x86_64-pc-windows-msvc`), Visual Studio C++ Build Tools, and the Windows 10/11 SDK (`rc.exe` embeds the app icon).
- For the Python version: Python 3.10 or newer and `pypresence`.

## 🔨 Build and run

```powershell
git clone https://github.com/Co2Noss/rusty-cs2.git
cd rusty-cs2
cargo build --release --locked
.\target\release\cs2-rpc.exe
```

For development, run `cargo run --release`. Release builds use the Windows GUI subsystem, so no console window appears. `Cargo.lock` is tracked so binary builds stay reproducible. `build.rs` uses the Windows SDK resource compiler (`rc.exe`) to embed `assets/icon.ico` into the exe. The logos in `assets/logos/` are built by `python tools/make_logos.py` (needs Pillow); the exe, window, and tray icon come from `python tools/make_icon.py`. Run the scripts, then rebuild.

To rebuild after a code change and update the installed copy in the project folder:

```powershell
cargo build --release
Copy-Item target\release\cs2-rpc.exe cs2-rpc.exe
```

### GitHub Actions build and releases

Every push runs `.github/workflows/windows-build.yml` on a Windows runner. It installs Rust stable, runs `cargo test --release --locked` and `cargo build --release --locked`, and uploads `cs2-rpc.exe` as the `cs2-rpc-windows-x64` artifact. You can also start it by hand from the **Actions** tab.

The workflow publishes releases from `main`. After the build, it reads the version from `Cargo.toml`, creates tag `v<version>`, and publishes a GitHub Release titled `RustRPC v<version>` with `cs2-rpc.exe`, `gamestate_integration_rpc.cfg`, and `config.example.json` attached. If the release exists, it skips it. To publish a new version, update `version` in `Cargo.toml`, commit, and push to `main`. The workflow uses the built-in `GITHUB_TOKEN` with `contents: write` permission.

### VirusTotal release scans

After the GitHub Release is published, a separate workflow job downloads `cs2-rpc.exe`, uploads it to VirusTotal, waits for the analysis, and updates the [VirusTotal](#-virustotal) section, chart, and engine table in this README. It uses the repository secret `VT_API_KEY` under Settings → Secrets and variables → Actions. Use a VirusTotal API key from <https://www.virustotal.com/gui/my-apikey>. Public API keys allow 4 requests per minute and 500 per day. The job uploads once per executable hash and keeps the recorded result when the hash is already in the README.

Uploaded release executables are shared with VirusTotal and its partners. RustRPC itself sends no data to VirusTotal. If the secret is missing or the scan fails, the GitHub Release still goes out and the README keeps its previous result. Add the secret and re-run the workflow. The job commits the README update as `github-actions[bot]` and pushes it with `GITHUB_TOKEN`. Pushes made with `GITHUB_TOKEN` do not start another workflow run. If branch protection blocks that push, the README update fails while the release stays published.

The offline tests for the script are in `.github/scripts/test_virustotal_release.py` and run with Python 3 before each upload.

### Test build scans

To compare release profile settings and metadata changes, start the **Test build scans** workflow from the **Actions** tab on `main`. It builds release-profile variants (`stripped`, `no-strip`, and `no-lto`), uploads each `cs2-rpc.exe` to VirusTotal with the same `VT_API_KEY` secret, and prints the detection counts, flagging engines, and SHA-256 hashes in the run log and step summary. It does not publish a release and does not change this README.

## 🌐 Website

The project website source lives in `site/` and follows the same pattern as [Ferrite](https://github.com/Co2Noss/Ferrite): a dependency-free Node.js build that reads this README, `site/content.json`, and the GitHub Releases API to produce a static site in `_site/`.

- **Features:** every `###` heading under **Features** in `README.md` becomes a feature card, and its details come from that section. Summaries and icons are set under `features` in `site/content.json`.
- **About sections:** the **Why the Name RustRPC?** and **Why the CS2 config file is safe** sections in `README.md` become the two About cards.
- **Download and release history:** the latest release, `cs2-rpc.exe` size, release notes, and earlier releases come from the GitHub Releases API. If the API cannot be reached, the build falls back to local version and tag data.
- **Screenshots and media:** any images added to `docs/screenshots/` appear in the gallery, and clips in `site/media/` appear under **In action**. Titles, captions, and order come from `site/content.json`. Read `site/media/README.md` before you add a clip.

To check the README parsing that the site relies on, run `node site/test_readme.mjs`. To build the site locally, run `node site/build.mjs` with Node.js 18 or newer (no packages needed), then open `_site/index.html`. Git ignores the built `_site/` folder.

Deployment uses `.github/workflows/pages.yml` (GitHub Pages, source **GitHub Actions**). The workflow rebuilds the site when changes reach `main` (app source, `Cargo.toml`, `README.md`, `CONTRIBUTING.md`, `assets/`, `docs/screenshots/`, or `site/`), when the Windows build workflow finishes, and when a release is published. GitHub Pages for a **private** repository needs a GitHub plan that supports it, or a public repository. While Pages is not available, the workflow still builds `_site/` and uploads it as a workflow artifact, and the deploy job is skipped. Once Pages is enabled with the **GitHub Actions** source, the site is served at <https://co2noss.github.io/rusty-cs2/>.

## 🧪 Testing

```powershell
cargo test --release
cargo build --release
```

The tests are offline. They cover the GSI parser with the sample payloads in `tests/fixtures/` (menu, warmup, live round, bomb planted, round over, spectator / GOTV), card part selection and order, `options.json` compatibility, config validation, the shipped `.cfg` block list and port, and route helpers. Only `live_fetch_and_ping` and `live_vpn_detection` are ignored by default; they contact Steam and NordVPN and are for manual runs.

The VirusTotal release script has offline tests too:

```bash
python .github/scripts/test_virustotal_release.py
```

## 🩺 Troubleshooting

- **"Set the Discord Application ID..." / "Application ID must be numbers only"**: paste your Application ID (numbers only) into the **Client Application ID** field in the GUI, or into `config.json`.
- **Top pill shows "Waiting for Discord"**: Discord desktop is not running. Start it. The app retries every 5 seconds. Hover the pill to see the last error. In the Python version this is `[rpc] Waiting for Discord ...`.
- **`[rpc] Discord IPC error: ... failed to write ...` or the pill stays on "Waiting for Discord" while Discord is open**: Discord closed the connection. The usual cause is a wrong Application ID. Copy it again from the Discord Developer Portal, then restart the app.
- **Text shows, but an image is blank or missing**: the asset key is not in your Discord application. Upload the PNGs from `assets/cs2_rpc/` with the exact names from the [art assets table](#-discord-art-assets). Discord ignores unknown asset keys, so the text still shows. The Python version logs a warning and retries the presence without images if Discord returns an error reply.
- **"Cannot listen on 127.0.0.1:30120"** (shown in a red banner in the GUI): another program is using the port (for example the Python version), or the port is in use. Close it, or change `port` in `config.json` (or in **Settings**) and in the `.cfg`.
- **App runs, but no data arrives from CS2**: the `.cfg` file is not in the CS2 `cfg` folder, or CS2 was not restarted, or the ports do not match.
- **HP, weapon, money or `Dead` do not show, or spectator parts stay empty**: the installed `.cfg` is old, or CS2 was not restarted after you installed it. Click **Steam API & CFG Sync** > **Install GSI config file**, then restart CS2. The sidebar note **CFG is old or uses another port — click to fix** also points to this. Spectator parts (`Spectated player`, `Phase timer`, bomb timer and carrier, tournament event) only arrive while you spectate or watch GOTV.
- **A part is checked in Card content but missing on the card**: the part only shows when CS2 sends data for it. Hover the value or look at the sample next to the checkbox; `no data now` means CS2 has not sent that field yet (for example, the bomb part is hidden in freeze time and warmup, and KDA needs **Show KDA stats** in Settings).

## 🔐 Safety notes

- Use only the GSI method. Do not use tools that read CS2 memory, inject DLLs, or hook the game.
- Do not start CS2 with `-allow_third_party_software` or `-insecure`. They lower Trust Factor or disable trusted mode. RustRPC does not need them.
- The `.cfg` requests only the blocks listed in [Why the CS2 config file is safe](#-why-the-cs2-config-file-is-safe) and posts to `127.0.0.1` only. It asks for your own state and weapons, map round history, and the spectator / GOTV blocks (empty while you play). It does not ask for world positions, grenades, or remote URLs.
- Firewall rules from **Route Options** are outbound block rules for Valve relay IP addresses only, in the group `RustRPC Route`, applied only after you click the button and approve the Windows UAC prompt.
- Never share `config.json`, `options.json`, or `routes.json` with others: they hold your Discord Application ID and local route data.
- The repository is private. Do not commit `config.json`, `options.json`, `routes.json`, `presets.json`, `cs2-rpc.exe`, `.env`, or build output.

<details>
<summary><strong>Project structure</strong></summary>

```text
Cargo.toml, Cargo.lock     Package metadata and locked dependencies (cs2-rpc 0.3.0)
build.rs                   Embeds assets/icon.ico with the Windows SDK resource compiler
gamestate_integration_rpc.cfg  GSI config: 15 data blocks, loopback URI http://127.0.0.1:30120
config.example.json        Example config.json with safe defaults
cs2_rpc.py                 Python command-line version (live GSI only)
src/engine.rs              Config, GSI HTTP server, Discord IPC engine, presence building, card parts
src/route.rs               Steam SDR list, ICMP ping, firewall plan and elevated helper, NordVPN, routes.json
src/tray.rs                Tray icon and menu, window show/hide, single-instance helpers
src/main.rs                egui app: pages, forms, Live Preview, card content picker, settings, dialogs
assets/                    Discord art tiles (cs2_rpc/), logos (logos/), icon.png and icon.ico, source sheets
tools/                     extract_assets.py, make_logos.py, make_icon.py
tests/fixtures/            Sample GSI payloads for tests and the README curl command
site/                      Website source: build.mjs, test_readme.mjs, content.json, lib/, static/, media/
docs/screenshots/          Optional sanitized screenshots for the README and website
.github/workflows/         Windows build/release, test build scans, and website workflows
.github/scripts/           VirusTotal release upload, README update, and offline tests
AGENTS.md, CLAUDE.md       Rules for AI coding agents
```

</details>

## 📝 License

RustRPC is licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE). This project follows the same license as the author's other tools, such as [Ferrite](https://github.com/Co2Noss/Ferrite).
