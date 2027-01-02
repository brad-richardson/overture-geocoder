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
    add(
        "SK",
        "Mesto",
        "Lesná",
        "",
        &[("1234B", "", ""), ("12/34B", "", "")],
    );
    add(
        "LT",
        "Vilnius",
        "Saulės g.",
        "LT01234",
        &[("5", "", "LT-01234"), ("15", "", "LT-01234")],
    );
    add(
        "CA",
        "Ottawa",
        "Maple Street",
        "K1A0B1 K1A0B2",
        &[("10", "A", "K1A0B1"), ("10", "B", "K1A0B2"), ("11", "", "")],
    );
    add(
        "BR",
        "Recife",
        "Rua Verde",
        "50000010",
        &[("10", "", "50000-010")],
    );
    add(
        "CH",
        "Bern",
        "Seestrasse",
        "3000 3001",
        &[
            ("1.234", "", "3000"),
            ("12.34", "", "3000"),
            ("12.34", "X", "3001"),
            ("1234", "", "3000"),
            ("45.67", "", "3000"),
        ],
    );
    add(
        "EE",
        "Tartu",
        "Pikk",
        "",
        &[("1234", "", ""), ("12/34", "", "")],
    );
    add(
        "NL",
        "Delft",
        "Kade",
        "1234AB",
        &[("12G3", "", "1234AB"), ("12-G3", "", "1234AB")],
    );
    add(
        "AU",
        "Sydney",
        "Park Road",
        "",
        &[("1214", "", ""), ("12-14", "", ""), ("12", "", "")],
    );
    add(
        "JP",
        "板橋区",
        "加賀二丁目",
        "",
        &[
            ("65", "", ""),
            ("67", "", ""),
            ("6-7", "", ""),
            ("12-34", "", ""),
            ("12", "", ""),
            ("34", "", ""),
        ],
    );
    add(
        "CO",
        "Bogotá",
        "CL 77",
        "",
        &[("12", "", ""), ("3 4", "", "")],
    );
    // A nearby locality point has a search radius but no polygon.
    // Repeating street grids can put the same address in both towns.
    add(
        "CO",
        "Soacha",
        "CL 77",
        "",
        &[("5 6", "", ""), ("3 4", "", "")],
    );
    add(
        "BR",
        "São Paulo",
        "RUA JOSE MARIA FERREIRA DE CASTRO",
        "05344050 05344051",
        &[("88", "", "05344-050"), ("89", "", "05344-051")],
    );
    add(
        "BR",
        "São Paulo",
        "Rua Cidade",
        "05344051",
        &[("88", "", "05344-051")],
    );
    add(
        "PT",
        "Lisboa",
        "Outra Rua",
        "05344050",
        &[("88", "", "05344-050")],
    );
    add(
        "RS",
        "BAČKA TOPOLA-GRAD",
        "7. JULA",
        "",
        &[("47", "", ""), ("40", "", "")],
    );
    add(
        "UY",
        "Maldonado",
        "6 DE JULIO DE 1784",
        "",
        &[("14", "", "")],
    );
    add("US", "Fairville", "7. JULA", "", &[("47", "", "")]);
    add("US", "Testville", "JULA 47", "", &[("7", "", "")]);
    add("US", "Testville", "7. JULA", "", &[("47", "", "")]);
    rows.push_str("abcdefff-0000-4000-8000-000000000000\tBogotá\t\tlocality\t\t\tCO\t200\t42\t-71\t0\t\tdivision\t\n");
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
    for (q, number, country) in [
        ("Rua Jose Maria Ferreira de Castro 88, 5344050", "88", "BR"),
        ("Rua Jose Maria Ferreira de Castro 88, 05344050", "88", "BR"),
        ("7. JULA 47 BAČKA TOPOLA-GRAD", "47", "RS"),
        ("6 DE JULIO DE 1784 14 Maldonado", "14", "UY"),
        ("7. JULA 47 Fairville", "47", "US"),
        // Don't displace an ordinary strict hit with an alternate reading.
        ("7. JULA 47 Testville", "7", "US"),
    ] {
        let results = search(q, true);
        let hit = &results[0];
        assert_eq!(hit["match"], "strict", "{q}: {hit}");
        assert_eq!(hit["country_code"], country, "{q}: {hit}");
        assert_eq!(hit["housenumber"], number, "{q}: {hit}");
        if country == "BR" {
            assert_eq!(hit["postcode"], "05344-050");
        }
    }
    for q in [
        "6 DE JULIO DE 1784 14th Maldonado",
        "Rua Cidade 88, São Paulo 5344050",
        "Rua Cidade 88, São Paulo 05344050",
    ] {
        let results = search(q, true);
        assert!(
            results.iter().all(|r| r["layer"] != "address"),
            "{q}: {results:?}"
        );
    }
    assert_eq!(
        search("Outra Rua 88, 5344050", true)[0]["match"],
        "ignored_locality"
    );
    for q in [
        "Rua Jose Maria Ferreira de Castro 88, 5344051",
        "Rua Jose Maria Ferreira de Castro 90, 5344050",
        "Rua Cidade 88, 5344050",
        "7. JULA 46 BAČKA TOPOLA-GRAD",
    ] {
        assert!(search(q, true).is_empty(), "{q}");
    }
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
            "Lesná 1/234B, Mesto, Slovensko",
            "CL 7 123 4, Bogotá, Colombia",
            "CL 7 # 123-4, Bogotá, Colombia",
            "加賀二丁目6-5 板橋区 東京都",
            "加賀二丁目 6-5 板橋区",
            "CL 77 #1-2, Bogotá, CO",
            "CL 77 #5-6, Bogotá, Colombia",
            "Seestrasse 123.4, Bern, CH",
            "Pikk 1/234, Tartu, EE",
            "Kade 12G-3, Delft, NL",
            "1-214 Park Road, Sydney, AU",
            "Park Road 12-16, Sydney, AU",
            "加賀二丁目 6-5, 板橋区, JP",
            "板橋区加賀二丁目６番地５",
            "加賀二丁目 ６－５, 板橋区, JP",
            "加賀二丁目6-5, 板橋区, JP",
            "板橋区加賀二丁目1234",
            "Seestrasse 4567, Bern, CH",
            "Seestrasse 12.34, 3002 Bern, CH",
            "Kade 12-G3, 1234 CD Delft, NL",
            "Saulės g. 5, LT-99999 Vilnius, LT",
            "10 Maple Street, Ottawa K1A 0B9, CA",
            "11 Maple Street, Ottawa K1A 0B1, Canada",
            "Rua Verde 10, Recife 50000-011, BR",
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
            ("Lesná 12/34b, Mesto, Slovakia", "12/34B"),
            ("Lesná 12/34B, Mesto, Slovensko", "12/34B"),
            ("CL 7 12 34, Bogotá, Colombia", "12 34"),
            ("CL 7 # 12-34, Bogotá, Colombia", "12 34"),
            ("CL 77 #3-4, Bogotá, Colombia", "3 4"),
            ("加賀二丁目 6-7 板橋区", "6-7"),
            ("加賀二丁目6-7 板橋区", "6-7"),
            ("Saulės g. 5, Vilnius, LT", "5"),
            ("Saulės g. 5, LT-01234 Vilnius, Lithuania", "5"),
            ("Seestrasse 12.34, Bern, CH", "12.34"),
            ("Seestrasse 1.234, Bern, Switzerland", "1.234"),
            ("Pikk 12/34, Tartu, EE", "12/34"),
            ("Kade 12-G3, Delft, NL", "12-G3"),
            ("12-14 Park Road, Sydney, AU", "12-14"),
            ("Park Road 12-14, Sydney, Australia", "12-14"),
            ("加賀二丁目 6-7, 板橋区, JP", "6-7"),
            ("板橋区加賀二丁目６番地７", "6-7"),
            ("加賀二丁目６－７, 板橋区, 日本", "6-7"),
            ("板橋区加賀二丁目12番地34", "12-34"),
            ("加賀二丁目12-34, 板橋区, Japan", "12-34"),
            ("Seestrasse 1234, Bern, CH", "1234"),
            ("Kade 12-G3, 1234 AB Delft, NL", "12-G3"),
            ("Rua Verde 10, Recife 50000-010, Brasil", "10"),
            ("Rua Verde 10, 50000010 Recife, BR", "10"),
            ("Hlavná 1/234, Mesto, SK", "1/234"),
            ("CL 7 12 34, Bogotá, CO", "12 34"),
            ("CL 7 1 234, Bogotá, CO", "1 234"),
        ] {
            let results = search(q, explicit);
            assert_eq!(
                results.first().map(|r| &r["housenumber"]),
                Some(&json!(n)),
                "{q}: {results:?}"
            );
        }
        let hits = search("CL 77 #3-4, Bogotá, Colombia", explicit);
        assert!(
            hits.iter()
                .all(|r| r["layer"] != "address" || r["city"] == "Bogotá"),
            "{hits:?}"
        );
        let hits = search("Seestrasse 12.34, 3001 Bern, CH", explicit);
        assert_eq!(hits[0]["unit"], "X");
        assert_eq!(hits[0]["postcode"], "3001");
        for q in [
            "10 Maple Street, Ottawa K1A 0B2, Canada",
            "10 Maple Street, K1A0B2 Ottawa, CA",
        ] {
            let results = search(q, explicit);
            assert!(!results.is_empty(), "{q}");
            assert_eq!(results[0]["unit"], "B", "{q}");
            assert!(
                results
                    .iter()
                    .all(|r| r["layer"] != "address" || r["postcode"] == "K1A0B2"),
                "{q}: {results:?}"
            );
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
