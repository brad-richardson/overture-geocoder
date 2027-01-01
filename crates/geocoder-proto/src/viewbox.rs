use crate::format::{quantize_lat, quantize_lon, COORD_BITS};

// One bit per 2048 x 2048 cell, collected from the actual decoded houses.
pub(crate) const GRID: &str = "address-grid-v1.bin";
const SIDE: usize = 2048;
pub(crate) const GRID_BYTES: usize = SIDE * SIDE / 8;
fn cell(q: u32) -> usize {
    (q >> (COORD_BITS - 11)) as usize
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn mark(grid: &mut [u8], lon: f64, lat: f64) {
    let at = cell(quantize_lat(lat)) * SIDE + cell(quantize_lon(lon));
    grid[at / 8] |= 1 << (at % 8);
}

/// A viewport is a soft ranking preference. It never excludes a result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewbox {
    bounds: [f64; 4],
    center: (f64, f64),
    half_width: f64,
    half_height: f64,
}

impl Viewbox {
    /// West, south, east, north. West > east crosses the antimeridian.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut fields = raw.split(',');
        let mut bounds = [0.0; 4];
        for value in &mut bounds {
            *value = fields.next()?.trim().parse().ok()?;
        }
        let [west, south, east, north] = bounds;
        if fields.next().is_some()
            || !(-180.0..=180.0).contains(&west)
            || !(-180.0..=180.0).contains(&east)
            || !(-90.0..=90.0).contains(&south)
            || !(-90.0..=90.0).contains(&north)
            || south >= north
        {
            return None;
        }
        let width = if west > east {
            east + 360.0 - west
        } else {
            east - west
        };
        let half_width = width / 2.0;
        let half_height = (north - south) / 2.0;
        if half_width <= 0.0 || half_height <= 0.0 {
            return None;
        }
        let middle = west + half_width;
        let lon = if middle > 180.0 {
            middle - 360.0
        } else {
            middle
        };
        Some(Self {
            bounds,
            center: (lon, south + half_height),
            half_width,
            half_height,
        })
    }

    pub fn bounds(self) -> [f64; 4] {
        self.bounds
    }

    pub fn center(self) -> (f64, f64) {
        self.center
    }

    /// Inclusive point filter, independent of soft ranking.
    pub fn contains(self, lon: f64, lat: f64) -> bool {
        let [w, s, e, n] = self.bounds;
        (s..=n).contains(&lat)
            && if w <= e {
                (w..=e).contains(&lon)
            } else {
                lon >= w || lon <= e
            }
    }

    /// Quantization is monotone. Only discard postings definitely outside.
    pub(crate) fn may_contain(self, entry: &crate::format::Entry) -> bool {
        use crate::format::{quantize_lat, quantize_lon};
        let [w, s, e, n] = self.bounds;
        (quantize_lat(s)..=quantize_lat(n)).contains(&entry.lat_q)
            && if w <= e {
                (quantize_lon(w)..=quantize_lon(e)).contains(&entry.lon_q)
            } else {
                entry.lon_q >= quantize_lon(w) || entry.lon_q <= quantize_lon(e)
            }
    }

    /// Only a negative answer is meaningful. Large boxes and older indexes
    /// take the ordinary search path. Both ends of a wrapped box are tested.
    pub(crate) fn may_have_house(self, grid: &[u8]) -> bool {
        if grid.len() != GRID_BYTES {
            return true;
        }
        let [w, s, e, n] = self.bounds;
        let x0 = cell(quantize_lon(w));
        let x1 = cell(quantize_lon(e)) + if w > e { SIDE } else { 0 };
        let y0 = cell(quantize_lat(s));
        let y1 = cell(quantize_lat(n));
        (x1 - x0 + 1) * (y1 - y0 + 1) > 4096
            || (y0..=y1).any(|y| {
                (x0..=x1).any(|x| {
                    let at = y * SIDE + x % SIDE;
                    grid[at / 8] & (1 << (at % 8)) != 0
                })
            })
    }

    /// Conservative, inclusive intersection with the quantized envelope.
    /// Wrapped boxes are the union of two longitude intervals.
    pub(crate) fn overlaps_block(self, entry: &crate::format::Entry) -> bool {
        use crate::format::{quantize_lat, quantize_lon};
        let [w, s, e, n] = self.bounds;
        let dx = entry.prefix_sig & 0xffff;
        let dy = entry.prefix_sig >> 16;
        let west = entry.lon_q.saturating_sub(dx) <= quantize_lon(e);
        let east = entry.lon_q + dx >= quantize_lon(w);
        entry.lat_q + dy >= quantize_lat(s)
            && entry.lat_q.saturating_sub(dy) <= quantize_lat(n)
            && if w <= e { west && east } else { west || east }
    }

    /// Full weight on screen, half in the surrounding rectangle twice as
    /// wide and tall. Retain some distance preference within each band.
    pub(crate) fn weight(self, lon: f64, lat: f64, point_weight: f64) -> f64 {
        let dx = (self.center.0 - lon).abs();
        let x = dx.min(360.0 - dx) / self.half_width;
        let y = (self.center.1 - lat).abs() / self.half_height;
        let band = if x.max(y) <= 1.0 {
            1.0
        } else if x.max(y) <= 2.0 {
            0.5
        } else {
            0.0
        };
        0.25 * point_weight + 0.75 * band
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_bounds() {
        for s in [
            "",
            "1,2,3",
            "1,2,3,4,5",
            "0,0,0,5",
            "180,0,-180,5",
            "1,4,2,4",
            "1,4,2,3",
            "-181,0,1,1",
            "0,-91,1,1",
            "0,0,181,1",
            "0,0,1,91",
            "NaN,0,1,1",
            "0,-inf,1,1",
        ] {
            assert!(Viewbox::parse(s).is_none(), "{s}");
        }
    }

    #[test]
    fn hard_bounds_wrap_and_include_edges() {
        use crate::format::{quantize_lat, quantize_lon, Entry};
        let b = Viewbox::parse("170,-12,-170,9").unwrap();
        for (lon, lat, inside) in [
            (170., -12., true),
            (-170., 9., true),
            (-179., 0., true),
            (179., 0., true),
            (0., 0., false),
            (175., 10., false),
        ] {
            assert_eq!(b.contains(lon, lat), inside);
            assert_eq!(
                b.may_contain(&Entry {
                    lat_q: quantize_lat(lat),
                    lon_q: quantize_lon(lon),
                    ..Entry::default()
                }),
                inside
            );
        }
    }

    #[test]
    fn preference_is_soft_and_wraps() {
        let v = Viewbox::parse("170, -4,-170, 4").unwrap();
        assert_eq!(v.center(), (180.0, 0.0));
        assert_eq!(v.weight(-179.0, 4.0, 0.5), v.weight(179.0, -4.0, 0.5));
        let edge = v.weight(-170.0, 4.0, 0.5);
        let outside = v.weight(-169.0, 4.0, 0.5);
        let far = v.weight(0.0, 0.0, 0.5);
        assert!(edge > outside && outside > far && far > 0.0);
        assert_eq!(
            Viewbox::parse("178,1,-170,5").unwrap().center(),
            (-176.0, 3.0)
        );
        assert_eq!(
            Viewbox::parse("-180,-90,180,90").unwrap().center(),
            (0.0, 0.0)
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod occupancy_tests {
    use super::*;
    use crate::format::Entry;

    #[test]
    fn both_sides_of_wrap_and_inclusive_edges() {
        let bbox = Viewbox::parse("179,-1,-179,1").unwrap();
        for lon in [-180., -179., 179., 180.] {
            let mut grid = vec![0; GRID_BYTES];
            assert!(!bbox.may_have_house(&grid));
            mark(&mut grid, lon, 1.);
            assert!(bbox.may_have_house(&grid));
            let e = Entry {
                lon_q: quantize_lon(lon),
                lat_q: quantize_lat(1.),
                ..Entry::default()
            };
            assert!(bbox.overlaps_block(&e));
        }
        assert!(!bbox.overlaps_block(&Entry {
            lon_q: quantize_lon(0.),
            lat_q: quantize_lat(0.),
            ..Entry::default()
        }));
        assert!(bbox.may_have_house(&[]));
    }
}
