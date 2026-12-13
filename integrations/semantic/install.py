"""Download a pinned local model and CPU runtime. Never open a tag library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess

models = json.loads(Path(__file__).with_name("models.json").read_text())
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("profile", choices=models)
profile = parser.parse_args().profile
os.umask(0o077)
data = Path(os.getenv("XDG_DATA_HOME") or Path.home() / ".local/share")
if not data.is_absolute():
    parser.error("Use an absolute XDG_DATA_HOME")
root = data / "heddly/semantic"
folder = root / profile
folder.mkdir(parents=True, exist_ok=True)
model = models[profile]
url = f"https://huggingface.co/{model['repo']}/resolve/{model['revision']}"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


for name, expected in model["files"].items():
    dest = folder / name
    if dest.is_file() and digest(dest) == expected:
        continue
    part = folder / (name + ".part")
    subprocess.run(["curl", "-fSL", "--retry", "3", "--proto", "=https",
                    "-o", part, f"{url}/{name}"], check=True)
    if digest(part) != expected:
        part.unlink()
        raise SystemExit(f"Checksum mismatch for {name}")
    part.replace(dest)
python = root / "venv/bin/python"
if not python.is_file():
    subprocess.run(["uv", "venv", "--python", "3.12", "--no-project", "--no-config", root / "venv"], check=True)
subprocess.run(["uv", "pip", "install", "--python", python, "--torch-backend", "cpu",
                "torch==2.15.0+cpu", "torchvision==0.29.2+cpu", "transformers==5.27.1",
                "numpy==2.5.5", "pillow==13.0.0", "tqdm==4.70.1", "safetensors==0.8.0"], check=True)
(folder / "revision").write_text(model["revision"])
print(f"Verified {model['repo']}. Enable with heddly semantic {profile}")
