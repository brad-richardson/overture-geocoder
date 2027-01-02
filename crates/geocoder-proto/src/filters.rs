//! Exact result constraints. Posting coordinates are quantized, and an
//! address posting describes the whole street block, not the matched unit.
use crate::format::{Entry, FLAG_ADDRESS, FLAG_DIVISION, FLAG_STREET};
use crate::viewbox::Viewbox;

const DIVISION: u8 = 1;
const STREET: u8 = 2;
const ADDRESS: u8 = 4;
const BUILDING: u8 = 8;
const POSTCODE: u8 = 16;
const POI: u8 = 32;
const OTHER: u8 = BUILDING | POSTCODE | POI;

/// An address block can also answer as a street fallback.
pub(crate) fn posting_layers(flags: u8) -> u8 {
    if flags & FLAG_ADDRESS != 0 {
        ADDRESS | STREET
    } else if flags & FLAG_DIVISION != 0 {
        DIVISION
    } else if flags & FLAG_STREET != 0 {
        STREET
    } else {
        OTHER
    }
}

fn layer_bit(name: &str) -> Option<u8> {
    Some(match name {
        "division" => DIVISION,
        "street" => STREET,
        "address" => ADDRESS,
        "building" => BUILDING,
        "postcode" => POSTCODE,
        "poi" => POI,
        _ => return None,
    })
}

fn subtype(name: &str) -> Option<u16> {
    Some(match name {
        "country" => 1,
        "dependency" => 2,
        "region" => 4,
        "county" => 8,
        "localadmin" => 16,
        "locality" => 32,
        "macrohood" => 64,
        "neighborhood" | "neighbourhood" => 128,
        "microhood" => 256,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Filters {
    layers: u8,
    types: Option<u16>,
    pub bbox: Option<Viewbox>,
}

impl Filters {
    pub fn parse(
        layer: Option<&str>,
        types: Option<&str>,
        bbox: Option<Viewbox>,
    ) -> Result<Self, &'static str> {
        let layers = match layer {
            None if types.is_some() => DIVISION,
            None => u8::MAX,
            Some(list) => {
                let mut mask = 0;
                for name in list.split(',') {
                    mask |= layer_bit(name.trim()).ok_or("unknown or empty search layer")?;
                }
                mask
            }
        };
        let types = if let Some(list) = types {
            if layers != DIVISION {
                return Err("types selects division subtypes only");
            }
            let mut mask = 0;
            for name in list.split(',') {
                mask |= subtype(&name.trim().to_ascii_lowercase())
                    .ok_or("unknown or empty division type")?;
            }
            Some(mask)
        } else {
            None
        };
        Ok(Self {
            layers,
            types,
            bbox,
        })
    }

    pub(crate) fn allows_suggestions(self) -> bool {
        self.layers & (DIVISION | STREET | POI) != 0
    }

    pub(crate) fn with_buildings(self) -> Self {
        Self {
            layers: self.layers | BUILDING,
            ..self
        }
    }

    pub(crate) fn buildings(self) -> bool {
        self.layers & BUILDING != 0
    }

    pub(crate) fn divisions(self) -> bool {
        self.layers & DIVISION != 0
    }

    /// A numbered reading can only resolve to a house or a street.
    /// Without a number the verifier can never produce a house.
    pub(crate) fn allows_reading(self, numbered: bool) -> bool {
        let mask = if numbered { ADDRESS | STREET } else { !ADDRESS };
        self.layers & mask != 0
    }

    pub(crate) fn posting_mask(self, numbered: bool) -> u8 {
        if numbered {
            self.layers & (ADDRESS | STREET)
        } else {
            self.layers
        }
    }

    pub(crate) fn address_only(self) -> bool {
        self.layers == ADDRESS
    }

    pub(crate) fn possible(self, entry: &Entry) -> bool {
        if self.layers & posting_layers(entry.flags) == 0 {
            return false;
        }
        let Some(bbox) = self.bbox else { return true };
        if entry.flags & FLAG_ADDRESS != 0 {
            return true;
        }
        bbox.may_contain(entry)
    }

    pub(crate) fn matches(self, kind: &str, category: &str, lon: f64, lat: f64) -> bool {
        let layer = layer_bit(kind).unwrap_or(POI);
        self.layers & layer != 0
            && self.types.is_none_or(|allow| {
                layer == DIVISION && subtype(category).is_some_and(|s| s & allow != 0)
            })
            && self.bbox.is_none_or(|b| b.contains(lon, lat))
    }
}
