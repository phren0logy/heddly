"""Install, upgrade or remove a built Heddly desktop package for this user."""
import argparse
import os
from pathlib import Path
from tempfile import NamedTemporaryFile


def files(root, overlay):
    if root is None:
        return {}
    home = Path.home()
    bins = home / ".local/bin"
    apps = Path(os.getenv("XDG_DATA_HOME") or home / ".local/share") / "applications"
    desktop = root / "integrations/desktop"
    name = "heddly"
    paths = {
        bins / name: (root / "target/release" / name, 0o755),
        bins / f"{name}-desktop": (desktop / f"{name}-desktop", 0o755),
    }
    for entry in (f"{name}.desktop", f"{name}-tag.desktop"):
        paths[apps / entry] = (desktop / entry, 0o644)
    # Builds before the custom icon used the generic desktop "tag" icon.
    artwork = root / "assets"
    if b"Icon=heddly" in (desktop / "heddly.desktop").read_bytes().splitlines():
        paths[apps.parent / "icons/hicolor/256x256/apps/heddly.png"] = (artwork / "heddly.png", 0o644)
        if overlay:
            for style in ("papercraft", "arcade"):
                template = home / ".config/omarchy/icons" / style / "heddly.svg.tpl"
                paths[template] = (artwork / template.name, 0o644)
    if overlay:
        config = Path(os.getenv("XDG_CONFIG_HOME") or home / ".config")
        plugin = config / "omarchy/plugins" / f"local.{name}"
        source = root / "integrations/omarchy"
        paths[bins / f"{name}-overlay"] = (source / f"{name}-overlay", 0o755)
        src = source / f"local.{name}"
        names = {"Picker.qml", "manifest.json", "i18n/en.json"}
        names.update(str(p.relative_to(src)) for p in (src / "i18n").glob("*.json"))
        for item in sorted(names):
            paths[plugin / item] = (src / item, 0o644)
    entries = {dest: (src.read_bytes(), mode) for dest, (src, mode) in paths.items()}

    return entries


def replace(path, entry):
    if entry is None:
        path.unlink()
        return
    data, mode = entry
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        with tmp:
            tmp.write(data)
            os.fchmod(tmp.fileno(), mode)
        os.replace(tmp.name, path)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def apply(old, new):
    # Check the entire set before touching any file, including obsolete catalogs.
    changes = []
    for path in sorted(old.keys() | new.keys()):
        if not path.is_absolute() or path.resolve() != path or path.is_symlink():
            raise ValueError(f"Unsafe destination {path}")
        current = (path.read_bytes(), path.stat().st_mode & 0o7777) if path.exists() else None
        if current != old.get(path):
            raise ValueError(f"Unexpected file, permissions or missing component at {path}")
        if current != new.get(path):
            changes.append(path)
    done = []
    try:
        for path in changes:
            replace(path, new.get(path))
            done.append(path)
    except BaseException:
        for path in reversed(done):
            replace(path, old.get(path))
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", type=Path, help="exact previously installed build")
    parser.add_argument("--next", type=Path, help="new build (omit for removal)")
    parser.add_argument("--overlay", action="store_true", help="include the Omarchy plugin and helper")
    args = parser.parse_args()
    if not args.previous and not args.next:
        parser.error("provide at least one build directory")
    try:
        apply(files(args.previous, args.overlay), files(args.next, args.overlay))
    except (ValueError, OSError) as error:
        parser.error(str(error))
