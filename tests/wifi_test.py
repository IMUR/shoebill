#!/usr/bin/env python3
"""wifi.py, exercised end to end against the fake nmcli. The decisions are what
matter: what is created, in what order, and that no failure strands the device."""
import json, os, shutil, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WIFI = os.path.join(HERE, "..", "deploy", "wifi.py")
FAKE = os.path.join(HERE, "fake-nmcli")
HOTSPOT = "shoebill-setup"


class World:
    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="wifi-test-")
        self.env = {**os.environ, "FAKE_STATE": self.dir, "FAKE_HOTSPOT": HOTSPOT, "PATH": FAKE + ":" + os.environ["PATH"], "PYTHONPATH": HERE}
        self.write("connections", "Internet Tube:wifi:wlan0\n")
        self.write("active", "Internet Tube:wifi:wlan0\n")

    def write(self, name, text):
        with open(os.path.join(self.dir, name), "w") as f:
            f.write(text)

    def run(self, *args, stdin=""):
        r = subprocess.run([sys.executable, WIFI, *args], env=self.env, input=stdin, capture_output=True, text=True, timeout=20)
        return r.returncode, r.stdout.strip(), r.stderr.strip()

    def calls(self):
        """Every nmcli call, with the global flags stripped, as "verb ..."."""
        with open(os.path.join(self.dir, "log")) as f:
            return [l.replace("--terse --colors no ", "").strip() for l in f if l.strip()]

    def cleanup(self):
        shutil.rmtree(self.dir, ignore_errors=True)


class WifiHelper(unittest.TestCase):
    def setUp(self):
        self.w = World()
        self.addCleanup(self.w.cleanup)

    def test_status_on_a_normal_device(self):
        rc, out, err = self.w.run("status")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out), {"mode": "client", "ssid": "Internet Tube", "hotspot": HOTSPOT})

    def test_hotspot_creates_the_profile_once_and_takes_the_radio(self):
        rc, out, err = self.w.run("hotspot")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out), {"ok": True})
        calls = self.w.calls()
        # the old client is brought down first, then the hotspot comes up
        self.assertIn("connection down Internet Tube", calls)
        self.assertLess(calls.index("connection down Internet Tube"), calls.index(f"connection up {HOTSPOT}"))
        add = [c for c in calls if c.startswith("connection add")][0]
        self.assertIn(f"wifi.ssid {HOTSPOT}", add)
        self.assertIn("wifi.mode ap", add)
        self.assertIn("802-11-wireless-security.psk pancakes", add)
        self.assertIn("connection.autoconnect no", add)  # never at boot by itself
        self.assertEqual(json.loads(self.w.run("status")[1])["mode"], "hotspot")
        # a second call reuses the profile: no second "add"
        self.w.run("hotspot")
        self.assertEqual(len([c for c in self.w.calls() if c.startswith("connection add")]), 1)

    def test_join_removes_the_hotspot_and_verifies_before_trusting(self):
        self.w.run("hotspot")
        self.w.calls()  # reset log
        rc, out, err = self.w.run("join", "Home Net", stdin="hunter2hunter2\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out), {"ok": True})
        calls = self.w.calls()
        # hotspot down before the new network is tried (one radio)
        self.assertLess(calls.index(f"connection down {HOTSPOT}"), calls.index("connection up shoebill-Home_Net"))
        add = [c for c in calls if c.startswith("connection add")][0]
        self.assertIn("wifi.ssid Home Net", add)
        self.assertIn("connection.autoconnect yes", add)
        self.assertIn("connection.autoconnect-priority 10", add)
        # the old network's profile is untouched: it stays as the boot fallback
        conns = open(os.path.join(self.w.dir, "connections")).read()
        self.assertIn("Internet Tube", conns)

    def test_a_wrong_passphrase_brings_the_hotspot_back(self):
        self.w.run("hotspot")
        self.w.write("fail_up", "shoebill-Home_Net\n")
        self.w.calls()
        rc, out, err = self.w.run("join", "Home Net", stdin="wrongpass\n")
        self.assertEqual(rc, 1)
        self.assertIn("could not join", err)
        calls = self.w.calls()
        # after the failure the hotspot is up again, so the phone can retry
        self.assertEqual(calls[-1], f"connection up {HOTSPOT}")
        self.assertEqual(json.loads(self.w.run("status")[1])["mode"], "hotspot")

    def test_a_network_that_never_connects_brings_the_hotspot_back(self):
        self.w.run("hotspot")
        self.w.write("never_connect", "1")
        self.w.calls()
        rc, out, err = self.w.run("join", "Cafe", stdin="eight8888\n")
        self.assertEqual(rc, 1)
        self.assertIn("did not connect", err)
        calls = self.w.calls()
        self.assertIn("connection down shoebill-Cafe", calls)  # the bad attempt is torn down
        self.assertEqual(calls[-1], f"connection up {HOTSPOT}")

    def test_passphrase_is_never_an_argument(self):
        self.w.run("hotspot"); self.w.calls()
        self.w.run("join", "Home Net", stdin="hunter2hunter2\n")
        for c in self.w.calls():
            self.assertNotIn("hunter2hunter2", c)
        # and it never reaches the process list: it only ever went in on stdin

    def test_input_is_validated_before_anything_is_changed(self):
        self.w.run("hotspot"); self.w.calls()
        for ssid, pw in [("", "eight8888"), ("x" * 40, "eight8888"), ("bad\nname", "eight8888"), ("ok", "short"), ("ok", "x" * 70)]:
            rc, out, err = self.w.run("join", ssid, stdin=pw + "\n")
            self.assertEqual(rc, 1, (ssid, pw))
            self.assertEqual(self.w.calls(), [], f"nothing should be touched for {ssid!r}")

    def test_rejoining_the_same_network_replaces_the_old_profile(self):
        self.w.run("hotspot"); self.w.write("connections", open(os.path.join(self.w.dir, "connections")).read() + "shoebill-Home_Net:wifi:wlan0\n")
        rc, out, err = self.w.run("join", "Home Net", stdin="newpass123\n")
        self.assertEqual(rc, 0, err)
        self.assertIn("connection delete shoebill-Home_Net", self.w.calls())

    def test_only_the_four_operations_exist(self):
        for op in ["", "destroy", "join", "up", "status extra"]:
            rc, out, err = self.w.run(*op.split()) if op else self.w.run()
            self.assertEqual(rc, 2, op)

    def test_scan_lists_networks_strongest_first_and_only_in_setup_mode(self):
        rc, out, err = self.w.run("scan")
        self.assertEqual(rc, 1, "scan must refuse outside setup mode")
        self.w.run("hotspot")
        self.w.write("wifi_list", "Weak 20 WPA2\nStrong 70 WPA2\nStrong 65 WPA2\n\nHidden 50 --\n")
        rc, out, err = self.w.run("scan")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out), [{"ssid": "Strong", "signal": 70, "security": "WPA2"}, {"ssid": "Hidden", "signal": 50, "security": "--"}, {"ssid": "Weak", "signal": 20, "security": "WPA2"}])


if __name__ == "__main__":
    unittest.main(verbosity=2)
