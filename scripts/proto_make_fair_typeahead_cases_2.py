"""Builds benchmarks/typeahead-fair-cases-v2.json: a second fair set, drawn after the first had been looked at.

Nothing is tuned on it. Chosen by open measures again, and so that nothing repeats the first set:
  towns     the largest town (GeoNames cities15000.txt, by population) of each of the 100 most populous countries
            that is not in the first set
  places    landmarks with 55 to 77 Wikipedia language links (Wikidata), at most 12 of one class, 60 cases
  airports  the busiest by passengers a year (Wikidata P3872, the largest figure stated; one planned airport's
            capacity of 120 million left out), 40 cases
Each name gets one beginning by the first set's rule (short / half / nearly whole, by a hash of the name).
Usage: proto_make_fair_typeahead_cases_2.py <countryInfo.txt> <cities15000.txt> <landmarks2.json> <airports.json> <first-set.json> <out.json>
"""
import sys, json, hashlib, unicodedata, math, collections
country_file, city_file, landmark_file, airport_file, first_file, out = sys.argv[1:7]
def plain(text):
    text = text.replace("ß", "ss").replace("ø", "o").replace("đ", "d").replace("ı", "i").replace("ł", "l")
    return "".join(ch for ch in unicodedata.normalize("NFD", text) if not unicodedata.combining(ch)).lower()
STYLES = ["short", "half", "nearly whole"]
def beginning(name):
    typed = plain(name); style = STYLES[int(hashlib.sha256(name.encode()).hexdigest(), 16) % 3]
    letters = len(typed)
    if style == "short": cut = 4 if letters >= 8 else 3
    elif style == "half": cut = max(3, math.ceil(letters / 2))
    else:
        words = typed.split(" ")
        cut = len(words[0]) + 3 if len(words) > 1 and len(words[1]) > 2 else max(4, letters - 2)
    if cut >= letters: cut = letters - 1
    text = typed[:cut].rstrip()
    return (style, text) if len(text) >= 3 and text != typed else None
first = json.load(open(first_file, encoding="utf-8"))["cases"]
taken = {plain(c["name"]) for c in first} | {c["query"] for c in first}
cases = []
countries = []
for line in open(country_file, encoding="utf-8"):
    if line.startswith("#"): continue
    p = line.rstrip("\n").split("\t")
    if len(p) > 7 and p[7].isdigit(): countries.append((int(p[7]), p[0]))
wanted = [iso for _, iso in sorted(countries, reverse=True)[:100]]
by_country = collections.defaultdict(list)
for line in open(city_file, encoding="utf-8"):
    p = line.rstrip("\n").split("\t")
    if p[7] in ("PPLX", "PPLH", "PPLQ", "PPLW") or not p[14].isdigit(): continue
    by_country[p[8]].append((int(p[14]), p))
for iso in wanted:
    for population, p in sorted(by_country[iso], key=lambda x: (-x[0], x[1][0])):
        made = beginning(p[1])
        if not made or plain(p[1]) in taken or made[1] in taken: continue
        taken.add(plain(p[1]))
        names = sorted({p[1], p[2]} | {x for x in p[3].split(",") if x and not x.startswith("http")})
        cases.append({"id": f"fair2:town:{p[0]}", "group": "town", "style": made[0], "query": made[1], "name": p[1], "names": names,
                      "measure": {"population": population}, "country": iso, "lat": float(p[4]), "lon": float(p[5]), "tolerance_km": 50.0})
        break
for group, path, limit, measure, tolerance in (("place", landmark_file, 60, "links", 5.0), ("airport", airport_file, 40, "passengers", 10.0)):
    made_count = 0
    for x in json.load(open(path, encoding="utf-8")):
        if made_count >= limit: break
        if group == "airport" and x["passengers"] > 115_000_000: continue
        made = beginning(x["name"])
        if not made or plain(x["name"]) in taken: continue
        taken.add(plain(x["name"])); made_count += 1
        cases.append({"id": f"fair2:{group}:{x['qid']}", "group": group, "style": made[0], "query": made[1], "name": x["name"],
                      "names": sorted(set(x["labels"]) | {x["name"]}),
                      "measure": {"wikipedia_language_links" if group == "place" else "passengers_a_year": x[measure]},
                      "lat": x["lat"], "lon": x["lon"], "tolerance_km": tolerance})
json.dump({"schema": "typeahead-fair-cases-v1", "description": __doc__.split("Usage")[0].strip(), "cases": cases},
          open(out, "w"), ensure_ascii=False, indent=1)
print(len(cases), collections.Counter(c["group"] for c in cases), collections.Counter(c["style"] for c in cases))
