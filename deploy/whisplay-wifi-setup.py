#!/usr/bin/env python3
"""Shoebill Wi-Fi setup, on the device's own screen.

Launched from the Whisplay desktop. It asks the Shoebill server to start the
setup hotspot, then shows the network name and the one-time password — which
IS the hotspot password — as large as the screen allows. When setup ends
(joined, failed and restarted, or timed out) the screen says so and returns
to the desktop.

The server owns the hotspot; this draws what the server reports and calls
`/api/setup/stop` when you leave (long press, focus loss, SIGTERM). A long
press therefore really turns the hotspot off and returns the radio to Wi-Fi.
"""
import sys
import time
import socket
import signal
import threading
import urllib.request
import urllib.error
import json
import os

sys.path.insert(0, os.path.expanduser("~/Whisplay/runtime"))
from whisplay_client import WhisplayDaemonProxy  # noqa: E402
from PIL import Image, ImageDraw, ImageFont  # noqa: E402

APP_ID = "shoebill-wifi-setup"
SERVER = "http://127.0.0.1:8090"
W, H = 240, 280
BG = (16, 21, 24)        # the app's --bg
TEXT = (233, 238, 240)   # --text
MUTED = (154, 168, 176)  # --muted
AMBER = (240, 180, 76)   # --amber
RED = (232, 102, 90)     # --red
TEAL = (108, 195, 191)   # --teal
FONT_DIR = os.path.expanduser("~/Whisplay/daemon/fonts")


def daemon_call(socket_path, cmd, payload=None, listen=2.0):
    """One request to the Whisplay daemon, which owns the screen and the button."""
    s = socket.socket(socket.AF_UNIX); s.settimeout(listen); s.connect(socket_path)
    s.sendall((json.dumps({"version": 1, "cmd": cmd, "payload": payload or {}}) + "\n").encode())
    out = b""
    try:
        while True:
            d = s.recv(8192)
            if not d:
                break
            out += d
            if b"\n" in out:
                break
    except socket.timeout:
        pass
    s.close()
    try:
        return json.loads(out.decode().splitlines()[0])
    except Exception:
        return {}


def ask_foreground_to_leave(socket_path):
    """The daemon's own mechanism: ask whichever app holds the screen to exit.
    A foreground app that ignores the request keeps the screen, and we say so."""
    who = daemon_call(socket_path, "health.ping").get("payload", {}).get("foreground_app_id")
    if who and who != APP_ID:
        print(f"the screen is held by {who}; asking it to leave")
        daemon_call(socket_path, "app.exit.request", {"app_id": who}, 3.0)


