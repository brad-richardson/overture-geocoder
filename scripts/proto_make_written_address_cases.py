"""Builds benchmarks/written-address-cases-v1.json: real addresses outside the US, each written one way people write it.

Every address is first asked for as the data stores it (street, number, town); only those that are found that way
are kept, so a failure is a failure of the written form and not of the data. Each kept address then gets one rule.

Input: a sample of Overture addresses (id, country, street, number, unit, postcode, postal_city, levels, lon, lat),
the stamped road streets for the UK (Overture has no UK addresses), and a running prototype server for the check.
Scored by scripts/proto_score_written.py. Held-out part: sha256(id) % 10 < 3.
"""
import csv, json, random, re, sys, unicodedata, collections, hashlib, urllib.parse, urllib.request
SAMPLE, STREETS, SERVER, OUT = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
random.seed(2026122202)
PER_COUNTRY = 40
AFTER = {"DE", "ES", "IT", "NL", "BR", "MX"}          # house number after the street
COUNTRY_NAME = {"DE": "Deutschland", "FR": "France", "ES": "España", "IT": "Italia", "NL": "Nederland", "BR": "Brasil",
                "MX": "México", "JP": "日本", "AU": "Australia", "GB": "UK"}
ABBREV = {
 "DE": {"straße": "Str.", "platz": "Pl."},
 "FR": {"avenue": "Av.", "boulevard": "Bd", "place": "Pl.", "chemin": "Ch.", "route": "Rte", "impasse": "Imp.", "allée": "All."},
 "ES": {"calle": "C/", "avenida": "Av.", "plaza": "Pza.", "carretera": "Ctra.", "paseo": "Pso."},
 "IT": {"piazza": "P.zza", "corso": "C.so", "viale": "V.le", "largo": "L.go", "via": "V."},
 "NL": {"straat": "str."},
 "BR": {"rua": "R.", "avenida": "Av.", "travessa": "Tv.", "alameda": "Al.", "rodovia": "Rod.", "estrada": "Estr."},
 "MX": {"calle": "C.", "avenida": "Av.", "boulevard": "Blvd.", "privada": "Priv.", "andador": "And.", "cerrada": "Cda."},
 "AU": {"road": "Rd", "street": "St", "avenue": "Ave", "drive": "Dr", "court": "Ct", "place": "Pl", "crescent": "Cres",
        "parade": "Pde", "highway": "Hwy", "lane": "Ln", "close": "Cl", "terrace": "Tce"},
 "GB": {"road": "Rd", "street": "St", "avenue": "Ave", "lane": "Ln", "close": "Cl", "drive": "Dr", "gardens": "Gdns",
        "crescent": "Cres", "place": "Pl"},
}
OMIT = {"ES": {"calle"}, "MX": {"calle"}, "BR": {"rua"}}
SAINT = {"FR": {"saint": "St", "sainte": "Ste"}, "ES": {"san": "S.", "santa": "Sta."}, "MX": {"san": "S.", "santa": "Sta."},
         "IT": {"san": "S.", "santa": "S.", "santo": "S."}, "BR": {"são": "S.", "sao": "S.", "santa": "Sta.", "santo": "Sto."},
         "DE": {"sankt": "St."}, "NL": {"sint": "St."}, "AU": {"st": "Saint", "saint": "St"}, "GB": {"st": "Saint", "saint": "St"}}
SMALL = {"de", "da", "do", "dos", "das", "del", "la", "las", "los", "el", "di", "della", "du", "des", "le", "les", "van", "der", "den", "e", "y", "d", "l"}

def title(text):
    if not text.isupper(): return text
    words = re.split(r"(\s+|-|')", text.lower())
    return "".join(w if (i and w in SMALL) or not w.strip() else w[:1].upper() + w[1:] for i, w in enumerate(words))
def strip_accents(text):
    text = text.replace("ß", "ss")
    return "".join(ch for ch in unicodedata.normalize("NFD", text) if not unicodedata.combining(ch))
