//! A viewport is a soft ranking preference. It never excludes a result.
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
