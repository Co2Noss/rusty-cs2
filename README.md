# CS2 Discord Rich Presence

Shows your Counter-Strike 2 map, score, round phase and match stats in Discord,
with map art and a team badge.

It uses Counter-Strike 2's Game State Integration (GSI), a Valve feature that
sends game data to a local address. The app never touches the CS2 process: no
memory reading, no injection, no hooks.

There are two versions that share the same config and the same GSI file:

- **Rust** (`Cargo.toml`, `src/main.rs`, `src/engine.rs`, `src/route.rs`): a
  desktop control panel (GUI) with live preview, CS2 route options, up to two
  buttons, a manual text mode and art thumbnails, built into one native
  `.exe`, no runtime.
- **Python** (`cs2_rpc.py`): command-line version, live GSI only; needs
  Python and `pypresence`. It shows only `Premier` as a mode label, and it
  has no buttons or route options.

Use one of them, not both at the same time. Both use port 30120.

## What Discord shows

This is the Rust GUI. The Python version shows the same lines, but its State
line adds only `Premier` (no other mode names).

- **Details**: `de_mirage · CT 7 - 5 T` (or `In main menu`)
- **State**: `CT · Competitive · Live · 12K / 9D / 4A`. The stats are in KDA
  order: kills, deaths, assists. The game mode comes
  from `map.mode` in the GSI data and is detected automatically:
  `Premier`, `Competitive`, `Wingman` (`scrimcomp2v2` or `wingman`), `Rush`
  (map `rush_001` with a wingman mode, or a mode with `rush` in its name),
  `Casual`, `Deathmatch`, `Practice` (`training`), `Custom`, `Co-op`,
  `Arms Race`, `Demolition`, `Retakes` or `Danger Zone`. Other values are
  shown with the words capitalized.
- **Large image**: the map art, or `cs2_menu` in the main menu
- **Small image**: your side (`team_ct` or `team_t`). `team_spec` when the side is not known; `mode_premier` when the side is not known and the mode is premier.
- **Timer**: time in the current map

CS2 GSI does not report matchmaking. In the main menu CS2 sends only the
provider and player blocks (`player.activity` is `menu`), also while you
search for a match. So the card shows `In main menu` during the search, and
the map and mode appear when the match loads.

## 1. Create your Discord application

1. Open <https://discord.com/developers/applications> and sign in.
2. Click **New Application**. Name it `Counter-Strike 2`. Discord shows this
   name as "Playing Counter-Strike 2".
3. On the **General Information** page, copy the **Application ID** (a long
   number).
4. Copy `config.example.json` to `config.json` (if you do not have one yet)
   and put that number in `discord_client_id`. The example file lists all
   settings with their default values.

You do not need a bot, a token, or to invite the app to a server. In the Rust
GUI you can also paste the Application ID into the **Client Application ID**
field; it is saved to `config.json` for you.

## 2. Upload the art assets (once)

The 13 art images are extracted to `assets/cs2_rpc/` as 1024x1024 PNG files.
Each file name is the Discord asset key. `rush_001` is the Rush mode map
(Complex) in CS2; its game file name is `rush_001`.

| Asset key       | File                        | Shown when                              |
| --------------- | --------------------------- | --------------------------------------- |
| `de_mirage`     | `assets/cs2_rpc/de_mirage.png`   | playing on Mirage                 |
| `de_inferno`    | `assets/cs2_rpc/de_inferno.png`  | playing on Inferno                |
| `de_dust2`      | `assets/cs2_rpc/de_dust2.png`    | playing on Dust 2                 |
| `de_nuke`       | `assets/cs2_rpc/de_nuke.png`     | playing on Nuke                   |
| `de_ancient`    | `assets/cs2_rpc/de_ancient.png`  | playing on Ancient                |
| `de_anubis`     | `assets/cs2_rpc/de_anubis.png`   | playing on Anubis                 |
| `de_vertigo`    | `assets/cs2_rpc/de_vertigo.png`  | playing on Vertigo                |
| `rush_001`      | `assets/cs2_rpc/rush_001.png`    | playing Rush (map Complex)        |
| `cs2_menu`      | `assets/cs2_rpc/cs2_menu.png`    | in the main menu                  |
| `team_ct`       | `assets/cs2_rpc/team_ct.png`     | your side is CT                   |
| `team_t`        | `assets/cs2_rpc/team_t.png`      | your side is T                    |
| `team_spec`     | `assets/cs2_rpc/team_spec.png`   | in a match, side not known (best guess for spectating) |
| `mode_premier`  | `assets/cs2_rpc/mode_premier.png`| `map.mode` is premier, side not known |

