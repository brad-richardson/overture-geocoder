"""Whole answers, reads and rounds of every case of the seven sets, from the local server.
usage: proto_compare_answers.py run <label>   |   proto_compare_answers.py cmp <before> <after>
IDENT_PORT (default 8798) is the local server's port; IDENT_DIR (default ident) holds the runs."""
import json,sys,urllib.parse,urllib.request,hashlib
SETS="written-address-cases-v1 missing-house-number-cases-v1 numbered-street-address-cases-v1 address-eval-cases-v1 feature-in-place-cases-v1 division-eval-cases-v1 forward-eval-cases-v2".split()
import os
B=os.path.join(os.path.dirname(os.path.abspath(__file__)),"..","benchmarks")+"/"
OUT=os.environ.get("IDENT_DIR","ident")  # where the runs are kept
q=lambda xs,p: sorted(xs)[min(len(xs)-1,int(len(xs)*p))]
if sys.argv[1]=="run":
    for s in SETS:
        out={}
        for c in json.load(open(B+s+".json"))["cases"]:
            p={'q':c['query'],'limit':'10','autocomplete':'false'}
            if c.get('proximity'): p['proximity']=f"{c['proximity'][0]},{c['proximity'][1]}"
            p.update(c.get('request_params') or {})
            try:
                d=json.load(urllib.request.urlopen("http://127.0.0.1:"+__import__("os").environ.get("IDENT_PORT","8798")+"/v2/forward?"+urllib.parse.urlencode(p),timeout=120))
                m=d["metadata"]
                # the whole answer but for the metadata, as a digest
                body=json.dumps(d["features"],sort_keys=True,ensure_ascii=False)
                out[c["id"]]={"digest":hashlib.sha256(body.encode()).hexdigest(),"n":len(d["features"]),"reads":sum(v[0] for v in m["storage"].values()),"bytes":sum(v[1] for v in m["storage"].values()),"rounds":m["rounds"],"pass_reads":m["pass_reads"],"storage":m["storage"]}
            except Exception as e: out[c["id"]]={"error":str(e)[:80]}
        json.dump(out,open(f"{OUT}/{sys.argv[2]}-{s}.json","w"))
        ok=[v for v in out.values() if "reads" in v]
        print(f"{s:36s} n={len(out)} errors={len(out)-len(ok)} reads p50/p95 {q([v['reads'] for v in ok],.5)}/{q([v['reads'] for v in ok],.95)} rounds p50/p95 {q([v['rounds'] for v in ok],.5)}/{q([v['rounds'] for v in ok],.95)}",flush=True)
else:
    for s in SETS:
        a=json.load(open(f"{OUT}/{sys.argv[2]}-{s}.json")); b=json.load(open(f"{OUT}/{sys.argv[3]}-{s}.json"))
        diff=[k for k in a if a[k].get("digest")!=b[k].get("digest")]
        up=[k for k in a if "reads" in a[k] and "reads" in b[k] and b[k]["reads"]>a[k]["reads"]]
        down=[k for k in a if "reads" in a[k] and "reads" in b[k] and b[k]["reads"]<a[k]["reads"]]
        ra=[v["rounds"] for v in a.values() if "rounds" in v]; rb=[v["rounds"] for v in b.values() if "rounds" in v]
        rda=[v["reads"] for v in a.values() if "reads" in v]; rdb=[v["reads"] for v in b.values() if "reads" in v]
        print(f"{s:36s} answers differ {len(diff)} | reads up in {len(up)} cases, down in {len(down)}; total {sum(rda)} -> {sum(rdb)}; p50/p95 {q(rda,.5)}/{q(rda,.95)} -> {q(rdb,.5)}/{q(rdb,.95)} | rounds p50/p95 {q(ra,.5)}/{q(ra,.95)} -> {q(rb,.5)}/{q(rb,.95)}, mean {sum(ra)/len(ra):.2f} -> {sum(rb)/len(rb):.2f}")
        if diff[:3]: print("   differ:",diff[:3])
        if up[:3]: print("   reads up:",[(k,a[k]["reads"],b[k]["reads"],a[k]["storage"],b[k]["storage"]) for k in up[:2]])
