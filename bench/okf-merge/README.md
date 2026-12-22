# Syncthing conflict merge prototype

## Phase A

Experiment 1, phase A, from the [OKF direction](../../docs/okf-direction.md#experiment-1-results). It runs three isolated Syncthing instances on one Linux host, named strix, mac and xps. It takes mac and xps offline, makes a pair of conflicting edits to each test card, then reconnects them. `merge.py` is a prototype of Heddly's merge rules. It runs against the strix copy. All data is synthetic and lives in the directory you pass.

Download a [Syncthing release](https://github.com/syncthing/syncthing/releases) and check it against the release's `sha256sum.txt.asc`. Nothing is installed. Each instance uses its own identity and settings under `WORKDIR`. Its config is locked before it first starts: it listens only on loopback and has discovery, relays, NAT and usage reporting turned off.

```sh
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" mac-first
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" xps-first
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" together
```

Each run prints a JSON report. Every check should read `ok`, except `s5-body-body` (`review-pending`) and `s7-delete-edit` (`observed`). Delete the work directory afterwards.

`merge.py` gets the true common ancestor, which a real merger doesn't have. Phase B replaces it.

## Phase B

Phase B runs on real machines over Tailscale: Strix, the Mac and a second laptop, either the XPS (Linux) or Windows. The scripts are in [`phase-b/`](phase-b/), and the results are in the [OKF direction](../../docs/okf-direction.md#experiment-1-results).

- `merge2.py` applies the revised merge rules using only the versions it has recorded itself. It edits only a strict header layout and sends anything else to review. Before every write it saves a backup, then checks the files again, writes, reads back and removes conflict copies.
- `coordinator.py` runs on Strix. It starts Strix's own Syncthing instance, runs the merger every half second and drives the scenarios. It serves `node.py` and commands only to the two laptop addresses. It writes `phaseb-report.json` next to itself. Set `PHASEB_SECOND=win` when the second laptop is Windows.
- `node.py` runs on each laptop (Linux, macOS or Windows), using only Python's standard library. It downloads and checks Syncthing, runs one throwaway instance in a temp folder and follows the coordinator's commands. It deletes everything when it gets "quit", when it gets SIGTERM, or after 80 minutes.

```sh
# On Strix
PHASEB_HOST_IP=<strix tailscale ip> PHASEB_MAC_IP=<mac ip> PHASEB_SECOND_IP=<second laptop ip> \
  PHASEB_SECOND=xps \
  python3 -I bench/okf-merge/phase-b/coordinator.py /path/to/syncthing "$(mktemp -d)"
# On each laptop, after checking node.py's SHA-256 and reading it
curl -fsS http://<strix tailscale ip>:28500/node.py -o node.py
python3 -I node.py http://<strix tailscale ip>:28500 mac   # or xps, or win on Windows
```

To rehearse on one host over loopback, set `PHASEB_LOCAL=1` and run the coordinator and both nodes with `http://127.0.0.1:28500`.
