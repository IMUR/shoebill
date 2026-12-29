"""Shoebill Wi-Fi app for the Whisplay built-in 'WiFi' slot (one-button hardware).

Installed over `~/Whisplay/daemon/internal_apps/wifi_app.py`. Same class name,
constructor and manager hooks, so `manager.py` and `whisplay_daemon.py` are
untouched. Only renders `kind: "list"` views; never opens a password keyboard.

Exactly three screens — never an available-network list on the device:
1. Main list: `Back`, `Hotspot setup`, then your registered (saved) networks.
   Forget removes the SSID from this list immediately. Join uses the saved
   password and never asks again.
2. Saved-network actions: `Back` / `Join` (pre-selected when not connected) /
   `Forget` (never pre-selected).
3. Hotspot code screen (reached ONLY via `Hotspot setup`): starts the `shoebill`
   hotspot right away and shows the 8-digit code. It has ONE row, so short
   clicks keep you on it and a long press always stops the hotspot and takes
   you back to the main list. The phone's captive-portal popup is the one
   place that shows the list of nearby available networks to choose from.

All radio changes go through `/usr/local/lib/shoebill-wifi.py` (root helper,
sudo-allow-listed, flock-serialized). Hotspot start/stop goes through Shoebill
on loopback.
"""

import json
import subprocess
import threading
import time
import urllib.request
from dataclasses import dataclass, field

from daemon_models import AppRecord

WIFI_APP_ID = "whisplay-wifi"
HELPER = "/usr/local/lib/shoebill-wifi.py"
SERVER = "http://127.0.0.1:8090"


@dataclass
class WifiNetwork:
    ssid: str
    signal: int = 0
    active: bool = False
    ipv4: str = ""
    saved_uuid: str = ""
    in_range: bool = True


@dataclass
class WifiViewState:
    networks: list = field(default_factory=list)  # registered/saved networks only
    selected_index: int = 0
    busy: bool = False
    status: str = "Loading..."
    last_refresh_at: float = 0.0
    screen: str = "list"  # "list" | "actions" | "hotspot"  (never an available list)
    target_ssid: str = ""
    hotspot_code: str = ""
    hotspot_phase: str = "hotspot"


def _split_fields(line, n):
    parts = []
    cur = []
    esc = False
    for ch in line:
        if esc:
            cur.append(ch)
            esc = False
        elif ch == "\\":
            esc = True
        elif ch == ":" and len(parts) < n - 1:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    parts.append("".join(cur))
    return parts


