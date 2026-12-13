"""Crash a disposable SQLite writer and validate reconnects after a fresh open."""
import argparse
from concurrent.futures import ProcessPoolExecutor
from contextlib import closing
import csv
import hashlib
import json
import math
import multiprocessing as mp
import os
from pathlib import Path
import platform
import signal
import sqlite3
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

from compare import HERE, ENGINES

POINTS = ('clean', 'catalogue', 'bucket', 'projection', 'before_commit', 'after_commit', 'after_ack')
STEPS = [(side, stage) for stage in range(4) for side in 'ab'] + [('a', 4), ('b', 5)]
SCHEMA = """
CREATE TABLE images(id INTEGER PRIMARY KEY, data BLOB NOT NULL);
CREATE TABLE tags(id TEXT PRIMARY KEY, label TEXT NOT NULL);
CREATE TABLE active(token TEXT PRIMARY KEY, item TEXT, tag TEXT, bucket INTEGER);
CREATE INDEX by_tag ON active(tag,item);
CREATE TABLE outbox(name TEXT PRIMARY KEY, data BLOB NOT NULL);
CREATE TABLE receipts(stage INTEGER PRIMARY KEY);
CREATE TABLE private(local_id TEXT PRIMARY KEY);
INSERT INTO private VALUES('local-only');
"""


