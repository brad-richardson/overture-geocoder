//! Verify the winning feature, not just a label close to the intended site.
use futures_executor::block_on;
use geocoder_proto::api::search_answer;
use geocoder_proto::build;
use geocoder_proto::fs::FsStorage;
use geocoder_proto::search::{Index, Tables};
use serde_json::Value;
use std::{collections::HashMap, fs, rc::Rc};

#[test]
fn landmark_evidence_respects_identity_locality_and_filters() {
    let dir = std::env::temp_dir().join(format!("proto-landmark-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut rows = String::new();
    let mut id = 0;
    let mut add = |name: &str,
                   category: &str,
                   city: &str,
                   lon: f64,
                   alias: &str,
                   building: bool| {
        id += 1;
        let (rank, signals, layer) = if building {
            (120, 0, "building")
        } else {
            (255, 39, "poi")
        };
        rows.push_str(&format!("{id:08x}-0000-4000-8000-000000000000\t{name}\t\t{category}\t{city}\t\tAU\t{rank}\t0\t{lon}\t{signals}\t{alias}\t{layer}\t\n"));
    };
    // Exact POIs fill the entire first batch. The first one is far from
    // the hall. Its matching on-site theatre has a longer name.
    for _ in 0..6 {
        add("Cedar Hall", "theatre", "Dale", 1.0, "", false);
    }
    add("Cedar Hall", "civic", "Grove", 2.0, "", true);
    add("Stage at Cedar Hall", "theatre", "Grove", 2.0005, "", false);
    add("River Tower", "monument", "Dale", 3.0, "", false);
    add(
        "Tour du Fleuve",
        "entertainment",
        "Grove",
        4.0,
        "River Tower",
        true,
    );
    for (name, kind, nearby, distance) in [
        ("Hill Museum", "church", "museum", 0.0001),
        ("Forest Museum", "civic", "cafe", 0.0001),
        ("Lime Museum", "civic", "museum", 0.004),
    ] {
        add(name, "museum", "Dale", 5.0, "", false);
        add(name, kind, "Grove", 6.0, "", true);
        add(
            &format!("{name} Annex"),
            nearby,
            "Grove",
            6.0 + distance,
            "",
            false,
        );
    }
    fs::write(dir.join("input.tsv"), rows).unwrap();
    build::build(&dir.join("input.tsv"), &dir, &mut |_| {}).unwrap();
    let tables = Rc::new(block_on(Tables::load(&FsStorage::new(&dir))).unwrap());
    let search = |q: &str, limit: usize, filters: &[(&str, &str)]| {
        let index = Index::new(FsStorage::new(&dir), tables.clone());
        let mut params = HashMap::from([
            ("q".into(), q.to_string()),
            ("limit".into(), limit.to_string()),
        ]);
        params.extend(filters.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let (status, body, _, _) = block_on(search_answer(&index, &params, "fixture"));
        assert_eq!(status, 200, "{body}");
        let features = body["features"].as_array().unwrap().clone();
        assert!(
            !features.is_empty() && features.len() <= limit,
            "{q} {body}"
        );
        features
    };
    let lon = |f: &Value| f["geometry"]["coordinates"][0].as_f64().unwrap();
    for limit in [1, 10] {
        let all = search("Cedar Hall", limit, &[]);
        assert_eq!(lon(&all[0]), 2.0);
        assert_eq!(all[0]["properties"]["geocoding"]["layer"], "building");
        let poi = search("Cedar Hall", limit, &[("layer", "poi")]);
        assert_eq!(lon(&poi[0]), 2.0005);
        assert_eq!(
            poi[0]["properties"]["geocoding"]["name"],
            "Stage at Cedar Hall"
        );
        assert!(poi
            .iter()
            .all(|f| f["properties"]["geocoding"]["layer"] == "poi"));
        assert_eq!(poi.iter().filter(|f| f["id"] == poi[0]["id"]).count(), 1);
    }
    for filter in [
        ("proximity", "1,0"),
        ("bbox", "0,-1,1.5,1"),
        ("viewbox", "0,-1,1.5,1"),
    ] {
        assert_eq!(lon(&search("Cedar Hall", 1, &[filter])[0]), 1.0);
    }
    assert_eq!(lon(&search("Cedar Hall Dale", 1, &[])[0]), 1.0);
    assert_eq!(lon(&search("River Tower", 1, &[])[0]), 4.0);
    assert_eq!(lon(&search("River Tower", 1, &[("layer", "poi")])[0]), 3.0);
    for q in ["Hill Museum", "Forest Museum", "Lime Museum"] {
        assert_eq!(lon(&search(q, 1, &[])[0]), 5.0, "{q}");
    }
    fs::remove_dir_all(dir).unwrap();
}
