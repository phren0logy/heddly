"""Check desktop upgrades with private homes and two synthetic releases."""
import json
import os
from pathlib import Path
import re
from tempfile import TemporaryDirectory
from unittest.mock import patch

import package

root = Path(__file__).resolve().parents[2]
with TemporaryDirectory() as tmp:
    home = Path(tmp)
    config = home / "config"
    os.environ.update(HOME=tmp, XDG_CONFIG_HOME=str(config), XDG_DATA_HOME=str(home / "data"))
    placement = config / "omarchy/shell.toml"
    placement.parent.mkdir(parents=True)
    placement.write_text("# local placement")
    generic = package.files(root, False)
    assert len(generic) == 5
    assert generic[home / "data/icons/hicolor/256x256/apps/heddly.png"][0].startswith(b"\x89PNG")
    assert b"Icon=heddly" in generic[home / "data/applications/heddly.desktop"][0]
    package.apply({}, generic)
    import subprocess
    assert subprocess.check_output([home / ".local/bin/heddly", "--version"]).startswith(b"heddly ")
    package.apply(generic, {})
    new = package.files(root, True)
    for style in ("papercraft", "arcade"):
        tpl = home / ".config/omarchy/icons" / style / "heddly.svg.tpl"
        assert tpl not in generic and b"{{ icon_main }}" in new[tpl][0]
    plugin = config / "omarchy/plugins/local.heddly"
    english = json.loads(new[plugin / "i18n/en.json"][0])
    for path, (data, mode) in new.items():
        assert mode == (0o755 if path.parent == home / ".local/bin" else 0o644)
        if path.parent == plugin / "i18n":
            strings = json.loads(data)
            assert strings.keys() == english.keys()
            for key, value in strings.items():
                assert value and sorted(re.findall(r"%\d+", value)) == sorted(re.findall(r"%\d+", english[key]))
    old = {p: (b"old", mode) for p, (_, mode) in new.items() if p.name not in ("ar.json", "es.json", "heddly.png", "heddly.svg.tpl")}
    package.apply({}, old)
    picker = plugin / "Picker.qml"
    picker.write_text("local edit")
    try:
        package.apply(old, new)
        raise AssertionError("overwrote a local edit")
    except ValueError:
        assert picker.read_text() == "local edit"
    picker.write_bytes(old[picker][0])
    real = os.replace

    def fail_once(src, dest):
        if dest == picker:
            raise OSError("simulated failure")
        real(src, dest)

    with patch("os.replace", fail_once):
        try:
            package.apply(old, new)
            raise AssertionError("expected failure")
        except OSError as error:
            assert str(error) == "simulated failure"
    package.apply(old, new)
    package.apply(new, old)
    package.apply(old, {})
    assert all(not path.exists() for path in new)
    assert placement.read_text() == "# local placement"
print("Desktop install, upgrade, rollback and removal passed")
