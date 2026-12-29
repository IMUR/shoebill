#!/usr/bin/env python3
"""The only thing on this device that touches the Wi-Fi radio.

Shoebill runs as `birdnet`, which may not control NetworkManager — by design,
since a program reachable from the internet must not reconfigure the network.
This helper runs as root through sudo, for exactly these operations, and nothing
else is accepted. Every call is logged with `logger -t shoebill-wifi`.

    wifi.py status                 -> {"mode": "client"|"hotspot"|"off", "ssid": ..., "ip": ...}
    wifi.py hotspot SSID PASS      -> bring up the setup hotspot (radio = AP only)
    wifi.py scan                   -> known nearby networks (hotspot mode only)
    wifi.py join SSID              (passphrase on stdin) -> verify-then-trust a new network
    wifi.py connect UUID           -> join an existing saved client profile (its stored key)
    wifi.py forget UUID            -> delete a saved client profile (never AP/ethernet)
    wifi.py stop                   -> hotspot off, back to a registered network

`hotspot` and `join` are mutually exclusive on the one radio: while the hotspot
is up, the device is not scanning or joining anything, by construction.

`join` never strands the device: the new profile is activated and verified
(association AND an address) before it is trusted; on any failure the hotspot
comes back with the same code. Registered networks are never removed.

Hotspot plumbing owned here (so nothing depends on a hand-edited file on the Pi):
- `/etc/NetworkManager/dnsmasq-shared.d/shoebill-captive.conf` answers every DNS
  name with `10.99.99.1`. NetworkManager's shared-mode dnsmasq only reads this
  directory while the hotspot is active, so normal Wi-Fi is unaffected.
- An isolated nftables table (`inet shoebill-setup`) redirects TCP port 80 on
  `wlan0` to the portal on `10.99.99.1:8091`, whatever the request's Host header
  is. Caddy is never touched. The table is removed whenever the hotspot stops.
"""

import fcntl
import json
import os
import re
import shutil
import subprocess
import sys
import time

HOTSPOT_CON = "shoebill-setup"
HOTSPOT_SSID = "shoebill"
HOTSPOT_IP = "10.99.99.1"
PORTAL_PORT = 8091
NFT_TABLE = "shoebill-setup"
DNS_SHARED_CONF = "/etc/NetworkManager/dnsmasq-shared.d/shoebill-captive.conf"
LOCK_FILE = "/run/shoebill-wifi.lock"
SCAN_SNAPSHOT = "/run/shoebill-wifi-scan.json"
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


def con_names():
    out = []
    for line in nm("connection", "show").splitlines():
        parts = re.split(r"(?<!\\):", line)
        if parts and parts[0]:
            out.append(parts[0].replace("\\:", ":"))
    return out


def wifi_cons():
    """Active Wi-Fi connections."""
    out = []
    for line in nm("connection", "show", "--active").splitlines():
        p = line.split(":")
        if len(p) >= 4 and p[2] == "802-11-wireless":
            out.append(p[0].replace("\\:", ":"))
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
        return {"mode": "hotspot", "ssid": hotspot_ssid(), "ip": wlan_ip()}
    cons = wifi_cons()
    ssid = None
    if cons:
        for line in nm("connection", "show", cons[0]).splitlines():
            if line.startswith("802-11-wireless.ssid:"):
                ssid = line.split(":", 1)[1].strip() or None
    return {"mode": "client" if cons else "off", "ssid": ssid, "ip": wlan_ip()}


# ---- portal plumbing (DNS catch-all and port 80 -> portal) --------------------

def nft_off():
    nft = shutil.which("nft") or "/usr/sbin/nft"
    subprocess.run([nft, "delete", "table", "inet", NFT_TABLE], capture_output=True, check=False)


def nft_on():
    nft = shutil.which("nft") or "/usr/sbin/nft"
    nft_off()
    rules = (
        f"table inet {NFT_TABLE} {{\n"
        f"  chain prerouting {{\n"
        f"    type nat hook prerouting priority dstnat; policy accept;\n"
        f'    iifname "wlan0" ip daddr {HOTSPOT_IP} tcp dport 80 redirect to :{PORTAL_PORT}\n'
        f"  }}\n"
        f"}}\n"
    )
    r = subprocess.run([nft, "-f", "-"], input=rules, text=True, capture_output=True)
    if r.returncode != 0:
        raise Fail(f"could not forward hotspot web traffic to the setup page: {(r.stderr or r.stdout).strip()[:160]}")


def dns_catchall():
    os.makedirs(os.path.dirname(DNS_SHARED_CONF), exist_ok=True)
    want = f"address=/#/{HOTSPOT_IP}\n"
    try:
        with open(DNS_SHARED_CONF) as f:
            if f.read() == want:
                return
    except OSError:
        pass
    with open(DNS_SHARED_CONF, "w") as f:
        f.write(want)
    os.chmod(DNS_SHARED_CONF, 0o644)


