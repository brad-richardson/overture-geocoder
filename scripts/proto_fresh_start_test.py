"""Fresh-start test of the prototype Worker.
usage: fresh.py reload <n> <out.jsonl>      n sequential requests that reload the tables in place
       fresh.py burst <parallel> <sequential> <out.jsonl> <label>   after a deploy: requests at once, then one by one"""
import json,sys,time,urllib.request,urllib.error,urllib.parse,concurrent.futures
U="https://geocoder-v2-proto.bradr.workers.dev/v2/forward?"
def ask(extra):
    p={"q":"paris","limit":"1","cache":"0",**extra}; t=time.time()
    try:
        r=urllib.request.urlopen(urllib.request.Request(U+urllib.parse.urlencode(p),headers={"User-Agent":"proto-eval"}),timeout=60); body=r.read(); h=r.headers; status=r.status
    except urllib.error.HTTPError as e: body=e.read(); h=e.headers; status=e.code
    except Exception as e: return {"status":None,"error":str(e)[:120],"client_ms":int((time.time()-t)*1000)}
    row={"status":status,"client_ms":int((time.time()-t)*1000),"cold":h.get("X-Cold"),"tables_ms":h.get("X-Tables-Ms"),"query_ms":h.get("X-Query-Ms"),"memory_mb":h.get("X-Memory-Mb"),"retries":h.get("X-Load-Retries"),"unavailable":h.get("X-Unavailable"),"type":h.get("Content-Type"),"at":time.strftime("%H:%M:%S",time.gmtime())}
    if status!=200: row["body"]=body[:300].decode("utf-8","replace")
    return row
out=open(sys.argv[-2] if sys.argv[1]=="burst" else sys.argv[3],"a")
if sys.argv[1]=="reload":
    for i in range(int(sys.argv[2])):
        row=ask({"fresh":"1"}); row["mode"]="reload"; out.write(json.dumps(row)+"\n"); out.flush(); time.sleep(0.55)
else:
    par,seq,label=int(sys.argv[2]),int(sys.argv[3]),sys.argv[5]
    with concurrent.futures.ThreadPoolExecutor(par) as ex: rows=list(ex.map(lambda i:ask({}),range(par)))
    for r in rows: r["mode"]="burst"
    for i in range(seq):
        time.sleep(0.3); r=ask({}); r["mode"]="after"; rows.append(r)
    for r in rows: r["label"]=label; out.write(json.dumps(r)+"\n")
    print(label,"statuses",[r["status"] for r in rows],"cold",sum(1 for r in rows if r.get("cold")=="1"),"memory",[r.get("memory_mb") for r in rows if r.get("cold")=="1"],"tables_ms",[r.get("tables_ms") for r in rows if r.get("cold")=="1"])