class WifiInternalApp:
    def __init__(self, lock, mark_dirty, run_command, spawn_worker, request_exit):
        self._lock = lock
        self._mark_dirty = mark_dirty
        self._run_command = run_command
        self._spawn_worker = spawn_worker
        self._request_exit = request_exit
        self.state = WifiViewState()

    # ---- plumbing ----------------------------------------------------------

    def builtin_app(self) -> AppRecord:
        return AppRecord(
            app_id=WIFI_APP_ID,
            display_name="WiFi",
            icon="WF",
            # Hardware escape hatch: 4 fast clicks always drop back to the
            # desktop (daemon releases focus for internal apps directly).
            exit_gesture="quad_click",
            priority=190,
            persist=False,
        )

    def _run(self, args, timeout=15, input_text=None):
        kw = dict(capture_output=True, text=True, timeout=timeout, check=False)
        if input_text is not None:
            kw["input"] = input_text
        else:
            kw["stdin"] = subprocess.DEVNULL
        return subprocess.run(args, **kw)

    def _helper(self, *args, timeout=60, input_text=None):
        r = self._run(["/usr/bin/sudo", "-n", "/usr/bin/python3", HELPER, *args], timeout=timeout, input_text=input_text)
        if r.returncode == 0:
            return json.loads(r.stdout or "{}")
        msg = (r.stderr or r.stdout or "Wi-Fi helper failed").strip()
        try:
            msg = json.loads(msg).get("error", msg)
        except Exception:
            pass
        raise RuntimeError(msg[:90])

    def _server(self, path, method="GET", body=None, timeout=15):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(
            SERVER + path,
            method=method,
            data=data,
            headers={"content-type": "application/json"},
        )
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return json.loads(r.read() or b"{}")

    def _bg(self, fn):
        threading.Thread(target=fn, daemon=True).start()

    # ---- manager hooks -------------------------------------------------------

    def activate(self):
        try:
            s = self._server("/api/setup", timeout=5)
        except Exception:
            s = {"active": False}
        with self._lock:
            self.state.selected_index = 0
            if s.get("active"):
                self.state.screen = "hotspot"
                self.state.hotspot_code = s.get("code") or ""
                self.state.hotspot_phase = s.get("phase") or "hotspot"
                self.state.status = "Hotspot running"
        if self.state.screen == "hotspot":
            self._mark_dirty()
            self._bg(self._watch_hotspot)
            return
        with self._lock:
            self.state.screen = "list"
        self._mark_dirty()
        self.refresh_async()

    def text_input_active(self) -> bool:
        return False

    def set_error(self, message: str):
        with self._lock:
            self.state.busy = False
            self.state.status = (message or "Operation failed")[:40]
            self.state.last_refresh_at = time.time()
        self._mark_dirty()

    def refresh_async(self):
        with self._lock:
            if self.state.busy or self.state.screen == "hotspot":
                return
            self.state.busy = True
        self._bg(self._refresh_saved)

    # ---- rows (one source of truth for render and actions) --------------------

    def _target_saved(self) -> WifiNetwork:
        for n in self.state.networks:
            if n.ssid == self.state.target_ssid:
                return n
        return WifiNetwork(ssid=self.state.target_ssid or "Wi-Fi", saved_uuid="")

    def _rows(self):
        """List of (key, title, meta). Caller holds self._lock."""
        if self.state.screen == "list":
            rows = [
                ("back", "Back", "Return to desktop"),
                ("hotspot", "Hotspot setup", "Code here, pick Wi-Fi on phone"),
            ]
            for n in self.state.networks:
                if n.active:
                    meta = "Connected" + (f" · {n.ipv4}" if n.ipv4 else "")
                elif not n.in_range:
                    meta = "Saved · not in range"
                else:
                    meta = f"Saved · signal {n.signal}%"
                rows.append(("net", n.ssid, meta[:32]))
            return rows

        if self.state.screen == "actions":
            n = self._target_saved()
            rows = [("back", "Back", "Back to saved networks")]
            if not n.active:
                rows.append(("connect_saved", "Join", "Use saved password"))
            if n.saved_uuid:
                rows.append(("forget", "Forget", "Remove from list"))
            return rows

        # Hotspot code screen: ONE row, so Back can never be missed by clicking.
        code = self.state.hotspot_code or "........"
        title = f"Code: {code}" if self.state.hotspot_code else "Starting hotspot..."
        return [("stop_hotspot", title, "Hold select to stop hotspot")]

    # ---- input ---------------------------------------------------------------

    def handle_button(self, is_long_press: bool):
        with self._lock:
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            if not is_long_press:
                self.state.selected_index = (self.state.selected_index + 1) % max(len(rows), 1)
                self._mark_dirty()
                return
            idx = self.state.selected_index
            key = rows[idx][0]
            busy = self.state.busy
            screen = self.state.screen

            if screen == "list" and key == "net" and not busy:
                net = self.state.networks[idx - 2]
                self.state.target_ssid = net.ssid
                self.state.screen = "actions"
                # Join pre-selected when offered; otherwise Back, never Forget.
                self.state.selected_index = 0 if net.active else 1
                self._mark_dirty()
                return

        # Back is NEVER blocked by a background task.
        if key == "back":
            if screen == "actions":
                with self._lock:
                    self.state.screen = "list"
                    self.state.selected_index = self._index_of_saved(self.state.target_ssid)
                self._mark_dirty()
            else:
                self._request_exit()
            return
        if busy:
            return

        if key == "hotspot":
            self._set_busy("Starting hotspot...")
            self._bg(self._start_hotspot)
        elif key == "stop_hotspot":
            self._set_busy("Turning hotspot off...")
            self._bg(self._stop_hotspot)
        elif key in ("connect_saved", "forget"):
            with self._lock:
                n = self._target_saved()
            if key == "connect_saved":
                self._set_busy(f"Joining {n.ssid[:14]}...")
                self._bg(lambda: self._connect_saved(n))
            else:
                # Remove SSID from the list immediately, then confirm on device.
                with self._lock:
                    self.state.networks = [x for x in self.state.networks if x.ssid != n.ssid]
                    self.state.screen = "list"
                    self.state.selected_index = 0
                self._mark_dirty()
                self._set_busy(f"Forgetting {n.ssid[:14]}...")
                self._bg(lambda: self._forget(n))

    def handle_keyboard_action(self, action):
        if action == "up":
            with self._lock:
                rows = self._rows()
                self.state.selected_index = (self.state.selected_index - 1) % max(len(rows), 1)
            self._mark_dirty()
        elif action == "down":
            self.handle_button(False)
        elif action == "submit":
            self.handle_button(True)
        elif action == "cancel":
            if self.state.screen == "actions":
                with self._lock:
                    self.state.screen = "list"
                    self.state.selected_index = 0
                self._mark_dirty()
            else:
                self._request_exit()

    # ---- rendering -------------------------------------------------------------

    def view_model(self) -> dict:
        with self._lock:
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            items = [{"title": t[:22], "meta": m[:34]} for _, t, m in rows]
            base = {
                "kind": "list",
                "items": items,
                "selected_index": self.state.selected_index,
                "status": self.state.status,
                "busy": self.state.busy,
            }

            if self.state.screen == "hotspot":
                if self.state.busy:
                    d1 = "Please wait..."
                elif self.state.hotspot_phase == "joining":
                    d1 = "Joining your Wi-Fi..."
                else:
                    d1 = "Pick Wi-Fi on phone popup"
                base.update({
                    "title": "Wi-Fi setup",
                    "subtitle": "Hotspot name: shoebill",
                    "detail_lines": ["shoebill hotspot", d1[:28]],
                })
                return base

            if self.state.screen == "actions":
                n = self._target_saved()
                hints = {
                    "connect_saved": ["Uses saved password", "Hold select to join"],
                    "forget": ["Removes SSID from list", "Re-add via Hotspot setup"],
                }.get(rows[self.state.selected_index][0], ["Click next · hold select", ""])
                base.update({"title": n.ssid[:22], "subtitle": "Saved network", "detail_lines": hints})
                return base

            active = next((n for n in self.state.networks if n.active), None)
            subtitle = (f"On: {active.ssid}" if active else "No saved Wi-Fi joined")[:30]
            d1 = "Start hotspot, code shown" if rows[self.state.selected_index][0] == "hotspot" else "Click next · hold select"
            base.update({
                "title": "WiFi",
                "subtitle": subtitle,
                "detail_lines": [self.state.status[:28], d1[:28]],
            })
            return base

    # ---- work -------------------------------------------------------------------

    def _set_busy(self, status: str):
        with self._lock:
            self.state.busy = True
            self.state.status = status
        self._mark_dirty()

    def _finish(self, status: str):
        with self._lock:
            self.state.busy = False
            self.state.status = status[:40]
        self._mark_dirty()

    def _start_hotspot(self):
        try:
            # No target SSID: the available-network list lives on the phone popup.
            r = self._server("/api/setup/start", "POST", {}, timeout=45)
            code = r.get("code") or ""
            with self._lock:
                self.state.screen = "hotspot"
                self.state.hotspot_code = code
                self.state.hotspot_phase = "hotspot"
                self.state.selected_index = 0
                self.state.busy = False
                self.state.status = "Hotspot up"
            self._mark_dirty()
            self._watch_hotspot()
        except Exception as e:
            self._finish(f"Could not start: {str(e)[:20]}")

    def _watch_hotspot(self):
        while True:
            with self._lock:
                if self.state.screen != "hotspot" or self.state.busy:
                    return
            time.sleep(1.5)
            try:
                s = self._server("/api/setup", timeout=5)
            except Exception:
                continue
            if s.get("active"):
                with self._lock:
                    code = s.get("code") or self.state.hotspot_code
                    ph = s.get("phase") or "hotspot"
                    changed = code != self.state.hotspot_code or ph != self.state.hotspot_phase
                    self.state.hotspot_code = code
                    self.state.hotspot_phase = ph
                if changed:
                    self._mark_dirty()
                continue
            joined = False
            try:
                d = self._server("/api/setup/done", timeout=5)
                joined = bool(d.get("joined")) and d.get("state") == "joined"
            except Exception:
                pass
            with self._lock:
                if self.state.screen != "hotspot" or self.state.busy:
                    return
            self._collect_and_set("Connected to Wi-Fi!" if joined else "Hotspot setup ended", "list")
            return

    def _stop_hotspot(self):
        try:
            self._server("/api/setup/stop", "POST", {}, timeout=75)
            self._collect_and_set("Hotspot off", "list")
        except Exception as e:
            self._finish(f"Stop failed: {str(e)[:18]}")

    def _connect_saved(self, n: WifiNetwork):
        try:
            self._helper("connect", n.saved_uuid, timeout=55)
            self._collect_and_set(f"Connected to {n.ssid}", "list")
        except Exception:
            self._finish(f"Couldn't join {n.ssid[:14]}")

    def _forget(self, n: WifiNetwork):
        try:
            self._helper("forget", n.saved_uuid, timeout=30)
            self._collect_and_set(f"Forgot {n.ssid}", "list", keep_ssids={n.ssid})
        except Exception as e:
            self._finish(f"Couldn't forget: {str(e)[:16]}")

    def _index_of_saved(self, ssid: str) -> int:
        for i, n in enumerate(self.state.networks):
            if n.ssid == ssid:
                return i + 2
        return 0

    def _refresh_saved(self):
        try:
            self._collect_saved()
            with self._lock:
                if self.state.status in ("Loading...", "Scanning Wi-Fi..."):
                    self.state.status = "Saved networks only" if self.state.networks else "No saved Wi-Fi yet"
        except Exception as e:
            with self._lock:
                self.state.status = (str(e) or "Read failed")[:40]
        finally:
            # `busy` is ALWAYS released here, even on unexpected failure.
            with self._lock:
                self.state.busy = False
                self.state.last_refresh_at = time.time()
                rows = self._rows()
                self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            self._mark_dirty()

    def _collect_and_set(self, status: str, screen: str, keep_ssids=frozenset()):
        with self._lock:
            self.state.busy = True
        try:
            self._collect_saved(skip_ssids=keep_ssids)
        except Exception:
            pass
        with self._lock:
            self.state.busy = False
            self.state.status = status[:40]
            self.state.screen = screen
            self.state.last_refresh_at = time.time()
            self.state.selected_index = 0
        self._mark_dirty()

    def _radio_status(self) -> dict:
        try:
            return self._helper("status", timeout=12)
        except Exception:
            return {"mode": "off"}

    def _scan_nearby(self) -> dict:
        """Signal levels for saved-network metadata. Never called in AP mode."""
        nets = {}
        sr = self._run(
            ["/usr/bin/nmcli", "--terse", "--escape", "yes", "--colors", "no",
             "--fields", "SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "auto"],
            timeout=15,
        )
        for line in sr.stdout.splitlines():
            p = _split_fields(line, 3)
            if len(p) < 3:
                continue
            ssid = p[0].strip()
            if not ssid:
                continue
            try:
                sig = int(p[1])
            except ValueError:
                sig = 0
            if ssid not in nets or nets[ssid] < sig:
                nets[ssid] = sig
        return nets

    def _saved_profiles(self) -> dict:
        """ssid -> profile UUID for saved client-mode Wi-Fi profiles only."""
        saved = {}
        r = self._run(["/usr/bin/nmcli", "--terse", "--colors", "no", "-f", "NAME,UUID,TYPE", "connection", "show"], timeout=15)
        uuids = []
        for line in r.stdout.splitlines():
            p = _split_fields(line, 3)
            if len(p) == 3 and p[2] == "802-11-wireless" and p[0] != "shoebill-setup":
                uuids.append(p[1])
        for u in uuids:
            try:
                pr = self._run(["/usr/bin/nmcli", "--terse", "--colors", "no", "connection", "show", "uuid", u], timeout=8)
            except Exception:
                continue
            ssid, mode = None, "infrastructure"
            for l in pr.stdout.splitlines():
                if l.startswith("802-11-wireless.ssid:"):
                    ssid = l.split(":", 1)[1].strip().replace("\\:", ":")
                elif l.startswith("802-11-wireless.mode:"):
                    mode = l.split(":", 1)[1].strip()
            if ssid and mode != "ap" and ssid not in saved:
                saved[ssid] = u
        return saved

    def _collect_saved(self, skip_ssids=frozenset()):
        st = self._radio_status()
        if st.get("mode") == "hotspot":
            with self._lock:
                self.state.networks = []
            return
        saved = self._saved_profiles()
        signals = self._scan_nearby()
        active_ssid = st.get("ssid") if st.get("mode") == "client" else None
        ip = st.get("ip") or ""

        out = []
        for ssid, uuid in saved.items():
            if ssid in skip_ssids:
                continue
            sig = signals.get(ssid)
            is_active = ssid == active_ssid
            out.append(WifiNetwork(
                ssid=ssid,
                signal=sig or 0,
                active=is_active,
                ipv4=ip if is_active else "",
                saved_uuid=uuid,
                in_range=(sig is not None or is_active),
            ))
        if active_ssid and active_ssid not in [n.ssid for n in out] and active_ssid not in skip_ssids:
            out.append(WifiNetwork(ssid=active_ssid, signal=100, active=True, ipv4=ip, in_range=True))

        out.sort(key=lambda n: (not n.active, -n.signal, n.ssid.lower()))
        with self._lock:
            self.state.networks = out
            self.state.last_refresh_at = time.time()
