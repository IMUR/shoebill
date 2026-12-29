#!/usr/bin/env python3
"""Package and verify a signed birdcall firmware release.

Usage (run under the ESP-IDF Python environment, via `make birdcall-release`):
    python pack_release.py KEYFILE build/birdcall.bin DIST_DIR

Writes `birdcall-<version>.bin` (signed image) and `manifest.json` into DIST_DIR,
verifying the RSA-3072 secure-boot v2 signature before accepting it (SB-70/SB-73).
Uses only Python stdlib + IDF's `espsecure` module already installed in IDF tools.
"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys


def main():
    if len(sys.argv) != 4:
        print(__doc__, file=sys.stderr)
        return 2
    keyfile = pathlib.Path(sys.argv[1]).resolve()
    image = pathlib.Path(sys.argv[2]).resolve()
    dist = pathlib.Path(sys.argv[3]).resolve()
    dist.mkdir(parents=True, exist_ok=True)

    cmake_text = (pathlib.Path(__file__).resolve().parent.parent / "CMakeLists.txt").read_text()
    m = re.search(r'set\(PROJECT_VER\s+"([^"]+)"\)', cmake_text)
    if not m:
        print("PROJECT_VER not found in CMakeLists.txt", file=sys.stderr)
        return 1
    version = m.group(1)
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        print(f"PROJECT_VER must be semver X.Y.Z, got {version!r}", file=sys.stderr)
        return 1

    # Verify RSA signature block with espsecure (public or private key both accepted for verify).
    pub = keyfile.with_suffix(".pub.pem")
    vkey = str(pub) if pub.is_file() else str(keyfile)
    subprocess.run(
        [sys.executable, "-m", "espsecure", "verify-signature", "--version", "2", "--keyfile", vkey, str(image)],
        check=True,
    )

    data = image.read_bytes()
    out_bin = dist / f"birdcall-{version}.bin"
    out_bin.write_bytes(data)
    sha = hashlib.sha256(data).hexdigest()
    manifest = {
        "name": "birdcall",
        "version": version,
        "protocol_version": 1,
        "file": out_bin.name,
        "size": len(data),
        "sha256": sha,
    }
    (dist / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"release verified and written: {out_bin} ({len(data)} bytes, sha256 {sha[:16]}...)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
