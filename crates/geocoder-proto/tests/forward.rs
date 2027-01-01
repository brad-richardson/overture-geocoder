//! Exercise the public search parameters on a tiny index built from rows.
use futures_executor::block_on;
use geocoder_proto::api::{forward, search_answer};
use geocoder_proto::build;
use geocoder_proto::fs::FsStorage;
use geocoder_proto::search::{Index, Tables};
use std::collections::HashMap;
use std::rc::Rc;

#[test]
fn viewport_and_global_ranking() {
    let dir = std::env::temp_dir().join(format!("proto-forward-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let rows = dir.join("input.tsv");
    let mut text = String::new();
    for (i, (name, category, lon, rank)) in [
        ("Old Mill", "museum", 2.0, 170),
        ("Old Mill", "museum", 2.001, 170), // duplicates alone add no weight
        ("Old Mill", "museum", 10.0, 150),
        ("Old Mill Tours", "tour", 10.001, 110),
        ("Old Mill", "museum", 19.0, 170),
        ("Old Mill Cafe", "cafe", 19.2, 110), // too far away
    ]
    .iter()
    .enumerate()
    {
        text.push_str(&format!("{i:08x}-0000-4000-8000-000000000000\t{name}\t\t{category}\t\t\t\t{rank}\t0\t{lon}\t0\t\tpoi\n"));
    }
    std::fs::write(&rows, text).unwrap();
    build::build(&rows, &dir, &mut |_| {}).unwrap();
    let storage = FsStorage::new(&dir);
    let tables = block_on(Tables::load(&storage)).unwrap();
    let index = Index::new(storage, Rc::new(tables));
    let mut query = HashMap::from([
        ("q".into(), "Old Mill".into()),
        ("autocomplete".into(), "false".into()),
    ]);
    let (status, body, _, _) = block_on(forward(&index, &query));
    assert_eq!(status, 200);
    assert_eq!(body["features"][0]["geometry"]["coordinates"][0], 10.0);
    query.insert("viewbox".into(), "18,-1,20,1".into());
    let (status, body, _, _) = block_on(search_answer(&index, &query, "fixture"));
    assert_eq!(status, 200);
    assert_eq!(body["geocoding"]["query"]["lon"], 19.0);
    assert_eq!(
        body["geocoding"]["query"]["viewbox"],
        serde_json::json!([18.0, -1.0, 20.0, 1.0])
    );
    assert_eq!(body["features"][0]["geometry"]["coordinates"][0], 19.0);
    assert!(body["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["geometry"]["coordinates"][0] == 2.0));
    query.insert("proximity".into(), "2,0".into());
    let (status, _, reads, _) = block_on(forward(&index, &query));
    assert_eq!((status, reads), (400, 0));
    query.remove("viewbox");
    let (_, body, _, _) = block_on(forward(&index, &query));
    assert_eq!(body["features"][0]["geometry"]["coordinates"][0], 2.0);
    query.remove("proximity");
    query.insert("viewbox".into(), "2,0,2,1".into());
    assert_eq!(block_on(search_answer(&index, &query, "fixture")).0, 400);
    std::fs::remove_dir_all(dir).unwrap();
}
