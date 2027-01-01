"""Give a place the other names of a building that has the same name within 150 m, when the place has none.
usage: join_names.py <buildings.tsv> <places.tsv> <out places.tsv>"""
import sys, math
buildings, places, out = sys.argv[1:4]
ALT, NAME, LAT, LON = 11, 1, 8, 9
by_name = {}
with open(buildings, "rb") as f:
    for line in f:
        fields = line.rstrip(b"\n").split(b"\t")
        if len(fields) < 14 or not fields[ALT]:
            continue
        alts = fields[ALT].split(b"|")
        try: lat, lon = float(fields[LAT]), float(fields[LON])
        except ValueError: continue
        for name in {fields[NAME]} | set(alts):
            if name.strip():
                by_name.setdefault(name.strip().lower(), []).append((lat, lon, fields[NAME], alts))
print("building names with alternates:", len(by_name), file=sys.stderr)
changed = total = 0
with open(places, "rb") as f, open(out, "wb", buffering=1 << 22) as g:
    for line in f:
        total += 1
        head = line.split(b"\t", 2)
        cands = by_name.get(head[1].strip().lower()) if len(head) > 2 else None
        if cands:
            fields = line.rstrip(b"\n").split(b"\t")
            if len(fields) >= 14 and not fields[ALT]:
                try: lat, lon = float(fields[LAT]), float(fields[LON])
                except ValueError: lat = None
                if lat is not None:
                    best = None
                    for blat, blon, primary, alts in cands:
                        d = math.hypot((blat - lat) * 111_000, (blon - lon) * 111_000 * math.cos(math.radians(lat)))
                        if d <= 150 and (best is None or d < best[0]): best = (d, primary, alts)
                    if best:
                        own = fields[NAME].strip().lower()
                        _, primary, alts = best
                        english = alts[0] if alts[0].strip().lower() != own else b""
                        others = []
                        for name in [primary] + alts[1:]:
                            if name.strip() and name.strip().lower() != own and name != english and name not in others:
                                others.append(name)
                        if english or others:
                            fields[ALT] = b"|".join([english] + others)
                            line = b"\t".join(fields) + b"\n"; changed += 1
        g.write(line)
print("places", total, "given names", changed, file=sys.stderr)