def umlauts(text):
    for a, b in (("ä", "ae"), ("ö", "oe"), ("ü", "ue"), ("Ä", "Ae"), ("Ö", "Oe"), ("Ü", "Ue"), ("ß", "ss")): text = text.replace(a, b)
    return text
def swap_words(text, table):
    """Replace whole words (and, for German and Dutch, word endings) by the table's short forms."""
    out, changed = [], False
    for word in text.split(" "):
        low = word.lower()
        if low in table: out.append(table[low]); changed = True; continue
        hit = next((k for k in table if k in ("straße", "straat", "platz") and low.endswith(k) and len(low) > len(k)), None)
        if hit: out.append(word[:len(word) - len(hit)] + table[hit].lower()); changed = True
        else: out.append(word)
    return " ".join(out) if changed else None
def saint_swap(text, table):
    parts = re.split(r"([ -])", text); changed = False
    for i, word in enumerate(parts):
        if word.lower() in table and i + 2 < len(parts): parts[i] = table[word.lower()]; changed = True
    return "".join(parts) if changed else None
def ask(q):
    url = SERVER + "/v2/forward?" + urllib.parse.urlencode({"q": q, "limit": "5", "autocomplete": "false"})
    with urllib.request.urlopen(url, timeout=60) as response: return json.load(response)["features"]
def fullwidth(text): return "".join(chr(ord(ch) + 0xFEE0) if ch.isdigit() else "－" if ch == "-" else ch for ch in text)
KANJI = "〇一二三四五六七八九"

def line(country, street, number, town, after=None, sep=", "):
    after = (country in AFTER) if after is None else after
    return (f"{street} {number}" if after else f"{number} {street}") + (sep + town if town else "")

# ---- candidates ---------------------------------------------------------
rows = collections.defaultdict(list)
with open(SAMPLE, encoding="utf-8") as f:
    for r in csv.DictReader(f, delimiter="\t"):
        levels = [x["value"] for x in json.loads(r["levels"] or "[]") if x and x.get("value")]
        r["town"] = re.sub(r",\s*(Stadt|Hansestadt|Landeshauptstadt|Universitätsstadt|Kreisstadt|Markt|Flecken)$", "", levels[-1]) if levels else r["postal_city"]
        r["region"] = levels[0] if len(levels) > 1 else ""
        if not r["town"] or len(r["street"]) < 3 or "(" in r["number"] or "（" in r["street"]: continue
        if r["country"] == "BR" and not r["number"].isdigit(): continue
        rows[r["country"]].append(r)
uk = []
with open(STREETS, encoding="utf-8") as f:
    for text in f:
        p = text.rstrip("\n").split("\t")
        if len(p) > 9 and p[6] == "GB" and p[4] and p[3] in ("residential", "tertiary", "secondary", "unclassified") and not re.search(r"\d", p[1]) and len(p[1].split()) >= 2:
            if random.random() < 0.004: uk.append(p)

