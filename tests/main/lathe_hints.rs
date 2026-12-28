//! Issue 2: `sbxm task ...` and `sbxm run ...` are refused by `sbxm` since the split, so every
//! command a hint names must be one `sbxm::hint::rewrite` changes to the running executable.
//! [`assert_named`] is that check; the tests of each hint's command call it, and the hints no
//! other test reaches are tested here.

use crate::common;

use common::task_fixture::{
    CLAUDE_DONE, CODEX_DONE, Play, Probe, backend, fixture, fixture_with, issue_text, ok,
    open_issue, play_reviews, play_tasks, source, worked_task,
};
use lathe::commands::{task_resume, task_start, task_status};
use lathe::github::fake::FakeGitHub;
use lathe::task::gates::FakeHostRunner;
use lathe::task::record::{self, Kind, ProcessProbe, Stage, Status};
use lathe::task::repo::Identity;
use sbxm::backend::FakeBackend;

const PROGRAM: &str = "<lathe>";

/// No process is alive: the task left by the earlier run is free to resume.
struct Gone;

impl ProcessProbe for Gone {
    fn start_time(&self, _pid: u32) -> Option<u64> {
        None
    }
}

/// Every command in `text` is rewritten to the running executable: what is left after
/// `rewrite` names no bare `sbxm task` or `sbxm run`.
pub(crate) fn assert_named(text: &str) {
    let shown = sbxm::hint::rewrite(text, PROGRAM).unwrap_or_else(|| text.to_owned());
    assert!(shown.contains(PROGRAM), "no command was rewritten: {text}");
    for bare in ["sbxm task", "sbxm run"] {
        assert!(!shown.contains(bare), "`{bare}` is left in: {shown}");
    }
}

#[test]
fn a_failed_worker_says_how_to_see_its_task_by_a_command_that_runs() {
    let f = fixture();
    let backend = backend().with_exec_output_matching(
        "claude",
        sbxm::backend::ExecOutput {
            stdout: String::new(),
            stderr: "boom\n".into(),
            exit_code: Some(1),
        },
    );
    let github = FakeGitHub::default()
        .with_default_branch("main")
        .with_issue_text(issue_text(41))
        .with_open_issues(vec![open_issue(41, &["should-fix"], "")]);
    let (mut out, mut warn) = (Vec::new(), Vec::new());

    let result = task_start::run(
        f.env.dirs(),
        &task_start::Options {
            repo_root: f.env.tmp.path().join("target-repo"),
            issues: vec![41],
            workers: None,
            worker_harness: None,
            worker_model: None,
            time_limit: None,
            reviewer_harness: None,
            reviewer_time_limit: None,
            profile: None,
            base: None,
            repo: Some("o/r".into()),
            clone_source: Some(source(&f)),
            identity: Some(Identity {
                name: "Dev".into(),
                email: "dev@example.com".into(),
            }),
            disk: Default::default(),
            location: None,
        },
        &backend,
        &github,
        &Probe,
        &mut out,
        &mut warn,
    );

    assert!(result.is_err());
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("see: `sbxm task status --issue 41`"), "{out}");
    assert_named(&out);
}

#[test]
fn a_status_filter_that_is_refused_names_the_command_so_it_is_rewritten() {
    let base = tempfile::tempdir().unwrap();
    for kind in [Kind::Spec, Kind::Fix] {
        let error = task_status::render(base.path(), Some((kind, 1)), false, &Probe).unwrap_err();

        assert_named(&format!("Error: {error:?}"));
    }
}

/// A review that repeats a finding stops the task with fix rounds left, so the hint offers
/// another round without `--rounds`.
#[test]
fn a_task_stopped_with_rounds_left_offers_another_round_by_a_command_that_runs() {
    const FINDING: &str = "Must-fix findings: 1\n\n## Must fix\n\n\
        ### M-1 - a.txt is wrong\n\n**Where:** `a.txt:1`\n**What happens:** it is wrong\n\
        **Why it matters:** decision 1\n**Fix:** fix it\n";
    const REPEAT: &str = "Must-fix findings: 1\n\n## Must fix\n\n\
        ### M-1 - a.txt is still wrong\n\n**Where:** `a.txt:5`\n**What happens:** it is wrong\n\
        **Why it matters:** decision 1\n**Fix:** fix it\n**Repeat of:** M-1\n";
    let f = fixture_with(
        "[sandbox]\nprofile = \"default\"\n\n[worker]\nfix_rounds = 4\n\n\
         [gates]\nsandbox = [\"cargo test\"]\n\n[reviewer]\nharness = \"codex\"\n",
    );
    let worker = play_tasks(
        &f.env.base_dir(),
        "main",
        Play {
            commits: vec!["a.txt".into()],
            result_md: Some(b"done\n".to_vec()),
            bundle_bytes: None,
        },
    );
    let reviewer = play_reviews(
        &f.env.base_dir(),
        "issue-41",
        vec![FINDING.into(), REPEAT.into(), REPEAT.into()],
    );
    let backend = FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("claude", ok(CLAUDE_DONE))
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(move |sandbox, spec| {
            worker(sandbox, spec);
            reviewer(sandbox, spec);
        });
    let mut prepared = worked_task(&f, &backend);
    prepared.record.stage = Stage::Working;
    prepared.record.status = Status::Failed;
    record::write(&prepared.meta, &prepared.record).unwrap();
    let (mut out, mut warn) = (Vec::new(), Vec::new());

    task_resume::run(
        f.env.dirs(),
        &task_resume::Options {
            repo_root: f.env.tmp.path().join("target-repo"),
            target: task_resume::Target::Issue(41),
            rounds: None,
            should_fix: false,
            disk: Default::default(),
            identity: None,
            forget_ambiguous: false,
        },
        &backend,
        &FakeGitHub::default(),
        &Gone,
        &FakeHostRunner::default(),
        &mut out,
        &mut warn,
    )
    .unwrap();

    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains("or fix them in another round: `sbxm task resume --issue 41`"),
        "{out}"
    );
    assert!(
        out.contains("file them: `sbxm task file-findings --issue 41`"),
        "{out}"
    );
    assert_named(&out);
}
