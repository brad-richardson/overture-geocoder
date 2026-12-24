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

| What v2 uses | Overture theme | License, as we read Overture's page |
|---|---|---|
| Streets | transportation | ODbL (OpenStreetMap data) |
| Named buildings | buildings | ODbL (OpenStreetMap and other sources) |
| Divisions | divisions | ODbL (OpenStreetMap and other sources) |
| Natural features | base | ODbL (OpenStreetMap and other sources) |
| Places | places | per source; mostly CDLA Permissive 2.0 |
| Addresses | addresses | per source; many different licenses |

**Not confirmed word for word:** the license column. Overture's page is
long, and we read the per-theme lines through a summary, not directly.
Check each row against Overture's page before relying on it. The same holds
for the per-source list of places (Meta, Microsoft, Foursquare and others)
and of addresses.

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
source. We have not copied them here; take them from Overture's page.

v2's answers do not carry an attribution field yet. That is a known gap.

## Not confirmed

- The license of each theme and source, word for word (see the table).
- Which address sources need their own credit or carry special terms.
- How the OpenStreetMap geocoding guideline applies to Overture's mixed
  themes.
- Whether the index files themselves, if you publish them, count as an
  adapted database under the ODbL. Treat them as if they do until you know
  otherwise.
