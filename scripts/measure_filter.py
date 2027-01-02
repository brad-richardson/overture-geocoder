"""Native trial after verification. No writes to the candidate."""
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import urllib.parse
import urllib.request
import urllib.error

from scripts.proto_world_trial import local_server

index = Path(sys.argv[1])
print('Postal alias marker', json.loads((index/'meta.json').read_text()).get('postal_aliases'))
cases = json.loads(subprocess.check_output([sys.executable, 'scripts/proto_make_submitted_cases.py']))['cases']
for label in ('everyday-poi-tripwire-cases-v1', 'forward-eval-cases-v2', 'feature-in-place-cases-v1',
              'division-eval-cases-v1', 'address-eval-cases-v1', 'written-address-cases-v1',
              'numbered-street-address-cases-v1', 'missing-house-number-cases-v1'):
    cases.extend(json.loads(Path(f'benchmarks/{label}.json').read_text())['cases'])
controls = ['7. JULA 47 BAČKA TOPOLA-GRAD', '6 DE JULIO DE 1784 14 MALDONADO',
            'Rua Jose Maria Ferreira de Castro 88, 5344050', '6178 SUNWOOD Place, Westerville']


def run(label):
    rows = []
    with local_server(index) as url:
        def fetch(q):
            try:
                with urllib.request.urlopen(url+'/v2/search?'+urllib.parse.urlencode(dict(q=q,limit=10,debug=1)),timeout=60) as r:
                    body = json.load(r)
                    return body['features'], int(r.headers['X-Storage-Reads']), body['debug']['rounds']
            except urllib.error.HTTPError as e:
                if e.code != 400:
                    raise
                return [], -1, 0
        for case in cases:
            features, reads, rounds = fetch(case['query'])
            rows.append((hashlib.sha256(json.dumps(features,sort_keys=True).encode()).digest(),reads,rounds,len(features)))
        for i,q in enumerate(controls):
            f, reads, rounds = fetch(q)
            print(label, 'control', i, reads, rounds, f[0]['properties']['geocoding']['layer'] if f else 'empty')
    return rows


base = run('alias')
os.environ['TRIAL_POSTINGS'] = str(index/'postings.bin')
trial = run('packed')
selected = [i for i,r in enumerate(base) if r[1] > 0]
for group, ids in [('all',selected), ('empty over 70',[i for i in selected if not base[i][3] and base[i][1]>70]),
                   ('hits over 100',[i for i in selected if base[i][3] and base[i][1]>100])]:
    for label,rows in [('alias',base),('packed',trial)]:
        reads = sorted(rows[i][1] for i in ids)
        print(group,label,len(ids),'reads',sum(reads),'p99',reads[math.ceil(.99*len(ids))-1] if ids else None,
              'rounds',sum(rows[i][2] for i in ids))
changes = [i for i,(a,b) in enumerate(zip(base,trial)) if a[0]!=b[0] or (a[1]<0)!=(b[1]<0)]
print('cases',len(base),'changed',len(changes),'first indices',changes[:10])
assert len(selected)>6000 and not changes
