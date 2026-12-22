"""Paired live timing: each query asked with the reads together and one after the other, in alternating order.
usage: paired.py <cases.json> <n> <out.json>"""
import json,sys,random,time,urllib.parse,urllib.request
cases=json.load(open(sys.argv[1]))["cases"]; random.seed(23); random.shuffle(cases); cases=cases[:int(sys.argv[2])]
def ask(q,together):
    p={"q":q,"limit":"10","autocomplete":"false","cache":"0","together":together}
    with urllib.request.urlopen(urllib.request.Request("https://geocoder-v2-proto.bradr.workers.dev/v2/forward?"+urllib.parse.urlencode(p),headers={"User-Agent":"proto-eval"}),timeout=60) as r:
        d=json.load(r); h=r.headers
    return {"ms":float(h["X-Query-Ms"]),"reads":int(h["X-Storage-Reads"]),"starts":len({e.split(":")[1] for e in (h.get("X-Read-Log") or "").split(",") if e}),"ids":[f.get("id") for f in d["features"]],"cold":h.get("X-Cold")}
rows=[]
for i,c in enumerate(cases):
    order=["1","0"] if i%2==0 else ["0","1"]; row={"q":c["query"]}
    try:
        for t in order: row[t]=ask(c["query"],t); time.sleep(0.5)
        rows.append(row)
    except Exception as e: print("error",str(e)[:60])
json.dump(rows,open(sys.argv[3],"w"))
q=lambda xs,p: sorted(xs)[min(len(xs)-1,int(len(xs)*p))]
a=[r["0"]["ms"] for r in rows]; b=[r["1"]["ms"] for r in rows]; d=[r["0"]["ms"]-r["1"]["ms"] for r in rows]
print(f"n={len(rows)} one after the other p50/p95 {q(a,.5):.0f}/{q(a,.95):.0f} | together p50/p95 {q(b,.5):.0f}/{q(b,.95):.0f} | saved per query: median {q(d,.5):.0f} ms, mean {sum(d)/len(d):.0f} ms, faster in {sum(1 for x in d if x>0)} of {len(d)} | starts p50 {q([r['0']['starts'] for r in rows],.5)} -> {q([r['1']['starts'] for r in rows],.5)} | reads equal in {sum(1 for r in rows if r['0']['reads']==r['1']['reads'])}, same answers in {sum(1 for r in rows if r['0']['ids']==r['1']['ids'])}")
