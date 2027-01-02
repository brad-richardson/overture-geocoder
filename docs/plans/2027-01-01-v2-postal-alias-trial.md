# V2 township and postal city trial

The [planet verification run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53206439294)
builds 2d68e31 with the state-only correction. The alias experiments below ran
in disposable local builds. They are independent of that candidate.

## Why the lookup has to change

An address street carries one city. Replacing the township with its postal
city loses searches using the township. Keeping both strings on the record
helps only when the posting filter admits the record to begin with. For
example, the location of a street in Blendon Township can fall outside
Westerville's administrative boundary despite its Westerville mailing address.

Compare three versions of the same regional index.

1. The state-only fix, with the township as the displayed city.
2. In addition, match the postal city during final record checks, with the
   same state and country checks as the primary locality.
3. Also let the posting pass for either name and include the alias in the
   locality directory. Keep the same street record, number block, address
   IDs and display name. Confirm the text on the record before scoring it.

The trial added an alias only when every sampled number in a US township
street group had the same nonblank alternate postal city. Treat missing
values and disagreements as reasons to skip the group. The source sample
has boundaries, so agreement here cannot establish agreement on the planet.

For the third variant, the scratch builder tried two 8-bit locality
fingerprints in the existing 16-bit slot, flagged with a zero country byte
on aliased address postings. This preserved entry width. Do not ship this
encoding as-is. Zero also represents an absent country on old data. A
format marker and reader compatibility test are needed. Short fingerprints
can admit more unrelated records and crowd out good results before exact
verification. The test used temporary record metadata for the second name.
A release builder would need to carry it through grouping and stamping.

## Evidence

Use the [same regional method](2027-01-01-v2-misses-memory.md) and source
release. The first set covers all 3,085 changed source rows around Blendon.
For an independent sample, take boxes of ±0.04° in both axes around these
longitude and latitude pairs, using the same ±0.14° context as before.

```text
-83.086 40.177
-84.425 39.338
-83.472 42.308
-76.360 40.070
-74.680 40.219
-81.510 40.873
```

Select US addresses whose final administrative label ends in TWP or
TOWNSHIP, ignoring case, and whose postal city differs. The second set
uses Python Random(440).sample over sorted eligible source IDs, 3,000
of 27,940. Of these, 2,999 were in New Jersey and one in Ohio. Do not
extrapolate the gain nationally. Unit numbers were omitted from the query.
Score the exact source ID in first place in ten submitted results.

| Postal-city queries | State fix | Record only | Posting and record |
|---|---:|---:|---:|
| Ohio, first of 3,085 | 2,657 | 2,785 | 2,820 |
| Ohio, reads | 153,023 | 102,482 | 46,882 |
| Second set, first of 3,000 | 149 | 150 | 2,538 |
| Second set, reads | 46,344 | 46,344 | 43,875 |
| Westerville missing house number, reads | 80 | 80 | 13 |

Across the two sets the third version gained 2,552 first-place IDs
and lost none. The count of postal queries requiring at least 100 reads
fell from 76 to zero. No first-place losses on 6,085 township queries or
800 controls. Township reads rose from 103,675 to 103,906. All 6,085
reverse top IDs were unchanged. The two regional indexes added 768 and
3,682 bytes across 152 and 898 aliased streets respectively. This measures
final file size only. It excludes any extra intermediate export bytes.

## Open questions after the first trial

Test the no-alias path for streets crossing postal boundaries on a full
release, including ZIP-qualified addresses and wrong towns. Compare the
number of candidates reaching record verification for common street names.
Keep the old primary display value for now and distinguish a correct
mailing locality match from containment.

A separate concern is the existing ignored-locality fallback. For each
set take 500 of the above IDs with Random(940).sample over sorted IDs.
Append AZ to the correct postal town or use Selma AL instead. The same
source ID still ranked first 911/1,000 and 910/1,000 times respectively
in both baseline and variant. These were marked `ignored_locality`.
The small regional indexes lack most competing results elsewhere. Test
this behavior on the planet before deciding whether to offer a strict
locality option or suppress address results with a contradictory state.

## Integrated implementation and second trial

The split builder now groups a US township street by the source postal
city, keeping rows without a postal city in their own group. Requiring a
single unanimous alias for a whole street cost 24 previously correct Ohio
matches once the fallback was tightened. Grouping recovered all 24. Every
point still belongs to one block and the displayed city is the township.

The primary locality hash still has all 16 bits. With the metadata marker
`postal_aliases=postal-city-v1`, the address posting's country byte stores
an 8-bit postal city tag, zero if absent. Only divisions use that byte for
country filtering. A tag match admits the record for verification against
the actual name and qualifiers. Older split indexes have no marker and
skip alias matching. Unknown markers fail to open.

Repeat the same two regional builds using the integrated exporter with
`--postal-aliases`, `proto-numbers --block-extents` and the split builder.
Compare with the state-only baseline above.

| Measure | State fix | Grouped postal cities and stricter fallback |
|---|---:|---:|
| Ohio postal city, first of 3,085 | 2,657 | 2,898 |
| Second set postal city, first of 3,000 | 149 | 2,595 |
| Postal city reads, both sets | 199,367 | 88,928 |
| Postal city queries with at least 100 reads | 76 | 0 |
| Township, first of 6,085 | 5,493 | 5,493 |
| Township reads | 103,675 | 104,283 |
| Westerville missing house number, reads | 80 | 13 |

No previously correct first result was lost on either spelling or on 800
controls. All 6,085 reverse top IDs stayed the same. The two regional
indexes together grew by 10 street records and 3,644 bytes. These are
local index reads and final file sizes. Planet build overhead, competition
for common street names and hosted latency remain unmeasured.

For numbered queries, the fallback now checks for a conflicting US state
code or a recognized area in a locality suffix, even when another parsing
puts a street word in front of that suffix. Unresolved text can still
fall back to `ignored_locality`. Disabling that fallback entirely lost
legitimate matches including West Island and Guetersloh.

Repeat the two 500-row samples above, with five suffixes per row. Use the
postal city plus AZ, postal city plus Arizona, Selma, Selma AL, and a wrong
town in the same state (Cleveland OH or Newark NJ). On the original two
variants, the source ID went from first 1,821 times out of 2,000 to absent
from the first ten every time. Across all 5,000 requests to the local
`/v2/search` with all layers and limit 10, no address appeared. Streets
and POIs can still appear. These are regional controls, so a real address
in the requested town elsewhere on the planet could be a valid result.

On the older V10 world index, seven suites gave identical feature arrays
for 5,839 of 5,840 cases. The remaining query, `6 DE JULIO DE 1784 14
MALDONADO`, lost two wrong house results. Its first result stayed the
same and neither version found the expected house. Seven queries used 36
extra reads in total. This checks reader compatibility only. Verify the
reader together with a new alias-enabled planet index before deployment.
