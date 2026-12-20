"""Counter-Strike 2 -> Discord Rich Presence through Game State Integration.

CS2 sends match data to a local HTTP endpoint that you enable with a
gamestate_integration_*.cfg file. This app reads that data and sets your
Discord Rich Presence. It never touches the CS2 process: no memory reads,
no injection, no hooks.
"""

from __future__ import annotations

import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from pypresence import Presence
from pypresence.exceptions import InvalidID, PyPresenceException, ServerError

BASE_DIR = Path(__file__).resolve().parent
CONFIG_PATH = BASE_DIR / "config.json"

DEFAULT_PORT = 30120
MIN_UPDATE_GAP = 5.0     # Discord allows about 5 presence updates per 20 seconds.
IDLE_CLEAR_AFTER = 35.0  # CS2 sends a heartbeat every 10 s while it runs.
RECONNECT_DELAY = 5.0
MAX_TEXT = 128

PHASE_LABELS = {
    "warmup": "Warmup",
    "freezetime": "Freeze time",
    "live": "Live",
    "over": "Round over",
    "intermission": "Halftime",
    "gameover": "Game over",
    "teamselect": "Team select",
    "pistolround": "Pistol round",
    "timeout_ct": "CT timeout",
    "timeout_t": "T timeout",
}

MAP_ASSETS = (
    "de_mirage",
    "de_inferno",
    "de_dust2",
    "de_nuke",
    "de_ancient",
    "de_anubis",
    "de_vertigo",
    "rush_001",
)

# GSI map file names that need a friendlier name on the card.
MAP_DISPLAY_NAMES = {
    "rush_001": "Complex (Rush)",
}


def map_display_name(map_name: str) -> str:
    return MAP_DISPLAY_NAMES.get(map_name.lower(), map_name)

_UNSET = object()


def clip(text: str) -> str:
    text = " ".join(str(text).split())
    if len(text) <= MAX_TEXT:
        return text
    return text[: MAX_TEXT - 3] + "..."


def load_config(path: Path = CONFIG_PATH) -> dict:
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise ValueError(f"Config file not found: {path}") from None
    except json.JSONDecodeError as exc:
        raise ValueError(f"Config file is not valid JSON: {path} ({exc})") from None
    if not isinstance(raw, dict):
        raise ValueError(f"Config file must contain a JSON object: {path}")

    client_id = str(raw.get("discord_client_id", "")).strip()
    if not client_id.isdigit():
        raise ValueError(
            'Set "discord_client_id" in config.json to your Discord Application ID '
            "(numbers only). Get it from https://discord.com/developers/applications"
        )

    try:
        port = int(raw.get("port", DEFAULT_PORT))
    except (TypeError, ValueError):
        raise ValueError('"port" in config.json must be a number.') from None
    if not 1 <= port <= 65535:
        raise ValueError('"port" in config.json must be between 1 and 65535.')

    return {
        "discord_client_id": client_id,
        "port": port,
        "show_stats": bool(raw.get("show_stats", True)),
        "use_art_assets": bool(raw.get("use_art_assets", True)),
        "large_image": str(raw.get("large_image") or "").strip(),
    }


class PresenceState:
    """Turns GSI payloads into the fields Discord Rich Presence needs."""

    def __init__(
        self, large_image: str = "", show_stats: bool = True, use_art_assets: bool = True
    ):
        self.large_image = large_image
        self.show_stats = show_stats
        self.use_art_assets = use_art_assets
        self.map_name: str | None = None
        self.started_at: int | None = None
        self.details = ""
        self.state = ""

    def reset(self) -> None:
        self.map_name = None
        self.started_at = None
        self.details = ""
        self.state = ""

    def from_gsi(self, data: dict) -> dict:
        map_info = data.get("map") if isinstance(data.get("map"), dict) else {}
        round_info = data.get("round") if isinstance(data.get("round"), dict) else {}
        player = data.get("player") if isinstance(data.get("player"), dict) else {}

        map_name = str(map_info.get("name") or "")
        display_name = map_display_name(map_name)
        now = int(time.time())
        if map_name != self.map_name:
            self.map_name = map_name
            self.started_at = now if map_name else None

        if map_name:
            team_ct = map_info.get("team_ct") if isinstance(map_info.get("team_ct"), dict) else {}
            team_t = map_info.get("team_t") if isinstance(map_info.get("team_t"), dict) else {}
            ct_score = team_ct.get("score")
            t_score = team_t.get("score")
            if ct_score is not None and t_score is not None:
                details = f"{display_name} · CT {ct_score} - {t_score} T"
            else:
                details = display_name
        else:
            details = "In main menu"

        mode = str(map_info.get("mode") or "").lower()
        team = player.get("team")

        parts: list[str] = []
        if team in ("CT", "T"):
            parts.append(str(team))
        if mode == "premier":
            parts.append("Premier")

        phase = str(round_info.get("phase") or map_info.get("phase") or "").lower()
        if phase:
            parts.append(PHASE_LABELS.get(phase, phase.replace("_", " ").capitalize()))

        stats = player.get("match_stats") if isinstance(player.get("match_stats"), dict) else {}
        if self.show_stats and stats.get("kills") is not None:
            # KDA order: kills, deaths, assists.
            parts.append(
                f"{stats.get('kills', 0)}K / {stats.get('deaths', 0)}D / {stats.get('assists', 0)}A"
            )

        state = clip(" · ".join(parts))
        presence: dict = {"details": clip(details)}
        if state:
            presence["state"] = state
        if self.started_at:
            presence["start"] = self.started_at

        large_image = ""
        large_text = ""
        small_image = ""
        small_text = ""
        map_key = map_name.lower()
        if self.use_art_assets:
            if not map_name:
                large_image, large_text = "cs2_menu", "Counter-Strike 2 · Main menu"
            elif map_key in MAP_ASSETS:
                large_image, large_text = map_key, f"Counter-Strike 2 · {display_name}"
            elif self.large_image:
                large_image, large_text = self.large_image, "Counter-Strike 2"
            if map_name:
                if team == "CT":
                    small_image, small_text = "team_ct", "CT side"
                elif team == "T":
                    small_image, small_text = "team_t", "T side"
                elif mode == "premier":
                    small_image, small_text = "mode_premier", "Premier mode"
                else:
                    small_image, small_text = "team_spec", "Spectating"
        elif self.large_image:
            large_image, large_text = self.large_image, "Counter-Strike 2"

        if small_image and not large_image:
            small_image, small_text = "", ""

        if large_image:
            presence["large_image"] = large_image
            presence["large_text"] = large_text
        if small_image:
            presence["small_image"] = small_image
            presence["small_text"] = small_text

        self.details = presence["details"]
        self.state = state
        return presence


