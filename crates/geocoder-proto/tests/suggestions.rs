//! The optional tier must never truncate a submitted search.
use futures_executor::block_on;
use geocoder_proto::api::{autocomplete_answer, search_answer};
use geocoder_proto::fs::FsStorage;
use geocoder_proto::search::Index;
use geocoder_proto::suggest::Cache;
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn tiered_search_uses_one_page_and_keeps_full_search() {
    let dir = std::env::temp_dir().join(format!("suggest-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let id = "10000000-0000-4000-8000-000000000000";
    let mut rows = format!("{id}\tMontréal\t\tlocality\t\tCA-QC\tCA\t250\t45\t-73\t0\tMontreal|Ville-Marie\tdivision\t-74,44,-72,46\n");
    rows.push_str("20000000-0000-4000-8000-000000000000\tMontagne\t\tprimary\t\t\tFR\t190\t48\t2\t0\t\tstreet\t\n");
    rows.push_str("30000000-0000-4000-8000-000000000000\t東京駅\t\tstation\t\t\tJP\t220\t35\t139\t0\t\tpoi\t\n");
    rows.push_str(
        "40000000-0000-4000-8000-000000000000\tTiny Café\t\tcafe\t\t\tFR\t10\t48\t2\t0\t\tpoi\t\n",
    );
    rows.push_str("50000000-0000-4000-8000-000000000000\tSpring Hill\t\tlocality\t\t\tUS\t120\t41\t-71\t0\t|Other Village\tdivision\t\n");
    for i in 0..550 {
        rows.push_str(&format!("{i:08x}-0000-4000-8000-000000000000\tMonte {i}\t\tstation\t\t\tFR\t150\t48\t2\t0\t\tpoi\t\n"));
    }
    fs::write(dir.join("rows"), rows).unwrap();
    let run = |name, args: &[&str]| {
        assert!(Command::new(name)
            .args(args)
            .current_dir(&dir)
            .status()
            .unwrap()
            .success())
    };
    run(
        env!("CARGO_BIN_EXE_proto-build"),
        &["--snappy-records", "rows", "."],
    );
    let open = || block_on(Index::open(FsStorage::new(&dir))).unwrap();
    let params = |q: &str, extra: &[(&str, &str)]| {
        std::iter::once(("q", q))
            .chain(extra.iter().copied())
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    };
    let ask = |index: &Index<FsStorage>, q: &str, extra: &[(&str, &str)]| {
        block_on(search_answer(index, &params(q, extra), "fixture"))
    };
    let storage = FsStorage::new(&dir);
    let cache = Cache::default();
    let suggest = |q: &str, extra: &[(&str, &str)]| {
        block_on(autocomplete_answer(
            &storage,
            &cache,
            &params(q, extra),
            "fixture",
        ))
    };
    let disabled = ask(&open(), "mont", &[("autocomplete", "true")]);
    assert_eq!(disabled.0, 501);
    assert_eq!(disabled.1["error"], "autocomplete_disabled");
    let submit = [("autocomplete", "false")];
    let before = ask(&open(), "Tiny Café", &submit);
    assert_eq!(
        before.1["features"][0]["properties"]["geocoding"]["name"],
        "Tiny Café"
    );
    run(env!("CARGO_BIN_EXE_proto-suggest"), &["."]);
    let index = open();
    assert_eq!(ask(&index, "Tiny Café", &submit), before);
    assert_eq!(ask(&index, "Tiny Café", &[]), before);
    assert_eq!(before.1["geocoding"]["mode"], "search");
    assert_eq!(before.1["geocoding"]["query"]["limit"], 10);
    assert_eq!(ask(&index, "mont", &[("limit", "40")]).0, 200);
    assert_eq!(ask(&index, "mont", &[("limit", "41")]).0, 400);
    let prefix = suggest("mont", &[]);
    assert_eq!(prefix.1["geocoding"]["query"]["limit"], 5);
    assert_eq!(suggest("mont", &[("limit", "10")]).0, 200);
    assert_eq!(suggest("mont", &[("limit", "11")]).0, 400);
    for flag in ["1", "true"] {
        assert_eq!(ask(&index, "mont", &[("autocomplete", flag)]), prefix);
        assert_eq!(
            ask(&index, "mont", &[("autocomplete", flag), ("limit", "11")]).0,
            400
        );
    }
    for (q, params, expected) in [
        ("mont", vec![("types", "locality")], "Montréal"),
        (
            "mónt",
            vec![("bbox", "1,47,3,49"), ("layer", "street")],
            "Montagne",
        ),
        ("mont", vec![("proximity", "2,48")], "Montagne"),
        ("ville m", vec![], "Montréal"),
        ("東京", vec![], "東京駅"),
        ("spring h", vec![], "Spring Hill"),
        ("Monte 544", vec![], "Monte 544"),
    ] {
        let (status, body, reads, _) = suggest(q, &params);
        assert_eq!((status, reads), (200, 1));
        assert_eq!(body["geocoding"]["mode"], "suggest");
        let props = &body["features"][0]["properties"]["geocoding"];
        assert_eq!(props["name"], expected, "{q}");
        assert_eq!(props["match"], "prefix");
    }
    let (_, body, _, _) = suggest("mont", &[("types", "locality")]);
    assert_eq!(body["features"].as_array().unwrap().len(), 1);
    assert_eq!(body["features"][0]["bbox"], json!([-74., 44., -72., 46.]));
    for (q, params) in [
        ("mont", vec![("bbox", "-2,-2,2,2")]),
        ("mont", vec![("types", "country")]),
        ("Tiny Café", vec![]),
        ("Other Vill", vec![]),
    ] {
        let (status, body, reads, _) = suggest(q, &params);
        assert_eq!(status, 200);
        assert!(reads <= 1);
        assert_eq!(body["features"], json!([]));
    }
    assert_eq!(suggest("mont", &[("layer", "postcode,address")]).2, 0);
    // A cold suggestion request needs only these three files. A failed
    // directory load must not leave the cache permanently disabled.
    let isolated = dir.join("isolated");
    fs::create_dir(&isolated).unwrap();
    for name in ["meta.json", "suggest.bin"] {
        fs::copy(dir.join(name), isolated.join(name)).unwrap();
    }
    let cold = Cache::default();
    let isolated_storage = FsStorage::new(&isolated);
    let isolated_ask = || {
        block_on(autocomplete_answer(
            &isolated_storage,
            &cold,
            &params("mont", &[]),
            "fixture",
        ))
    };
    assert_eq!(isolated_ask().0, 503);
    fs::copy(dir.join("suggest.idx"), isolated.join("suggest.idx")).unwrap();
    assert_eq!(isolated_ask(), prefix);
    fs::remove_file(isolated.join("suggest.idx")).unwrap();
    assert_eq!(isolated_ask(), prefix);

    fs::write(dir.join("suggest.bin"), []).unwrap();
    assert_eq!(suggest("mont", &[]).0, 503);
    fs::write(dir.join("suggest.idx"), "L\t-1\tx\n").unwrap();
    assert_eq!(ask(&open(), "Tiny Café", &[]), before);
    assert_eq!(ask(&open(), "mont", &[("autocomplete", "true")]).0, 503);
    fs::remove_dir_all(dir).unwrap();
}
