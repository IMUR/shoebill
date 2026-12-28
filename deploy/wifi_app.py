"""Shoebill Wi-Fi app for the Whisplay built-in 'WiFi' slot (one-button hardware).

Replaces the vendor keyboard-based internal app in place at
`~/Whisplay/daemon/internal_apps/wifi_app.py`. Same class name, constructor and
manager hooks, so `manager.py` and `whisplay_daemon.py` are untouched.

One-button rules (drawn by the daemon's native list renderer):
- Short click: move to the next row ("next").
- Long press: choose the highlighted row ("select").

What it does:
- Always lists nearby Wi-Fi networks. It never opens a password keyboard.
- Saved network: Join (uses its stored password, never asks again) or Forget.
- Open network: Join directly, no password needed.
- Brand-new protected network: 'Join with phone' starts the `shoebill` hotspot
  and shows the 8-digit code right here; the phone's portal page takes the
  network password. 'Hotspot setup' on the main list does the same without
  pre-choosing a network.
- Long-pressing while the hotspot code is on screen stops the hotspot.

All radio changes go through `/usr/local/lib/shoebill-wifi.py` (root helper,
sudo-allow-listed for `birdnet`, flock-serialized, refuses AP/wired profiles).
Starting/stopping the setup hotspot goes through Shoebill on loopback, the
same endpoints the screen app and portal use.
"""

import json
import re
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


