"""Collect the declared licenses and upstream notices for locked Rust dependencies."""
import json
import sys
from pathlib import Path
import subprocess

metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1",
    "--filter-platform", sys.argv[1] if len(sys.argv)>1 else "x86_64-pc-windows-msvc",
]))
with Path("dist/DeltaTorX/Third-party.txt").open("w", encoding="utf-8") as out:
    print("Tor Expert Bundle 16.0.4\nhttps://www.torproject.org/download/tor/\n"
          "Licenses and credits are in engines/docs.\n\n"
          "sing-box 1.14.11 (standalone routing process)\n"
          "https://github.com/SagerNet/sing-box/releases/tag/v1.14.11\n"
          "License and sources are in engines/LICENSE and engines/docs/sing-box-source.zip.\n",
          file=out)
    print("gate (SSTP transport over the local Tor listener)\n"
          "Dependency versions and licenses are in engines/docs/gate-dependencies.txt and gate-licenses.txt.\n"
          "Map data adapted from Natural Earth 1:110m. https://www.naturalearthdata.com/\n",
          file=out)
    for package in metadata["packages"]:
        if not package["source"]:
            continue
        location = Path(package["manifest_path"]).parent
        print("\n", "=" * 70, file=out)
        print(package["name"], package["version"], package["license"] or "", file=out)
        print(package["repository"] or "https://crates.io/crates/" + package["name"], file=out)
        for notice in sorted(location.iterdir()):
            if notice.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING")) and notice.is_file():
                print(notice.read_text(encoding="utf-8", errors="replace"), file=out)
