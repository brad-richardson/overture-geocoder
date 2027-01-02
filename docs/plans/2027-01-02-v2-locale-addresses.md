# Local address forms in the experimental V2 reader

January 2, 2027. Compared with `f4347c8` using the same local V10 index.
This index contains July 2026 addresses. These are retrieval checks with
known fields. Hosted performance and the December world candidate still
need separate verification.

## What the reader accepts

The extra reading requires comma-separated street, locality and country,
or a recognized native Japanese address. The country may be a code or
one of the supported names. Colombian numbered streets accept both
`CL 7 12 34` and `CL 7 #12-34`. Slovak dual numbers can have a suffix.
Lithuanian `g. 5` keeps the street abbreviation separate from the digit.
A Canadian, Brazilian or Lithuanian postcode can appear before or after
the town. The reader checks it on the selected house row.

For two-part numbers in Switzerland, Estonia, Australia, the Netherlands,
Slovakia, Colombia and Japan, the compact key finds candidates. Check
the original components before returning a house. For example, an
Australian range cannot satisfy a query for the concatenated digits.
A user omitting the separator may lose a formerly plausible match.
Without a country, an ordinary reading can still use the original
number to verify its candidate. No new search pass or index file is needed.

A nearby town can have an identical street grid. Four Colombian queries
returned the right street and number in a different town 4.7–14.5 km
away, with the target second. For the extra reading, require a city or
postal alias match or a division stamp. A locality point's search radius
alone is insufficient. This can lose houses with sparse locality data.

## Local comparison

Select July 22 Overture addresses with nonblank street, number and last
address level in DuckDB 2.0.1. Use AU, BR, CA, CH, CL, CO, CZ, EE, ES,
FI, JP, LT, MX, NL, SK and US. Order by `hash(id), id` per country.
The original sample takes up to 300 per country with
`hash(id) % 1500 = 0`. The second sample takes 140 per country with
`hash(id) % 1543 = 1 AND hash(id) % 1500 <> 0`. The second sample exposed
the locality issue above and was replayed after the fix.

Submit `street number, town, country code` to local `/v2/search` with
autocomplete off, limit 10 and no location hint. Count a nearby hit when
the first result is an address within 50 m. Compare the top ID separately.
The p95 column uses logical reads at index `floor(0.95 * n)` after sorting.

| Second sample | Queries | Nearby before → after | Exact ID before → after | p95 reads before → after |
| --- | ---: | ---: | ---: | ---: |
| All 16 countries | 2,240 | 1,844 → 2,048 | 1,556 → 1,750 | 150 → 58 |
| Canada with spaced postcode | 140 | 0 → 137 | 0 → 75 | 361 → 69 |
| Brazil with hyphenated postcode | 124 | 0 → 94 | 0 → 76 | 377 → 225 |
| Colombia with hash, dash and country name | 140 | 0 → 126 | 0 → 117 | 679 → 235 |
| Slovakia with Slovensko | 140 | 1 → 140 | 1 → 140 | 259 → 29 |

The last four rows are separate variants of the same source points.
Canada puts the number first and a space after the first three postcode
characters. Brazil uses only source postcodes with a hyphen. Both put
the code after the town and before the country code. Colombia uses
`street #first-second, town, Colombia` with spaces in the source number
replaced by hyphens. The Slovakia variant changes only the country.

A nearby address can have a different ID, particularly when the query
omits unit information. In Japan these tests use older source numbers.
The [December investigation](2027-01-02-v2-international-quality.md)
found missing components that a reader cannot recover.

In the original 4,795 queries, nearby first results rose from 3,902 to
4,366 and exact IDs from 3,296 to 3,736. Neither sample lost a nearby
first result or exact first ID. One Swiss query that previously returned
the requested street and number in the wrong town now returns a street.
All 1,690 rows in the four frozen V10 reports from
`scripts.proto_forward_checks` were unchanged, including strict ranks and
logical read counts.
