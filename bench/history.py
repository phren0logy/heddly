"""Run the six-month experiment or verify an archive and print its summary."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys
import tempfile
import time

from compare import HERE, ENGINES

DAYS = (0, 1, 7, 30, 90, 180)
LAGS = (7, 30, 90, 180)
SIZES = (1, 5, 20)
ROUNDS = 6


def fingerprints():
    paths = [HERE/'history.py', HERE/'history.md', HERE/'compare.py', HERE/'fly/peer.hpp',
             *HERE.glob('*/history'), *HERE.glob('*/src/bin/history.rs'),
             *HERE.glob('fly/history.cpp'), *HERE.glob('*/Cargo.lock'),
             *HERE.glob('*/Cargo.toml')]
    return {str(p.relative_to(HERE)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(paths)}


def check(row):
    assert row['verified'] is True and row['peak_kib'] > 0
    assert [(x['day'], x['edits']) for x in row['batches']] == [
        (d, SIZES[(d-1+k) % 3]) for d in range(1, 181) for k in range(3)]
    assert sorted(x['lag'] for x in row['reconnect']) == list(LAGS)
    assert [x['day'] for x in row['snapshots']] == list(DAYS)
    for group in ('batches', 'reconnect', 'snapshots'):
        for x in row[group]:
            assert type(x['bytes']) is int and x['bytes'] > 0
            times = ['save_ms', 'load_ms'] if group == 'snapshots' else ['export_ms', 'apply_ms']
            if group == 'batches':
                times.append('edit_ms')
            assert all(math.isfinite(x[t]) and x[t] >= 0 for t in times)


def trial(engine, iteration, lane, mode):
    with tempfile.TemporaryDirectory(prefix='heddly-history-') as tmp:
        start = time.monotonic()
        p = subprocess.run(['taskset', '-c', lane, str(HERE/engine/'history'), tmp],
                           cwd=HERE/engine, text=True, stdout=subprocess.PIPE,
                           check=True, timeout=180)
        row = json.loads(p.stdout)
        row.update(engine=engine, iteration=iteration, cpus=lane, mode=mode,
                   wall_s=time.monotonic()-start)
        check(row)
        return row


def run(lanes):
    cpu = next(line.split(':')[1].strip() for line in Path('/proc/cpuinfo').read_text().splitlines()
               if line.startswith('model name'))
    rows = []
    report = dict(cpu=cpu, kernel=platform.release(), date_utc=time.strftime('%F', time.gmtime()),
                  sha256=fingerprints(), rows=rows)
    with ThreadPoolExecutor(3) as pool:
        for i in range(ROUNDS):
            jobs = [pool.submit(trial, e, i, lanes[(i+j)%3], 'parallel')
                    for j, e in enumerate(ENGINES)]
            rows.extend(job.result() for job in jobs)
    for e in ENGINES:
        rows.append(trial(e, 0, lanes[0], 'serial'))
    return report


def summarize(report):
    assert report['sha256'] == fingerprints()
    rows = report['rows']
    assert sorted((r['mode'], r['engine'], r['iteration']) for r in rows) == sorted(
        (m, e, i) for m, n in [('parallel', ROUNDS), ('serial', 1)]
        for e in ENGINES for i in range(n))
    for r in rows:
        check(r)
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['mode','engine','case','days','edits','samples','median_bytes',
                     'median_ms','p95_ms','edit_ms','export_ms','apply_ms','save_ms','load_ms'])

    def emit(case, days, edits, samples):
        keys = ['edit_ms','export_ms','apply_ms','save_ms','load_ms']
        active = [k for k in keys if k in samples[0]]
        durations = sorted(sum(x[k] for k in active) for x in samples)
        writer.writerow([mode, engine, case, days, edits, len(samples),
                         median(x['bytes'] for x in samples), round(median(durations), 6),
                         round(durations[math.ceil(.95*len(samples))-1], 6) if len(samples)>=20 else '',
                         *(round(median(x[k] for x in samples), 6) if k in active else '' for k in keys)])

    for mode in ('parallel','serial'):
        for engine in ENGINES:
            selected = [r for r in rows if r['mode']==mode and r['engine']==engine]
            for n in SIZES:
                for a,b in ((1,30),(151,180),(1,180)):
                    emit('batch', f'{a}-{b}', n, [x for r in selected for x in r['batches']
                                                 if a<=x['day']<=b and x['edits']==n])
            for lag in LAGS:
                emit('reconnect', lag, 26*lag, [x for r in selected for x in r['reconnect']
                                               if x['lag']==lag])
            for day in DAYS:
                emit('snapshot', day, 26*day, [x for r in selected for x in r['snapshots']
                                               if x['day']==day])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path)
    parser.add_argument('--verify', action='store_true')
    parser.add_argument('--lanes', nargs=3, default=['2,3', '6,7', '12,13'])
    args = parser.parse_args()
    if not __debug__:
        parser.error('Validation requires Python assertions')
    if args.verify:
        data = json.loads(args.archive.read_text())
    else:
        if args.archive.exists():
            parser.error('Choose a new archive path')
        if any(not set(map(int, lane.split(','))) <= os.sched_getaffinity(0) for lane in args.lanes):
            parser.error('Select available CPU pairs with --lanes')
        data = run(args.lanes)
        with args.archive.open('x') as out:
            json.dump(data, out, separators=(',', ':'))
            out.write('\n')
    summarize(data)