To upload them:

1. Open your application in the Discord Developer Portal.
2. Click **Rich Presence** > **Art Assets**.
3. Click **Add Image(s)** and select all 13 PNG files in `assets/cs2_rpc/`.
4. Give each asset the key shown in the table (the file name without `.png`).
   Discord changes keys to lowercase; the names are already lowercase.
5. Click **Save Changes**.

If you do not want images, set `"use_art_assets": false` in `config.json` (or
in the GUI **Settings**). Then only text is shown. `large_image` is a
fallback asset key for maps that have no art in the table above (for example
workshop maps); leave it empty for no fallback.

The GUI loads the PNG files from `assets/cs2_rpc/` to show thumbnails in the
form and in the Live Preview. Discord itself only shows an image after you
upload it to your application (steps above).

Notes:
- A config file without `use_art_assets` is treated as `true`.
- `team_spec` is a best guess: CS2 does not always say that you spectate, so
  a spectator who still has a team shows `team_ct` or `team_t`.
- CS2 docs list `map.mode` values such as `competitive` and `casual`. The
  `mode_premier` badge only appears when CS2 sends `premier` and your side is
  not known; otherwise the team badge is used.
- `rush_001` is the CS2 game file name for the Rush map Complex. If a game
  update changes the name that CS2 sends in GSI, the Rush art is not shown
  and the `large_image` fallback is used instead.
- CS2 does not document a separate Rush value for `map.mode`. So the `Rush`
  mode label is a best guess: map `rush_001` with a wingman mode, or a mode
  name that contains `rush`.

### Re-extract the tiles

The source images are saved as `assets/source/cs2_rich_presence_sheet.webp`
(the 12-tile sheet) and `assets/source/rush_001.webp`. To rebuild the PNG
files from them:

```bash
python -m pip install pillow numpy
python tools/extract_assets.py
```

### Config options

| Key                 | Meaning                                                       |
| ------------------- | ------------------------------------------------------------- |
| `discord_client_id` | Discord Application ID (numbers only)                         |
| `port`              | Local port for GSI. Must match the `.cfg` file.               |
| `show_stats`        | `true` shows KDA stats (kills / deaths / assists) in the state line. |
| `use_art_assets`    | `true` uses the uploaded map/team assets above.               |
| `large_image`       | Fallback asset key for maps without art, or `""` for none.    |
| `close_to_tray`     | `true`: the close button and Alt+F4 hide the window to the tray. |
| `minimize_to_tray`  | `true`: the minimize button hides the window to the tray.     |
| `start_minimized`   | `true`: the app starts minimized. It hides to the tray when a tray option is on; with both off, it starts minimized on the taskbar. |

## 3. Install the GSI config file

Copy `gamestate_integration_rpc.cfg` into the CS2 `cfg` folder:

```
...\steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg\
```

To find the folder: in Steam, right-click **Counter-Strike 2** > **Manage** >
**Browse local files**, then open `game\csgo\cfg`.

In the Rust GUI you can skip the manual copy: click **Steam API & CFG Sync**
in the left sidebar, then **Install GSI config file**. The app finds the CS2
`cfg` folder, copies `gamestate_integration_rpc.cfg` and sets the port in the
file to your configured port.

If CS2 is open, restart it. CS2 reads this file only at start. The file asks
CS2 to send only provider, map, round, player id and match stats data to
`http://127.0.0.1:30120`.

## 4. Run the Rust version (recommended)

Rust is installed in `%USERPROFILE%\.cargo\bin`. If `cargo` is not found in a
new terminal, add that folder to your PATH, or call
`%USERPROFILE%\.cargo\bin\cargo.exe` directly.

