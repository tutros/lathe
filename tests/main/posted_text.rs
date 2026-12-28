//! Issue 4: what lathe posts to GitHub or shows in a toast names `lathe`, never `sbxm task` or
//! `sbxm run`. The toasts of a running loop are checked in `task_loop_jobs` and
//! `task_loop_real_check`.

use std::fs;

use lathe::github::fake::{FakeGitHub, GhCall};
use lathe::notify::Notification;
use lathe::posted;
use lathe::task::record::{Kind, NewTask, Process, Record};
use lathe::task::{finish, loop_log, queue, review, summary};
use tempfile::TempDir;

const HEAD: &str = "1234567890abcdef1234567890abcdef12345678";

fn assert_names_lathe_only(text: &str) {
    for old in ["sbxm task", "sbxm run", "sbxm in-task", "sbxm review"] {
        assert!(!text.contains(old), "{old:?} in:\n{text}");
    }
}

/// Every body and title lathe sent to GitHub.
fn sent(github: &FakeGitHub) -> String {
    github
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            GhCall::IssueComment(_, _, body) => Some(body),
            GhCall::IssueCreate(_, request) => Some(format!("{}\n{}", request.title, request.body)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_helper_renames_only_lathes_commands() {
    assert_eq!(
        posted::commands(
            "sbxm task finish; next: sbxm run x, or see `sbxm status`\nrun it with sbxm doctor"
        ),
        "lathe task finish; next: lathe run x, or see `lathe status`\nrun it with lathe doctor"
    );
    for kept in [
        "`sbxm config profiles-dir`",
        "lathe never forces a push",
        "/opt/sbxm run",
        ".sbxm run",
        "sbxm-task-7-claude",
        "sbxm tasks",
        "SBXM_CONFIG_DIR",
    ] {
        assert_eq!(posted::commands(kept), kept);
    }
}

#[test]
fn a_notification_names_lathe_in_its_title_and_body() {
    let note = Notification {
        key: "k".into(),
        title: "sbxm task 7 stopped".into(),
        body: "see `sbxm task status`; next: sbxm run resume".into(),
        click: "https://example.invalid".into(),
    }
    .posted();

    assert_eq!(note.title, "lathe task 7 stopped");
    assert_eq!(note.body, "see `lathe task status`; next: lathe run resume");
    assert_eq!(note.key, "k");
}

#[test]
fn a_pr_body_names_lathe() {
    let unresolved = finish::unresolved_section(&["no review result is recorded".into()], &[]);

    let (body, _) = finish::pr_body(41, "## Risk: low", Some(&unresolved), None, None);

    assert_names_lathe_only(&body);
}

#[test]
fn a_review_comment_names_lathe() {
    for comment in [
        review::pr_comment(7, "", "Must-fix findings: 0\n"),
        review::in_task_pr_comment(3, HEAD, "", "Must-fix findings: 0\n"),
        review::in_task_spec_pr_comment("spec-x", HEAD, "", "Must-fix findings: 0\n"),
        review::in_task_fix_comment(7, HEAD, "", "Must-fix findings: 0\n"),
    ] {
        assert_names_lathe_only(&comment);
        assert!(comment.contains("lathe"), "{comment}");
    }
}

#[test]
fn an_issue_comment_names_lathe() {
    let meta = TempDir::new().unwrap();
    let task = Record::new(
        &NewTask {
            kind: Kind::Issue,
            number: 41,
            repo: "o/r",
            title: "Fix 41",
            base: "main",
            branch: "issue-41",
            config_hash: "h",
            id: None,
        },
        0,
        Process::new(1, 0),
    );

    let body = summary::issue_comment(&task, meta.path(), "https://github.com/o/r/pull/1").unwrap();

    assert_names_lathe_only(&body);
    assert!(body.starts_with("**lathe task finish**: "), "{body}");
}

#[test]
fn a_pushed_commits_comment_names_lathe() {
    let long = format!("abc1234 {}", "x".repeat(5_000));

    let body = finish::pr_comment(7, "issue-7", &[long], None);

    assert_names_lathe_only(&body);
    assert!(
        body.contains("`lathe task finish` pushed 1 commit(s)"),
        "{body}"
    );
    assert!(body.contains("(lathe cut 1 commit subject(s)"), "{body}");
}

#[test]
fn the_loop_log_names_lathe_in_its_header_notes_rows_heading_and_issue() {
    let base = TempDir::new().unwrap();
    let log = loop_log::path(base.path(), 1_800_000_000);
    let row = queue::Row {
        issue: 3,
        title: "Fix 3".into(),
        size: None,
        slot: None,
        started: 1_800_000_000,
        ready: None,
        worker_s: None,
        reviewer_s: None,
        rounds: None,
        must_fix: Vec::new(),
        outcome: "parked: run `sbxm task finish --issue 3` again".into(),
        stops: vec![("sbxm task resume".into(), 1)],
        idle_before: None,
    };
    queue::append_row(&log, "o/r", &row).unwrap();
    queue::append_note(&log, "o/r", "continue with sbxm run resume").unwrap();
    let github = FakeGitHub::default();

    loop_log::post(
        &github,
        "o/r",
        &log,
        1_800_000_000,
        "no `sbxm task loop` here",
    )
    .unwrap();

    assert_names_lathe_only(&fs::read_to_string(&log).unwrap());
    let posted = sent(&github);
    assert_names_lathe_only(&posted);
    assert!(posted.contains("`lathe task finish --issue 3`"), "{posted}");
    assert!(posted.contains("no `lathe task loop` here"), "{posted}");
    assert!(
        posted.contains("Logs of `lathe task loop` runs"),
        "{posted}"
    );
}
