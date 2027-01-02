//! Exercise real number blocks and the public result shape on a tiny fixture.
use futures_executor::block_on;
use geocoder_proto::api::search_answer;
use geocoder_proto::fs::FsStorage;
use geocoder_proto::numbers::BlockWriter;
use geocoder_proto::search::{Index, Tables};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::rc::Rc;

#[test]
fn house_matches_the_requested_postcode_and_number_components() {
    let dir = std::env::temp_dir().join(format!("proto-addresses-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut rows = String::new();
    let mut numbers = Vec::new();
    let mut next = 0;
    let mut add = |country, city, street, codes, houses: &[(&str, &str, &str)]| {
        let mut block = BlockWriter::default();
        for (number, unit, code) in houses {
            next += 1;
            block.push(
                number,
                unit,
                code,
                -71.0,
                if *unit == "B" { 42.001 } else { 42.0 },
                &format!("{next:08x}-0000-4000-8000-000000000000"),
            );
        }
        let bytes = block.finish();
        rows.push_str(&format!("n:{:x}:{:x}\t{street}\t{codes}\taddress\t{city}\t\t{country}\t110\t42\t-71\t0\t\taddress\t\n",
                               numbers.len(), bytes.len()));
        numbers.extend(bytes);
    };
    add(
        "US",
        "Testville",
        "Main Street",
        "01234 01235",
        &[
            ("10", "A", "01234"),
            ("12", "", "01235"),
            ("14", "", "01234"),
            ("14", "B", "01235"),
            ("16bis", "", "01235"),
            ("18", "B", "01235"),
        ],
    );
    add(
        "SK",
        "Mesto",
        "Hlavná",
        "",
        &[("1234", "", ""), ("1/234", "", ""), ("12/34", "", "")],
    );
    add(
        "CO",
        "Bogotá",
        "CL 7",
        "",
        &[("1234", "", ""), ("1 234", "", ""), ("12 34", "", "")],
    );
    add(
        "TW",
        "三民里",
        "三民路",
        "",
        &[
            ("１２", "之１號", ""),
            ("１２號", "３樓", ""),
            ("１３", "之２號", ""),
            ("１４號", "", ""),
            ("15號", "", ""),
            ("16", "號", ""),
        ],
    );
    // A lane off the requested road has 13號, but the road has only 13.
    add("TW", "三民里", "三民路７巷", "", &[("１３號", "", "")]);
    fs::write(dir.join("rows"), rows).unwrap();
    fs::write(dir.join("numbers.bin"), numbers).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_proto-build"))
        .current_dir(&dir)
        .args(["rows", "."])
        .status()
        .unwrap();
    assert!(status.success());
    let storage = FsStorage::new(&dir);
    let tables = block_on(Tables::load(&storage)).unwrap();
    let index = Index::new(storage, Rc::new(tables));
    let search = |text: &str, explicit| {
        let mut params = HashMap::from([("q".to_string(), text.to_string())]);
        if explicit {
            params.insert("autocomplete".into(), "false".into());
        }
        let (status, data, _, _) = block_on(search_answer(&index, &params, "fixture"));
        assert_eq!(status, 200);
        data["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["properties"]["geocoding"].clone())
            .collect::<Vec<_>>()
    };
    for explicit in [false, true] {
        for q in [
            "三民路13號, 三民里, TW",
            "三民路 13 號, 三民里, TW",
            "三民路 13 號",
            "13號 三民路",
            "三民路13號",
            "三民路 １３號, 三民里",
            "三民路 14, 三民里, TW",
            "三民路15h, 三民里, TW",
            "三民路16號, 三民里, TW",
            "12 Main Street 01234",
            "10 Main Street 01235",
            "01234 12",
            "12 Main Street 99999",
            "12 Main Street, 01234 Testville MA",
            "Hlavná 123/4, Mesto, SK",
            "CL 7 123 4, Bogotá, CO",
            "12 Main Street Testville 01234",
            "12 Main Street, 01234 Testville",
            "16b Main Street 01234",
            "18b Main Street 01234",
        ] {
            let results = search(q, explicit);
            assert!(
                results.iter().all(|r| r["layer"] != "address"),
                "{q}: {results:?}"
            );
        }
        let hit = &search("14 Main Street 01235", explicit)[0];
        assert_eq!(hit["postcode"], "01235");
        assert_eq!(hit["housenumber"], "14");
        assert_eq!(hit["unit"], "B");
        // Both rows can be present on one street. Preserve the spelling
        // and unit from the selected source row, including digit width.
        for (q, house, unit) in [
            ("三民路12號, 三民里, TW", "１２號", "３樓"),
            ("三民路 １２號, 三民里, TW", "１２號", "３樓"),
            ("12號 三民路, 三民里, TW", "１２號", "３樓"),
            ("三民路 12, 三民里, TW", "１２", "之１號"),
            ("三民路１５號", "15號", ""),
            ("三民路7巷13號, 三民里, TW", "１３號", ""),
        ] {
            let results = search(q, explicit);
            let hit = &results[0];
            assert_eq!(hit["housenumber"], house, "{q}: {results:?}");
            assert_eq!(hit["unit"].as_str().unwrap_or(""), unit, "{q}");
            assert!(
                results
                    .iter()
                    .all(|r| r["layer"] != "address" || r["housenumber"] == house),
                "{q}: {results:?}"
            );
        }
        for (q, n) in [
            ("12 Main Street 01235", "12"),
            ("01235 12", "12"),
            ("12 Main Street Testville", "12"),
            ("12 Main Street, 01235 Testville", "12"),
            ("12 Main Street Testville 01235", "12"),
            ("Hlavná 12/34, Mesto, SK", "12/34"),
            ("Hlavná 1/234, Mesto, SK", "1/234"),
            ("CL 7 12 34, Bogotá, CO", "12 34"),
            ("CL 7 1 234, Bogotá, CO", "1 234"),
        ] {
            let results = search(q, explicit);
            assert_eq!(results[0]["housenumber"], n, "{q}: {results:?}");
        }
    }
    // A street block's point and the unit without a suffix are both
    // outside this box. Filtering after choosing a unit loses 14 B.
    let mut params = HashMap::from([
        ("q".into(), "14 Main Street Testville".into()),
        ("layer".into(), "address".into()),
        ("bbox".into(), "-71.1,42.0005,-70.9,42.002".into()),
        ("limit".into(), "1".into()),
        ("autocomplete".into(), "false".into()),
    ]);
    let (_, body, _, _) = block_on(search_answer(&index, &params, "fixture"));
    let g = &body["features"][0]["properties"]["geocoding"];
    assert_eq!(g["unit"], "B");
    assert_eq!(g["layer"], "address");
    params.insert("q".into(), "12 Main Street Testville".into());
    assert_eq!(
        block_on(search_answer(&index, &params, "fixture")).1["features"],
        json!([])
    );
    // The same token is tried in both typo passes. This tiny directory
    // has just one page, so each deletion key costs at most one read.
    // Run twice on the same index to check cache scope.
    params.insert("q".into(), "12 Main".into());
    for _ in 0..2 {
        let (status, reply, _, _) = block_on(geocoder_proto::api::forward(&index, &params));
        assert_eq!(status, 200);
        let reads = reply["metadata"]["storage"]["fuzzy"][0].as_u64().unwrap();
        assert!(
            (1..=geocoder_proto::text::deletion_keys("main").len() as u64).contains(&reads),
            "{reply}"
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}
