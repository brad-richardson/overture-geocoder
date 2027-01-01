//! Qualified towns can share a suffix. The interpretation of the street
//! must leave room for the complete locality name.
use futures_executor::block_on;
use geocoder_proto::{api::search_answer, fs::FsStorage, search::Index};
use std::{fs, process::Command};

#[test]
fn address_in_longer_qualified_town() {
    let dir = std::env::temp_dir().join(format!("qualified-town-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    // The provider has the region abbreviation in its city field. Only
    // containment can confirm the locality of the address.
    fs::write(
        dir.join("raw"),
        concat!(
            "US\tNY\tNY\t10032\tW 163 ST\t100\t\t-73.94\t40.83\t10000000-0000-4000-8000-000000000000\n",
            "US\tNY\tYork\t14592\tW 163 ST\t100\t\t-77.89\t42.87\t40000000-0000-4000-8000-000000000000\n",
        ),
    )
    .unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_proto-numbers"))
        .current_dir(&dir)
        .args([
            "--block-extents",
            "raw",
            "streets",
            "numbers.bin",
            "postcodes",
            "codes",
            "2",
        ])
        .status()
        .unwrap()
        .success());
    let street = fs::read_to_string(dir.join("streets")).unwrap();
    let mut rows = String::new();
    for (line, area) in street.lines().zip(["22222222", "33333333"]) {
        rows.push_str(&format!("{line}\t{area}\n"));
    }
    rows.push_str(concat!(
        "22222222-0000-4000-8000-000000000000\tNew York\t\tlocality\t\tUS-NY\tUS\t250\t40.75\t-73.95\t0\t\tdivision\t-74.3,40.5,-73.7,40.95\n",
        "33333333-0000-4000-8000-000000000000\tYork\t\tlocality\t\tUS-NY\tUS\t180\t42.87\t-77.89\t0\t\tdivision\t-78,42.8,-77.8,42.95\n",
    ));
    fs::write(dir.join("rows"), rows).unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_proto-build"))
        .current_dir(&dir)
        .args(["--split-search", "rows", "."])
        .status()
        .unwrap()
        .success());
    let index = block_on(Index::open(FsStorage::new(&dir))).unwrap();
    for (town, expected) in [
        ("New York", "10000000-0000-4000-8000-000000000000"),
        ("York", "40000000-0000-4000-8000-000000000000"),
    ] {
        let params = [
            ("q".into(), format!("100 West 163rd Street {town} NY")),
            ("layer".into(), "address".into()),
        ]
        .into_iter()
        .collect();
        let (status, body, _, _) = block_on(search_answer(&index, &params, "test"));
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            index.pass_reads().len(),
            2,
            "expected a strict match, got {body}"
        );
        assert_eq!(body["features"][0]["id"], expected, "{body}");
    }
    fs::remove_dir_all(dir).unwrap();
}
