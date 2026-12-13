"""Validate saved evidence and emit a compact CSV without executing the engines."""
import argparse
from collections import Counter
import csv
import hashlib
import json
import statistics
import sys

from partitions import HERE, ENGINES, PROBE, SEED, summarize


def validate(report, sizes, layouts, count):
    rows = report['rows']
    expected = Counter()
    for n in sizes:
        for s in layouts:
            for engine in ENGINES:
                expected[engine,n,s,0,0] += 1
                for k in sorted({1, min(s,4), s}):
                    for seq in range(1, count+1):
                        expected[engine,n,s,k,seq] += 1
    assert Counter((r['engine'], r['items'], r['parts'], r['touched'], r['iteration'])
                   for r in rows) == expected
    assert report['rounds'] == count
    assert summarize(rows) == report['medians']
    for path, digest in report['sha256'].items():
        assert hashlib.sha256((HERE/path).read_bytes()).hexdigest() == digest, path
    for r in rows:
        if r['phase'] == 'seed':
            assert r['snapshot_bytes'] > 0 and not r['touched']
            continue
        assert r['phase'] == 'probe' and r['converged'] and r['replay_ok']
        assert r['images'] == r['touched'] + (r['parts'] > 1)
        assert 0 < r['rss_kib'] <= r['peak_kib']
        assert r['winner'] == 'renovation'
        assert r['both_names'] == (r['engine'] == 'auto')
        assert len(r['warm_ms']) == 21
        assert r['warm_us'] == statistics.median(r['warm_ms'][1:])*1000
        assert r['sync_ms'] >= sum(r[m] for m in ('load_ms','edit_ms','exchange_ms'))
    print('Verified', len(rows), 'records, including', sum(r['phase']=='seed' for r in rows),
          'seeds.',file=sys.stderr)


def main():
    if not __debug__:
        raise SystemExit('Run with Python assertions enabled')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--serial', action='store_true')
    args = parser.parse_args()
    file = 'partitions-serial.json' if args.serial else 'partitions.json'
    report = json.loads((HERE/'results'/file).read_text())
    assert args.serial == report['serial']
    if args.serial:
        validate(report, [100000], [1,16,64], 1)
    else:
        validate(report, [10000,100000], [1,4,16,64], 3)
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(['items','engine','partitions','touched','both_names','trials',*SEED,*PROBE])
    for key, metrics in report['medians'].items():
        n,engine,s,k = key.split('/')
        if k == '0':
            continue
        seed = report['medians'][f'{n}/{engine}/{s}/0']
        names = all(row['both_names'] for row in report['rows']
                    if row['engine'] == engine and row['touched'])
        writer.writerow([n,engine,s,k,int(names),report['rounds'],
                         *(seed[f] for f in SEED), *(metrics[f] for f in PROBE)])


if __name__ == '__main__':
    main()
