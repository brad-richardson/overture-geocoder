"""Builds benchmarks/split-joined-street-cases-v1.json: a real street in a real town, asked for with its name split
where the data writes one word ("Karolinger straße" for "Karolingerstraße") or joined where the data writes two
("Berlinerstraße" for "Berliner Straße"), in the Netherlands, Germany, Denmark, Norway and Finland.

Every case has a trap: the same town has another street that begins the same way and ends otherwise
("Karolingerweg"), so that an answer by the first part alone is as likely wrong as right. The right answer is the
street asked for, as a street, in that town. Scored by name and distance, as the missing-house-number set is.
Drawn from the address streets of the December 2026 build (release 2026-12-16.0); nothing is picked by hand, and the search is not consulted.
"""
from pathlib import Path
import collections, hashlib, json, math, random

SOURCE = "/mnt/share/overture-local/proto/address-streets.stamped.tsv"
OUT = Path(__file__).resolve().parents[1] / "benchmarks/split-joined-street-cases-v1.json"
random.seed(2026122401)
# country: (street words that end a name, cases with the name split, cases with it joined)
COUNTRIES = {
    "NL": (["straat", "weg", "laan", "plein", "gracht", "kade", "dijk", "singel", "steeg", "pad", "hof", "dreef"], 30, 10),
    "DE": (["straße", "strasse", "weg", "platz", "allee", "gasse", "ring", "damm", "ufer"], 30, 50),
    "DK": (["vej", "gade", "allé", "plads", "stræde", "vænget"], 20, 10),
    "NO": (["veien", "vegen", "gata", "gaten", "gate", "vei", "plass"], 20, 5),
    "FI": (["katu", "tie", "kuja", "polku", "kaari"], 20, 5),
}


def km(a, b, c, d):
    x = math.radians(d - b) * math.cos(math.radians((a + c) / 2))
    return 6371 * math.hypot(x, math.radians(c - a))


# (country, town) -> name -> [(lat, lon)]
towns = collections.defaultdict(lambda: collections.defaultdict(list))
with open(SOURCE, encoding="utf-8") as f:
    for line in f:
        p = line.rstrip("\n").split("\t")
        if len(p) < 13 or p[6] not in COUNTRIES or not p[4].strip() or not p[1].strip():
            continue
        towns[(p[6], p[4].strip())][p[1].strip()].append((float(p[8]), float(p[9])))


def parts(name, endings):
    """(first part, ending, style) if the name is one word ending in a street word, or two words whose second is one."""
    words = name.split()
    low = name.lower()
    if len(words) == 1 and name.isalpha():
        for ending in sorted(endings, key=len, reverse=True):
            if low.endswith(ending) and len(low) - len(ending) >= 4:
                return name[: len(name) - len(ending)], ending, "split"
    if len(words) == 2 and words[1].lower() in endings and words[0].isalpha() and len(words[0]) >= 4:
        return words[0], words[1].lower(), "joined"
    return None


candidates = collections.defaultdict(list)  # (country, style) -> cases
for (country, town), names in sorted(towns.items()):
    endings = COUNTRIES[country][0]
    by_stem = collections.defaultdict(list)  # (stem lowered, style) -> [(name, ending)]
    for name in sorted(names):
        found = parts(name, endings)
        if found:
            by_stem[(found[0].lower(), found[2])].append((name, found[0], found[1]))
    for (stem, style), group in sorted(by_stem.items()):
        if len({ending for _, _, ending in group}) < 2:
            continue  # no trap in this town
        name, first, ending = random.choice(group)
        points = names[name]
        lat = sum(point[0] for point in points) / len(points)
        lon = sum(point[1] for point in points) / len(points)
        spread = max(km(lat, lon, point[0], point[1]) for point in points)
        if spread > 5:
            continue
        typed = f"{first} {ending}" if style == "split" else f"{first}{ending}"
        trap = sorted(other for other, _, _ in group if other != name)[0]
        candidates[(country, style)].append({
            "id": f"split-joined:{country}:{hashlib.sha256((name + '|' + town + '|' + style).encode()).hexdigest()[:16]}",
            "kind": "place", "query_style": style, "query": f"{typed} {town}",
            "expected_name": name, "expected_feature_type": "street",
            "expected_lat": round(lat, 7), "expected_lon": round(lon, 7),
            "tolerance_km": round(max(0.5, spread + 0.3), 2),
            "strata": {"country": country, "town": town, "trap": trap},
        })

cases = []
for country, (_, split, joined) in COUNTRIES.items():
    for style, wanted in (("split", split), ("joined", joined)):
        pool = candidates[(country, style)]
        random.shuffle(pool)
        cases.extend(pool[:wanted])
        print(f"{country} {style}: {min(wanted, len(pool))} of {len(pool)} candidates")
json.dump({"schema": "benchmark-v2-forward-cases-v1",
           "description": "A real street in a real town, its name typed split where the data writes one word or joined "
                          "where the data writes two; five countries; each town also has a street that begins the same "
                          "way and ends otherwise. The right answer is that street, as a street. Name-and-distance scored. "
                          "Held-out part: sha256(id) % 10 < 3.",
           "cases": cases}, open(OUT, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(len(cases), "cases")