@dataclass
class WifiViewState:
    networks: list = field(default_factory=list)
    selected_index: int = 0
    busy: bool = False
    status: str = "Loading..."
    last_refresh_at: float = 0.0
    screen: str = "list"  # "list" | "actions" | "hotspot"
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

    # ---- helpers ------------------------------------------------------------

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

    def _bg(self, target):
        threading.Thread(target=target, daemon=True).start()

    # ---- manager hooks --------------------------------------------------------

    def activate(self):
        with self._lock:
            self.state.selected_index = 0
        # If a setup hotspot is already running, show its code right away.
        try:
            s = self._server("/api/setup", timeout=5)
        except Exception:
            s = {"active": False}
        if s.get("active"):
            with self._lock:
                self.state.screen = "hotspot"
                self.state.hotspot_code = s.get("code") or ""
                self.state.hotspot_phase = s.get("phase") or "hotspot"
                self.state.selected_index = 1
                self.state.status = "Hotspot running"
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
        self._bg(self._refresh)

    # ---- rows (single source of truth for drawing and button actions) ---------

    def _target(self) -> WifiNetwork:
        for n in self.state.networks:
            if n.ssid == self.state.target_ssid:
                return n
        return WifiNetwork(ssid=self.state.target_ssid or "Wi-Fi")

    def _rows(self):
        """List of (key, title, meta). Caller holds self._lock."""
        rows = [("back", "Back", "Return to desktop")]
        if self.state.screen == "list":
            rows.append(("hotspot", "Hotspot setup", "Add Wi-Fi with your phone"))
            for n in self.state.networks:
                if n.active:
                    meta = "Connected" + (f" · {n.ipv4}" if n.ipv4 else "")
                elif n.saved_uuid:
                    meta = f"Saved · signal {n.signal}%"
                elif not n.protected:
                    meta = f"Open · signal {n.signal}%"
                else:
                    meta = f"Signal {n.signal}% · locked"
                rows.append(("net", n.ssid or "<Hidden>", meta[:32]))
            return rows

        if self.state.screen == "actions":
            rows = [("back", "Back", "Back to network list")]
            n = self._target()
            if n.active:
                if n.saved_uuid:
                    rows.append(("forget", "Forget", "Forget saved password"))
            elif n.saved_uuid:
                rows.append(("connect_saved", "Join", "Use saved password"))
                rows.append(("forget", "Forget", "Forget saved password"))
            elif not n.protected:
                rows.append(("join_open", "Join", "Open network, no password"))
            else:
                rows.append(("phone_join", "Join with phone", "Show hotspot code"))
            return rows

        # hotspot screen
        code = self.state.hotspot_code or "........"
        return [
            ("noop", f"Code: {code}", "Network: shoebill"),
            ("stop_hotspot", "Stop hotspot", "Turn off and go back"),
        ]

    # ---- button and keyboard input ---------------------------------------------

    def handle_button(self, is_long_press: bool):
        with self._lock:
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            if not is_long_press:
                self.state.selected_index = (self.state.selected_index + 1) % max(len(rows), 1)
                self._mark_dirty()
                return
            key = rows[self.state.selected_index][0]
            idx = self.state.selected_index
            busy = self.state.busy
            screen = self.state.screen
            target = self._target() if screen == "actions" else None
            if screen == "list" and idx >= 2 and key == "net":
                net = self.state.networks[idx - 2]
                self.state.target_ssid = net.ssid
                self.state.screen = "actions"
                # Pre-select 'Join' (never 'Forget') when joining is offered.
                self.state.selected_index = 0 if net.active else 1
                self._mark_dirty()
                return

        if key == "noop":
            return
        if key == "back":
            with self._lock:
                if self.state.screen == "actions":
                    back_to = self._index_of_ssid(self.state.target_ssid)
                    self.state.screen = "list"
                    self.state.selected_index = back_to
                    self._mark_dirty()
                    return
            self._request_exit()
            return
        if busy:
            return

        if key == "hotspot":
            self._set_busy("Starting hotspot...")
            self._bg(lambda: self._start_hotspot(""))
        elif key == "phone_join":
            self._set_busy("Starting hotspot...")
            self._bg(lambda: self._start_hotspot(target.ssid))
        elif key == "stop_hotspot":
            self._set_busy("Turning hotspot off...")
            self._bg(self._stop_hotspot)
        elif key == "connect_saved":
            self._set_busy(f"Joining {target.ssid[:14]}...")
            self._bg(lambda: self._connect_saved(target))
        elif key == "join_open":
            self._set_busy(f"Joining {target.ssid[:14]}...")
            self._bg(lambda: self._join_open(target))
        elif key == "forget":
            self._set_busy(f"Forgetting {target.ssid[:14]}...")
            self._bg(lambda: self._forget(target))

    def handle_keyboard_action(self, action):
        # Optional external keyboard convenience only; never enters input mode.
        if action == "up":
            with self._lock:
                rows = self._rows()
                self.state.selected_index = (self.state.selected_index - 1) % max(len(rows), 1)
            self._mark_dirty()
        elif action in ("down",):
            self.handle_button(False)
        elif action == "submit":
            self.handle_button(True)
        elif action == "cancel":
            if self.state.screen != "list":
                self.handle_button(True)
            else:
                self._request_exit()

    # ---- view model for the native renderer --------------------------------------

    def view_model(self) -> dict:
        with self._lock:
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            items = [{"title": t[:22], "meta": m[:34]} for _, t, m in rows]

            if self.state.screen == "hotspot":
                if self.state.hotspot_phase == "joining":
                    d0, d1 = "Joining your Wi-Fi...", "Please wait a moment"
                else:
                    d0, d1 = "Join 'shoebill' on phone", "Page opens by itself"
                return {
                    "kind": "list",
                    "title": "Wi-Fi setup",
                    "subtitle": "SSID: shoebill",
                    "items": items,
                    "selected_index": self.state.selected_index,
                    "status": self.state.status,
                    "busy": self.state.busy,
                    "detail_lines": [d0, d1],
                }

            if self.state.screen == "actions":
                n = self._target()
                sec = n.security or ("Open" if not n.protected else "Wi-Fi")
                subtitle = f"{sec} · {n.signal}%"[:28]
                hints = {
                    "connect_saved": ["Uses saved password", "Hold select to join"],
                    "forget": ["Erases saved password", "Re-add later via hotspot"],
                    "join_open": ["Open network (no key)", "Hold select to join"],
                    "phone_join": ["Password via your phone", "Hold to show code"],
                }.get(rows[self.state.selected_index][0], ["Click next · hold select", ""])
                return {
                    "kind": "list",
                    "title": (n.ssid or "Wi-Fi")[:22],
                    "subtitle": subtitle,
                    "items": items,
                    "selected_index": self.state.selected_index,
                    "status": self.state.status,
                    "busy": self.state.busy,
                    "detail_lines": hints,
                }

            # main list
            active = next((n for n in self.state.networks if n.active), None)
            subtitle = (f"On: {active.ssid}" if active else "Wi-Fi not connected")[:30]
            d1 = "Hold select on a row"
            if rows[self.state.selected_index][0] == "hotspot":
                d1 = "Code appears here" if not self.state.networks else "For adding new Wi-Fi"
            return {
                "kind": "list",
                "title": "WiFi",
                "subtitle": subtitle,
                "items": items,
                "selected_index": self.state.selected_index,
                "status": self.state.status,
                "busy": self.state.busy,
                "detail_lines": [self.state.status[:28], d1[:28]],
            }

    # ---- background work ---------------------------------------------------------

    def _set_busy(self, status: str):
        with self._lock:
            self.state.busy = True
            self.state.status = status
        self._mark_dirty()

    def _finish(self, status: str, screen: str = None):
        with self._lock:
            self.state.busy = False
            self.state.status = status[:40]
            if screen is not None:
                self.state.screen = screen
                self.state.selected_index = 0
        self._mark_dirty()

    def _start_hotspot(self, target_ssid: str):
        try:
            r = self._server("/api/setup/start", "POST", {}, timeout=45)
            code = r.get("code") or ""
            with self._lock:
                self.state.screen = "hotspot"
                self.state.hotspot_code = code
                self.state.hotspot_phase = "hotspot"
                self.state.selected_index = 1
                self.state.busy = False
                self.state.status = f"Pick {target_ssid[:12]}" if target_ssid else "Hotspot ready"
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
            # Setup ended on its own (joined or timed out).
            joined = False
            try:
                d = self._server("/api/setup/done", timeout=5)
                joined = bool(d.get("joined")) and d.get("state") == "joined"
            except Exception:
                pass
            with self._lock:
                if self.state.screen != "hotspot" or self.state.busy:
                    return
            self._refresh_now(
                status="Connected to Wi-Fi!" if joined else "Hotspot setup ended",
                screen="list",
            )
            return

    def _stop_hotspot(self):
        try:
            self._server("/api/setup/stop", "POST", {}, timeout=75)
            self._refresh_now(status="Hotspot off", screen="list")
        except Exception as e:
            self._finish(f"Stop failed: {str(e)[:18]}")

    def _connect_saved(self, n: WifiNetwork):
        try:
            self._helper("connect", n.saved_uuid, timeout=55)
            self._refresh_now(status=f"Connected to {n.ssid}", screen="list", focus_ssid=n.ssid)
        except Exception as e:
            self._finish(f"Couldn't join {n.ssid[:12]}")

    def _join_open(self, n: WifiNetwork):
        try:
            self._helper("join", n.ssid, timeout=55, input_text="\n")
            self._refresh_now(status=f"Connected to {n.ssid}", screen="list", focus_ssid=n.ssid)
        except Exception:
            self._finish(f"Couldn't join {n.ssid[:12]}")

    def _forget(self, n: WifiNetwork):
        try:
            self._helper("forget", n.saved_uuid, timeout=30)
            self._refresh_now(status=f"Forgot {n.ssid}", screen="list")
        except Exception as e:
            self._finish(f"Couldn't forget ({str(e)[:16]})")

    def _refresh_now(self, status: str, screen: str, focus_ssid: str = ""):
        with self._lock:
            self.state.busy = True
        try:
            self._collect_networks()
        except Exception:
            pass
        with self._lock:
            self.state.busy = False
            self.state.status = status[:40]
            self.state.screen = screen
            self.state.last_refresh_at = time.time()
            self.state.selected_index = self._index_of_ssid(focus_ssid) if focus_ssid else 0
        self._mark_dirty()

    def _index_of_ssid(self, ssid: str) -> int:
        for i, n in enumerate(self.state.networks):
            if n.ssid == ssid:
                return i + 2  # +2 for Back and Hotspot setup rows
        return 0

    def _refresh(self):
        # refresh_async() already claimed busy=True; always release it here.
        try:
            self._collect_networks()
        except Exception as e:
            with self._lock:
                self.state.status = (str(e) or "Scan failed")[:40]
        with self._lock:
            self.state.busy = False
            self.state.last_refresh_at = time.time()
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            if self.state.status in ("Loading...", "Scanning Wi-Fi..."):
                self.state.status = "Networks updated" if self.state.networks else "No Wi-Fi found yet"
        self._mark_dirty()

    def _collect_networks(self):
        # 1. Radio status via helper (read-only).
        try:
            st = self._helper("status", timeout=15)
        except Exception:
            st = {"mode": "off"}
        if st.get("mode") == "hotspot":
            # Never run a client scan while radio is an AP (brcmfmac firmware stalls).
            with self._lock:
                self.state.networks = []
                self.state.status = "Hotspot is running"
                self.state.last_refresh_at = time.time()
            return

        # 2. Saved client profiles: ssid -> profile UUID (one summary + per-profile read).
        saved = {}
        r = self._run(["/usr/bin/nmcli", "--terse", "--colors", "no", "-f", "NAME,UUID,TYPE", "connection", "show"], timeout=15)
        uuids = []
        for line in r.stdout.splitlines():
            parts = _split_fields(line, 3)
            if len(parts) == 3 and parts[2] == "802-11-wireless" and parts[0] != "shoebill-setup":
                uuids.append(parts[1])
        for u in uuids:
            try:
                pr = self._run(["/usr/bin/nmcli", "--terse", "--colors", "no", "connection", "show", "uuid", u], timeout=8)
            except Exception:
                continue
            ssid = None
            mode = "infrastructure"
            for l in pr.stdout.splitlines():
                if l.startswith("802-11-wireless.ssid:"):
                    ssid = l.split(":", 1)[1].strip().replace("\\:", ":")
                elif l.startswith("802-11-wireless.mode:"):
                    mode = l.split(":", 1)[1].strip()
            if ssid and mode != "ap" and ssid not in saved:
                saved[ssid] = u

        # 3. Nearby networks scan (radio is in client/off mode, safe to scan).
        nets = {}
        sr = self._run(
            ["/usr/bin/nmcli", "--terse", "--escape", "yes", "--colors", "no",
             "--fields", "SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "auto"],
            timeout=20,
        )
        for line in sr.stdout.splitlines():
            p = _split_fields(line, 3)
            if len(p) < 3:
                continue
            ssid = p[0].strip()
            if not ssid or ssid == HOTSPOT_SSID:
                continue  # never offer our own hotspot as something to join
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
                    saved_uuid=saved.get(ssid, ""),
                    protected=protected,
                )

        # Mark active connection from helper status; include it even if scan missed it.
        if st.get("mode") == "client" and st.get("ssid"):
            assid = st["ssid"]
            ip = st.get("ip") or ""
            if assid in nets:
                nets[assid].active = True
                nets[assid].ipv4 = ip
                if not nets[assid].saved_uuid:
                    nets[assid].saved_uuid = saved.get(assid, "")
            else:
                nets[assid] = WifiNetwork(
                    ssid=assid, signal=100, security="Saved", active=True, ipv4=ip,
                    saved_uuid=saved.get(assid, ""), protected=True,
                )

        out = sorted(nets.values(), key=lambda n: (not n.active, -n.signal, n.ssid.lower()))[:10]
        with self._lock:
            self.state.networks = out
            rows = self._rows()
            self.state.selected_index = min(self.state.selected_index, max(len(rows) - 1, 0))
            self.state.last_refresh_at = time.time()
