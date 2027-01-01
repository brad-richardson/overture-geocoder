# Code and data licenses

Draft for review. This page is not legal advice. It points to what the
publishers say. Read their pages, and ask a lawyer if it matters to you.

Quotes below were read from the publishers' own pages on 2026-12-24.

## The code

MIT. See `LICENSE` at the top of the repository.

## The data

The index is built from [Overture Maps](https://overturemaps.org/)
releases. Every answer contains Overture data: names, addresses,
coordinates, ids. The code's MIT license does not cover that data.

Overture publishes the license of each theme and source at
<https://docs.overturemaps.org/attribution/>. That page is the authority.

| What v2 uses | Overture theme | What Overture's page says for the theme |
|---|---|---|
| Streets | transportation | "License for theme: ODbL" |
| Named buildings | buildings | "License for theme: ODbL" |
| Divisions | divisions | "License for theme: ODbL" |
| Natural features | base | "License for theme: ODbL" |
| Places | places | no theme line; a license per source (below) |
| Addresses | addresses | no single license; terms per source (below) |

Read directly from Overture's page on 2026-12-24 (the page says "Last
updated on May 15, 2026"). Under each of the four ODbL themes the first
credit line is:

> © OpenStreetMap contributors. Available under the Open Database License.

Each of those themes also lists other sources with licenses of their own,
for example "Google Open Buildings. Available under CC BY 4.0." under
buildings and "geoBoundaries. Available under CC BY 4.0." under divisions.
Take the full list from Overture's page.

Places lists one line per source. Ten read "Available under CDLA Permissive
2.0" (Meta, Microsoft, PinMeTo, Krick, RenderSEO, DAC, BrightQuery, Birdeye,
Uberall, OpenTravel Alliance). Two differ:

> Data from Foursquare. Copyright 2024 Foursquare Labs, Inc. All rights
> reserved. Available under Apache 2.0.

> Data from AllThePlaces. Available under CC0 1.0.

About addresses, Overture's page says:

> The addresses data comes from a variety of sources. All carry permissive
> open licenses. Some have special terms or require attribution.

So an address answer can carry terms of its own, by country or source. v2
does not yet tell you the source of an address in its answer. That is a
known gap.

## OpenStreetMap and the ODbL

Much of Overture's data comes from OpenStreetMap. OpenStreetMap's copyright
page (<https://www.openstreetmap.org/copyright>) says:

> You are free to copy, distribute, transmit and adapt our data, as long as
> you credit OpenStreetMap and its contributors.

> If you alter or build upon our data, you may distribute the result only
> under the same license.

And where you use the data:

> Provide credit to OpenStreetMap by displaying our attribution notice.

> Make clear that the data is available under the Open Database License.

The Open Data Commons summary of the ODbL
(<https://opendatacommons.org/licenses/odbl/summary/>) puts share-alike
this way:

> If you publicly use any adapted version of this database, or works
> produced from an adapted database, you must also offer that adapted
> database under the ODbL.

### What this means if you store or republish answers

The OpenStreetMap Foundation has a guideline for geocoding
(<https://osmfoundation.org/wiki/Licence/Community_Guidelines/Geocoding_-_Guideline>).
It says:

> Individual Geocoding Results are insubstantial database extracts

and that a collection of results is not a substantial extract provided,
among other conditions:

> only names, addresses, and/or latitude/longitude information are included
> in the Geocoding Results

and

> the Geocoding Results are not used to create a new database that contains
> the whole or a substantial part of the original OSM database

If results are used to build such a database, the guideline says it

> would be considered a Derivative Database and would trigger share-alike
> obligations under section 4.4.b of the ODbL.

On credit, it says the provider of the geocoder, or the application that
includes it,

> must provide attribution to OpenStreetMap as described in Section 4.3 of
> the ODbL.

In plain words, as we understand it:

- Looking up addresses or places one at a time and keeping the answers with
  your own records is the ordinary case the guideline describes.
- Collecting answers in bulk until you hold a large part of the underlying
  data is different. That can make your collection a database you must
  share under the ODbL.
- Either way, credit the data.

The guideline is written for OpenStreetMap data. Whether and how it applies
to Overture's ODbL themes, which mix OpenStreetMap with other sources, is
**not confirmed**.

## CDLA Permissive 2.0 (most places data)

The agreement (<https://cdla.dev/permissive-2-0/>) has one condition for
sharing, in section 2.1: you may share the data, changed or not,

> so long as the Data Recipient makes available the text of this agreement
> with the shared Data.

## Attribution to show

Overture's page gives this line, which Overture itself uses to meet the
ODbL:

> © OpenStreetMap contributors, Overture Maps Foundation

Show it wherever you show answers from this geocoder, for example next to
the results or on the map. Overture's page lists further credit lines per
source, and a long list per country for addresses. We have not copied them
all here; take them from Overture's page.

V2 feature collections include `geocoding.attribution` and `geocoding.licence`.

## Not confirmed

- Which address sources need their own credit or carry special terms.
- How the OpenStreetMap geocoding guideline applies to Overture's mixed
  themes.
- Whether the index files themselves, if you publish them, count as an
  adapted database under the ODbL. Treat them as if they do until you know
  otherwise.