def server(path, method="GET", body=None, timeout=30):
    """Call the Shoebill server on localhost. The device trusts its own loopback
    for this one action; the daemon launched us as the signed-in desktop."""
    req = urllib.request.Request(SERVER + path, method=method, data=json.dumps(body).encode() if body is not None else None,
                                 headers={"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read() or b"{}")


def font(size, bold=True):
    return ImageFont.truetype(os.path.join(FONT_DIR, "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"), size)


def to_rgb565(img):
    px = img.load()
    out = bytearray(W * H * 2)
    i = 0
    for y in range(H):
        for x in range(W):
            r, g, b = px[x, y]
            v = ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3)
            out[i] = v >> 8
            out[i + 1] = v & 0xFF
            i += 2
    return bytes(out)


def frame(title, lines, footer):
    img = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(img)
    y = 22
    d.text((W / 2, y), title, font=font(20), fill=TEXT, anchor="ma"); y += 44
    for text, size, color, gap in lines:
        d.text((W / 2, y), text, font=font(size), fill=color, anchor="ma"); y += gap
    d.text((W / 2, H - 22), footer, font=font(12, bold=False), fill=MUTED, anchor="mm")
    return img


def show(proxy, img):
    proxy.draw_image(0, 0, W, H, to_rgb565(img))


def main():
    proxy = WhisplayDaemonProxy(app_id=APP_ID, display_name="Wi-Fi Setup", icon="WF", priority=195,
                                launch_command="python3 " + os.path.abspath(__file__),
                                launch_cwd=os.path.dirname(os.path.abspath(__file__)), exit_gesture="long_press")
    proxy.register()
    # Another app may still hold the screen (the Hardware Test is the usual one).
    # Ask it to leave, then keep trying: giving up here used to leave the admin
    # joining a hotspot that never came up.
    try:
        proxy.acquire_foreground(timeout_sec=3.0)
    except Exception as e:
        print(f"screen busy ({e}); asking the foreground app to leave")
        ask_foreground_to_leave(proxy.socket_path)
        try:
            proxy.acquire_foreground(timeout_sec=12.0)
        except Exception as e2:
            print(f"could not get the screen: {e2}")
            return 1
    proxy.start_event_listener()

    state = {"exit": False}
    def on_exit(_=None):
        state["exit"] = True
    proxy.on_exit_request(on_exit)
    proxy.on_focus_revoked(on_exit)
    signal.signal(signal.SIGTERM, lambda *_: on_exit())

    started = False
    try:
        show(proxy, frame("Wi-Fi setup", [("Starting the", 16, MUTED, 22), ("shoebill", 26, TEXT, 32), ("hotspot…", 16, MUTED, 22)], "one moment"))
        try:
            r = server("/api/setup/start", "POST", {}, timeout=45)
            code = r["code"]
            started = True
        except urllib.error.HTTPError as e:
            detail = e.read().decode()[:80]
            show(proxy, frame("Wi-Fi setup", [("Could not start", 16, RED, 28), (detail, 12, MUTED, 20)], "hold the button to leave"))
            while not state["exit"]:
                time.sleep(0.2)
            return 1
        except Exception as e:
            show(proxy, frame("Wi-Fi setup", [("Could not start", 16, RED, 28), (str(e)[:40], 12, MUTED, 20)], "hold the button to leave"))
            while not state["exit"]:
                time.sleep(0.2)
            return 1

        # The password is the code, typed exactly as shown: no spaces, no grouping.
        grouped = code
        poll_errors = 0
        while not state["exit"]:
            try:
                s = server("/api/setup", timeout=10)
                poll_errors = 0
            except Exception:
                # One slow poll is not the end of setup; only give up if the
                # server stays silent for several seconds.
                poll_errors += 1
                if poll_errors >= 5:
                    break
                time.sleep(0.5)
                continue
            if not s.get("active"):
                break
            if s.get("phase") == "joining":
                show(proxy, frame("Wi-Fi setup", [("Joining", 18, MUTED, 28), ("your Wi-Fi…", 22, AMBER, 36), ("If it does not", 14, TEXT, 22), ("work, this code", 14, TEXT, 22), ("comes back.", 14, TEXT, 22)], "hold the button to cancel"))
            else:
                img = Image.new("RGB", (W, H), BG)
                d = ImageDraw.Draw(img)
                d.text((W / 2, 20), "Wi-Fi setup", font=font(20), fill=TEXT, anchor="ma")
                d.text((W / 2, 64), "Join this network", font=font(14, bold=False), fill=MUTED, anchor="ma")
                d.text((W / 2, 88), "shoebill", font=font(30), fill=AMBER, anchor="ma")
                d.text((W / 2, 138), "with this password", font=font(14, bold=False), fill=MUTED, anchor="ma")
                d.text((W / 2, 176), grouped, font=font(34), fill=TEXT, anchor="ma")
                d.text((W / 2, 232), "then follow the page", font=font(14, bold=False), fill=MUTED, anchor="ma")
                d.text((W / 2, H - 22), "hold the button to cancel", font=font(12, bold=False), fill=MUTED, anchor="mm")
                show(proxy, img)
            for _ in range(10):  # poll twice a second, but leave the button responsive
                if state["exit"]:
                    break
                time.sleep(0.1)

        if state["exit"] and started:
            # You left on purpose: turn the hotspot off and return to Wi-Fi.
            # The server finishes teardown even if we stop waiting on HTTP.
            try:
                show(proxy, frame("Wi-Fi setup", [("Turning the", 18, MUTED, 26), ("hotspot off…", 20, TEXT, 30)], "back to your Wi-Fi"))
            except Exception:
                pass
            done = threading.Event()
            def stop_server():
                try:
                    server("/api/setup/stop", "POST", {}, timeout=60)
                except Exception as e:
                    print(f"could not stop setup cleanly: {e}")
                finally:
                    done.set()
            threading.Thread(target=stop_server, daemon=True).start()
            done.wait(45)
            return 0

        # Setup ended on its own (joined, timed out, or server unreachable).
        ok = False
        try:
            d = server("/api/setup/done", timeout=5)
            ok = bool(d.get("joined")) and d.get("state") == "joined"
        except Exception:
            ok = False
        if ok:
            show(proxy, frame("Connected", [("The device is on", 16, MUTED, 24), ("your Wi-Fi now.", 16, MUTED, 24), ("", 10, MUTED, 10), ("Open the page on", 14, TEXT, 22), ("your phone to sign in.", 14, TEXT, 22)], ""))
            time.sleep(3)
        else:
            show(proxy, frame("Wi-Fi setup", [("ended", 16, MUTED, 24)], ""))
            time.sleep(1.5)
        return 0
    finally:
        try:
            proxy.release_focus()
        except Exception as e:
            print(f"could not release the screen: {e}")
        try:
            proxy.prepare_exit()
        except Exception:
            pass


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(0)
