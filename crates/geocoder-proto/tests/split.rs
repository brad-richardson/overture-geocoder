//! Split index contract, including house envelopes and optional reverse grid.
use futures_executor::block_on;
use geocoder_proto::api::search_answer;
use geocoder_proto::fs::FsStorage;
use geocoder_proto::search::Index;
use std::{fs, process::Command};

#[test]
fn split_profile_preserves_houses_and_guards_old_prefix_path() {
    let dir = std::env::temp_dir().join(format!("split-search-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |bin, args: &[&str]| {
        assert!(Command::new(bin)
            .current_dir(&dir)
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    fs::write(dir.join("raw"),concat!(
        "US\tMA\tBoston\t02101\tStreetname\t10\t\t-71.1\t42.1\t10000000-0000-4000-8000-000000000000\n",
        "US\tMA\tBoston\t02101\tStreetname\t11\t\t-71.3\t42.3\t20000000-0000-4000-8000-000000000000\n"
    )).unwrap();
    run(
        env!("CARGO_BIN_EXE_proto-numbers"),
        &[
            "--block-extents",
            "raw",
            "streets",
            "numbers.bin",
            "postcodes",
            "codes",
            "2",
        ],
    );
    let mut rows = fs::read_to_string(dir.join("streets")).unwrap();
    assert!(rows.contains("\tb:"));
    rows.push_str("30000000-0000-4000-8000-000000000000\tBoston\t\tlocality\t\tUS-MA\tUS\t250\t42\t-71\t0\t\tdivision\t\n");
    fs::write(dir.join("rows"), rows).unwrap();
    run(
        env!("CARGO_BIN_EXE_proto-build"),
        &["--split-search", "--snappy-records", "rows", "."],
    );
    run(env!("CARGO_BIN_EXE_proto-reverse"), &["."]);
    let dict = fs::read(dir.join("terms.dict")).unwrap();
    assert_ne!(dict[2], 1);
    let open = || block_on(Index::open(FsStorage::new(&dir)));
    let index = open().unwrap();
    let ask = |args: &[(&str, &str)]| {
        let params = args
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let r = block_on(search_answer(&index, &params, "test"));
        assert_eq!(r.0, 200);
        (r.1["features"].clone(), r.2)
    };
    assert_eq!(ask(&[("q", "Bos"), ("autocomplete", "1")]).1, 1);
    for text in ["10 Streetname", "10 Stretname"] {
        let (hits, _) = ask(&[
            ("q", text),
            ("layer", "address"),
            ("bbox", "-71.1,42.1,-71.09,42.11"),
        ]);
        assert_eq!(
            hits[0]["properties"]["geocoding"]["housenumber"], "10",
            "{hits}"
        );
    }
    assert_eq!(
        ask(&[
            ("q", "10 Streetname"),
            ("bbox", "1,1,2,2"),
            ("layer", "address")
        ])
        .1,
        0
    );
    assert!(
        ask(&[
            ("q", "10 Streetname"),
            ("viewbox", "1,1,2,2"),
            ("layer", "address")
        ])
        .1 > 0
    );
    let meta = dir.join("meta.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&meta).unwrap()).unwrap();
    assert_eq!(
        value["postal_aliases"],
        geocoder_proto::format::POSTAL_ALIASES
    );
    value["postal_aliases"] = serde_json::json!("future-codec");
    fs::write(&meta, value.to_string()).unwrap();
    assert!(open().is_err());
    // A previous split index stores the country hash in every posting.
    value.as_object_mut().unwrap().remove("postal_aliases");
    fs::write(&meta, value.to_string()).unwrap();
    assert!(open().is_ok());
    value.as_object_mut().unwrap().remove("suggestions");
    fs::write(meta, value.to_string()).unwrap();
    assert!(open().is_err());
    fs::remove_dir_all(dir).unwrap();
}
