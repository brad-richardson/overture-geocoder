//! Fail a trial when the encoder skips an eligible input row.
use std::fs;
use std::process::Command;

#[test]
fn check_encoded_count_against_raw_input() {
    let dir = std::env::temp_dir().join(format!("proto-count-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("addresses"),
        concat!(
            "US\tMA\tBoston\t02116\tMain\t1\t\t-71\t42\t00000000-0000-4000-8000-000000000001\n",
            "malformed\n"
        ),
    )
    .unwrap();
    let run = |expected| {
        Command::new(env!("CARGO_BIN_EXE_proto-numbers"))
            .current_dir(&dir)
            .args([
                "addresses",
                "streets",
                "numbers",
                "codes",
                "street-codes",
                expected,
            ])
            .output()
            .unwrap()
    };
    assert!(run("1").status.success());
    let output = run("2");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("expected 2 addresses, encoded 1"));
    fs::remove_dir_all(dir).unwrap();
}