def rules_for(r):
    """(kind, written query) for every rule that applies to this address; None when it changes nothing."""
    c = r["country"]; street = title(r["street"]); town = title(r["town"]); number = r["number"]; out = {}
    plain = line(c, street, number, town)
    out["lower_case_no_comma"] = line(c, street, number, town, sep=" ").lower()
    out["number_other_side"] = line(c, street, number, town, after=c not in AFTER)
    out["with_country"] = plain + ", " + COUNTRY_NAME[c]
    bare = strip_accents(plain)
    if bare != plain: out["no_accents"] = bare
    if c == "DE" and umlauts(plain) != plain and umlauts(plain) != bare: out["umlaut_as_ae_oe_ue"] = umlauts(plain)
    short = swap_words(street, ABBREV.get(c, {}))
    if short: out["street_type_short"] = line(c, short, number, town)
    first = street.split(" ")[0].lower()
    if first in OMIT.get(c, ()) and len(street.split(" ")) > 1: out["street_type_left_out"] = line(c, street.split(" ", 1)[1], number, town)
    for what, value in (("street", street), ("town", town)):
        swapped = saint_swap(value, SAINT.get(c, {}))
        if swapped:
            out["saint_short_or_long"] = line(c, swapped if what == "street" else street, number, town if what == "street" else swapped); break
    if r["postcode"]:
        out["postcode_no_town"] = line(c, street, number, r["postcode"])
        out["postcode_and_town"] = line(c, street, number, f"{town} {r['postcode']}" if c in ("AU", "BR", "MX") else f"{r['postcode']} {town}")
        if c == "NL" and re.fullmatch(r"\d{4}[A-Z]{2}", r["postcode"]): out["postcode_and_town"] = line(c, street, number, f"{r['postcode'][:4]} {r['postcode'][4:]} {town}")
    if r["unit"]:
        unit = r["unit"]
        if c == "AU":
            digits = re.sub(r"^\D+", "", unit)
            out["unit"] = random.choice([f"{digits}/{number} {street}, {town}", f"{title(unit)}, {number} {street}, {town}", f"{title(unit)} {number} {street} {town}"]) if digits else None
        elif c == "IT": out["unit"] = line(c, street, random.choice([f"{number}/{unit}", f"{number}{unit}", f"{number} {unit}"]), town)
        elif c == "ES": out["unit"] = line(c, street, random.choice([f"{number} {unit}", f"{number}-{unit}", f"{number}{unit}"]), town)
        elif c == "DE": out["unit"] = line(c, street, random.choice([f"{number} {unit}", f"{number}{unit}", f"{number}/{unit}"]), town)
    m = re.fullmatch(r"(\d+)\s*-?\s*([A-Za-z]{1,6})", number)
    if m and c in ("FR", "DE", "NL", "MX", "AU"):
        digits, letters = m.groups()
        forms = [f"{digits} {letters}", f"{digits}{letters}", f"{digits}-{letters}"]
        if c == "FR" and letters.lower() in ("bis", "ter", "quater"):
            forms = [f"{digits} {letters.lower()}", f"{digits} {letters.upper()}", f"{digits}{letters[0].upper()}", f"{digits} {letters[0].lower()}"]
        forms = [x for x in forms if x != number]
        out["number_suffix_bis_ter_letter"] = line(c, street, random.choice(forms), town)
    if c == "JP":
        region = r["region"]; out = {}
        out["jp_joined_large_to_small"] = f"{region}{town}{street}{number}"
        out["jp_full_width_digits"] = f"{region}{town}{street}{fullwidth(number)}"
        parts = number.split("-")
        if len(parts) == 2 and all(x.isdigit() for x in parts):
            out["jp_banchi_go"] = f"{region}{town}{street}{parts[0]}番地{parts[1]}"
            out["jp_no_prefecture"] = f"{town}{street}{number}"
            out["jp_spaces_small_to_large"] = f"{street}{number} {town} {region}"
        m = re.search(r"([一二三四五六七八九])丁目", street)
        if m: out["jp_chome_digit"] = f"{region}{town}{street.replace(m.group(0), str(KANJI.index(m.group(1))) + '丁目')}{number}"
    return {k: v for k, v in out.items() if v}

def control_ok(r):
    c = r["country"]; queries = [line(c, r["street"], r["number"], r["town"], sep=" ")]
    if c == "JP": queries.append(f"{r['number']} {r['street']} {r['town']}")
    for q in queries:
        try: top = ask(q)[:1]
        except Exception: return False
        if top and top[0]["id"] == r["id"]: return True
    return False

