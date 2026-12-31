//! The metadata decides which indexes exist. Everything it names can start
//! loading while the first file is still in flight.
use std::cell::RefCell;
use std::future::{pending, Future};
use std::task::Context;

use futures_util::task::noop_waker_ref;
use geocoder_proto::search::{Storage, Tables};

struct Probe {
    meta: &'static str,
    files: RefCell<Vec<String>>,
    sizes: RefCell<Vec<String>>,
}

impl Storage for Probe {
    async fn read(&self, _: &str, _: u64, _: usize) -> Result<Vec<u8>, String> {
        unreachable!("table loading uses whole files")
    }

    async fn read_all(&self, name: &str) -> Result<Vec<u8>, String> {
        if name == "meta.json" {
            return Ok(self.meta.as_bytes().to_vec());
        }
        self.files.borrow_mut().push(name.to_owned());
        pending().await
    }

    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.sizes.borrow_mut().push(name.to_owned());
        pending().await
    }
}

#[test]
fn independent_table_reads_start_together() {
    for (meta, dictionary, optional) in [
        (r#"{"tables":"steps"}"#, "terms.idx", &[][..]),
        (
            r#"{"tables":"steps","inline_df":24,"pointer_rows":1,"name_pages":1}"#,
            "terms-inline.idx",
            &[
                "skips.bin",
                "areas.bloom",
                "common.terms",
                "pointers.idx",
                "names.idx",
            ][..],
        ),
    ] {
        let storage = Probe {
            meta,
            files: RefCell::default(),
            sizes: RefCell::default(),
        };
        let mut load = std::pin::pin!(Tables::load(&storage));
        let mut cx = Context::from_waker(noop_waker_ref());
        assert!(load.as_mut().poll(&mut cx).is_pending());
        let mut expected = vec![
            dictionary,
            "cells.idx",
            "records.idx",
            "areas.idx",
            "fuzzy.idx",
            "locality.idx",
        ];
        expected.extend_from_slice(optional);
        expected.sort_unstable();
        let mut files = storage.files.borrow_mut();
        files.sort_unstable();
        assert_eq!(*files, expected);
        let mut sizes = storage.sizes.borrow_mut();
        sizes.sort_unstable();
        assert_eq!(
            *sizes,
            [
                "areas.bin",
                "fuzzy.bin",
                "locality.bin",
                "numbers.bin",
                &dictionary.replace(".idx", ".dict"),
            ]
        );
    }
}
