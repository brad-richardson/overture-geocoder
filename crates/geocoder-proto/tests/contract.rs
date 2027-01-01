//! Build with the actual command-line tools. Each stage starts with a new
//! tokenizer, matching the local and hosted build scripts.
use futures_executor::block_on;
use geocoder_proto::api::{id_answer, search_answer};
use geocoder_proto::fs::FsStorage;
use geocoder_proto::records;
use geocoder_proto::reverse::ReverseTables;
use geocoder_proto::search::{Index, Tables};
use serde_json::json;
use std::{collections::HashMap, fs, process::Command, rc::Rc};

#[test]
fn independent_build_steps_contract_and_pinning() {
    let dir = std::env::temp_dir().join(format!("proto-contract-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let id = "abcdabcd-0000-4000-8000-000000000000";
    let mut rows =
        format!("{id}\tMuseum\t\tmuseum\tTestville\tUS-MA\tUS\t170\t42\t-71\t0\t\tpoi\t\n");
    rows.push_str("10000000-0000-4000-8000-000000000000\tSankt Johann\t\tlocality\t\t\tAT\t240\t47.1\t15.1\t0\t\tdivision\t\n");
    for i in 0..145 {
        rows.push_str(&format!("{i:08x}-0000-4000-8000-000000000000\tPlace {i}\t\tcafe\tTestville\tUS-MA\tUS\t100\t42.0001\t-71\t0\t\tpoi\t\n"));
    }
    fs::write(dir.join("rows"), rows).unwrap();
    fs::write(dir.join("numbers.bin"), [0]).unwrap();
    for (bin, args) in [
        (
            env!("CARGO_BIN_EXE_proto-build"),
            &["--snappy-records", "rows", "."][..],
        ),
        (env!("CARGO_BIN_EXE_proto-names"), &["."][..]),
        (env!("CARGO_BIN_EXE_proto-reverse"), &["."][..]),
    ] {
        assert!(Command::new(bin)
            .current_dir(&dir)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    let storage = FsStorage::new(&dir);
    let tables = block_on(Tables::load(&storage)).unwrap();
    let rev = block_on(ReverseTables::load(&storage)).unwrap();
    let index = Index::new(FsStorage::new(&dir), Rc::new(tables));
    let ask = |pairs: &[(&str, &str)]| {
        let params: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        block_on(search_answer(&index, &params, "fixture"))
    };
    for (k, v) in [
        ("lat", "1"),
        ("lon", "1"),
        ("layer", "poi"),
        ("countrycode", "NZ"),
        ("lang", "fr"),
        ("proximity", "0,NaN"),
        ("proximity", "181,0"),
        ("limit", "41"),
        ("autocomplete", "maybe"),
        ("fresh", "1"),
    ] {
        let (status, _, reads, _) = ask(&[("q", "Museum"), (k, v)]);
        assert_eq!((status, reads), (400, 0), "{k}");
    }
    let (_, answer, _, _) = ask(&[
        ("q", "Sankt Johann"),
        ("autocomplete", "false"),
        ("debug", "1"),
    ]);
    assert_eq!(answer["debug"]["answered_by"], "name table");
    let (_, a, _, _) = ask(&[
        ("q", "Museum"),
        ("lat", "42"),
        ("lon", "-71"),
        ("autocomplete", "0"),
    ]);
    let (_, b, _, _) = ask(&[
        ("q", "Museum"),
        ("proximity", "-71,42"),
        ("autocomplete", "false"),
    ]);
    assert_eq!(a, b);
    assert_eq!(a["features"][0]["id"], id);
    assert_eq!(
        a["features"][0]["geometry"]["coordinates"],
        json!([-71.0, 42.0])
    );
    let mut v1 = json!({"id":id,"data_version":"build1","bbox":{"xmin":-71,"xmax":-71,"ymin":42,"ymax":42},"last_seen_release":"old-release","exists_in_current_release":true});
    let lookup = |body: &serde_json::Value, pin| {
        block_on(id_answer(
            &storage,
            rev.as_ref(),
            "ABCDABCD000040008000000000000000",
            body,
            "fixture",
            pin,
        ))
    };
    let (status, matched, _, _) = lookup(&v1, Some("build1"));
    assert_eq!(status, 200);
    assert_eq!(matched["features"][0]["id"], id);
    assert_eq!(matched["geocoding"]["id_result"], "feature");
    assert_eq!(matched["geocoding"]["id_index_version"], "build1");
    for pin in [None, Some("other")] {
        let (status, unpaired, reads, _) = lookup(&v1, pin);
        assert_eq!((status, reads), (200, 0));
        assert_eq!(unpaired["geocoding"]["id_result"], "locator");
        let f = &unpaired["features"][0];
        assert!(f["geometry"].is_null());
        assert_eq!(f["bbox"], json!([-71.0, 42.0, -71.0, 42.0]));
        assert_eq!(
            f["properties"]["geocoding"]["last_seen_release"],
            "old-release"
        );
        assert!(f["properties"]["geocoding"]
            .get("overture_release")
            .is_none());
    }
    let mut legacy = v1.clone();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("exists_in_current_release");
    assert_eq!(lookup(&legacy, Some("build1")).2, 0);
    v1["exists_in_current_release"] = json!(false);
    assert_eq!(lookup(&v1, Some("build1")).2, 0);
    v1["bbox"]["xmax"] = json!(999);
    assert_eq!(lookup(&v1, None).0, 502);
    v1["bbox"]["xmax"] = json!(-71);
    v1["id"] = json!("different");
    assert_eq!(lookup(&v1, None).0, 502);
    let path = dir.join("records.bin");
    let mut data = fs::read(&path).unwrap();
    let decoded = block_on(records::read(&storage, "records.bin", 0, data.len(), true)).unwrap();
    assert_eq!(decoded.iter().filter(|&&c| c == b'\n').count(), 147);
    data[0] = 1;
    fs::write(&path, &data).unwrap();
    assert!(records::Scan::open(&dir).is_err());
    assert!(block_on(records::read(&storage, "records.bin", 0, data.len(), true)).is_err());
    fs::remove_dir_all(dir).unwrap();
}
