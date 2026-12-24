// Ported from KiCad: none (tests of Leadframe's footprint library fetch)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `leadframe libraries fetch` against a fixture archive served from a local socket, so the tests
//! need no network. Each test works in its own folder under `target/tmp/`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use flate2::Compression;
use flate2::write::GzEncoder;
use lf_library::{FOOTPRINTS_PIN, Libraries, LibraryConfig, Scope, read_table_file};
use lf_server::fetch::{Fetched, fetch_archive};
use sha2::{Digest, Sha256};

const COMMIT: &str = "0123abc";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fetch-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A `.tar.gz` of the shape GitLab makes: everything under `kicad-footprints-<commit>/`.
fn archive(extra_raw_path: Option<&str>) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let root = format!("kicad-footprints-{COMMIT}");
    let files = [
        ("README.md", "not a library"),
        ("A.pretty/R_0603.kicad_mod", "(footprint \"R_0603\")"),
        ("B.pretty/C_0603.kicad_mod", "(footprint \"C_0603\")"),
    ];
    for (path, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, format!("{root}/{path}"), text.as_bytes())
            .unwrap();
    }
    if let Some(path) = extra_raw_path {
        // `set_path` refuses these, so the name goes in by hand.
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        let name = &mut header.as_old_mut().name;
        name.fill(0);
        name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_cksum();
        tar.append(&header, "evil".as_bytes()).unwrap();
    }
    let tar = tar.into_inner().unwrap();
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Serves `body` to the next `requests` connections, then stops. Returns the URL, and a handle
/// that gives back how many requests it answered.
fn serve(body: Vec<u8>, requests: usize) -> (String, JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(false).unwrap();
    let url = format!("http://{}/archive.tar.gz", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut answered = 0;
        for stream in listener.incoming().take(requests) {
            let mut stream = stream.unwrap();
            let mut seen = Vec::new();
            let mut byte = [0u8; 1];
            while !seen.ends_with(b"\r\n\r\n") {
                if stream.read(&mut byte).unwrap_or(0) == 0 {
                    break;
                }
                seen.push(byte[0]);
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/gzip\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
            answered += 1;
        }
        answered
    });
    (url, handle)
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn a_good_archive_writes_the_folders_and_the_table_and_leaves_kicads_table_alone() {
    let dir = scratch("good");
    let kicad = dir.join("kicad-settings");
    std::fs::create_dir_all(&kicad).unwrap();
    std::fs::write(kicad.join("fp-lib-table"), "(fp_lib_table (version 7))\n").unwrap();
    let data = dir.join("data");

    let bytes = archive(None);
    let (url, server) = serve(bytes.clone(), 1);
    let fetched = fetch_archive(&url, &sha256(&bytes), COMMIT, &data, false).unwrap();
    assert_eq!(server.join().unwrap(), 1);

    let Fetched::Downloaded {
        footprints,
        libraries,
    } = fetched
    else {
        panic!("expected a download, got {fetched:?}");
    };
    assert_eq!(libraries, 2);
    let root = data.join("footprints").join(COMMIT);
    assert_eq!(footprints, root);
    assert_eq!(names_in(&root), ["A.pretty", "B.pretty"]);
    assert_eq!(
        std::fs::read_to_string(root.join("A.pretty/R_0603.kicad_mod")).unwrap(),
        "(footprint \"R_0603\")"
    );
    // Nothing else is left in the data directory: no download, no half-made folder.
    assert_eq!(names_in(&data), ["footprints", "fp-lib-table"]);

    let table = read_table_file(&data.join("fp-lib-table")).unwrap();
    let rows: Vec<(&str, &str)> = table
        .rows
        .iter()
        .map(|r| (r.name.as_str(), r.kind.as_str()))
        .collect();
    assert_eq!(rows, [("A", "KiCad"), ("B", "KiCad")]);
    assert_eq!(table.rows[0].uri, "${KICAD11_FOOTPRINT_DIR}/A.pretty");

    assert_eq!(
        std::fs::read_to_string(kicad.join("fp-lib-table")).unwrap(),
        "(fp_lib_table (version 7))\n"
    );
    assert_eq!(names_in(&kicad), ["fp-lib-table"]);
}

#[test]
fn a_bad_checksum_leaves_nothing_behind() {
    let dir = scratch("bad-sum");
    let data = dir.join("data");
    let bytes = archive(None);
    let (url, server) = serve(bytes.clone(), 1);
    let wrong = sha256(b"something else");
    let error = fetch_archive(&url, &wrong, COMMIT, &data, false).unwrap_err();
    server.join().unwrap();
    let message = error.to_string();
    assert!(message.contains("SHA-256"), "{message}");
    assert!(
        message.contains(&wrong) && message.contains(&sha256(&bytes)),
        "{message}"
    );
    assert_eq!(names_in(&data), Vec::<String>::new());
}

#[test]
fn an_entry_that_leaves_the_folder_is_refused() {
    for evil in [
        format!("kicad-footprints-{COMMIT}/../../escape.txt"),
        "/etc/escape.txt".to_string(),
    ] {
        let dir = scratch("unsafe");
        let data = dir.join("data");
        let bytes = archive(Some(&evil));
        let (url, server) = serve(bytes.clone(), 1);
        let error = fetch_archive(&url, &sha256(&bytes), COMMIT, &data, false).unwrap_err();
        server.join().unwrap();
        let message = error.to_string();
        assert!(message.contains("unsafe path"), "{evil}: {message}");
        assert_eq!(names_in(&data), Vec::<String>::new(), "{evil}");
        assert!(!dir.join("escape.txt").exists());
    }
}

#[test]
fn a_server_that_refuses_leaves_nothing_behind() {
    let dir = scratch("unreachable");
    let data = dir.join("data");
    // A port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}/archive.tar.gz");
    let error = fetch_archive(&url, &sha256(b""), COMMIT, &data, false).unwrap_err();
    assert!(error.to_string().contains(&url), "{error}");
    assert_eq!(names_in(&data), Vec::<String>::new());
}

#[test]
fn a_second_fetch_does_nothing_unless_forced() {
    let dir = scratch("again");
    let data = dir.join("data");
    let bytes = archive(None);
    let sum = sha256(&bytes);
    let (url, server) = serve(bytes, 2);

    assert!(matches!(
        fetch_archive(&url, &sum, COMMIT, &data, false).unwrap(),
        Fetched::Downloaded { .. }
    ));
    // A file added since stays: the second fetch doesn't touch the folder.
    let marker = data.join("footprints").join(COMMIT).join("marker");
    std::fs::write(&marker, "x").unwrap();
    // A row the user added to the table stays through a second fetch and a forced one.
    let table_file = data.join("fp-lib-table");
    let mut table = read_table_file(&table_file).unwrap();
    table.rows.push(lf_library::TableRow {
        name: "Mine".into(),
        kind: "KiCad".into(),
        uri: "/elsewhere/Mine.pretty".into(),
        ..Default::default()
    });
    std::fs::write(&table_file, lf_library::format_table(&table)).unwrap();
    let edited = std::fs::read_to_string(&table_file).unwrap();
    // No server is needed for it: the url is one nothing answers.
    assert!(matches!(
        fetch_archive("http://127.0.0.1:9/x", &sum, COMMIT, &data, false).unwrap(),
        Fetched::AlreadyThere { libraries: 2, .. }
    ));
    assert!(marker.exists());
    assert_eq!(std::fs::read_to_string(&table_file).unwrap(), edited);

    // Forced, it downloads again and replaces the folder.
    assert!(matches!(
        fetch_archive(&url, &sum, COMMIT, &data, true).unwrap(),
        Fetched::Downloaded { .. }
    ));
    assert!(!marker.exists());
    let names: Vec<String> = read_table_file(&table_file)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(names, ["A", "B", "Mine"]);
    // Two downloads in all: the first fetch and the forced one.
    assert_eq!(server.join().unwrap(), 2);
    assert_eq!(
        names_in(&data.join("footprints")),
        [COMMIT.to_string()],
        "no old copy is left"
    );
}

#[test]
fn a_failed_forced_fetch_keeps_what_was_there() {
    let dir = scratch("forced-fail");
    let data = dir.join("data");
    let bytes = archive(None);
    let sum = sha256(&bytes);
    let (url, server) = serve(bytes, 1);
    fetch_archive(&url, &sum, COMMIT, &data, false).unwrap();
    server.join().unwrap();

    let (url, server) = serve(b"not an archive".to_vec(), 1);
    assert!(fetch_archive(&url, &sum, COMMIT, &data, true).is_err());
    server.join().unwrap();
    assert_eq!(
        names_in(&data.join("footprints").join(COMMIT)),
        ["A.pretty", "B.pretty"]
    );
    assert_eq!(names_in(&data), ["footprints", "fp-lib-table"]);
}

#[test]
fn the_fetched_library_is_what_a_machine_without_kicad_lists() {
    let dir = scratch("list");
    let data = dir.join("data");
    // The pinned commit's folder is where a config looks, so the fixture is unpacked as it.
    let bytes = archive(None);
    let (url, server) = serve(bytes.clone(), 1);
    fetch_archive(&url, &sha256(&bytes), FOOTPRINTS_PIN.commit, &data, false).unwrap();
    server.join().unwrap();

    let env: BTreeMap<String, String> = [
        ("LEADFRAME_DATA_DIR", data.to_str().unwrap()),
        ("PATH", ""),
        ("HOME", dir.to_str().unwrap()),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let libraries = Libraries::new(LibraryConfig::from_variables_with(env, &[]));
    let rows = libraries.rows(None, &BTreeMap::new());
    let listed: Vec<(&str, bool, Scope)> = rows
        .iter()
        .map(|r| (r.name.as_str(), r.loads, r.scope))
        .collect();
    assert_eq!(
        listed,
        [("A", true, Scope::Global), ("B", true, Scope::Global)]
    );
}

#[test]
fn a_folder_without_libraries_is_fetched_again() {
    let dir = scratch("empty-folder");
    let data = dir.join("data");
    std::fs::create_dir_all(data.join("footprints").join(COMMIT)).unwrap();
    let bytes = archive(None);
    let (url, server) = serve(bytes.clone(), 1);
    let fetched = fetch_archive(&url, &sha256(&bytes), COMMIT, &data, false).unwrap();
    server.join().unwrap();
    assert!(
        matches!(fetched, Fetched::Downloaded { libraries: 2, .. }),
        "{fetched:?}"
    );
}

#[test]
fn a_fetch_of_a_new_commit_moves_the_table_to_it() {
    let dir = scratch("new-commit");
    let data = dir.join("data");
    let bytes = archive(None);
    let sum = sha256(&bytes);
    let (url, server) = serve(bytes, 2);

    // The old pin, fetched by an earlier Leadframe, which wrote absolute paths into its folder.
    let old = "00000000old";
    fetch_archive(&url, &sum, old, &data, false).unwrap();
    let old_folder = std::path::absolute(data.join("footprints").join(old)).unwrap();
    let table_file = data.join("fp-lib-table");
    let mut table = read_table_file(&table_file).unwrap();
    for row in &mut table.rows {
        row.uri = old_folder
            .join(format!("{}.pretty", row.name))
            .to_string_lossy()
            .into_owned();
    }
    table.rows.push(lf_library::TableRow {
        name: "Mine".into(),
        kind: "KiCad".into(),
        uri: "/elsewhere/Mine.pretty".into(),
        ..Default::default()
    });
    std::fs::write(&table_file, lf_library::format_table(&table)).unwrap();

    // The new pin: a plain fetch, no `--force`.
    assert!(matches!(
        fetch_archive(&url, &sum, FOOTPRINTS_PIN.commit, &data, false).unwrap(),
        Fetched::Downloaded { libraries: 2, .. }
    ));
    assert_eq!(server.join().unwrap(), 2);

    let rows: Vec<(String, String)> = read_table_file(&table_file)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| (r.name, r.uri))
        .collect();
    assert_eq!(
        rows,
        [
            ("A".into(), "${KICAD11_FOOTPRINT_DIR}/A.pretty".into()),
            ("B".into(), "${KICAD11_FOOTPRINT_DIR}/B.pretty".into()),
            ("Mine".into(), "/elsewhere/Mine.pretty".into()),
        ]
    );

    // A machine without KiCad now reads the new folder.
    let env: BTreeMap<String, String> = [
        ("LEADFRAME_DATA_DIR", data.to_str().unwrap()),
        ("PATH", ""),
        ("HOME", dir.to_str().unwrap()),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let libraries = Libraries::new(LibraryConfig::from_variables_with(env, &[]));
    let new_folder =
        std::path::absolute(data.join("footprints").join(FOOTPRINTS_PIN.commit)).unwrap();
    let listed: Vec<(String, bool, Option<PathBuf>)> = libraries
        .rows(None, &BTreeMap::new())
        .into_iter()
        .filter(|r| r.name != "Mine")
        .map(|r| (r.name, r.loads, r.path))
        .collect();
    assert_eq!(
        listed,
        [
            ("A".into(), true, Some(new_folder.join("A.pretty"))),
            ("B".into(), true, Some(new_folder.join("B.pretty"))),
        ]
    );
}

#[test]
fn a_plain_http_url_is_refused_unless_it_is_this_machine() {
    let dir = scratch("plain-http");
    let data = dir.join("data");
    // Refused before any connection: nothing listens there, and the error says why.
    let error = fetch_archive(
        "http://example.invalid/archive.tar.gz",
        &sha256(b""),
        COMMIT,
        &data,
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("HTTPS"), "{error}");
    assert_eq!(names_in(&data), Vec::<String>::new());
}

#[test]
fn a_redirect_from_a_plain_http_url_is_not_followed() {
    let dir = scratch("redirect");
    let data = dir.join("data");
    let bytes = archive(None);
    // The archive is served, but only after a redirect, which a plain-HTTP fetch won't follow.
    let (target, archive_server) = serve(bytes.clone(), 1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/archive.tar.gz", listener.local_addr().unwrap());
    let redirect = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut seen = Vec::new();
        let mut byte = [0u8; 1];
        while !seen.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            seen.push(byte[0]);
        }
        let head = format!(
            "HTTP/1.1 302 Found\r\nlocation: {target}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).unwrap();
    });
    let error = fetch_archive(&url, &sha256(&bytes), COMMIT, &data, false).unwrap_err();
    redirect.join().unwrap();
    assert!(error.to_string().contains("redirect"), "{error}");
    assert_eq!(names_in(&data), Vec::<String>::new());
    // The archive server was never asked; its thread is left waiting and ends with the test.
    drop(archive_server);
}