def bring_hotspot_up():
    dns_catchall()
    rc, out = nm("connection", "up", HOTSPOT_CON, check=False, timeout=30)
    if rc != 0:
        raise Fail(f"could not start the hotspot: {out[:160]}")
    for _ in range(20):
        if wlan_ip() == HOTSPOT_IP:
            break
        time.sleep(0.5)
    if wlan_ip() != HOTSPOT_IP:
        raise Fail("the hotspot came up without its address")
    nft_on()


# ---- hotspot lifecycle --------------------------------------------------------

def ensure_profile(ssid, psk):
    """The hotspot's profile, built fresh every time, and never modified while
    the AP is live (modifying or bouncing a live profile on this firmware can
    leave it advertising while ignoring clients).

    `proto=rsn` and `pmf=disable` together are what give plain WPA2-PSK here:
    - without proto=rsn NM maps bare wpa-psk to key_mgmt NONE (WPA1/open);
    - with default PMF, NM adds SAE (WPA3) and PMF to key_mgmt, and clients on
      this brcmfmac AP time out associating.
    With pmf=disable NM sends 'WPA-PSK WPA-PSK-SHA256' and ieee80211w=0.
    """
    if HOTSPOT_CON in con_names():
        nm("connection", "delete", HOTSPOT_CON, check=False)
    nm("connection", "add", "type", "wifi", "ifname", "wlan0", "con-name", HOTSPOT_CON,
       "wifi.ssid", ssid, "wifi.mode", "ap", "wifi.band", "bg", "wifi.channel", "6",
       "802-11-wireless-security.key-mgmt", "wpa-psk", "802-11-wireless-security.psk", psk,
       "802-11-wireless-security.proto", "rsn", "802-11-wireless-security.pairwise", "ccmp",
       "802-11-wireless-security.group", "ccmp", "802-11-wireless-security.pmf", "disable",
       "ipv4.method", "shared", "ipv4.addresses", f"{HOTSPOT_IP}/24",
       "connection.autoconnect", "no")
    log(f"created hotspot profile '{ssid}'")


def _save_scan_snapshot(nets):
    tmp = SCAN_SNAPSHOT + ".tmp"
    with open(tmp, "w") as f:
        json.dump(nets, f)
    os.chmod(tmp, 0o644)
    os.replace(tmp, SCAN_SNAPSHOT)


def _clear_scan_snapshot():
    try:
        os.remove(SCAN_SNAPSHOT)
    except OSError:
        pass


def hotspot(ssid, psk):
    if not ssid or len(ssid.encode()) > SSID_MAX or re.search(r"[\n\r]", ssid):
        raise Fail("that hotspot name will not work")
    if not (PASS_MIN <= len(psk) <= PASS_MAX):
        raise Fail("a hotspot password has 8 to 63 characters")
    nft_off()
    # Do ONE real STA-mode scan on ALL channels BEFORE the radio becomes an AP.
    # Once in AP mode the kernel BSS cache expires non-home-channel networks
    # after ~15s (and in-AP firmware scans time out), which otherwise leaves
    # only the strongest adjacent-channel network on the popup. Saving our own
    # snapshot means the phone sees the full nearby list for all of setup.
    if not hotspot_up():
        try:
            nm("device", "wifi", "rescan", "ifname", "wlan0", check=False, timeout=15)
            time.sleep(4)
            snap = parse_scan(nm("--fields", "SSID,SIGNAL,SECURITY", "device", "wifi", "list", "ifname", "wlan0", "--rescan", "no"))
            if snap:
                _save_scan_snapshot(snap)
        except Exception as e:
            log(f"pre-hotspot scan warning: {e}")
    else:
        # Already an AP: never rescan; carry forward snapshot if present.
        pass
    for c in wifi_cons():
        nm("connection", "down", c, check=False)
    # One settle after the client disconnects, then one clean AP bring-up.
    time.sleep(1.5)
    ensure_profile(ssid, psk)
    bring_hotspot_up()
    log(f"hotspot '{ssid}' up at {HOTSPOT_IP}")
    return {"ok": True, "ip": HOTSPOT_IP}


def client_connected():
    """True when wlan0 is on a Wi-Fi CLIENT connection with a non-hotspot IP."""
    ip = wlan_ip()
    if not ip or ip == HOTSPOT_IP or not wifi_cons():
        return False
    st = status()
    return st.get("mode") == "client" and st.get("ip") == ip