The repository holds the source and the assets. `cs2-rpc.exe`, `target/`,
`config.json`, `options.json` and `routes.json` are local files and are not in
it. If you have a built `cs2-rpc.exe` and `config.json` in the project folder,
double-click the exe to open the **RustRPC — CS2 Rich Presence Controller**
window. No console window opens.

From a fresh clone, build the exe first. You need Rust and the Microsoft C++
Build Tools with the Windows SDK (for `rc.exe`, which embeds the icon).

```bash
git clone https://github.com/Co2Noss/rusty-cs2
cd rusty-cs2
cp config.example.json config.json
cargo build --release
cp target/release/cs2-rpc.exe cs2-rpc.exe
```

Then put your Discord Application ID in the new `config.json` (section 1).

The window has its own title bar (the Windows title bar is off). Drag the
empty part of the title bar to move the window, double-click it to maximize
or restore, and drag the window edges to resize. The buttons at the top
right minimize, maximize/restore and close the window. The app icon
(`assets/icon.png` and `assets/icon.ico`, made from the orange app logo) is
shown on the exe, the window and the tray icon. The orange app logo is also
in the top bar. Each page shows its logo: the blurple P on **RPC Presence**
and the blue shield on **Route Options** (`assets/logos/`).

The sidebar has two pages: **RPC Presence** and **Route Options**. Below them
are **Settings** (the port, the stats, the art assets, the fallback image key
and the tray options: **Close button goes to the tray**, **Minimize button
goes to the tray** and **Open minimized**), **Steam API & CFG Sync** (finds
the CS2 `cfg` folder and installs the `.cfg` file) and **Game Telemetry
Integration** (shows the GSI port and the age of the last CS2 data). When
either tray option is on, a tray icon shows while the app runs. Click it to
open the window; right-click it and pick **Quit RustRPC** to exit (this
clears the Discord presence).

**RPC Presence** shows:

- **Center: the options form.**
  - **Client Application ID**: your Discord Application ID.
  - **Details** and **State**: while live, these show what CS2 detects (map,
    score, side, mode, round phase, stats). The `DETECTED` line above them
    shows the same. If you type here, the app switches to manual text mode.
  - **Timestamps**: `Match Time (Elapsed)` or `None`.
  - **Large Image / Small Image**: `Auto` follows the detected map art and
    team badge. You can pick `(none)` or a fixed image instead. The hover
    text fields are optional; an empty field keeps the detected text for
    auto images.
  - **Buttons**: up to two labels with `http://` or `https://` links.
  - **Sync Live Game State** returns to live GSI data. **Test Connection**
    reconnects to Discord: it resends the live presence (or waits for CS2
    data) in live mode, and sends your text at once in manual text mode.
- **Right: Live Preview.** Shows the card as Discord shows it. Before CS2
  sends data, the card shows `Waiting for CS2 GSI data`.

**Route Options** blocks Valve relay regions that are far from you, so CS2
matchmaking picks closer servers. It works like Steam Route Tool:

- The route list comes live from Steam (`ISteamApps/GetSDRConfig` for CS2).
- Each route shows its region and ping. **Ping All** measures all routes,
  also blocked ones: the firewall rules block only UDP and TCP, not ping.
- Click **Allowed** or **Blocked** on a route to choose it. **Auto select 5
  fastest** keeps the 5 routes with the lowest ping and blocks the rest.
  **Unblock all** clears the selection. Use the Region, Show and Sort lists
  to find routes.
- **Apply firewall rules (admin)** writes the rules to Windows Firewall.
  Windows asks for administrator permission each time. Rules are named
  `RustRPC-UDP-<route>` and `RustRPC-TCP-<route>`, and are grouped under
  **RustRPC Route** in Windows Defender Firewall. Each apply first removes
  the whole group, so old RustRPC rules (also older ping rules from before
  this change) are cleaned up.
  A blocked route blocks its Valve relay addresses for all apps, not only
  CS2 (the same as Steam Route Tool). Discord traffic is not changed.
- To remove the rules, click **Unblock all**, then **Apply firewall rules**.
  A change applies to new connections; restart CS2 if it is open.
- The selection, applied rules and pings are saved to `routes.json`
  next to `config.json`.

