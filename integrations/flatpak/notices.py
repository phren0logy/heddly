"""Collect dependency notices from the locked Cargo sources for redistribution."""
import json
from pathlib import Path
import subprocess

metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--format-version", "1", "--locked",
    "--filter-platform", "x86_64-unknown-linux-gnu",
]))
for package in sorted(metadata["packages"], key=lambda p: p["name"]):
    if not package["source"]:
        continue
    name, version = package["name"], package["version"]
    print(f"\n{name} {version} — {package['license']}")
    if package["source"].startswith("registry+"):
        print(f"Source: https://static.crates.io/crates/{name}/{name}-{version}.crate")
    else:
        print(package["source"])
    root = Path(package["manifest_path"]).parent
    files = sorted(p for p in root.iterdir() if p.is_file() and
                   p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")))
    if not files and name in {"automerge", "hexane"}:
        # Both crates omit the workspace license from their crates.io archives.
        files = [Path(__file__).with_name("Automerge-LICENSE")]
    if not files:
        raise SystemExit(f"Missing license for {name}")
    for file in files:
        print(file.read_text())