def registered_clients():
    """Registered Wi-Fi client networks, highest priority first. AP-mode
    profiles (any of them, never assumed to be named one way) are excluded."""
    out = []
    for name in con_names():
        if name == HOTSPOT_CON or name == "lo":
            continue
        show = nm("connection", "show", name).splitlines()
        fields = {}
        for l in show:
            if l.startswith(("connection.type:", "802-11-wireless.mode:", "connection.autoconnect-priority:")):
                k, v = l.split(":", 1)
                fields[k] = v.strip()
        if fields.get("connection.type") != "802-11-wireless":
            continue
        if fields.get("802-11-wireless.mode", "infrastructure") == "ap":
            continue
        try:
            pri = int(fields.get("connection.autoconnect-priority") or 0)
        except ValueError:
            pri = 0
        out.append((pri, name))
    out.sort(key=lambda t: -t[0])
    return [n for _, n in out]


def stop():
    """Hotspot off, back to a registered client network.

    A manual `connection down` blocks NM autoconnect on the connection that was
    downed, so `stop` explicitly brings up the best registered client profile.
    It never races itself (flock above) and never touches AP-mode profiles."""
    nft_off()
    _clear_scan_snapshot()
    for c in wifi_cons():
        nm("connection", "down", c, check=False)
    for _ in range(12):
        if not wifi_cons():
            break
        time.sleep(0.5)
    for con in registered_clients():
        rc, _ = nm("connection", "up", con, check=False, timeout=40)
        if rc == 0:
            for _ in range(8):
                if client_connected():
                    st = status()
                    log(f"hotspot stopped; on {st.get('ssid')!r} at {st.get('ip')}")
                    return {"ok": True, "ip": st.get("ip"), "ssid": st.get("ssid")}
                time.sleep(1)
    log("hotspot stopped; none of the registered networks in reach")
    return {"ok": False, "ip": None, "error": "no registered network in reach"}


def parse_scan(out):
    """Parse terse SSID:SIGNAL:SECURITY lines into a list of network dicts,
    skipping hidden and our own hotspot SSID and deduplicating by SSID."""
    own = HOTSPOT_SSID
    try:
        own = hotspot_ssid() if hotspot_up() else HOTSPOT_SSID
    except Exception:
        own = HOTSPOT_SSID
    seen = {}
    for line in out.splitlines():
        parts = [x.replace("\\:", ":") for x in re.split(r"(?<!\\):", line)]
        if len(parts) < 3 or not parts[0] or not parts[1].isdigit():
            continue
        ssid, sig, sec = parts[0], int(parts[1]), ":".join(parts[2:])
        if ssid == own:
            continue
        if ssid not in seen or seen[ssid]["signal"] < sig:
            seen[ssid] = {"ssid": ssid, "signal": sig, "security": sec, "protected": "--" not in sec}
    return list(seen.values())


def scan():
    """The full pre-AP scan snapshot merged with whatever is currently cached.

    Never requests a firmware scan in AP mode (brcmfmac scan stalls and kernel
    BSS expiry after ~15s otherwise shrink the list to adjacent-channel APs).
    """
    if not hotspot_up():
        raise Fail("scan is only available in hotspot mode")
    merged = {}
    try:
        with open(SCAN_SNAPSHOT) as f:
            for n in json.load(f):
                if n.get("ssid") and n["ssid"] != HOTSPOT_SSID:
                    merged[n["ssid"]] = n
    except Exception:
        pass
    for n in parse_scan(nm("--fields", "SSID,SIGNAL,SECURITY", "device", "wifi", "list", "ifname", "wlan0", "--rescan", "no")):
        s = n["ssid"]
        if s not in merged or merged[s]["signal"] < n["signal"]:
            merged[s] = n
    return sorted(merged.values(), key=lambda n: -n["signal"])