**NordVPN (optional)** helps you test whether a VPN route is better for CS2.
The app does not carry its own VPN. It uses your installed NordVPN app for
Windows:

- The **NORDVPN** card shows if the app is installed and if a tunnel is
  connected (NordLynx, NordWhisper or OpenVPN). It reads the Windows network
  adapters and default route only; it never asks for your NordVPN login.
- **Connect** sends NordVPN's own `--connect` flag to the app, with the
  country you pick under **Location** (`--group-name`), or **Auto (NordVPN
  picks)** for automatic choice. **Change location** does the same while
  connected. **Disconnect** sends `--disconnect`. The NordVPN app must be
  signed in.
- Location shows what you ask NordVPN for. RustRPC cannot see the exact
  server or city NordVPN uses; the NordVPN app shows that. While connected,
  the status line says when NordVPN picked the server or which country you
  asked for.
- If the tunnel comes up later (for example after you connect in the
  NordVPN app), the status and the message update on their own. A timeout
  message is replaced as soon as the tunnel matches the request.
- To compare routes: click **Ping All** before you connect (saved as
  Direct), connect NordVPN, then click **Ping All** again (saved as VPN).
  Each route then shows the other reading and the difference, for example
  `Direct 38 ms (+17)`. Negative means the current route is faster.
  **Auto select 5 fastest** uses the current pings. Firewall blocking works
  the same with the VPN on. Each mode keeps its own readings: after you
  switch, the ping column stays empty until the next **Ping All**. VPN
  readings are cleared when a tunnel connects or a location change is sent,
  because the exit server can change.
- A VPN adds an extra hop. It only helps when your internet provider's path
  to Valve is worse than NordVPN's path; the ping numbers show if it helps.
  Direct is often faster because CS2 already uses Valve's own relay network.
- **Split tunneling:** `Ping All` measures the connection this app uses.
  If NordVPN split tunneling sends only selected apps through the VPN, add
  `cs2-rpc.exe` (this app) as well as `cs2.exe`, so the VPN pings go through
  the tunnel. If the tunnel is up but the default route stays direct, the
  card says so. Do not exclude `cs2-rpc.exe` in the other mode (all apps
  through the VPN, selected apps excluded): the default route uses the
  tunnel then, but this app's pings stay direct. To send only CS2 through
  NordVPN while you play: open NordVPN > Settings > Split tunneling, add
  Counter-Strike 2 (`cs2.exe`) and choose the mode that sends only selected
  apps through the VPN. Discord then stays on your normal connection.
- Discord: this page does not route Discord. Discord voice picks its own
  server. With split tunneling as above, Discord stays direct.
- Direct pings, VPN pings, the selection and applied rules are saved to
  `routes.json`. Each connection mode keeps its own readings; `Auto select`
  and the ping column use only the active mode. Files from older versions
  with a single ping list are read as Direct pings.

How it works:

- The app detects the game mode, map, score, side, round phase, timer and
  stats from CS2 Game State Integration (GSI). You do not pick a game mode.
  When data arrives, the form and the preview update.
- Changing options (timer, images, hover texts, buttons) keeps live sync on:
  the options are applied to the detected presence.
- If you type in Details or State, the app switches to manual text mode:
  Discord shows your text with the same options. `Auto` images keep the art
  that was detected when you switched. Click **Sync Live Game State** to
  follow CS2 again.
- The **Active** switch turns the presence off and on. Off clears it.
- The top pill shows the Discord connection; hover it to see an error.
  **Auto-Detect CS2** shows `Game Running (GSI)` when CS2 data arrives. It
  uses GSI data only and never reads the CS2 process.
- The Client Application ID (saved when you press Enter or click away) and
  Settings are saved to `config.json`. The display options (timer, images,
  hover texts, buttons) are saved to `options.json` in the same folder.
- The app connects to Discord at start and retries every 5 seconds. It sends
  at most one presence update every 5 seconds. In live sync mode, when CS2
  sends no data for 35 seconds, the presence is cleared. A manual presence
  stays until you turn it off or close the app.
- If you change the port in Settings, click **Steam API & CFG Sync** > **Install
  GSI config file** again so the `.cfg` file uses the new port (and restart
  CS2).

