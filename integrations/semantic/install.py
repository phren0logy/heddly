"""Install a pinned local model and CPU runtime. Never open a tag library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

models = json.loads(Path(__file__).with_name("models.json").read_text())
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("profile", choices=models)
parser.add_argument("--onnx", type=Path, metavar="DIR",
                    help="folder holding the verified ONNX export (text_model.onnx and its .data file)")
args = parser.parse_args()
profile = args.profile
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
    if name in model["export"]:
        # The ONNX export is not published yet. Copy it from a local folder.
        if args.onnx is None:
            raise SystemExit(f"Missing {name}. Pass --onnx DIR with the verified export")
        shutil.copyfile(args.onnx / name, part)
    else:
        subprocess.run(["curl", "-fSL", "--retry", "3", "--proto", "=https",
                        "-o", part, f"{url}/{name}"], check=True)
    if digest(part) != expected:
        part.unlink()
        raise SystemExit(f"Checksum mismatch for {name}")
    part.replace(dest)
python = root / "venv/bin/python"
if not python.is_file():
    subprocess.run(["uv", "venv", "--python", "3.12", "--no-project", "--no-config", root / "venv"], check=True)
subprocess.run(["uv", "pip", "install", "--python", python,
                "onnxruntime==1.31.0", "tokenizers==0.23.3", "numpy==2.5.5"], check=True)
(folder / "revision").write_text(f"{model['revision']}/{model['build']}")
print(f"Verified {model['repo']} ({model['build']}). Enable with heddly semantic {profile}")
