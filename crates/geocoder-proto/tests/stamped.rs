//! Reference a fresh address block directly even if a second block with
//! a different locality has exactly the same street name and center.
use std::fs;
use std::process::Command;

#[test]
fn same_export_preserves_colliding_address_streets() {
    let dir = std::env::temp_dir().join(format!("proto-stamped-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let road = "00000000-0000-4000-8000-000000000001";
    fs::write(
        dir.join("roads"),
        format!("{road}\tMain\t\troad\t\t\tUS\t120\t42\t-71\t0\t\tstreet\t\n"),
    )
    .unwrap();
    fs::write(
        dir.join("streets"),
        concat!(
            "n:a:1\tMain\t\taddress\tNorth\tUS-MA\tUS\t100\t42\t-71\t0\t\taddress\taaaa\n",
            "n:b:1\tMain\t\taddress\tSouth\tUS-MA\tUS\t100\t42\t-71\t0\t\taddress\tbbbb\n",
        ),
    )
    .unwrap();
    fs::write(dir.join("codes"), "n:b:1\t01234\nn:a:1\t01235\n").unwrap();
    fs::write(dir.join("postcodes"), "").unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_proto-join"))
        .current_dir(&dir)
        .args(["--stamped", "roads", "streets", "codes", "postcodes", "out"])
        .status()
        .unwrap();
    assert!(status.success());
    let text = fs::read_to_string(dir.join("out")).unwrap();
    let rows: Vec<_> = text.lines().collect();
    assert_eq!(rows.len(), 3);
    for (row, key, city, code, area) in [
        (rows[1], "a", "North", "01235", "aaaa"),
        (rows[2], "b", "South", "01234", "bbbb"),
    ] {
        assert!(row.starts_with(&format!(
            "n:{key}:1:{road}\tMain\t{code}\taddress\t{city}\t"
        )));
        assert_eq!(row.split('\t').next_back(), Some(area));
    }
    fs::remove_dir_all(dir).unwrap();
}
