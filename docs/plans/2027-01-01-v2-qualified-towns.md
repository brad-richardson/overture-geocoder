# Expensive address searches and overlapping town names

The [first integrated split run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53094621670)
at `88ab797` used Overture 2026-12-16.0. Its 1,690 frozen address
queries needed 68,676 logical reads. The 56 queries costing at least 100
reads used 22,644 of those. A blanket cutoff risks losing the target.
Nineteen expensive queries got it first and two more found it in the top ten.

## New York

The first 60 numbered-street fixtures cover New York City. The 33 expensive
ones used 16,428 reads. Of these, 13,789 were spent on the two typo passes.
All 33 proceeded to the fallback that ignores locality. Only one of the 34
expensive numbered-street cases retained its original Overture ID.

Matching the 60 targets against December source points by folded number,
street and position found all 60 at the expected locations. The address
level on those points was NY with no postal city. The old fixture IDs were
a poor diagnostic of whether the actual addresses survived.

A regional build with December addresses and surrounding records from the
older V10 index found all 60 first. Replacing only its area directory,
Bloom filter and area rows with the world versions pushed 33 queries
beyond the strict pass. The local index had excluded York, NY, which is
also a real town. An address ending in New York NY could settle on York
NY first. With NY in the city field, an exact text match could no longer
rescue the New York City interpretation.

The candidate reader checks whether the existing area Bloom filter admits
a longer name with the same qualifier. For submitted queries with a house
number, it resolves that reading alongside the shorter one. The index and
public response format stay unchanged. The regression fixture puts the
same house number and street in both towns and checks the ID and strict
match for each.

## Local controls

For the simulation use V10 and treat address postings with New York as
their city inside the NYC box (west -74.30, south 40.48, east -73.67,
north 40.94) as having the NY city hash. Substitute NY for the address
record's New York city during verification. Run the four frozen suites
with the same simulation both ways. The original reader reproduced the
planet run's ranks for 58 of 60 NYC cases and its count of expensive NYC
queries. The simulation still uses older points and global competitors.

| Measurement | Original | Candidate |
|---|---:|---:|
| NYC first hits out of 60 | 42 | 59 |
| NYC reads | 20,345 | 2,717 |
| NYC queries of 100+ reads | 33 | 0 |
| Numbered streets p95 reads | 541 | 70 |
| All 1,690 reads | 69,087 | 50,840 |

Nineteen ranks improved and none worsened under the simulation. On
unmodified V10, all 1,690 ranks stayed unchanged and reads rose from
50,440 to 50,840. Compare both readers on the same verified world
candidate before drawing conclusions about hosted latency.
