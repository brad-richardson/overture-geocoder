"""Builds benchmarks/numbered-street-address-cases-v1.json: addresses on numbered streets, written as people write them."""
from pathlib import Path
import re, json, random, mmap, collections, hashlib
P="/mnt/share/overture-local/proto/"
random.seed(20261222)
ONES="first second third fourth fifth sixth seventh eighth ninth tenth eleventh twelfth thirteenth fourteenth fifteenth sixteenth seventeenth eighteenth nineteenth".split()
TENS=["twenty","thirty","forty","fifty","sixty","seventy","eighty","ninety"]; TENTH=["twentieth","thirtieth","fortieth","fiftieth","sixtieth","seventieth","eightieth","ninetieth"]
TYPES={"ST":"Street","STREET":"Street","AVE":"Avenue","AVENUE":"Avenue","AV":"Avenue","RD":"Road","ROAD":"Road","PL":"Place","PLACE":"Place","DR":"Drive","DRIVE":"Drive","CT":"Court","COURT":"Court","TER":"Terrace","TERRACE":"Terrace","LN":"Lane","LANE":"Lane","WAY":"Way"}
DIRS={"N":"North","S":"South","E":"East","W":"West","NE":"NE","NW":"NW","SE":"SE","SW":"SW","NORTH":"North","SOUTH":"South","EAST":"East","WEST":"West","NORTHEAST":"NE","NORTHWEST":"NW","SOUTHEAST":"SE","SOUTHWEST":"SW"}
def word_to_n(w):
    w=w.lower().replace("-"," ").split()
    if len(w)==1:
        if w[0] in ONES: return ONES.index(w[0])+1
        if w[0] in TENTH: return (TENTH.index(w[0])+2)*10
    if len(w)==2 and w[0] in TENS and w[1] in ONES[:9]: return (TENS.index(w[0])+2)*10+ONES.index(w[1])+1
def n_word(n):
    if n<=19: return ONES[n-1].title()
    if n%10==0: return TENTH[n//10-2].title()
    return TENS[n//10-2].title()+"-"+ONES[n%10-1].title()
def n_end(n):
    e="th" if 11<=n%100<=13 else {1:"st",2:"nd",3:"rd"}.get(n%10,"th"); return f"{n}{e}"
D="|".join(sorted(DIRS,key=len,reverse=True)); T="|".join(sorted(TYPES,key=len,reverse=True))
pat=re.compile(rf"^(?:({D}) )?(?:(0?\d{{1,3}})(ST|ND|RD|TH)?|((?:(?:TWENTY|THIRTY|FORTY|FIFTY|SIXTY|SEVENTY|EIGHTY|NINETY)[ -])?[A-Z]+)) ({T})(?: ({D}))?$")
CITIES=[("New York","US-NY",60),("San Francisco","US-CA",30),("Miami","US-FL",25),("Phoenix","US-AZ",20),("Seattle","US-WA",20),("Washington","US-DC",20),("Chicago","US-IL",15),("Los Angeles","US-CA",15),("Portland","US-OR",15),("Tulsa","US-OK",10),("Saint Cloud","US-MN",10),("Toledo","US-OH",8),("South Boston","US-MA",12),("Fresno","US-CA",10),("Winston-Salem","US-NC",10),("Calgary","CA-AB",20)]
want={(c.upper(),r):n for c,r,n in CITIES}; pool=collections.defaultdict(list)
with open(P+"address-streets.stamped.tsv",encoding="utf-8") as f:
    for line in f:
        p=line.split("\t")
        if len(p)<13: continue
        key=(p[4].upper().replace("ST. ","SAINT "),p[5])
        if key not in want: continue
        m=pat.match(p[1].upper().strip())
        if not m: continue
        pre,num,end,wordy,typ,post=m.groups()
        if num: n=int(num); stored="padded" if num.startswith("0") and end else "ending" if end else "bare"
        else:
            n=word_to_n(wordy); stored="word"
            if not n: continue
        if not 1<=n<=199: continue
        pool[key].append((p,pre,n,stored,typ,post))
nb=open(P+"index-v8-2026-12-16.0/numbers.bin","rb"); mm=mmap.mmap(nb.fileno(),0,access=mmap.ACCESS_READ)
def rows(ptr):
    _,o,l=ptr.split(":"); raw=mm[int(o,16):int(o,16)+int(l,16)]; at=0; out=[]
    while at<len(raw):
        ln=raw[at]; number=raw[at+1:at+1+ln].decode("utf-8","replace"); at+=1+ln
        ln=raw[at]; unit=raw[at+1:at+1+ln]; at+=1+ln
        lon=int.from_bytes(raw[at:at+4],"little",signed=True)/1e7; lat=int.from_bytes(raw[at+4:at+8],"little",signed=True)/1e7
        gid=raw[at+8:at+24].hex(); at+=24; out.append((number,unit,lat,lon,gid))
    return out
cases=[]; skipped=collections.Counter(); stats=collections.Counter()
for (city,region,count) in CITIES:
    streets=pool[(city.upper(),region)]; random.shuffle(streets); made=0; used=set()
    stats[f"{city}: numbered streets found"]=len(streets)
    for p,pre,n,stored,typ,post in streets:
        if made>=count: break
        rs=rows(p[0]); plain=[r for r in rs if not r[1] and r[0].isdigit()]
        if not plain: skipped["no plain number"]+=1; continue
        r=random.choice(plain)
        if sum(1 for x in rs if x[0]==r[0])>1: skipped[f"{city}: number twice on one street record"]+=1; continue
        if n>99: form="ending"
        elif n<=20: form=random.choice(["word","ending"])
        else: form="word" if random.random()<0.2 else "ending"
        street=" ".join(x for x in [DIRS[pre] if pre else None, n_word(n) if form=="word" else n_end(n), TYPES[typ], DIRS[post] if post else None] if x)
        town=p[4].title() if p[4].isupper() else p[4]
        state=region.split("-")[1]
        tail=random.choice([f", {town}", f", {town}, {state}", f" {town} {state}"])
        q=f"{r[0]} {street}{tail}"
        if q in used: continue
        used.add(q); made+=1
        gid=f"{r[4][:8]}-{r[4][8:12]}-{r[4][12:16]}-{r[4][16:20]}-{r[4][20:]}"
        cases.append({"id":f"numbered:{form}:{gid}","kind":"place","query_style":f"written_{form}","query":q,"expected_name":f"{r[0].upper()} {p[1]}","expected_feature_type":"address","expected_lat":r[2],"expected_lon":r[3],"tolerance_km":0.2,"strata":{"country":region[:2],"town":town,"stored":stored}})
    stats[f"{city}: cases"]=made
json.dump({"schema":"benchmark-v2-forward-cases-v1","description":"Addresses on numbered streets in 16 cities, written the way people write them (Fifth / 5th, the street type in full), whatever form the source stores (5 AVE, 5th Ave, 05TH ST, FIFTH AVE). Name-and-distance scored. Held-out part: sha256(id) % 10 < 3.","cases":cases},open(Path(__file__).resolve().parents[1] / "benchmarks/numbered-street-address-cases-v1.json","w"),ensure_ascii=False,indent=1)
held=lambda cid: int(hashlib.sha256(cid.encode()).hexdigest(),16)%10<3
print(len(cases),"cases; held out",sum(held(c["id"]) for c in cases)); print(dict(stats)); print(dict(skipped))
print(collections.Counter((c["strata"]["stored"],c["query_style"]) for c in cases))
for c in random.sample(cases,10): print("  ",c["query"],"  =>",c["expected_name"])