class DiscordWorker(threading.Thread):
    """Owns the Discord IPC connection. All RPC calls run on this thread."""

    def __init__(self, client_id: str):
        super().__init__(name="discord-rpc", daemon=True)
        self.client_id = client_id
        self._lock = threading.Lock()
        self._want: object = _UNSET
        self._applied: object = _UNSET
        self._stop = threading.Event()
        self._rpc: Presence | None = None
        self._connected = False
        self._fatal = False
        self._last_sent = 0.0
        self._next_try = 0.0

    @property
    def connected(self) -> bool:
        return self._connected

    def set_presence(self, presence: dict | None) -> None:
        with self._lock:
            self._want = dict(presence) if presence is not None else None

    def request_stop(self) -> None:
        with self._lock:
            self._want = None
        deadline = time.time() + 1.5
        while time.time() < deadline and self._want is not _UNSET:
            time.sleep(0.05)
        self._stop.set()

    def _connect(self) -> bool:
        rpc = Presence(self.client_id)
        try:
            rpc.connect()
        except InvalidID:
            print(
                "[rpc] Discord rejected the Application ID. "
                "Check discord_client_id in config.json, then restart this app.",
                flush=True,
            )
            self._fatal = True
            self._close_loop(rpc)
            return False
        except Exception as exc:
            print(
                f"[rpc] Waiting for Discord ({exc}). "
                f"Retrying every {RECONNECT_DELAY:.0f} s. Start Discord desktop.",
                flush=True,
            )
            self._close_loop(rpc)
            self._next_try = time.time() + RECONNECT_DELAY
            return False
        self._rpc = rpc
        self._connected = True
        self._applied = _UNSET
        print("[rpc] Connected to Discord.", flush=True)
        return True

    @staticmethod
    def _close_loop(rpc: Presence) -> None:
        try:
            rpc.loop.close()
        except Exception:
            pass

    def _disconnect(self) -> None:
        rpc, self._rpc = self._rpc, None
        self._connected = False
        self._applied = _UNSET
        if rpc is not None:
            try:
                rpc.close()
            except Exception:
                pass

    def run(self) -> None:
        while not self._stop.is_set() and not self._fatal:
            time.sleep(0.2)
            if self._stop.is_set() or self._fatal:
                break

            with self._lock:
                want = self._want
            if want is _UNSET:
                continue

            if not self._connected:
                if want is None:
                    # Nothing to clear on a closed connection.
                    with self._lock:
                        if self._want is None:
                            self._want = _UNSET
                    continue
                if time.time() < self._next_try:
                    continue
                if not self._connect():
                    continue

            if want == self._applied:
                with self._lock:
                    if (want is None and self._want is None) or (
                        want is not None and self._want == want
                    ):
                        self._want = _UNSET
                continue

            now = time.time()
            if want is not None and now - self._last_sent < MIN_UPDATE_GAP:
                continue

            try:
                if want is None:
                    self._rpc.clear()
                    self._applied = None
                    print("[rpc] Presence cleared.", flush=True)
                else:
                    try:
                        self._rpc.update(**want)
                    except ServerError:
                        if not (want.get("large_image") or want.get("small_image")):
                            raise
                        print(
                            "[rpc] Discord rejected an image asset key. Upload the PNGs "
                            "in assets/cs2_rpc with matching names, or set use_art_assets "
                            "to false in config.json.",
                            flush=True,
                        )
                        text_only = {
                            k: v
                            for k, v in want.items()
                            if k
                            not in ("large_image", "large_text", "small_image", "small_text")
                        }
                        self._rpc.update(**text_only)
                    self._applied = dict(want)
                    label = want["details"]
                    if want.get("state"):
                        label += f" | {want['state']}"
                    print(f"[rpc] Presence set: {label}", flush=True)
                with self._lock:
                    if (want is None and self._want is None) or (
                        want is not None and self._want == want
                    ):
                        self._want = _UNSET
                self._last_sent = time.time()
            except PyPresenceException as exc:
                print(f"[rpc] Discord IPC error: {exc}. Reconnecting...", flush=True)
                self._disconnect()
                self._next_try = time.time() + RECONNECT_DELAY
            except Exception as exc:
                print(f"[rpc] Discord IPC error: {exc}. Reconnecting...", flush=True)
                self._disconnect()
                self._next_try = time.time() + RECONNECT_DELAY


