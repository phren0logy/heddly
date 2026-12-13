"""Partition sweep. Each paired dataset is immutable across fresh probe processes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile
import time

from compare import ENGINES, HERE

PROBE = ('open_ms', 'rss_kib', 'peak_kib', 'sync_ms', 'load_ms', 'edit_ms',
         'exchange_ms', 'delta_bytes', 'warm_us')
SEED = ('seed_ms', 'snapshot_bytes', 'provision_ms')


def trial(engine, phase, n, parts, directory, cpus, k=0, iteration=0):
    args = ['taskset', '-c', cpus, str(HERE / engine / 'partition'),
            phase, str(n), str(parts), str(directory)]
    if k:
        args.append(str(k))
    t = time.monotonic()
    child = subprocess.run(args, cwd=HERE / engine, text=True, capture_output=True, timeout=240)
    if child.returncode:
        raise RuntimeError((args, child.returncode, child.stderr[-1500:]))
    data = json.loads(child.stdout)
    data.update(engine=engine, phase=phase, items=n, parts=parts, cpus=cpus,
                touched=k, iteration=iteration, wall_s=round(time.monotonic()-t, 4))
    if k:
        samples = data['warm_ms']
        if len(samples) != 21 or not all(math.isfinite(x) and x >= 0 for x in samples):
            raise ValueError(data)
        data['warm_us'] = statistics.median(samples[1:]) * 1000
        if (data['images'] != k + int(parts > 1) or data['winner'] not in ('home', 'renovation')
                or any(type(data[f]) is not bool for f in ('both_names','converged','replay_ok'))):
            raise ValueError(data)
    if not all(math.isfinite(data[f]) and data[f] >= 0 for f in (PROBE if k else SEED)):
        raise ValueError(data)
    return data


def summarize(rows):
    groups = {}
    for row in rows:
        name = '{items}/{engine}/{parts}/{touched}'.format(**row)
        groups.setdefault(name, []).append(row)
    result = {}
    for name, runs in groups.items():
        fields = PROBE if runs[0]['touched'] else SEED
        result[name] = {key: statistics.median(r[key] for r in runs) for key in fields}
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('output', type=Path)
    p.add_argument('--sizes', nargs='+', type=int, default=[10000, 100000])
    p.add_argument('--parts', nargs='+', type=int, default=[1, 4, 16, 64])
    p.add_argument('--lanes', nargs=3, default=['2,3', '6,7', '12,13'])
    p.add_argument('--rounds', type=int, default=3)
    p.add_argument('--serial', action='store_true')
    args = p.parse_args()
    if args.output.exists():
        p.error('Choose a fresh result file')
    if args.rounds < 1 or not set(args.sizes) <= {10000,100000} or not set(args.parts) <= {1,4,16,64}:
        p.error('Use documented sizes, partition counts and positive rounds')
    for lane in args.lanes:
        if not set(map(int, lane.split(','))) <= os.sched_getaffinity(0):
            p.error('Select available CPUs with --lanes')
    host = next(x.split(':')[1].strip() for x in Path('/proc/cpuinfo').read_text().splitlines()
                if x.startswith('model name'))
    files = [HERE/'partitions.py', HERE/'partition.md', *HERE.glob('*/src/bin/partition.rs'),
             *HERE.glob('fly/*.cpp'), *HERE.glob('fly/*.hpp'), *HERE.glob('*/Cargo.lock'), *HERE.glob('*/partition')]
    hashes = {str(f.relative_to(HERE)): hashlib.sha256(f.read_bytes()).hexdigest() for f in sorted(files)}
    rows = []
    report = dict(cpu=host, kernel=platform.release(), date_utc=time.strftime('%F',time.gmtime()),
                  serial=args.serial, rounds=args.rounds, sha256=hashes, rows=rows)
    def save():
        report['medians'] = summarize(rows)
        tmp = args.output.with_suffix('.partial')
        tmp.write_text(json.dumps(report, indent=2)+'\n')
        tmp.replace(args.output)

    with ThreadPoolExecutor(1 if args.serial else 3) as pool:
        for n in args.sizes:
            for parts in args.parts:
                with tempfile.TemporaryDirectory(prefix='heddly-') as tmp:
                    for e in ENGINES:
                        (Path(tmp)/e).mkdir()
                    spans = sorted({1, min(4, parts), parts})
                    tasks = [(0,0)] + [(i, k) for i in range(1, args.rounds+1)
                                       for k in (spans if i % 2 else spans[::-1])]
                    for i,k in tasks:
                        jobs = [pool.submit(trial, e, 'probe' if k else 'seed', n, parts,
                                            Path(tmp)/e, args.lanes[0 if args.serial else (j+i)%3], k, i)
                                for j,e in enumerate(ENGINES)]
                        rows.extend(job.result() for job in jobs)
                        save()
                    print(n, parts, len(rows), 'records', flush=True)
    if not all(r['converged'] and r['replay_ok'] for r in rows if r['touched']):
        raise SystemExit('Inspect convergence and replay failures')


if __name__ == '__main__':
    main()