cases, report = [], collections.OrderedDict()
for country in ("DE", "FR", "GB", "ES", "IT", "NL", "BR", "MX", "JP", "AU"):
    if country == "GB":
        random.shuffle(uk); made = collections.Counter(); tried = kept = 0
        for p in uk:
            if sum(made.values()) >= PER_COUNTRY: break
            tried += 1
            street, town = p[1], p[4]
            try: top = ask(f"{street} {town}")[:1]
            except Exception: continue
            if not (top and top[0]["id"] == p[0]): continue
            kept += 1
            number = random.randint(1, 60)
            options = {"lower_case_no_comma": f"{street} {town}".lower(), "with_country": f"{street}, {town}, UK",
                       "house_number_street_only_data": f"{number} {street}, {town}"}
            short = swap_words(street, ABBREV["GB"])
            if short: options["street_type_short"] = f"{short}, {town}"
            for what, value in (("street", street), ("town", town)):
                swapped = saint_swap(value, SAINT["GB"]) if what == "street" else (re.sub(r"^St\.? ", "Saint ", value) if re.match(r"St\.? ", value) else None)
                if swapped: options["saint_short_or_long"] = f"{swapped if what == 'street' else street}, {town if what == 'street' else swapped}"; break
            kind = min(options, key=lambda k: (made[k], random.random()))
            if made[kind] >= 10: continue
            made[kind] += 1
            cases.append({"id": f"written:GB:{kind}:{p[0]}", "kind": "place", "query_style": kind, "query": options[kind],
                          "expected_gers_id": p[0], "expected_name": street, "expected_feature_type": "street",
                          "expected_lat": float(p[8]), "expected_lon": float(p[9]), "tolerance_km": 1.0,
                          "strata": {"country": "GB", "town": town, "stored": f"{street} | {town}"}})
        report[country] = {"asked as stored": tried, "found as stored": kept, "cases": dict(made)}
        continue
    pool = rows[country]; random.shuffle(pool); made = collections.Counter(); tried = kept = 0; used = set()
    # the kinds this country's sample can make at all, so the 40 are spread over them
    possible = collections.Counter(k for r in pool[:3000] for k in rules_for(r))
    quota = max(3, -(-PER_COUNTRY // max(1, len(possible))))
    rare_first = sorted(pool[:6000], key=lambda r: min((possible[k] for k in rules_for(r)), default=10**9))
    for r in rare_first:
        if sum(made.values()) >= PER_COUNTRY or tried >= 600: break
        options = {k: v for k, v in rules_for(r).items() if made[k] < quota}
        if not options or r["id"] in used: continue
        tried += 1
        if not control_ok(r): continue
        kept += 1; used.add(r["id"])
        kind = min(options, key=lambda k: (made[k], possible[k], random.random()))
        made[kind] += 1
        cases.append({"id": f"written:{country}:{kind}:{r['id']}", "kind": "place", "query_style": kind, "query": options[kind],
                      "expected_gers_id": r["id"], "expected_name": line(country, r["street"], r["number"], ""),
                      "expected_feature_type": "address", "expected_lat": float(r["lat"]), "expected_lon": float(r["lon"]),
                      "tolerance_km": 0.05, "house_number": r["number"],
                      "strata": {"country": country, "town": r["town"],
                                 "stored": " | ".join([r["street"], r["number"], r["unit"], r["postcode"], r["town"], r["region"]])}})
    report[country] = {"asked as stored": tried, "found as stored": kept, "cases": dict(made)}
json.dump({"schema": "benchmark-v2-forward-cases-v1",
           "description": "Real addresses in 10 countries outside the US, each found when written as the data stores it, then written one other way people write it (short street types, saint, missing accents, number on the other side, postcode with or without the town, units, bis/ter). UK: streets, since Overture has no UK addresses. Scored by scripts/proto_score_written.py. Held-out part: sha256(id) % 10 < 3.",
           "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
held = lambda cid: int(hashlib.sha256(cid.encode()).hexdigest(), 16) % 10 < 3
print(len(cases), "cases; held out", sum(held(c["id"]) for c in cases))
for country, line_ in report.items(): print(country, json.dumps(line_, ensure_ascii=False))
for c in random.sample(cases, 30): print("  ", c["query_style"], "|", c["query"], " <=", c["strata"]["stored"])
