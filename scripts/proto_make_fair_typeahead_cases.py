"""Builds benchmarks/typeahead-fair-cases-v1.json: beginnings of the names of well-known countries, towns and places.

What is "well known" is decided by open measures, not by this geocoder's ranking:
  countries  the 40 with the most people (GeoNames countryInfo.txt)
  towns      GeoNames cities15000.txt by population: the first 100, then every 11th of the next 880 (80 more)
  places     the 80 landmarks with the most Wikipedia language links (Wikidata sitelinks, fetched class by class;
             airports left out, their counts are swollen by bot-made articles)
Each name gets one beginning, by a fixed rule chosen by a hash of the name:
  short        the first 3 letters (4 for names of 8 letters or more)
  half         the first half of the name (at least 3 letters)
  nearly whole all but the last 2 letters; for a name of several words, the first word and 2 letters of the next
Typed in lower case without accents. Scored by scripts/proto_run_fair_typeahead.py.
Usage: proto_make_fair_typeahead_cases.py <countryInfo.txt> <cities15000.txt> <landmarks.json> <out.json>
"""
import sys, json, hashlib, unicodedata, math
country_file, city_file, landmark_file, out = sys.argv[1:5]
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
cases = []
countries = []
for line in open(country_file, encoding="utf-8"):
    if line.startswith("#"): continue
    p = line.rstrip("\n").split("\t")
    if len(p) > 7 and p[7].isdigit(): countries.append((int(p[7]), p[0], p[4]))
for population, iso, name in sorted(countries, reverse=True)[:40]:
    made = beginning(name)
    if made: cases.append({"id": f"fair:country:{iso}", "group": "country", "style": made[0], "query": made[1], "name": name,
                           "measure": {"population": population}, "country": iso})
cities = []
for line in open(city_file, encoding="utf-8"):
    p = line.rstrip("\n").split("\t")
    if p[7] in ("PPLX", "PPLH", "PPLQ", "PPLW") or not p[14].isdigit(): continue
    cities.append((int(p[14]), p))
cities.sort(key=lambda x: (-x[0], x[1][0]))
chosen = cities[:100] + cities[100:980:11]
seen = set()
for population, p in chosen:
    name = p[1]; made = beginning(name)
    if not made or plain(name) in seen: continue
    seen.add(plain(name))
    names = sorted({name, p[2]} | {x for x in p[3].split(",") if x and not x.startswith("http")})
    cases.append({"id": f"fair:town:{p[0]}", "group": "town", "style": made[0], "query": made[1], "name": name, "names": names,
                  "measure": {"population": population}, "country": p[8], "lat": float(p[4]), "lon": float(p[5]), "tolerance_km": 50.0})
places = 0
for x in json.load(open(landmark_file, encoding="utf-8")):
    if places >= 80: break
    made = beginning(x["name"])
    if not made: continue
    places += 1
    cases.append({"id": f"fair:place:{x['qid']}", "group": "place", "style": made[0], "query": made[1], "name": x["name"],
                  "names": sorted(set(x["labels"]) | {x["name"]}), "measure": {"wikipedia_language_links": x["links"]},
                  "lat": x["lat"], "lon": x["lon"], "tolerance_km": 5.0})
json.dump({"schema": "typeahead-fair-cases-v1", "description": __doc__.split("Usage")[0].strip(), "cases": cases},
          open(out, "w"), ensure_ascii=False, indent=1)
import collections
print(len(cases), collections.Counter(c["group"] for c in cases), collections.Counter(c["style"] for c in cases))
for c in cases[::9]: print("  ", c["group"], "|", c["query"], "=>", c["name"], c["measure"])
