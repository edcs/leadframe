// Ported from KiCad: none (tests of the atomic board save)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::fs;
use std::path::{Path, PathBuf};

use lf_pcb_io::save_atomic;

/// A fresh scratch directory under target/tmp, never /tmp.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-pcb-io-save")
        .join(name);
    if dir.exists() {
        make_writable(&dir);
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn make_read_only(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
}

#[cfg(unix)]
fn make_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn make_read_only(dir: &Path) {
    let mut p = fs::metadata(dir).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(dir, p).unwrap();
}

#[cfg(not(unix))]
fn make_writable(dir: &Path) {
    let mut p = fs::metadata(dir).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    fs::set_permissions(dir, p).unwrap();
}

#[test]
fn save_replaces_the_file_and_leaves_no_temp() {
    let dir = scratch("replace");
    let board = dir.join("board.kicad_pcb");
    fs::write(&board, "old\n").unwrap();
    save_atomic(&board, "new\n").unwrap();
    assert_eq!(fs::read_to_string(&board).unwrap(), "new\n");
    assert_eq!(entries(&dir), ["board.kicad_pcb"]);
    // A board that doesn't exist yet is created.
    let fresh = dir.join("fresh.kicad_pcb");
    save_atomic(&fresh, "made\n").unwrap();
    assert_eq!(fs::read_to_string(&fresh).unwrap(), "made\n");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn save_failure_keeps_original() {
    let dir = scratch("read-only");
    let board = dir.join("board.kicad_pcb");
    let original = "(kicad_pcb (version 20261031))\n";
    fs::write(&board, original).unwrap();
    make_read_only(&dir);
    // A superuser can write into a read-only directory, so there is nothing to test.
    let probe = dir.join("probe");
    if fs::write(&probe, "").is_ok() {
        fs::remove_file(&probe).ok();
        make_writable(&dir);
        eprintln!("skipped: this user can write into a read-only directory");
        return;
    }
    let result = save_atomic(&board, "replacement\n");
    make_writable(&dir);
    assert!(
        result.is_err(),
        "saving into a read-only directory succeeded"
    );
    assert_eq!(fs::read(&board).unwrap(), original.as_bytes());
    assert_eq!(entries(&dir), ["board.kicad_pcb"]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_at_the_temp_name_is_never_touched() {
    // Someone else's file sits where a fixed temp name would go. A failed save must not delete
    // it, and a good one must not overwrite it.
    let dir = scratch("foreign-temp");
    let foreign = dir.join("board.kicad_pcb.leadframe-tmp");
    fs::write(&foreign, "not ours").unwrap();
    let target = dir.join("board.kicad_pcb");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), "x").unwrap();
    assert!(save_atomic(&target, "text\n").is_err());
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "not ours");
    fs::remove_dir_all(&target).unwrap();
    save_atomic(&target, "text\n").unwrap();
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "not ours");
    assert_eq!(
        entries(&dir),
        ["board.kicad_pcb", "board.kicad_pcb.leadframe-tmp"]
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn failed_rename_removes_the_temp_file() {
    // The target is a directory with something in it, so the rename over it fails after the
    // temp file has been written.
    let dir = scratch("rename-fails");
    let target = dir.join("board.kicad_pcb");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), "x").unwrap();
    assert!(save_atomic(&target, "text\n").is_err());
    assert_eq!(entries(&dir), ["board.kicad_pcb"]);
    assert_eq!(entries(&target), ["keep"]);
    fs::remove_dir_all(&dir).unwrap();
}

/// The saved file keeps the board's permissions, and a read-only board is refused, not
/// replaced.
#[cfg(unix)]
#[test]
fn save_keeps_permissions_and_refuses_a_read_only_board() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("save_keeps_permissions");
    let board = dir.join("a.kicad_pcb");
    fs::write(&board, "old").unwrap();
    fs::set_permissions(&board, fs::Permissions::from_mode(0o640)).unwrap();
    save_atomic(&board, "new").unwrap();
    assert_eq!(
        fs::metadata(&board).unwrap().permissions().mode() & 0o777,
        0o640
    );

    fs::set_permissions(&board, fs::Permissions::from_mode(0o444)).unwrap();
    let err = save_atomic(&board, "newer").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(fs::read_to_string(&board).unwrap(), "new");
    assert_eq!(entries(&dir), vec!["a.kicad_pcb".to_string()]);
    fs::set_permissions(&board, fs::Permissions::from_mode(0o644)).unwrap();
}