def join(ssid, psk):
    """Verify-then-trust. On any failure the hotspot comes back with the same code."""
    if not ssid or len(ssid.encode()) > SSID_MAX or re.search(r"[\n\r:]", ssid):
        raise Fail("that network name will not work")
    if psk and not (PASS_MIN <= len(psk) <= PASS_MAX):
        raise Fail("a Wi-Fi password has 8 to 63 characters")
    was_hotspot = hotspot_up()
    nft_off()
    if not was_hotspot:
        _clear_scan_snapshot()
    name = MANAGED_PREFIX + re.sub(r"[^A-Za-z0-9_-]", "_", ssid)[:40]
    if name in con_names():
        nm("connection", "delete", name)
    # Create with autoconnect OFF: if it were on, NM's autoconnect would start
    # joining the moment the hotspot drops and our explicit `connection up`
    # below would cancel its 4-way handshake and restart it mid-swap. We run
    # exactly ONE activation; autoconnect is enabled once verified.
    args = ["connection", "add", "type", "wifi", "ifname", "wlan0", "con-name", name,
            "wifi.ssid", ssid, "connection.autoconnect", "no", "connection.autoconnect-priority", "10"]
    if psk:
        args += ["wifi-sec.key-mgmt", "wpa-psk", "wifi-sec.psk", psk]
    nm(*args)

    for c in wifi_cons():
        nm("connection", "down", c, check=False)
    for _ in range(20):
        if not wifi_cons():
            break
        time.sleep(0.5)
    time.sleep(2)  # let firmware finish leaving AP mode before STA association
    rc, out = nm("connection", "up", name, check=False, timeout=45)
    ip = wlan_ip() if rc == 0 else None
    for _ in range(5):
        if ip and ip != HOTSPOT_IP:
            break
        time.sleep(1)
        ip = wlan_ip()

    if rc == 0 and ip and ip != HOTSPOT_IP:
        nm("connection", "modify", name, "connection.autoconnect", "yes", check=False)
        log(f"joined {ssid!r} at {ip}")
        return {"ok": True, "ip": ip}

    log(f"join {ssid!r} failed: {out[:120]}")
    nm("connection", "down", name, check=False)
    nm("connection", "delete", name, check=False)
    try:
        if was_hotspot:
            bring_hotspot_up()
        else:
            stop()
    except Exception as e:
        log(f"join failed and fallback did not recover cleanly: {e}")
    raise Fail("could not join that network with that password")


def _client_profile_fields(uuid):
    """Settings for a saved client Wi-Fi profile, refusing anything else."""
    show = nm("connection", "show", "uuid", uuid).splitlines()
    fields = {}
    for l in show:
        if ":" in l:
            k, v = l.split(":", 1)
            fields[k] = v.replace("\\:", ":").strip()
    if fields.get("connection.type") != "802-11-wireless":
        raise Fail("that profile is not a Wi-Fi connection")
    if fields.get("802-11-wireless.mode", "infrastructure") == "ap" or fields.get("connection.id") == HOTSPOT_CON:
        raise Fail("that profile is an access point, not a saved Wi-Fi network")
    return fields


def connect_saved(uuid):
    """Join an already-saved client profile using its stored password."""
    f = _client_profile_fields(uuid)
    ssid = f.get("802-11-wireless.ssid") or f.get("connection.id")
    if client_connected() and status().get("ssid") == ssid:
        return {"ok": True, "ip": wlan_ip(), "ssid": ssid}
    for c in wifi_cons():
        nm("connection", "down", c, check=False)
    time.sleep(1.5)
    rc, out = nm("connection", "up", "uuid", uuid, check=False, timeout=45)
    for _ in range(8):
        if rc == 0 and client_connected():
            ip = wlan_ip()
            log(f"connected saved profile {uuid} ({ssid!r}) at {ip}")
            return {"ok": True, "ip": ip, "ssid": ssid}
        time.sleep(1)
    log(f"connect saved {ssid!r} failed: {out[:120]}")
    raise Fail(f"could not join {ssid}")


def forget(uuid):
    """Forget a saved client profile by UUID. Never touches AP or wired profiles."""
    f = _client_profile_fields(uuid)
    ssid = f.get("802-11-wireless.ssid") or f.get("connection.id")
    nm("connection", "down", "uuid", uuid, check=False)
    nm("connection", "delete", "uuid", uuid)
    log(f"forgot saved profile {uuid} ({ssid!r})")
    return {"ok": True}


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ("status", "scan", "hotspot", "join", "connect", "forget", "stop"):
        print("usage: wifi.py status|scan|hotspot SSID PASS|join SSID|connect UUID|forget UUID|stop", file=sys.stderr)
        sys.exit(2)
    op = sys.argv[1]
    try:
        if op == "status":
            print(json.dumps(status()))
            return
        if op == "scan":
            print(json.dumps(scan()))
            return
        # Serialize every operation that touches the radio, even if two
        # processes call this helper at once: never run two NM transitions.
        lock_fd = open(LOCK_FILE, "w")
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_EX)
            if op == "hotspot":
                if len(sys.argv) != 4:
                    raise Fail("usage: wifi.py hotspot SSID PASSWORD")
                out = hotspot(sys.argv[2], sys.argv[3])
            elif op == "join":
                if len(sys.argv) != 3:
                    raise Fail("usage: wifi.py join SSID  (password on stdin)")
                out = join(sys.argv[2], sys.stdin.readline().rstrip("\n"))
            elif op == "connect":
                if len(sys.argv) != 3:
                    raise Fail("usage: wifi.py connect UUID")
                out = connect_saved(sys.argv[2])
            elif op == "forget":
                if len(sys.argv) != 3:
                    raise Fail("usage: wifi.py forget UUID")
                out = forget(sys.argv[2])
            elif op == "stop":
                out = stop()
            print(json.dumps(out))
        finally:
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
            lock_fd.close()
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
