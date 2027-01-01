// Ported from KiCad: none (tests of the commit and history API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Commits that change the board's setup and the project's settings.

use lf_board::{Board, BoardSetup, Header};
use lf_commit::{Commit, CommitError, History, Origin, SetupChange, apply, revert};
use serde_json::json;

fn board() -> Board {
    Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: Some("10.99".into()),
    })
}

/// The board's setup with the property `REV` = `rev`.
fn with_rev(board: &Board, rev: &str) -> BoardSetup {
    let mut setup = board.setup();
    setup.properties.insert("REV".into(), rev.into());
    setup
}

fn setup_commit(board: &Board) -> Commit {
    let before = board.setup();
    let after = with_rev(board, "A");
    Commit::new("set_board_setup", Origin::Server, Vec::new()).with_setup(SetupChange {
        embedded: None,
        board: Some((Box::new(before), Box::new(after))),
        project: Some((
            Box::new(json!({"text_variables": {}})),
            Box::new(json!({"text_variables": {"REV": "A"}})),
        )),
    })
}

#[test]
fn a_setup_only_commit_is_a_revision_that_undoes_and_redoes() {
    let mut board = board();
    let mut history = History::default();
    let commit = setup_commit(&board);
    assert!(!commit.is_empty(), "a setup change is a change");
    history.commit(&mut board, commit).unwrap();
    assert_eq!(history.revision(), 1);
    assert_eq!(board.properties.get("REV").map(String::as_str), Some("A"));

    let undone = history.undo(&mut board).expect("something to undo");
    assert_eq!(history.revision(), 2);
    assert!(
        board.properties.is_empty(),
        "undo restores the board's setup"
    );
    let setup = undone.setup.expect("the inverse carries the setup");
    let (from, to) = setup.project.expect("and the project");
    assert_eq!(*from, json!({"text_variables": {"REV": "A"}}));
    assert_eq!(
        *to,
        json!({"text_variables": {}}),
        "undo gives the old tree"
    );
    let (board_from, board_to) = setup.board.unwrap();
    assert_eq!(board_from.properties.len(), 1);
    assert_eq!(*board_to, board.setup());

    assert!(history.redo(&mut board));
    assert_eq!(history.revision(), 3);
    assert_eq!(board.properties.get("REV").map(String::as_str), Some("A"));
    let redone = history.latest().unwrap().setup.clone().unwrap();
    assert_eq!(
        *redone.project.unwrap().1,
        json!({"text_variables": {"REV": "A"}}),
        "redo gives the new tree again"
    );
}

#[test]
fn a_setup_change_on_a_board_that_moved_on_is_refused() {
    let mut board = board();
    let commit = setup_commit(&board);
    board.properties.insert("OTHER".into(), "x".into());
    let before = board.clone();
    assert_eq!(apply(&mut board, &commit), Err(CommitError::StaleSetup));
    assert_eq!(board, before, "nothing changed");
}

#[test]
fn revert_puts_the_setup_back() {
    let mut board = board();
    let commit = setup_commit(&board);
    apply(&mut board, &commit).unwrap();
    revert(&mut board, &commit).unwrap();
    assert!(board.properties.is_empty());
    let inverse = commit.inverse();
    assert_eq!(inverse.inverse(), commit, "inverse swaps the pairs back");
}

#[test]
fn setup_set_setup_round_trip() {
    let mut board = board();
    let mut setup = board.setup();
    setup.design_settings.solder_mask_expansion = 50_000;
    setup.properties.insert("A".into(), "1".into());
    board.set_setup(setup.clone());
    assert_eq!(board.setup(), setup);
    assert_eq!(board.design_settings.solder_mask_expansion, 50_000);
}

/// The drill symbols a generated table assigns into the board's profile after a commit are no
/// commit's: an undo of a setup change neither refuses over them nor takes them back.
#[test]
fn drill_symbols_assigned_after_a_setup_change_dont_block_its_undo() {
    let mut board = board();
    let mut history = History::default();
    let commit = setup_commit(&board);
    history.commit(&mut board, commit).unwrap();
    board
        .design_settings
        .drill_symbol_profile
        .assignments
        .insert("0.3".into(), Default::default());
    let assigned = board
        .design_settings
        .drill_symbol_profile
        .assignments
        .clone();
    history.undo(&mut board).expect("the undo goes ahead");
    assert!(board.properties.is_empty());
    assert_eq!(
        board.design_settings.drill_symbol_profile.assignments,
        assigned
    );
    assert!(history.redo(&mut board));
    assert_eq!(board.properties.get("REV").map(String::as_str), Some("A"));
}