class CS2RPCApp:
    def __init__(self, config: dict, worker: DiscordWorker):
        self.config = config
        self.worker = worker
        self.state = PresenceState(
            config["large_image"],
            config["show_stats"],
            config.get("use_art_assets", True),
        )
        self._lock = threading.Lock()
        self._last_gsi = 0.0
        self._active = False
        self._last_label = "none"

    def handle_gsi(self, payload: dict) -> None:
        # Real CS2 GSI posts have provider/map/round/player at the top level.
        # Some tools wrap that object in a "data" field; accept both shapes.
        data = payload.get("data")
        if not isinstance(data, dict):
            has_gsi_fields = any(
                isinstance(payload.get(key), dict)
                for key in ("provider", "map", "round", "player")
            )
            if has_gsi_fields:
                data = payload
        if not isinstance(data, dict):
            return
        with self._lock:
            self._last_gsi = time.time()
            self._active = True
            presence = self.state.from_gsi(data)
            label = presence["details"]
            if presence.get("state"):
                label += f" | {presence['state']}"
            self._last_label = label
        self.worker.set_presence(presence)

    def watchdog(self, stop_event: threading.Event) -> None:
        while not stop_event.wait(1.0):
            with self._lock:
                expired = self._active and time.time() - self._last_gsi > IDLE_CLEAR_AFTER
                if expired:
                    self._active = False
                    self._last_label = "none"
                    self.state.reset()
            if expired:
                self.worker.set_presence(None)
                print(
                    f"[gsi] No data from CS2 for {IDLE_CLEAR_AFTER:.0f} s. Presence cleared.",
                    flush=True,
                )

    def status(self) -> str:
        with self._lock:
            age = None if not self._last_gsi else round(time.time() - self._last_gsi, 1)
            label = self._last_label
        lines = [
            "CS2 Discord RPC",
            f"Discord connected: {'yes' if self.worker.connected else 'no'}",
            f"Last GSI data: {f'{age} s ago' if age is not None else 'none yet'}",
            f"Presence: {label}",
        ]
        return "\n".join(lines) + "\n"


class GSIHandler(BaseHTTPRequestHandler):
    app: CS2RPCApp
    protocol_version = "HTTP/1.1"

    def do_POST(self) -> None:
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        if length <= 0 or length > 1_000_000:
            self._reply(400, "Bad request\n")
            return
        body = self.rfile.read(length)
        try:
            payload = json.loads(body.decode("utf-8-sig", "replace"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            self._reply(400, "Bad JSON\n")
            return
        if isinstance(payload, dict):
            self.app.handle_gsi(payload)
        self._reply(200, "OK\n")

    def do_GET(self) -> None:
        self._reply(200, self.app.status())

    def _reply(self, code: int, text: str) -> None:
        data = text.encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, format: str, *args) -> None:
        pass


def main() -> int:
    try:
        config = load_config()
    except ValueError as exc:
        print(f"Config error: {exc}", file=sys.stderr)
        return 1

    worker = DiscordWorker(config["discord_client_id"])
    app = CS2RPCApp(config, worker)
    handler = type("BoundGSIHandler", (GSIHandler,), {"app": app})

    try:
        server = ThreadingHTTPServer(("127.0.0.1", config["port"]), handler)
    except OSError as exc:
        print(f"Cannot listen on 127.0.0.1:{config['port']}: {exc}", file=sys.stderr)
        print("Is another copy of this app running, or is the port in use?", file=sys.stderr)
        return 1

    worker.start()
    stop_watchdog = threading.Event()
    threading.Thread(
        target=app.watchdog, args=(stop_watchdog,), name="watchdog", daemon=True
    ).start()

    print("CS2 Discord RPC", flush=True)
    print(f"Discord Application ID: {config['discord_client_id']}", flush=True)
    print(f"GSI endpoint: http://127.0.0.1:{config['port']}", flush=True)
    print("Keep gamestate_integration_rpc.cfg in the CS2 cfg folder, then start CS2.", flush=True)
    print("Open the GSI endpoint in a browser to see the status. Press Ctrl+C to quit.", flush=True)

    try:
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        print("\nStopping...", flush=True)
    finally:
        stop_watchdog.set()
        server.server_close()
        worker.request_stop()
        worker.join(timeout=3)
    return 0


if __name__ == "__main__":
    sys.exit(main())
