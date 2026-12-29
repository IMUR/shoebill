"""Shoebill Wi-Fi app for the Whisplay built-in 'WiFi' slot (one-button hardware).

Installed over `~/Whisplay/daemon/internal_apps/wifi_app.py`. Same class name,
constructor and manager hooks, so `manager.py` and `whisplay_daemon.py` are
untouched. Only renders `kind: "list"` views; never opens a password keyboard.

Mental model (three clear lists, never mixed):
- Main WiFi list = your registered (saved) networks. Forget removes the SSID
  from this list immediately and for good. Join on a saved network uses its
  stored password, with no prompts.
- Hotspot setup = nearby available networks (fresh scan on entry). Picking one
  starts the `shoebill` hotspot locked to that network; the screen shows the
  8-digit hotspot code and the phone asks only for that network's password
  (never a scan list of other networks, and the server refuses other SSIDs).
  `Not listed` is the escape hatch for hidden networks, letting the phone pick.
- Long-pressing while the hotspot code is shown stops the hotspot.

All radio changes go through `/usr/local/lib/shoebill-wifi.py` (root helper,
sudo-allow-listed, flock-serialized, refuses AP/wired profiles). Hotspot
start/stop goes through Shoebill on loopback.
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
HOTSPOT_SSID = "shoebill"


@dataclass
class WifiNetwork:
    ssid: str
    signal: int = 0
    security: str = ""
    active: bool = False
    ipv4: str = ""
    saved_uuid: str = ""
    protected: bool = True
    in_range: bool = True


@dataclass
class WifiViewState:
    networks: list = field(default_factory=list)  # saved networks on main list
    available: list = field(default_factory=list)  # scan results on Hotspot setup list
    selected_index: int = 0
    busy: bool = False
    status: str = "Loading..."
    last_refresh_at: float = 0.0
    screen: str = "list"  # "list" | "actions" | "avail" | "hotspot"
    target_ssid: str = ""  # action-menu target, or locked hotspot target SSID
    target_protected: bool = True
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
            exit_gesture="",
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
        # Re-opening while a hotspot session is running shows its code at once.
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
                self.state.target_ssid = s.get("target_ssid") or ""
                self.state.selected_index = 1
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
            screen = self.state.screen
        self._bg(self._refresh_avail if screen == "avail" else self._refresh_saved)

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
                ("hotspot", "Hotspot setup", "Join a network with phone"),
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

        if self.state.screen == "avail":
            rows = [
                ("back", "Back", "Back to saved networks"),
                ("pick_on_phone", "Not listed?", "Choose network on phone"),
            ]
            for n in self.state.available:
                meta = f"Open · {n.signal}%" if not n.protected else f"Signal {n.signal}%"
                rows.append(("pick_avail", n.ssid, meta))
            return rows

        # hotspot screen
        code = self.state.hotspot_code or "........"
        return [
            ("noop", f"Code: {code}", "Hotspot password"),
            ("stop_hotspot", "Stop hotspot", "Cancel and turn off"),
        ]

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

            if screen == "list" and key == "net":
                net = self.state.networks[idx - 2]
                self.state.target_ssid = net.ssid
                self.state.screen = "actions"
                # Join pre-selected when offered; otherwise Back, never Forget.
                self.state.selected_index = 0 if net.active else 1
                self._mark_dirty()
                return
            if screen == "list" and key == "hotspot" and not busy:
                self.state.screen = "avail"
                self.state.available = []
                self.state.selected_index = 0
                self.state.busy = True
                self.state.status = "Scanning nearby..."
                self._mark_dirty()
                self._bg(self._load_available)
                return

        if key == "noop" or busy:
            return
        if key == "back":
            with self._lock:
                if self.state.screen == "actions":
                    back_to = self._index_of_saved(self.state.target_ssid)
                    self.state.screen = "list"
                    self.state.selected_index = back_to
                    self._mark_dirty()
                    return
                if self.state.screen == "avail":
                    self.state.screen = "list"
                    self.state.selected_index = 1  # stay on Hotspot setup
                    self._mark_dirty()
                    return
            self._request_exit()
            return

        if key == "pick_avail":
            n = self.state.available[idx - 2]
            self._set_busy("Starting hotspot...")
            self._bg(lambda: self._start_hotspot(n.ssid, n.protected))
        elif key == "pick_on_phone":
            self._set_busy("Starting hotspot...")
            self._bg(lambda: self._start_hotspot("", True))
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
                # Remove from the list immediately so Forget visibly takes effect.
                with self._lock:
                    self.state.networks = [x for x in self.state.networks if x.ssid != n.ssid]
                    self.state.screen = "list"
                    self.state.selected_index = self._index_of_saved(n.ssid)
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
            if self.state.screen in ("actions", "avail"):
                self.handle_button(True)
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
                if self.state.hotspot_phase == "joining":
                    d0, d1 = "Joining your Wi-Fi...", "Please wait a moment"
                elif self.state.target_ssid:
                    d0 = f"Wi-Fi pw for: {self.state.target_ssid}"[:28]
                    d1 = "Asked on phone now"
                else:
                    d0, d1 = "Pick network on phone", "Then enter its Wi-Fi pw"
                base.update({"title": "Wi-Fi setup", "subtitle": "Hotspot: shoebill", "detail_lines": [d0, d1]})
                return base

            if self.state.screen == "avail":
                base.update({
                    "title": "Available Wi-Fi",
                    "subtitle": "Pick the network to join",
                    "detail_lines": ["Shows nearby Wi-Fi", "Phone types password" if self.state.selected_index >= 2 else "Hold select to start"],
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
            d1 = "For a new network" if rows[self.state.selected_index][0] == "hotspot" else "Click next · hold select"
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

    def _start_hotspot(self, ssid: str, protected: bool):
        try:
            body = {"ssid": ssid, "protected": protected} if ssid else {}
            r = self._server("/api/setup/start", "POST", body, timeout=45)
            code = r.get("code") or ""
            with self._lock:
                self.state.screen = "hotspot"
                self.state.hotspot_code = code
                self.state.hotspot_phase = "hotspot"
                self.state.target_ssid = ssid
                self.state.target_protected = protected
                self.state.selected_index = 1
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
                    tssid = s.get("target_ssid") or self.state.target_ssid
                    changed = code != self.state.hotspot_code or ph != self.state.hotspot_phase or tssid != self.state.target_ssid
                    self.state.hotspot_code = code
                    self.state.hotspot_phase = ph
                    self.state.target_ssid = tssid
                if changed:
                    self._mark_dirty()
                continue
            # Setup ended on its own.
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
        # SSID is already off self.state.networks; confirm removal on device.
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
        except Exception as e:
            with self._lock:
                self.state.status = (str(e) or "Read failed")[:40]
        with self._lock:
            self.state.busy = False
            self.state.last_refresh_at = time.time()
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            if self.state.status in ("Loading...", "Scanning Wi-Fi..."):
                self.state.status = "Saved networks only" if self.state.networks else "No saved Wi-Fi yet"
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
        """Nearby SSIDs by SSID name. Never called while radio is an AP."""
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
            if not ssid or ssid == HOTSPOT_SSID:
                continue
            try:
                sig = int(p[1])
            except ValueError:
                sig = 0
            sec = p[2].strip()
            protected = bool(sec) and sec not in ("--", "NONE", "OPEN")
            if ssid not in nets or nets[ssid].signal < sig:
                nets[ssid] = WifiNetwork(
                    ssid=ssid,
                    signal=max(0, min(100, sig)),
                    security=sec if protected else "Open",
                    protected=protected,
                    in_range=True,
                )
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
        scan = self._scan_nearby()
        active_ssid = st.get("ssid") if st.get("mode") == "client" else None
        ip = st.get("ip") or ""

        out = []
        for ssid, uuid in saved.items():
            if ssid in skip_ssids:
                continue
            s = scan.get(ssid)
            is_active = ssid == active_ssid
            out.append(WifiNetwork(
                ssid=ssid,
                signal=s.signal if s else 0,
                security=(s.security if s else "Saved"),
                active=is_active,
                ipv4=ip if is_active else "",
                saved_uuid=uuid,
                protected=s.protected if s else True,
                in_range=(s is not None or is_active),
            ))
        # Active Wi-Fi that somehow has no saved profile still shows so it can be seen.
        if active_ssid and active_ssid not in [n.ssid for n in out] and active_ssid not in skip_ssids:
            out.append(WifiNetwork(ssid=active_ssid, signal=100, active=True, ipv4=ip, in_range=True))

        out.sort(key=lambda n: (not n.active, -n.signal, n.ssid.lower()))
        with self._lock:
            self.state.networks = out
            self.state.last_refresh_at = time.time()

    def _load_available(self):
        st = self._radio_status()
        if st.get("mode") == "hotspot":
            avail = []
        else:
            nets = self._scan_nearby()
            avail = sorted(nets.values(), key=lambda n: (-n.signal, n.ssid.lower()))[:12]
        with self._lock:
            if self.state.screen != "avail":
                self.state.busy = False
                return
            self.state.available = avail
            self.state.busy = False
            self.state.status = "Hold select to pick" if avail else "None found; use Not listed"
            self.state.selected_index = 2 if avail else 1
            self._mark_dirty()
