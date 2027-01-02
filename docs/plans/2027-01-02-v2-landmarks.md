# Landmark ranking on the existing V2 index

## Why namesakes won

An exact POI gets full text credit plus a category prior. All monuments
share that prior. A nearby venue room often has a longer name and scores
lower. With a limit of one, five exact POIs can fill the normal verification
batch before the building record is even read.

For strict submitted searches with a multiword cultural venue as the
winner, the reader now checks for a matching building at least 500 m from
the winning POI. The check skips spatial bias, hard boxes, numbered
answers and autocomplete. It considers at most two existing finalists
in the same interpretation under the normal record budget. The posting
flags and prior only identify records to verify. The building needs a
full name or alias match, including any requested locality. A generic
civic building also needs an on-site POI.

A POI-only query can use that evidence only to return a real POI in the
same category as the winner, with the complete phrase in its name and
within 150 m of the building. For Sydney this is the Playhouse Theatre.
It keeps its own name, point, layer and ID. Where buildings are allowed,
the building can represent the whole venue. No point is moved.

## Hosted check

On the [verified December index](https://github.com/brad-richardson/overture-geocoder/actions/runs/53206439294),
compare the previous reader at e68beb4 to the preview with the same
parameters. Distances are approximate and use the public probe points.

| Query at limit 1 | Layer requested | Before | After | Logical reads |
| --- | --- | ---: | ---: | ---: |
| Sydney Opera House | all | 6.9 km | 38 m | 16 → 18 |
| Sydney Opera House | POI | 6.9 km | 91 m | 15 → 15 |
| Tour Eiffel Paris | all | 4.7 km | 15 m | 15 → 16 |
| Tour Eiffel Paris | POI | 4.7 km | 15 m | 14 → 15 |
| Eiffel Tower | all | 1.27 km | 15 m | 10 → 11 |
| Eiffel Tower | POI | 1.27 km | 1.27 km | 9 → 9 |

The English alias is on the building. No qualifying on-site POI matched
that phrase. The [world checks](../../scripts/proto_regressions.py) track
this remaining gap. A building and POI can share a location without
representing exactly the same entity. Unqualified names shared with
divisions, such as Sagrada Familia, remain ambiguous.

## Broader local replay

Use the same local V10 index for both readers. It has a different build
history from the hosted index. From both `benchmarks/typeahead-fair-cases-v*.json`
sets take the 140 rows with group `place`. Submit each full `name` as `q`
to `/v2/search` with no other bias. Count first points within 400 m of
fixture coordinates and sum `X-Storage-Reads`. This measures location,
not identity. The sample includes large features whose representative
points can be much farther apart. Several cases informed the rule.

| Layers | Limit | Within 400 m before → after | Logical reads before → after |
| --- | ---: | ---: | ---: |
| All | 1 | 49 → 56 | 1,720 → 1,731 |
| All | 10 | 50 → 56 | 2,494 → 2,498 |
| POI | 1 | 40 → 42 | 2,145 → 2,147 |
| POI | 10 | 40 → 42 | 3,075 → 3,075 |

A wider trial promoted unrelated churches for Hagia Sophia and Christ
the Redeemer. Another trial changed ordinary results simply by widening
the initial verification batch. The selected rule restricts the venue
categories and runs after ordinary ranking.

At limit ten, names, layers, categories and coordinates stayed unchanged
across 1,690 address queries, 900 division queries, 1,250 features in a
place, 1,996 accepted forward examples, 200 everyday POIs and 322 submitted
names. Four more forward inputs returned HTTP 400 on both versions.
The 322-name sample used one additional logical read. The separate
55-case gold set changed five first results, all closer to their targets.
These are small trials and logical reads include cache hits. A late
record check can add a round trip on a cold cache.
