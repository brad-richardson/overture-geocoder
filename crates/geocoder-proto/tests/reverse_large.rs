//! Exercise the production reverse reader with a synthetic >4 GiB point file.
//! Only the sparse index and requested ranges need real memory.
use geocoder_proto::reverse::{
    point_code, reverse, Layers, ReverseQuery, ReverseTables, BLOCKS, BLOCKS_INDEX,
    BLOCK_ROW_BYTES, POINTS, POINTS_INDEX, POINT_PAGE_ROWS, POINT_ROW_BYTES,
};
use geocoder_proto::search::Storage;
use std::cell::Cell;

const ROWS: u64 = 475_287_173;
const PAGE_BYTES: usize = POINT_PAGE_ROWS * POINT_ROW_BYTES;
const LAST: usize = 464_147;
// The apparent final page if the byte length were truncated before division.
const FALSE_LAST: usize = 114_622;

#[derive(Default)]
struct World {
    checked_full: Cell<bool>,
    checked_last: Cell<bool>,
}

impl Storage for World {
    async fn size(&self, file: &str) -> Result<Option<u64>, String> {
        Ok(match file {
            BLOCKS => Some(BLOCK_ROW_BYTES as u64), // closing row only
            POINTS => Some(ROWS * POINT_ROW_BYTES as u64),
            _ => None,
        })
    }

    async fn read_all(&self, file: &str) -> Result<Vec<u8>, String> {
        if file == "meta.json" {
            return Ok(b"{}".to_vec());
        }
        if file == BLOCKS_INDEX {
            return Ok(Vec::new());
        }
        assert_eq!(file, POINTS_INDEX);
        let mut keys = Vec::with_capacity((LAST + 1) * 8);
        for page in 0..=LAST {
            let code = match page {
                FALSE_LAST => point_code(100_000_000, 50_000_000),
                LAST => point_code(550_000_000, 700_000_000),
                p if p < FALSE_LAST => 0,
                _ => point_code(300_000_000, 300_000_000),
            };
            keys.extend_from_slice(&code.to_le_bytes());
        }
        Ok(keys)
    }

    async fn read(&self, file: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        assert_eq!(file, POINTS);
        let page = (offset / PAGE_BYTES as u64) as usize;
        assert_eq!(offset, page as u64 * PAGE_BYTES as u64);
        if page == LAST {
            assert_eq!(length, 645 * POINT_ROW_BYTES);
            assert_eq!(offset + length as u64, ROWS * POINT_ROW_BYTES as u64);
            self.checked_last.set(true);
        } else {
            assert!(page < LAST);
            assert_eq!(length, PAGE_BYTES);
            if page == FALSE_LAST {
                self.checked_full.set(true);
            }
        }
        // Dummy points at (0, 0) are outside both queries.
        Ok(vec![0; length])
    }
}

pub async fn check_world_pages() {
    let storage = World::default();
    let tables = ReverseTables::load(&storage).await.unwrap().unwrap();
    for (lat, lon) in [(10., 5.), (55., 70.)] {
        let query = ReverseQuery {
            bbox: None,
            lat,
            lon,
            layers: Layers::parse("address").unwrap(),
            radius_m: 5.,
            limit: 1,
        };
        let (found, stats) = reverse(&storage, &tables, &query).await.unwrap();
        assert!(stats.certain && found.is_empty());
    }
    assert!(storage.checked_full.get() && storage.checked_last.get());
}

#[test]
fn world_pages() {
    futures_executor::block_on(check_world_pages());
}

// A temporary cdylib compiles this same fixture against the wasm32 library.
// All reads in World are immediately ready, so no JS event loop is needed.
#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub extern "C" fn check_reverse() {
    use std::future::Future;
    use std::task::{Context, Waker};
    let future = std::pin::pin!(check_world_pages());
    assert!(future
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_ready());
}

/// Run with cargo test -p geocoder-proto --test reverse_large -- --ignored.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires a local wasm32-unknown-unknown target, cached crates and Node"]
fn world_pages_on_wasm32() {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = std::env::temp_dir().join(format!("proto-reverse-wasm-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::copy(root.join("../Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "reverse-fixture"
version = "0.0.1"
edition = "2021"
[lib]
crate-type = ["cdylib"]
path = {test:?}
[dependencies]
geocoder-proto = {{ path = {root:?} }}
"#,
            test = root.join("tests/reverse_large.rs")
        ),
    )
    .unwrap();
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--offline",
            "--release",
            "--lib",
            "--target-dir",
            "target",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(built.success());
    let result = Command::new("node")
        .args(["-e", "const mod=new WebAssembly.Module(require('fs').readFileSync(process.argv[1])); new WebAssembly.Instance(mod).exports.check_reverse()",
            "target/wasm32-unknown-unknown/release/reverse_fixture.wasm"])
        .current_dir(&dir)
        .status()
        .unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(result.success());
}
