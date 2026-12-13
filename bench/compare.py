"""Run prepared release harnesses in rotating CPU lanes. Linux only."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import time

HERE = Path(__file__).resolve().parent
ENGINES = ('auto', 'loro', 'fly')
METRICS = ('seed_ms', 'lookup_ms', 'snapshot_ms', 'snapshot_bytes', 'rss_kib',
           'load_ms', 'edit_ms', 'export_ms', 'delta_bytes', 'merge_ms',
           'duplicate_ms', 'rebuild_ms')
CHECKS = ('converged', 'replay_ok', 'excluded_ok', 'both_names', 'dependent_visible')


def trial(engine, size, cpus, iteration, mode):
    start = time.monotonic()
    process = subprocess.run(['taskset', '-c', cpus, str(HERE / engine / 'run'), str(size)],
                             cwd=HERE / engine, capture_output=True, text=True, timeout=300)
    if process.returncode:
        raise RuntimeError((engine, process.returncode, process.stderr[-2000:]))
    row = json.loads(process.stdout)
    assert all(math.isfinite(row[k]) and row[k] >= 0 for k in METRICS), row
    assert all(isinstance(row[k], bool) for k in CHECKS), row
    assert row['winner'] in ('home', 'renovation'), row
    for key in ('warm_ms', 'warm_bytes'):
        assert len(row[key]) == 21 and all(x >= 0 for x in row[key])
        row['median_'+key] = statistics.median(row[key][1:])
    row.update(engine=engine, items=size, cpus=cpus, trial=iteration, mode=mode,
               exchange_ms=sum(row[k] for k in ('export_ms', 'merge_ms')),
               wall_s=round(time.monotonic() - start, 3))
    print(engine, size, iteration, mode, row['wall_s'], 's', flush=True)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--sizes', type=int, nargs='+', default=[10000, 100000])
    parser.add_argument('--rounds', type=int, default=3)
    parser.add_argument('--serial', action='store_true')
    parser.add_argument('--lanes', nargs=3, default=['2,3', '6,7', '12,13'])
    args = parser.parse_args()
    mode = 'serial' if args.serial else 'parallel'
    assert args.rounds > 0 and all(n >= 1000 for n in args.sizes)
    for lane in args.lanes:
        assert set(map(int, lane.split(','))) <= os.sched_getaffinity(0)
    host = next(line.split(':')[1].strip() for line in Path('/proc/cpuinfo').read_text().splitlines()
                if line.startswith('model name'))
    report = dict(cpu=host, kernel=platform.release(), rows=[], medians={})
    with ThreadPoolExecutor(1 if args.serial else 3) as pool:
        for size in args.sizes:
            for i in range(args.rounds):
                jobs = [pool.submit(trial, engine, size, args.lanes[0 if args.serial else (j+i)%3],
                                    i+1, mode) for j, engine in enumerate(ENGINES)]
                for job in jobs:
                    report['rows'].append(job.result())
                args.output.write_text(json.dumps(report, indent=2)+'\n')
            for engine in ENGINES:
                runs = [r for r in report['rows'] if (r['items'],r['engine']) == (size,engine)]
                stats = {k: statistics.median(r[k] for r in runs)
                         for k in (*METRICS, 'exchange_ms', 'wall_s', 'median_warm_ms', 'median_warm_bytes')}
                stats.update({k: all(r[k] for r in runs) for k in CHECKS})
                report['medians'][f'{size}/{engine}'] = stats
    args.output.write_text(json.dumps(report, indent=2)+'\n')
    if not all(row[k] for row in report['rows'] for k in CHECKS[:3]):
        raise SystemExit('Check the report for correctness failures')


if __name__ == '__main__':
    main()
