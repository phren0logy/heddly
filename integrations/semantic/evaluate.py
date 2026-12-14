"""Measure synthetic top hits and false positives without touching a real library."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

binary = sys.argv[1] if len(sys.argv) > 1 else "heddly"
def installed():
    """The user's installed model folder, as Heddly's default_path() finds it."""
    if os.getenv("XDG_DATA_HOME"):
        return Path(os.environ["XDG_DATA_HOME"]) / "heddly/semantic"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Heddly/semantic"
    return Path.home() / ".local/share/heddly/semantic"


source = installed()
cases = [
    ("Replacement cabinets and countertops", "home/kitchen/renovation"),
    ("The tomato seedlings need compost and regular watering.", "home/garden"),
    ("Collect W-2 forms and deductible receipts for the IRS.", "finance/taxes"),
    ("Schedule an oil change and replace the worn brake pads.", "personal/vehicle/maintenance"),
    ("Book a return flight and a hotel near the station.", "travel"),
    ("Practice Bach cello suites before the recital.", None),
    ("The telescope revealed a distant galaxy.", None),
    ("Remember to call Sam tomorrow.", None),
]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)/"heddly/semantic"
    root.mkdir(parents=True)
    for folder in ("lightweight",):
        (root/folder).symlink_to(source/folder)
    env = dict(os.environ, HOME=tmp, XDG_DATA_HOME=tmp, XDG_RUNTIME_DIR=tmp, HEDDLY_DB=tmp+"/test.db")

    def run(*args, data=None):
        return subprocess.check_output([binary, *args], env=env, input=data, text=True, timeout=100)

    def api(op, **kwargs):
        return json.loads(run("api", data=json.dumps(dict(version=2, op=op, **kwargs))))

    run("init")
    run("semantic", "lightweight")
    for name in [n for _, n in cases if n] + ["home/kitchen/recipes", "finance/budget", "inbox"]:
        api("create", name=name)
    hits = false_positives = extras = 0
    for text, expected in cases:
        r = api("recommend", context={"text": text})
        assert r["available"]
        names = r["suggestions"]
        print(expected, names, flush=True)
        hits += int(expected is not None and names[:1] == [expected])
        false_positives += int(expected is None and bool(names))
        extras += sum(name != expected for name in names)
    count = sum(n is not None for _, n in cases)
    print(f"Top hits {hits}/{count}, unrelated prompts with matches {false_positives}/{len(cases)-count}, extra labels {extras}")
    run("semantic","off")
