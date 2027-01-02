"""Exercise the published V2 contract without a hosted index or network."""

from copy import deepcopy
from pathlib import Path

from jsonschema import Draft202012Validator
import pytest
import yaml


SPEC = yaml.safe_load((Path(__file__).parents[1] / "docs/api/openapi.yaml").read_text())
ROUTES = SPEC["paths"]
LOOKUP = "/v2/id/{gers_id}"


def response(route):
    return ROUTES[route]["get"]["responses"]["200"]["content"]["application/geo+json"]


def validator(route):
    # Keep local JSON pointers rooted in the document when resolving the schema.
    return Draft202012Validator({"components": SPEC["components"], **response(route)["schema"]})


@pytest.mark.parametrize("route", ROUTES)
def test_examples_and_required_fields(route):
    check = validator(route)
    example = deepcopy(response(route)["example"])
    check.validate(example)
    assert example["geocoding"]["data_version"]
    assert not check.is_valid({**example, "features": None})
    del example["features"][0]["geometry"]
    assert not check.is_valid(example)


@pytest.mark.parametrize("route", ["/v2/search", "/v2/autocomplete"])
def test_forward_results_require_strategy_and_mode(route):
    check = validator(route)
    example = deepcopy(response(route)["example"])
    check.validate({**example, "features": []})
    feature = example["features"][0]
    geo = feature["properties"]["geocoding"]
    # Synthetic streets, optional address fields and new strategies remain safe.
    del feature["id"], geo["id"]
    geo["match"] = "new_strategy"
    check.validate(example)
    del geo["match"]
    assert not check.is_valid(example)
    del example["geocoding"]["mode"]
    assert not check.is_valid({**example, "features": []})


def test_lookup_geometry_agrees_with_result_kind():
    check = validator(LOOKUP)
    body = deepcopy(response(LOOKUP)["example"])
    locator = body["features"][0]
    assert not check.is_valid({**body, "features": []})
    assert not check.is_valid({**body, "features": [locator, locator]})
    locator["properties"]["geocoding"]["exists_in_current_release"] = "false"
    assert not check.is_valid(body)
    body["geocoding"]["id_result"] = "feature"
    del locator["properties"]["geocoding"]["exists_in_current_release"]
    assert not check.is_valid(body)
    point = deepcopy(response("/v2/search")["example"]["features"][0])
    body["features"] = [point]
    assert not check.is_valid(body)
    point["bbox"] = locator["bbox"]
    check.validate(body)
    body["geocoding"]["id_result"] = "locator"
    assert not check.is_valid(body)


def test_reverse_and_error_examples():
    params = ROUTES["/v2/reverse"]["get"]["parameters"]
    # Generated clients must not automatically add radius to division reverse.
    assert "default" not in next(p for p in params if p.get("name") == "radius")["schema"]
    body = deepcopy(response("/v2/reverse")["example"])
    body["features"][0]["properties"]["geocoding"]["hierarchy"] = [None]
    assert not validator("/v2/reverse").is_valid(body)
    for schema in SPEC["components"]["schemas"].values():
        Draft202012Validator.check_schema(schema)
    errors = list(SPEC["components"]["responses"].values())
    errors.append(ROUTES[LOOKUP]["get"]["responses"]["404"])
    for item in errors:
        error = item["content"]["application/json"]
        Draft202012Validator(SPEC["components"]["schemas"]["Error"]).validate(error["example"])
