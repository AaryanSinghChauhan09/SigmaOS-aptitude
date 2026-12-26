// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use sigmaos_aptitude::{Mark, MarkSet};
use std::process::Command;

#[test]
fn mark_set_rejects_empty_and_redundant_marks() {
    // Arrange
    let mut set = MarkSet::new();

    // Act
    let empty = set.mark("  ", Mark::Install);
    set.mark("vim", Mark::Hold).expect("first mark");
    let dup = set.mark("vim", Mark::Hold);

    // Assert
    assert!(empty.is_err());
    assert!(dup.is_err());
    assert_eq!(set.get("vim"), Some(Mark::Hold));
}

#[test]
fn cli_mark_list_and_unmark_in_isolated_state() {
    // Arrange
    let bin = env!("CARGO_BIN_EXE_sigmaos_aptitude");
    let state = std::env::temp_dir().join(format!(
        "sigmaos-aptitude-it-{}-{}.marks",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    // Act
    let mark = Command::new(bin)
        .env("SIGMAOS_APTITUDE_MARKS", &state)
        .args(["mark", "hold", "sigma-kernel"])
        .output()
        .expect("mark");
    let list = Command::new(bin)
        .env("SIGMAOS_APTITUDE_MARKS", &state)
        .arg("list")
        .output()
        .expect("list");
    let unmark = Command::new(bin)
        .env("SIGMAOS_APTITUDE_MARKS", &state)
        .args(["unmark", "sigma-kernel"])
        .output()
        .expect("unmark");

    // Assert
    assert!(
        mark.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&mark.stderr)
    );
    assert!(list.status.success());
    assert!(String::from_utf8_lossy(&list.stdout).contains("sigma-kernel"));
    assert!(unmark.status.success());
    let _ = std::fs::remove_file(&state);
}

#[test]
fn cli_help_version_dry_run_and_json_aaa() {
    // Arrange
    let bin = env!("CARGO_BIN_EXE_sigmaos_aptitude");
    let state = std::env::temp_dir().join(format!(
        "sigmaos-aptitude-json-{}-{}.marks",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    // Act
    let help = Command::new(bin).arg("--help").output().unwrap();
    let ver = Command::new(bin).arg("--version").output().unwrap();
    let dry = Command::new(bin)
        .env("SIGMAOS_APTITUDE_MARKS", &state)
        .args(["--dry-run", "--json", "mark", "install", "vim"])
        .output()
        .unwrap();
    let list = Command::new(bin)
        .env("SIGMAOS_APTITUDE_MARKS", &state)
        .args(["list", "--json"])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&state);

    // Assert
    assert!(help.status.success());
    assert!(ver.status.success());
    assert!(String::from_utf8_lossy(&ver.stdout).contains("sigmaos-aptitude"));
    assert!(dry.status.success());
    assert!(String::from_utf8_lossy(&dry.stdout).contains("\"dry_run\":true"));
    assert!(list.status.success());
    assert!(String::from_utf8_lossy(&list.stdout).contains("\"marks\":[]"));
}
