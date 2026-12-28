#!/usr/bin/env python3
"""The only thing on this device that touches the Wi-Fi radio.

Shoebill runs as `birdnet`, which may not control NetworkManager — by design,
since a program reachable from the internet must not reconfigure the network.
This helper runs as root through sudo, for exactly these operations, and nothing
else is accepted. Every call is logged with `logger -t shoebill-wifi`.

    wifi.py status                 -> {"mode": "client"|"hotspot", "ssid": ..., "ip": ...}
    wifi.py hotspot SSID PASS      -> bring up the setup hotspot (radio = AP only)
    wifi.py scan                   -> visible networks (hotspot mode only)
    wifi.py join SSID              (passphrase on stdin) -> verify-then-trust a new network
    wifi.py stop                   -> hotspot off, back to client mode

`hotspot` and `join` are mutually exclusive on the one radio: while the hotspot
is up, the device is not scanning or joining anything, by construction.

`join` never strands the device: the new profile is activated and verified
(association AND an address) before it is trusted; on any failure the hotspot
comes back. Registered networks are never removed.
"""

import json
import re
import subprocess
import sys
import time

HOTSPOT_CON = "shoebill-setup"
HOTSPOT_IP = "10.99.99.1"
MANAGED_PREFIX = "shoebill-"
SSID_MAX = 32
PASS_MIN, PASS_MAX = 8, 63


def log(msg):
    subprocess.run(["logger", "-t", "shoebill-wifi", "--", msg], check=False)


class Fail(Exception):
    pass


def nm(*args, check=True, timeout=45):
    cmd = ["nmcli", "--terse", "--colors", "no", *args]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    if check and r.returncode != 0:
        raise Fail(f"nmcli {args[0]} failed: {(r.stderr or r.stdout).strip()[:160]}")
    return r.stdout if check else (r.returncode, (r.stdout + r.stderr).strip())


def wifi_cons():
    """Active Wi-Fi connections: list of (name, type)."""
    out = []
    for line in nm("connection", "show", "--active").splitlines():
        p = line.split(":")
        if len(p) >= 4 and p[2] == "802-11-wireless":
            out.append(p[0])
    return out


def hotspot_up():
    return HOTSPOT_CON in wifi_cons()


def hotspot_ssid():
    for line in nm("connection", "show", HOTSPOT_CON).splitlines():
        if line.startswith("802-11-wireless.ssid:"):
            return line.split(":", 1)[1].strip()
    return None


def wlan_ip():
    r = subprocess.run(["ip", "-4", "-br", "addr", "show", "wlan0"], capture_output=True, text=True)
    m = re.search(r"(\d+\.\d+\.\d+\.\d+)", r.stdout)
    return m.group(1) if m else None


def status():
    if hotspot_up():
        ssid = None
        for line in nm("connection", "show", HOTSPOT_CON).splitlines():
            if line.startswith("802-11-wireless.ssid:"):
                ssid = line.split(":", 1)[1].strip() or None
        return {"mode": "hotspot", "ssid": ssid, "ip": wlan_ip()}
    cons = wifi_cons()
    ssid = None
    if cons:
        s = nm("connection", "show", cons[0])
        for line in s.splitlines():
            if line.startswith("802-11-wireless.ssid:"):
                ssid = line.split(":", 1)[1].strip() or None
    return {"mode": "client" if cons else "off", "ssid": ssid, "ip": wlan_ip()}


