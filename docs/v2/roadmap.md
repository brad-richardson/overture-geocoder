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

## Before widening access

1. **Reduce the remaining search tail.** [Dictionary pruning](../plans/2027-01-02-v2-search-baseline.md)
   cut two hosted misses from 455 to 385 R2 range attempts with unchanged
   top tens. Both still took over ten seconds. Test cheaper typo lookup
   and locality resolution against wrong numbers and contradictory places.
   Keep the valid 341-read address as a control before tightening limits.
2. **Check location accuracy.** [Building evidence](../plans/2027-01-02-v2-landmarks.md)
   fixes the two monitored landmark misses. Keep testing aliases across
   layers. English POI-only Eiffel Tower still misses. Investigate how
   to link translated venue names and how to disambiguate landmarks
   from divisions without weakening locality search. Test Dutch house numbers split into number and unit in December.
   Recheck Australian and Colombian misses and [Japanese and Taiwan
   formats](../plans/2027-01-02-v2-international-quality.md) against current
   sources. Distinguish changed records from reader regressions.
3. **Measure sustained load.** Repeat the [manual baseline](monitoring.md#measure-first-and-repeat-passes)
   from different regions across releases. Local quota, timeout and
   recovery checks passed. Compare platform errors, CPU and bucket totals
   over longer windows. Wasm peaks exclude JS. Revisit thresholds and a
   monthly cost budget after representative traffic.
4. **Rehearse release and rollback.** Follow the [world runbook](../plans/2027-01-01-v2-world-release.md)
   on a new Overture release. Check V1 release alignment, runner disk and
   time margins, scores, strict baselines and read deltas. Verify the
   matched reader and files on an isolated preview, rehearse rollback and
   check V1 before and after. Confirm environment approval protections.
   Keep the current pin until a hosted switch proves memory headroom.
   Decide how long to retain the previous generation and failed candidates
   before enabling unattended builds. Protect every serving or rollback
   generation. No local machine should be required.
5. **Review the public contract.** Confirm examples, error and retry
   behavior, attribution, privacy, limits and the [data license review](DATA-LICENSES.md).
   Test downstream clients against the result object, especially missing
   fields, unit versus number, bbox ordering, score semantics and ID
   responses when versions diverge. Decide how to announce changes and
   collect voluntary, reproducible quality reports.

## Separate decisions

Keep V1 routes and data independent. Any proposal to move V1 traffic
needs a [compatibility and cost comparison](../plans/2027-01-01-v2-coexistence.md)
covering ranking, bias, containment, historical IDs and result shape.
Keep automatic promotion and production routing behind explicit owner decisions.
