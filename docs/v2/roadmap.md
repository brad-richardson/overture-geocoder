# V2 release roadmap

Updated January 2, 2027. The target is a useful public geocoder on the
[experimental hostname](https://geocoder-v2.bradr.dev/health), affordable
to run and rebuild on standard GitHub Actions runners. V1 remains the
supported production service. A V2 release does not require replacing V1,
integrating Explore, adopting Durable Objects or changing DNS.

## Working today

- A [verified world build](https://github.com/brad-richardson/overture-geocoder/actions/runs/53206439294)
  from Overture 2026-12-16.0 serves the [experimental API](../api/README.md).
  A clean runner verified all 30 files, about 60 GiB. The separate Worker
  pins this generation. The build and switch workflow remains manual.
- One-read autocomplete covers selected features. Submitted search includes
  addresses. Reverse can return nearby features or delegate administrative
  containment to V1. ID lookup reuses V1's locator. Hard bounding boxes,
  layer and division subtype filters are available.
- Independent suggestion and full-query quotas, an eight-search limit per
  isolate, four slots for searches past 100 reads and a 20-second search
  deadline protect the Worker. Clients can retry a busy or timed-out 503.
- [Monitoring](monitoring.md) covers live probes, sampled traffic trends,
  alerts and world fixtures. The [quality comparison](../plans/2027-01-02-v2-quality.md)
  tracks ranks and reads by fixture across builds.
- [Reader changes in #316](https://github.com/brad-richardson/overture-geocoder/pull/316)
  recovered the intended houses in Serbia, Uruguay and Brazil on the
  hosted December index. Logical reads fell from 251 to 25, 278 to 29
  and 341 to 34 respectively. Westerville remained empty at 304 reads.
- [The API reference](../api/README.md) covers match strategies, ID
  locators, versions, filter semantics and retry handling. The contract
  review checked 11 hosted responses, Python and JavaScript examples
  and a generated TypeScript consumer. The packaged SDKs still target V1.

## Before widening access

1. **Evaluate the [postal alias trial](https://github.com/brad-richardson/overture-geocoder/actions/runs/53309948014).**
   Compare Westerville, wrong cities and missing numbers against the pin.
   Check ordered results, latency, memory and build headroom. The optional
   [packed word summary](../plans/2027-01-02-v2-prototype-comparison.md)
   step models reads on the candidate. It leaves the index format unchanged.
   Inspect its output separately since that step can fail on a green run.
2. **Check location accuracy.** [Building evidence](../plans/2027-01-02-v2-landmarks.md)
   fixes the two monitored landmark misses. Keep testing aliases across
   layers. English POI-only Eiffel Tower still misses. Investigate how
   to link translated venue names and how to disambiguate landmarks
   from divisions without weakening locality search. Test Dutch house numbers split into number and unit in December.
   Recheck Australian and Colombian misses and [Japanese and Taiwan
   formats](../plans/2027-01-02-v2-international-quality.md) against current
   sources. Distinguish changed records from reader regressions.
3. **Compare traffic across releases.** Repeat the [mixed traffic and regional checks](../plans/2027-01-02-v2-traffic.md)
   on new candidates. Include fresh inputs and warm repeats. Local quota, timeout and
   recovery checks passed. Compare platform errors, CPU and bucket totals
   over longer windows. Wasm peaks exclude JS. Compare actual CPU and R2
   charges with the [operating budget](costs.md). A Boston preview test
   paired ten searches twice without the custom domain cache. Virginia
   was faster than Seattle in all 20 pairs (medians 2.36 vs 3.74 seconds,
   including two Seattle timeouts). All 18 successful pairs agreed.
   Repeat from other regions before routing searches by location.
4. **Rehearse release and rollback.** Follow the [manual release guide](release.md)
   on a new Overture release. Check V1 release alignment, runner disk and
   time margins, scores, strict baselines and read deltas. Verify the
   matched reader and files on an isolated preview, rehearse rollback and
   check V1 before and after. The approval gate allows self-review.
   Keep the current pin until a hosted switch proves memory headroom.
   Decide how long to retain the previous generation and failed candidates
   before enabling unattended builds. Protect every serving or rollback
   generation. No local machine should be required.
5. **Set public beta expectations.** The [source review](DATA-LICENSES.md)
   found both mixed-license POIs and address sources with specific terms.
   Resolve ODbL public-use and access obligations, Michigan county conditions,
   and required notices before widening distribution. Confirm privacy and
   limits. Exercise an enriched ID
   on a hosted aligned build. The three live ID samples were all locators,
   so only fixtures covered the point response. Decide how to announce
   API changes and collect voluntary, reproducible quality reports.

## Separate decisions

Keep V1 routes and data independent. Any proposal to move V1 traffic
needs a [compatibility and cost comparison](../plans/2027-01-01-v2-coexistence.md)
covering ranking, bias, containment, historical IDs and result shape.
Keep automatic promotion and production routing behind explicit owner decisions.
