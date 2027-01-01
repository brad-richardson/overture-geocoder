# V2 address coverage across releases

The missing fields are already in Overture. The share of points without a
street or a house number barely moved between November and December. It was
also above 8% in two older snapshots. This measures field presence in the
published address theme. It says nothing about homes missing from that theme.

| Overture release | Total points | Both present | Missing street only | Missing number only | Missing both | Missing either or both |
|---|---:|---:|---:|---:|---:|---:|
| 2026-06-17.0 | 473,576,753 | 431,705,590 | 6,990,642 | 34,002,993 | 877,528 | 8.8415% |
| 2026-07-22.0 | 472,703,893 | 430,832,352 | 6,990,819 | 34,003,218 | 877,504 | 8.8579% |
| 2026-11-18.0 | 475,239,461 | 434,124,588 | 7,036,667 | 34,078,206 | 0 | 8.6514% |
| 2026-12-16.0 | 475,287,173 | 434,171,816 | 7,037,262 | 34,078,095 | 0 | 8.6506% |

See the [country counts](../../benchmarks/2026-12-31-address-coverage.csv)
for all releases. Count a field as missing if null or empty after trimming
spaces. For November and December every missing value was null. No filtering
by geometry, administrative coverage or searchability was applied. The
[Overture schema](https://docs.overturemaps.org/schema/reference/addresses/address/)
allows both fields to be omitted. The counts do not detect placeholders,
misspellings or other defects in populated fields.

## What changed in December

The [comparison run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53024988004)
read all 64 public address Parquet files in each of November and December.
It grouped the raw inputs before geocoder processing, then joined on country
and address ID across 32 partitions and reconciled both row totals. June
and July use the same field test on 32 cached files per release, without
an ID comparison. The two older snapshots contain 39 country codes each,
the newer ones 41. This comparison does not date the disappearance of
rows missing both fields.

* Total points grew by 47,712. The count missing a street grew by 595 and
  the count missing a number fell by 111. That is a net increase of 484
  partial points, from 41,114,873 to 41,115,357.
* Of 475,013,802 matching country and ID pairs, zero switched field presence
  categories. This includes 41,113,064 matching partial points. Another
  2,293 partial points appeared and 1,809 disappeared by this key.
  [Address IDs can change](https://docs.overturemaps.org/guides/addresses/)
  when a record changes. These differences cannot distinguish edits from
  genuine additions and removals.
* The partial count changed in just five country codes. French Polynesia
  gained 480 and Czechia gained 271. The US lost 139, Taiwan 100 and
  Iceland 28.

## Where it matters

In December, 31 of 41 country codes have some missing fields, 25 have
less than 1% missing and 10 have more than 10% missing.

| Country | Missing street | Missing number | Share of domestic points missing either |
|---|---:|---:|---:|
| Brazil | 0 | 15,943,461 | 17.74% |
| Mexico | 395 | 15,709,520 | 51.13% |
| Poland | 3,082,113 | 0 | 35.68% |
| Czechia | 1,444,876 | 0 | 47.78% |
| Portugal | 1,861 | 1,240,321 | 22.15% |
| Estonia | 960,097 | 19,699 | 42.98% |
| Slovakia | 943,949 | 0 | 55.38% |
| United States | 206,040 | 448,460 | 0.52% |

Brazil and Mexico account for 92.9% of missing numbers. Poland, Czechia,
Estonia and Slovakia account for 91.4% of missing streets. Even the US
average hides local concentrations. The first listed source is
`us/co/statewide` for 189,584 of the 206,040 US streetless points and one
of two Mississippi statewide feeds for 228,091 of the 448,460 US points
without numbers. Source labels alone cannot tell us why a field is absent.

A missing street can be valid. For example,
[Statistics Poland](https://eteryt.stat.gov.pl/eTeryt/rejestr_teryt/udostepnianie_danych/zasady_implementacji_slownikow/zasady_implementacji_slownikow.aspx?contrast=black-white)
describes rural localities with continuous house numbering and no street
names. The counts do not establish how often each explanation applies.

## How far the remaining fields get us

The [second run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53025812254)
tested whether the available fields singled out a point among partial
addresses of the same kind in the same country. It lowercased and trimmed
the fields, using the last address level, then postal city as a fallback
for locality. Each key requires every listed component. The
[full results](../../benchmarks/2026-12-31-address-ambiguity.csv) also give
postcode-only context and the number of points sharing a key with at
least nine others.

| Missing field | Total | Unique with locality and remaining field | Have locality, postcode and remaining field | Unique with all three | Share unique among total |
|---|---:|---:|---:|---:|---:|
| Street | 7,037,262 | 4,629,206 | 6,002,966 | 5,271,735 | 74.91% |
| Number | 34,078,095 | 930,148 | 33,639,813 | 1,065,181 | 3.13% |

Uniqueness is a diagnostic. This excludes competing complete addresses
and other features, ignores units and uses source spellings. It measures
neither query recall nor deliverability.

* **Street missing.** Number, locality and postcode single out 3,078,172
  of 3,082,113 in Poland and 943,799 of 943,949 in Slovakia. These are
  promising places to test a country-aware fallback against the entire
  index. The same test only singles out 34,425 of 206,040 US streetless
  points. Estonia has no postcode on any streetless point. Worldwide,
  1,006,539 streetless points carry a number with no ASCII digits. Preserve
  the original string.
* **Number missing.** Even with locality and postcode, 25,781,544 points
  share the same street key with at least nine others. Prefer a street
  result to choosing an arbitrary house. Do not invent a number.
* **Reverse.** Keep both groups available as points with the fields the
  source actually provides. The [separate all-points trial](2026-12-31-v2-world-addresses.md)
  tested that path. The integrated forward trial only uses addresses with
  both street and number.

Both Actions jobs ran on standard hosted runners. To repeat them while
the releases are available, use the `audit` and `context` modes of the V2
world trial separately. The release pair is fixed in
`scripts/proto_address_audit.py`. Only aggregate counts are logged.
