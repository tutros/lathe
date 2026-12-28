//! Issue 4: lathe reads `lathe.toml`. A repo that holds only sbxm's `sbxm-task.toml` is refused,
//! not read (decision 1002).

use std::fs;
use std::path::Path;

use lathe::task::config::{self, TaskConfig};
use lathe::task::doctor::check_repo_file;
use sbxm::commands::doctor::Report;
use tempfile::TempDir;

use crate::common;

const NEW: &str = "lathe.toml";
const OLD: &str = "sbxm-task.toml";
const VALID: &str = "[sandbox]\nprofile = \"new-one\"\n\n[gates]\nsandbox = []\n\n\
                     [warm]\ncommands = [\"true\"]\nlock_files = []\n";

/// A folder holding each of `files`, as `(name, text)`.
fn repo(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

/// The refusal of a folder that holds only the old file: it names both files.
fn assert_refuses_old(message: &str) {
    assert!(message.contains(OLD), "{message}");
    assert!(
        message.contains(&format!("lathe reads {NEW} now")),
        "{message}"
    );
    assert!(
        message.contains(&format!("rename {OLD} to {NEW}")),
        "{message}"
    );
}

/// What each of the loading entry points says about `dir`.
fn load_errors(dir: &Path) -> [String; 3] {
    let none = dir.join("no-config");
    [
        format!("{:#}", TaskConfig::load(dir).unwrap_err()),
        format!(
            "{:#}",
            config::load_for_task(dir, &none, Some("issue-4")).unwrap_err()
        ),
        format!("{:#}", config::load_warm(dir).unwrap_err()),
    ]
}

#[test]
fn only_the_new_file_is_read_by_every_loader() {
    let dir = repo(&[(NEW, VALID)]);
    let none = dir.path().join("no-config");

    let loaded = TaskConfig::load(dir.path()).unwrap();
    let for_task = config::load_for_task(dir.path(), &none, Some("issue-4")).unwrap();
    let warm = config::load_warm(dir.path()).unwrap();

    assert_eq!(loaded.sandbox.profile, "new-one");
    assert_eq!(for_task.sandbox.profile, "new-one");
    assert!(warm.is_some());
}

#[test]
fn only_the_old_file_is_refused_by_every_loader() {
    // Valid as a config, so nothing but its name is what's wrong.
    let dir = repo(&[(OLD, VALID)]);

    for message in load_errors(dir.path()) {
        assert_refuses_old(&message);
    }
}

#[test]
fn with_both_files_the_new_one_is_used_and_the_old_one_is_not_even_parsed() {
    let dir = repo(&[(NEW, VALID), (OLD, "not [ toml")]);
    let none = dir.path().join("no-config");

    let loaded = TaskConfig::load(dir.path()).unwrap();
    let for_task = config::load_for_task(dir.path(), &none, Some("issue-4")).unwrap();

    assert_eq!(loaded.sandbox.profile, "new-one");
    assert!(loaded.warnings.iter().all(|w| !w.contains(OLD)));
    assert_eq!(for_task.sandbox.profile, "new-one");
    assert!(config::load_warm(dir.path()).unwrap().is_some());
}

#[test]
fn with_neither_file_the_errors_are_as_before_with_the_new_name() {
    let dir = repo(&[]);
    let none = dir.path().join("no-config");

    for message in [
        TaskConfig::load(dir.path()).unwrap_err(),
        config::load_for_task(dir.path(), &none, Some("issue-4")).unwrap_err(),
    ] {
        let message = format!("{message:#}");
        assert!(
            message.starts_with(&format!("there is no {NEW} in ")),
            "{message}"
        );
        assert!(!message.contains(OLD), "{message}");
    }
    assert!(config::load_warm(dir.path()).unwrap().is_none());
}

#[test]
fn task_init_refuses_a_folder_with_only_the_old_file_and_writes_nothing() {
    let dir = repo(&[(OLD, VALID)]);

    let output = common::lathe_command()
        .current_dir(dir.path())
        .env("SBXM_CONFIG_DIR", dir.path().join("no-such-config"))
        .args(["task", "init"])
        .assert()
        .failure()
        .get_output()
        .clone();

    assert_refuses_old(&common::text(&output.stderr));
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [OLD]);
    assert_eq!(fs::read_to_string(dir.path().join(OLD)).unwrap(), VALID);
}

#[test]
fn doctor_fails_a_repo_with_only_the_old_file() {
    let dir = repo(&[(OLD, VALID)]);
    let mut report = Report::default();

    check_repo_file(&mut report, Some(dir.path()));

    assert!(report.failed());
    let text = report.render();
    assert!(text.starts_with("FAIL "), "{text}");
    assert_refuses_old(&text);
}

#[test]
fn doctor_says_nothing_about_a_folder_with_the_new_file_or_neither() {
    for files in [
        &[(NEW, VALID)][..],
        &[(NEW, VALID), (OLD, VALID)][..],
        &[][..],
    ] {
        let dir = repo(files);
        let mut report = Report::default();

        check_repo_file(&mut report, Some(dir.path()));
        check_repo_file(&mut report, None);

        assert!(!report.failed(), "{files:?}: {}", report.render());
    }
}
