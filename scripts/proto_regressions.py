"""Replay the same public fixtures on a staged world index and the V2 host."""

import sys
import unicodedata
from dataclasses import dataclass
from http.client import HTTPException
from urllib.parse import urlencode

from scripts.proto_monitor import check, fetch, valid_origin
from scripts.proto_trial_checks import km


@dataclass(frozen=True)
class Case:
    label: str
    params: dict
    layer: str
    country: str
    name: str
    # Latitude, longitude and tolerance in km. A label alone can match a namesake.
    near: tuple[float, float, float]
    number: str = ""
    suggest: bool = False
    advisory: bool = False


CASES = (
    Case("accent_prefix", dict(q="São Pau", types="locality"),
         "division", "BR", "São Paulo", (-23.55, -46.63, 10), suggest=True),
    Case("japanese_bbox", dict(q="東京", types="locality", bbox="139,35,140,36"),
         "division", "JP", "東京", (35.677, 139.764, 20)),
    Case("locality", dict(q="Cape Town", types="locality"),
         "division", "ZA", "Cape Town", (-33.93, 18.42, 10)),
    Case("street", dict(q="Unter den Linden Berlin", layer="street"),
         "street", "DE", "Unter den Linden", (52.517, 13.39, 2)),
    Case("number_first", dict(q="1600 Pennsylvania Avenue NW Washington DC", layer="address"),
         "address", "US", "Pennsylvania", (38.8977, -77.0365, 0.3), number="1600"),
    Case("number_marker", dict(q="信義路五段7號, 臺北市, TW", layer="address"),
         "address", "TW", "信義路五段", (25.0334, 121.565, 0.3), number="7號"),
    Case("poi_bbox", dict(q="Sydney Opera House", layer="poi", bbox="151.20,-33.86,151.23,-33.85"),
         "poi", "AU", "Sydney Opera House", (-33.8568, 151.2153, 0.4)),
    Case("excluded_bbox", dict(q="Cambridge", types="locality", bbox="0,0,0.1,0.1"),
         "empty", "", "", (0, 0, 0)),
    Case("opera_house", dict(q="Sydney Opera House", layer="poi"),
         "poi", "AU", "Sydney Opera House", (-33.8568, 151.2153, 0.4)),
    Case("eiffel", dict(q="Tour Eiffel Paris", layer="poi"),
         "poi", "FR", "Tour Eiffel", (48.8584, 2.2945, 0.4)),
    Case("eiffel_building", dict(q="Eiffel Tower"),
         "building", "FR", "Tour Eiffel", (48.8584, 2.2945, 0.4)),
    # The English alias belongs to the building. Track the POI-only gap.
    Case("eiffel_english_poi", dict(q="Eiffel Tower", layer="poi"),
         "poi", "FR", "Eiffel Tower", (48.8584, 2.2945, 0.4), advisory=True),
)


def matches(case, features):
    if case.layer == "empty":
        return features == []
    if len(features) != 1:
        return False
    feature = features[0]
    hit = feature["properties"]["geocoding"]
    lat, lon, tolerance = case.near
    x, y = feature["geometry"]["coordinates"][:2]
    name = hit["street" if case.number else "name"]
    return (
        feature["geometry"]["type"] == "Point"
        and -180 <= x <= 180 and -90 <= y <= 90
        and km(lat, lon, y, x) <= tolerance
        and hit["layer"] == case.layer
        and hit["country_code"] == case.country
        and case.name.casefold() in name.casefold()
        and (not case.number or unicodedata.normalize("NFKC", hit["housenumber"]) == case.number)
    )


def run(origin, get=fetch, cases=CASES):
    if not valid_origin(origin):
        print("invalid_origin")
        return 1
    base = origin.rstrip("/")
    try:
        status, headers, body = get(base + "/health")
        if status != 200:
            raise ValueError
        version, _ = check("health", headers, body)
    except (OSError, HTTPException, LookupError, ValueError, TypeError, RecursionError):
        print("health_failed")
        return 1

    failed = False
    for case in cases:
        route = "autocomplete" if case.suggest else "search"
        path = f"/v2/{route}?" + urlencode(dict(case.params, limit=1))
        try:
            status, headers, body = get(base + path)
            if status != 200:
                raise ValueError
            reads = int(headers["X-Storage-Reads"])
            if (headers["X-Data-Version"] != version or body["geocoding"]["data_version"] != version
                    or body["type"] != "FeatureCollection" or not isinstance(body["features"], list)
                    or body["geocoding"]["mode"] != ("suggest" if case.suggest else "search")
                    or reads < 0 or (case.suggest and reads != 1)):
                raise ValueError
            correct = matches(case, body["features"])
        except (OSError, HTTPException, LookupError, ValueError, TypeError, AttributeError,
                OverflowError, RecursionError):
            print(case.label, "request_or_contract_failure")
            failed = True
            continue
        result = "ok" if correct else "known_miss" if case.advisory else "regression"
        failed |= result == "regression"
        print(case.label, result, f"logical_reads={reads}", flush=True)
    return int(failed)


if __name__ == "__main__":
    sys.exit(run(sys.argv[1]))