def fingerprints():
    paths = [HERE/'durable.py', HERE/'durable.md', HERE/'compare.py', HERE/'fly/peer.hpp',
             HERE/'fly/durable.cpp', *HERE.glob('*/durable'), *HERE.glob('*/src/bin/durable.rs'),
             *HERE.glob('*/Cargo.lock'), *HERE.glob('*/Cargo.toml')]
    return {str(p.relative_to(HERE)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(paths)}


def db(path):
    c = sqlite3.connect(path, isolation_level=None)
    assert c.execute('PRAGMA journal_mode=WAL').fetchone() == ('wal',)
    c.execute('PRAGMA synchronous=FULL')
    c.execute("PRAGMA cache_size=-64")
    assert c.execute('PRAGMA synchronous').fetchone() == (2,)
    return c


def elapsed(start):
    return (time.perf_counter_ns() - start)/1e6


def publish(path, stage, old, new, point, channel):
    def stop(where):
        if point == where:
            os.kill(os.getpid(), signal.SIGKILL)

    with closing(db(path)) as c:
        start = time.perf_counter_ns()
        c.execute('BEGIN IMMEDIATE')
        prior = [x for x, in c.execute('SELECT stage FROM receipts ORDER BY stage')]
        if stage in prior:
            c.execute('ROLLBACK')
            channel.send({'duplicate': True})
            return
        assert prior == old['receipts']
        for i, image in enumerate(new['images']):
            c.execute('INSERT OR REPLACE INTO images VALUES(?,?)', (i, image))
            if i < 2:
                stop('catalogue' if i == 0 else 'bucket')
        c.execute("INSERT OR REPLACE INTO tags VALUES('t0',?)", (new['winner'],))
        before, after = old['links'], new['links']
        c.executemany('DELETE FROM active WHERE token=?', ((k,) for k in sorted(before.keys()-after.keys())))
        c.executemany('INSERT INTO active VALUES(?,?,?,?)',
                      ((k, *k.split(':')[:2], after[k]) for k in sorted(after.keys()-before.keys())))
        stop('projection')
        c.executemany('INSERT INTO outbox VALUES(?,?)',
                      [(k, v) for k, v in new['outbox'].items() if k not in old['outbox']])
        c.execute('INSERT INTO receipts VALUES(?)', (stage,))
        stop('before_commit')
        start_commit = time.perf_counter_ns()
        c.execute('COMMIT')
        commit_ms = elapsed(start_commit)
        total_ms = elapsed(start)
        stop('after_commit')
        channel.send(dict(duplicate=False, commit_ms=commit_ms, publish_ms=total_ms,
                          wal_bytes=Path(str(path)+'-wal').stat().st_size))
        stop('after_ack')


def write(path, stage, old, new, point):
    ctx = mp.get_context('fork')
    receiver, sender = ctx.Pipe(duplex=False)
    child = ctx.Process(target=publish, args=(path, stage, old, new, point, sender))
    child.start()
    sender.close()
    child.join(30)
    if child.is_alive():
        child.kill()
        child.join()
        raise TimeoutError('writer')
    assert child.exitcode == (0 if point == 'clean' else -signal.SIGKILL), child.exitcode
    try:
        result = receiver.recv()
    except EOFError:
        result = None
    receiver.close()
    assert (result is not None) == (point in ('clean', 'after_ack'))
    return result


def read(path):
    start = time.perf_counter_ns()
    with closing(db(path)) as c:
        assert c.execute('PRAGMA integrity_check').fetchall() == [('ok',)]
        assert c.execute('SELECT * FROM private').fetchall() == [('local-only',)]
        images = [x for x, in c.execute('SELECT data FROM images ORDER BY id')]
        labels = c.execute("SELECT label FROM tags WHERE id='t0'").fetchall()
        links = dict(c.execute('SELECT token,bucket FROM active'))
        assert all(k.split(':')[:2] == [i,t] for k,i,t in c.execute('SELECT token,item,tag FROM active'))
        assert len(links) == c.execute('SELECT count(*) FROM active').fetchone()[0]
        result = dict(images=images, winner=labels[0][0] if labels else None, links=links,
                      receipts=[x for x, in c.execute('SELECT stage FROM receipts ORDER BY stage')],
                      outbox=dict(c.execute('SELECT * FROM outbox')))
    return result, elapsed(start)


def expected_links(side, stage):
    links = {}
    for bucket, first in enumerate((0, 1562), 1):
        for i in range(first, first+1562):
            for slot in range(5):
                links[f'i{i}:t{(7*i+slot)%1000}'] = bucket
        for writer in 'ab':
            count = 91 if writer == side or stage >= 2 else (90 if stage else 0)
            for d in range(count):
                links[f'i{first+d}:t900:{writer}'] = bucket
    if side == 'a' or stage:
        del links['i0:t0']
    if (side == 'b' or stage) and stage < 4:
        links['i0:t0:b'] = 1
    return links


def trial(engine, point, root, lane, serial):
    os.sched_setaffinity(0, set(map(int, lane.split(','))))
    with TemporaryDirectory(dir=root, prefix='durable-') as tmp:
        folder = Path(tmp)

        def invoke(command, *args):
            proc = subprocess.run([HERE/engine/'durable', command, folder, *map(str, args)],
                                  cwd=HERE/engine, stdout=subprocess.PIPE, check=True, timeout=120)
            data = json.loads(proc.stdout)
            assert data['ok'] is True
            return data

        def inputs(images):
            for i, img in enumerate(images):
                (folder/f'input.{i}').write_bytes(img)

        def collect(prefix):
            return [(folder/f'{prefix}.{i}').read_bytes() for i in range(3)]

        invoke('prepare')
        records = []
        states = {}
        for side in 'ab':
            with closing(db(folder/side)) as c:
                c.executescript(SCHEMA)
            states[side] = read(folder/side)[0]
        for side, stage in STEPS:
            path = folder/side
            old = states[side]
            outbox = old['outbox'].copy()
            merge_ms = 0
            if stage == 0:
                images = collect(side+'0')
                names = [f'{side}{r}.{i}' for r in (1,2) for i in range(r-1,3)]
            else:
                inputs(old['images'])
                for key, value in states['b' if side == 'a' else 'a']['outbox'].items():
                    (folder/key).write_bytes(value)
                for i in range(3):
                    (folder/f'output.{i}').unlink(missing_ok=True)
                merge_ms = invoke('merge', side, stage)['merge_ms']
                images = collect('output')
                names = ['r.0','r.1'] if stage == 4 else []
            for key in names:
                outbox[key] = (folder/key).read_bytes()
                (folder/key).unlink()
            inputs(images)
            check = invoke('verify', side, stage)
            assert check['links'] == expected_links(side, stage)
            new = dict(images=images, winner=check['winner'], links=check['links'],
                       receipts=old['receipts']+[stage], outbox=outbox)
            result = write(path, stage, old, new, point)
            wal = Path(str(path)+'-wal')
            pending_bytes = wal.stat().st_size if wal.exists() else 0
            recovered, check_ms = read(path)
            committed = point in ('clean','after_commit','after_ack')
            assert recovered == (new if committed else old)
            retry = write(path, stage, old, new, 'clean')
            assert retry['duplicate'] == committed
            states[side] = read(path)[0]
            assert states[side] == new
            inputs(states[side]['images'])
            assert invoke('verify', side, stage) == check
            records.append(dict(side=side, stage=stage, winner=check['winner'],
                                both_names=check['both_names'], merge_ms=merge_ms,
                                snapshot_bytes=sum(map(len, images)), active=len(new['links']),
                                recovered='new' if committed else 'old', ack=result is not None,
                                retry_duplicate=retry['duplicate'], check_ms=check_ms,
                                timing=result, pending_bytes=pending_bytes, verified=True))
        assert states['a']['links'] == states['b']['links']
        return dict(engine=engine, point=point, serial=serial, lane=lane, records=records)


def run(lanes):
    fs = subprocess.check_output(['findmnt','-no','FSTYPE','-T',HERE], text=True).strip()
    if fs in ('tmpfs', 'ramfs'):
        raise ValueError('Run on a disk-backed filesystem')
    report = dict(filesystem=fs, sqlite=sqlite3.sqlite_version, kernel=platform.release(),
                  python=platform.python_version(), date_utc=time.strftime('%F', time.gmtime()),
                  cpu=next(x.split(':')[1].strip() for x in Path('/proc/cpuinfo').read_text().splitlines()
                           if x.startswith('model name')), sha256=fingerprints(), runs=[])
    with ProcessPoolExecutor(3, mp_context=mp.get_context('spawn')) as pool:
        for n, point in enumerate(POINTS):
            jobs = [pool.submit(trial, e, point, HERE, lanes[(i+n)%3], False)
                    for i,e in enumerate(ENGINES)]
            report['runs'].extend(j.result() for j in jobs)
            print(point, 'passed', file=sys.stderr)
        for e in ENGINES:
            for _ in range(3):
                report['runs'].append(pool.submit(trial,e,'clean',HERE,lanes[0],True).result())
            print(e, 'serial passed', file=sys.stderr)
    return report


def summarize(report):
    assert report['sha256'] == fingerprints()
    runs = report['runs']
    assert sorted((r['engine'], r['point'], r['serial']) for r in runs) == sorted(
        (e,p,s) for e in ENGINES for p,s in ([(x,False) for x in POINTS]+[('clean',True)]*3))
    for run in runs:
        rows = run['records']
        point = run['point']
        assert [(r['side'],r['stage']) for r in rows] == STEPS
        for row in rows:
            stage, side = row['stage'], row['side']
            committed = point in ('clean','after_commit','after_ack')
            assert row['verified'] and row['retry_duplicate'] == committed
            assert row['recovered'] == ('new' if committed else 'old')
            assert row['ack'] == (point in ('clean','after_ack'))
            assert row['active'] == (15801 if side == 'a' else 15803,15982,15984,15984,15983,15983)[stage]
            assert row['winner'] == (('home' if side == 'a' else 'renovation') if not stage
                                     else 'renovation' if stage < 4 else 'resolved')
            assert row['both_names'] == (run['engine']=='auto' and 1 <= stage <= 3)
            assert row['snapshot_bytes'] > 0 and row['pending_bytes'] >= 0
            assert all(math.isfinite(row[k]) and row[k] >= 0 for k in ('merge_ms','check_ms'))
            if row['ack']:
                t = row['timing']
                assert 0 < t['commit_ms'] <= t['publish_ms'] and t['wal_bytes'] > 0
                assert not t['duplicate']
            else:
                assert row['timing'] is None
    out = csv.writer(sys.stdout, lineterminator='\n')
    out.writerow(['engine','stage','side','samples','winner','both_names','active','snapshot_bytes',
                  'merge_ms','publish_ms','commit_ms','wal_bytes','check_ms'])
    for engine in ENGINES:
        samples = [r['records'] for r in runs if r['engine']==engine and r['serial']]
        for group in zip(*samples):
            first = group[0]
            def mid(key):
                return round(median(x[key] if key in x else x['timing'][key] for x in group), 5)
            out.writerow([engine, first['stage'], first['side'], len(group), first['winner'],
                          first['both_names'], first['active'], *(mid(k) for k in
                          ('snapshot_bytes','merge_ms','publish_ms','commit_ms','wal_bytes','check_ms'))])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path)
    parser.add_argument('--verify', action='store_true')
    parser.add_argument('--lanes', nargs=3, default=['2,3', '6,7', '12,13'])
    args = parser.parse_args()
    if not __debug__:
        parser.error('Keep assertions enabled')
    if args.verify:
        data = json.loads(args.archive.read_text())
    else:
        if args.archive.exists():
            parser.error('Provide a fresh archive path')
        if any(not set(map(int, lane.split(','))) <= os.sched_getaffinity(0) for lane in args.lanes):
            parser.error('Select available CPUs with --lanes')
        data = run(args.lanes)
        with args.archive.open('x') as f:
            json.dump(data, f, indent=2)
            f.write('\n')
    summarize(data)
