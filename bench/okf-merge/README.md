# Syncthing conflict merge prototype

Experiment 1, phase A, from the [OKF direction](../../docs/okf-direction.md#experiment-1-results). It runs three isolated Syncthing instances on one Linux host, named strix, mac and xps. It takes mac and xps offline, makes a pair of conflicting edits to each test card, then reconnects them. `merge.py` is a prototype of Heddly's merge rules. It runs against the strix copy. All data is synthetic and lives in the directory you pass.

Download a [Syncthing release](https://github.com/syncthing/syncthing/releases) and check it against the release's `sha256sum.txt.asc`. Nothing is installed. Each instance uses its own identity and settings under `WORKDIR`, listens only on loopback and has discovery, relays, NAT and usage reporting turned off.

```sh
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" mac-first
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" xps-first
python3 -I bench/okf-merge/harness.py /path/to/syncthing "$(mktemp -d)" together
```

Each run prints a JSON report. Every check should read `ok`, except `s5-body-body` (`review-pending`) and `s7-delete-edit` (`observed`). Delete the work directory afterwards.