The exe looks for `config.json` in the current folder first, then next to the
exe. So you can also start it from a shortcut or another folder. To use
another config file, pass its path: `cs2-rpc.exe path\to\config.json`.

When both tray options are off, the close button quits the app and clears the
presence. With **Close button goes to the tray** on, the close button (and
Alt+F4) hides the window to the tray and the app keeps running. Use **Quit
RustRPC** in the tray menu to exit; the presence is cleared. If the tray icon
cannot start, the window closes normally instead of hiding.

With **Open minimized** on, the app starts without a window on screen. When a
tray option is on, it starts in the tray; click the tray icon to open it.
With both tray options off, it starts minimized on the taskbar. The app
sends the Discord presence in both cases.

To rebuild after a code change, run this from the project folder:

```bash
cargo build --release
cp target/release/cs2-rpc.exe cs2-rpc.exe
```

The build embeds `assets/icon.ico` into the exe (`build.rs`, needs the
Windows SDK `rc.exe`). The logos live in `assets/logos/` and are built by
`python tools/make_logos.py` (needs Pillow); the app embeds them in the
window (top bar, side menu and page headers). The exe, window and tray icon
are built from the orange app logo by `python tools/make_icon.py`. Run the
scripts, then rebuild.

If you use `cmd.exe` instead of Git Bash, the second line is
`copy /Y target\release\cs2-rpc.exe cs2-rpc.exe`.

To check status, open <http://127.0.0.1:30120> in a browser.

## 4b. Run the Python version (command line)

Requirements: Python 3.10 or newer.

```bash
python -m pip install -r requirements.txt
python cs2_rpc.py
```

## 5. Test it

1. Upload the art assets (section 2).
2. Start Discord, then start the app. The top pill shows
   `Connected to Discord (IPC-0)`.
3. Start CS2 and join a match.
4. The form and the Live Preview fill in with the mode, map, score and stats,
   and **Auto-Detect CS2** shows `Game Running (GSI)`. (The Python version
   prints `[rpc] Presence set: ...` lines in the console.)
5. Discord shows "Playing Counter-Strike 2" with the map art, team badge,
   map, score and stats.

When CS2 closes, CS2 stops sending data. In live sync mode, the app clears
the presence about 35 seconds later. A manual presence stays until you turn
it off or close the app.

## Troubleshooting

- **"Set the Discord Application ID..." / "Application ID must be numbers
  only"**: paste your Application ID (numbers only) into the **Client
  Application ID** field in the GUI, or into `config.json`.
- **Top pill shows "Waiting for Discord"**: Discord desktop is not running.
  Start it. The app retries every 5 seconds. Hover the pill to see the last
  error. In the Python version this is `[rpc] Waiting for Discord ...`.
- **`[rpc] Discord IPC error: ... failed to write ...` or the pill stays on
  "Waiting for Discord" while Discord is open**: Discord closed the
  connection. The usual cause is a wrong Application ID. Copy it again from
  the Discord Developer Portal, then restart the app.
- **Text shows, but an image is blank or missing**: the asset key is not in
  your Discord application. Upload the PNGs from `assets/cs2_rpc/` with the
  exact names from the table. Discord ignores unknown asset keys, so the text
  still shows. The Python version logs a warning and retries the presence
  without images if Discord returns an error reply.
- **"Cannot listen on 127.0.0.1:30120"** (shown in a red banner in the GUI):
  another copy is running (for example the Python version), or the port is in
  use. Close it, or change `port` in `config.json` (or in **Settings**) and in
  the `.cfg`.
- **App runs, but no data arrives from CS2**: the `.cfg` file is not in the
  CS2 `cfg` folder, or CS2 was not restarted, or the ports do not match.

## Safety notes

- Use only the GSI method. Do not use tools that read CS2 memory, inject
  DLLs, or hook the game.
- Do not start CS2 with `-allow_third_party_software` or `-insecure`.
  They lower your Trust Factor or disable trusted mode. This app does not
  need them.
- The `.cfg` requests only the data fields listed above. It does not ask for
  player positions, weapons, or other players' data.

More on GSI: <https://developer.valvesoftware.com/wiki/Counter-Strike:_Global_Offensive_Game_State_Integration>