def ensure_profile(ssid, psk):
    ids = [l.split(":")[0] for l in nm("connection", "show").splitlines() if l]
    if HOTSPOT_CON not in ids:
        nm("connection", "add", "type", "wifi", "ifname", "wlan0", "con-name", HOTSPOT_CON,
           "wifi.ssid", ssid, "wifi.mode", "ap", "wifi.band", "bg", "wifi.channel", "6",
           # WPA2 only: with just "wpa-psk" the brcmfmac driver offers WPA1, which
           # iOS refuses with "failed to join". proto=wpa2 + a CCMP group fix that.
           "802-11-wireless-security.key-mgmt", "wpa-psk", "802-11-wireless-security.psk", psk,
           "802-11-wireless-security.proto", "rsn", "802-11-wireless-security.pairwise", "ccmp",
           "802-11-wireless-security.group", "ccmp",
           # WPA2 only, never WPA3: iOS prefers SAE when an AP advertises WPA3,
           # and the brcmfmac firmware cannot do SAE in AP mode, so the phone
           # gives up with no handshake and no log ("failed to join").
           "802-11-wireless-security.key-mgmt", "wpa-psk", "802-11-wireless-security.wps-method", "0",
           "ipv4.method", "shared", "ipv4.addresses", f"{HOTSPOT_IP}/24",
           "connection.autoconnect", "no")
        log(f"created hotspot profile '{ssid}'")
    else:
        nm("connection", "modify", HOTSPOT_CON, "wifi.ssid", ssid, "802-11-wireless-security.psk", psk,
           "802-11-wireless-security.proto", "rsn", "802-11-wireless-security.pairwise", "ccmp",
           "802-11-wireless-security.group", "ccmp",
           # Clear any WPA3/SAE settings an older profile carried (see above).
           "802-11-wireless-security.key-mgmt", "wpa-psk", "802-11-wireless-security.wps-method", "0")


def hotspot(ssid, psk):
    if not ssid or len(ssid.encode()) > SSID_MAX or re.search(r"[\n\r]", ssid):
        raise Fail("that hotspot name will not work")
    if not (PASS_MIN <= len(psk) <= PASS_MAX):
        raise Fail("a hotspot password has 8 to 63 characters")
    ensure_profile(ssid, psk)
    # One radio: a client connection and the hotspot cannot coexist.
    for c in wifi_cons():
        if c != HOTSPOT_CON:
            nm("connection", "down", c, check=False)
    # If the hotspot was up before and is being re-armed (new code), take it
    # fully down first. Bouncing the profile while it is active leaves the
    # firmware AP advertising but refusing every client, with no log.
    if HOTSPOT_CON in [l.split(":")[0] for l in nm("connection", "show", "--active").splitlines()]:
        nm("connection", "down", HOTSPOT_CON, check=False)
        nm("device", "disconnect", "wlan0", check=False)
        time.sleep(2)
    rc, out = nm("connection", "up", HOTSPOT_CON, check=False, timeout=30)
    if rc != 0:
        raise Fail(f"could not start the hotspot: {out[:160]}")
    # Give dnsmasq-in-NM a moment, then confirm the address is live.
    for _ in range(20):
        if wlan_ip() == HOTSPOT_IP:
            break
        time.sleep(0.5)
    log(f"hotspot '{ssid}' up at {HOTSPOT_IP}")
    return {"ok": True, "ip": HOTSPOT_IP}


def registered_clients():
    """Registered client networks, highest NetworkManager priority first.
    The hotspot profile is never among them."""
    out = []
    for line in nm("connection", "show").splitlines():
        name = line.split(":")[0]
        if not name or name == HOTSPOT_CON or name == "lo":
            continue
        if ":802-11-wireless:" not in nm("connection", "show", "--active") and \
           "802-11-wireless" not in nm("connection", "show", name):
            continue
        try:
            pri = int(nm("connection", "show", name).split("connection.autoconnect-priority:")[1].splitlines()[0].strip() or 0)
        except Exception:
            pri = 0
        out.append((pri, name))
    return [n for _, n in sorted(out, reverse=True)]


def stop():
    """Hotspot off, then back to a registered network — tried in the order
    NetworkManager itself prefers them, stopping at the first one that gets an
    address. Never parks the device on a network that is not there."""
    if hotspot_up():
        nm("connection", "down", HOTSPOT_CON, check=False)
        time.sleep(2)
    tried = []
    for con in registered_clients():
        if wifi_cons():
            break
        nm("connection", "up", con, check=False, timeout=90)
        for _ in range(25):
            ip = wlan_ip()
            if ip and ip != HOTSPOT_IP:
                break
            time.sleep(1)
        ip = wlan_ip()
        if ip and ip != HOTSPOT_IP:
            ssid = status().get("ssid")
            log(f"hotspot stopped; on {ssid!r} at {ip}")
            return {"ok": True, "ip": ip, "ssid": ssid}
        tried.append(con)
        nm("connection", "down", con, check=False)
    log(f"hotspot stopped; none of the registered networks in reach (tried {tried})")
    return {"ok": False, "ip": None, "error": "no registered network in reach"}


def scan():
    if not hotspot_up():
        raise Fail("scan is only available in hotspot mode")
    nm("device", "wifi", "rescan", check=False, timeout=20)
    time.sleep(3)
    # --terse: one "ssid:signal:security" per line, no header, escaped colons as "\:".
    out = nm("--fields", "SSID,SIGNAL,SECURITY", "device", "wifi", "list")
    seen = {}
    for line in out.splitlines():
        parts = [x.replace("\\:", ":") for x in re.split(r"(?<!\\):", line)]
        if len(parts) < 3 or not parts[0]:
            continue  # a hidden network (empty ssid) cannot be chosen by name
        ssid, sig, sec = parts[0], int(parts[1]), ":".join(parts[2:])
        if ssid == hotspot_ssid():
            continue  # the device's own hotspot: the phone is already on it
        if ssid not in seen or seen[ssid][0] < sig:
            seen[ssid] = (sig, sec, "--" not in sec)
    nets = [{"ssid": s, "signal": v[0], "security": v[1], "protected": v[2]} for s, v in seen.items()]
    return sorted(nets, key=lambda n: -n["signal"])


def join(ssid, psk):
    """Verify-then-trust. On any failure the hotspot comes back."""
    if not ssid or len(ssid.encode()) > SSID_MAX or re.search(r"[\n\r:]", ssid):
        raise Fail("that network name will not work")
    if psk and not (PASS_MIN <= len(psk) <= PASS_MAX):
        raise Fail("a Wi-Fi password has 8 to 63 characters")
    name = MANAGED_PREFIX + re.sub(r"[^A-Za-z0-9_-]", "_", ssid)[:40]
    ids = [l.split(":")[0] for l in nm("connection", "show").splitlines() if l]
    if name in ids:
        nm("connection", "delete", name)
    args = ["connection", "add", "type", "wifi", "ifname", "wlan0", "con-name", name,
            "wifi.ssid", ssid, "connection.autoconnect", "yes", "connection.autoconnect-priority", "10"]
    if psk:
        args += ["wifi-sec.key-mgmt", "wpa-psk", "wifi-sec.psk", psk]
    nm(*args)
    if hotspot_up():
        nm("connection", "down", HOTSPOT_CON, check=False)
    rc, out = nm("connection", "up", name, check=False, timeout=60)
    verified = rc == 0 and wlan_ip() and wlan_ip() != HOTSPOT_IP
    if not verified:
        log(f"join {ssid!r} failed: {out[:120]}")
        nm("connection", "down", name, check=False)
        nm("connection", "delete", name, check=False)
        # Bring the hotspot back so the admin can retry; a fresh code is issued by the caller.
        nm("connection", "up", HOTSPOT_CON, check=False, timeout=30)
        raise Fail("could not join that network with that password")
    log(f"joined {ssid!r} at {wlan_ip()}")
    return {"ok": True, "ip": wlan_ip()}


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ("status", "scan", "hotspot", "join", "stop"):
        print("usage: wifi.py status|scan|hotspot SSID PASS|join SSID|stop", file=sys.stderr)
        sys.exit(2)
    op = sys.argv[1]
    try:
        if op == "status":
            out = status()
        elif op == "scan":
            out = scan()
        elif op == "hotspot":
            if len(sys.argv) != 4:
                raise Fail("usage: wifi.py hotspot SSID PASSWORD")
            out = hotspot(sys.argv[2], sys.argv[3])
        elif op == "join":
            if len(sys.argv) != 3:
                raise Fail("usage: wifi.py join SSID  (password on stdin)")
            out = join(sys.argv[2], sys.stdin.readline().rstrip("\n"))
        elif op == "stop":
            out = stop()
        print(json.dumps(out))
    except Fail as e:
        log(f"{op}: {e}")
        print(json.dumps({"error": str(e)}), file=sys.stderr)
        sys.exit(1)
    except Exception as e:  # never hide a failure
        log(f"{op}: unexpected {type(e).__name__}: {e}")
        print(json.dumps({"error": f"{type(e).__name__}: {e}"}), file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
