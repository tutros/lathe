//! Issue 39: the model of `task ready-check --judge`, from this computer's config.

use std::time::Duration;

use crate::common::task_fixture::open_issue;
use crate::common::{Env, write_lathe_config};
use lathe::commands::task_ready_check::{self, Judge};
use lathe::github::IssueText;
use lathe::github::fake::FakeGitHub;
use sbxm::backend::{ExecOutput, FakeBackend};

/// A Claude `stream-json` run that answers without naming its model.
fn reply() -> ExecOutput {
    let result = serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false,
        "result": "files: none\nopen_points: none\nboundary_cases: none\n\
                   acceptance_vs_answers: none\nsize: fits\n",
    });
    ExecOutput {
        stdout: format!("{result}\n"),
        stderr: String::new(),
        exit_code: Some(0),
    }
}

fn github() -> FakeGitHub {
    let issue = open_issue(
        7,
        &["size:M"],
        "**Size:** M: a reason.\n\n**Depends on:** none\n\n## Acceptance criteria\n\n- [ ] It works\n",
    );
    FakeGitHub::default()
        .with_default_branch("main")
        .with_issue_text(IssueText {
            number: 7,
            title: issue.title.clone(),
            state: "OPEN".into(),
            text: issue.body.clone(),
        })
        .with_issue_label_names(7, &["size:M"])
        .with_issues(vec![issue])
        .with_repo_files(&[("README.md", "")])
}

struct Judged {
    result: anyhow::Result<i32>,
    out: String,
    backend: FakeBackend,
    github: FakeGitHub,
}

/// One `--judge` run on a computer whose config is `computer`.
fn judged(computer: &str) -> Judged {
    let env = Env::new();
    env.write_profile("ready-check", "description = \"model only\"\n");
    write_lathe_config(&env.config_dir(), computer);
    let backend = FakeBackend::default().with_default_exec_output(reply());
    let github = github();
    let mut out = Vec::new();
    let result = task_ready_check::run_judged(
        &task_ready_check::Options {
            repo_root: std::env::temp_dir(),
            repo: Some("o/r".into()),
            issue: 7,
            json: false,
        },
        &Judge {
            config_dir: env.dirs().clone(),
            guard: sbxm::disk::Guard::default(),
            time_limit: Duration::from_secs(60),
            write_files: false,
            yes: false,
        },
        &backend,
        &github,
        &mut out,
        &mut Vec::new(),
    );
    Judged {
        result,
        out: String::from_utf8(out).unwrap(),
        backend,
        github,
    }
}

/// The model the judge's run was given.
fn model(ran: &Judged) -> Option<String> {
    let execs = ran.backend.execs();
    let argv = &execs
        .iter()
        .find(|(_, spec)| spec.argv.iter().any(|a| a == "claude"))
        .expect("the judge ran")
        .1
        .argv;
    let at = argv.iter().position(|a| a == "--model")?;
    Some(argv[at + 1].clone())
}

#[test]
fn the_judge_takes_the_computers_model_for_its_job_then_for_claude() {
    let cases = [
        (
            "[models]\nclaude = \"agent-c\"\n[models.judge]\nclaude = \"judge-c\"\n",
            Some("judge-c"),
        ),
        ("[models]\nclaude = \"agent-c\"\n", Some("agent-c")),
        // Another agent's and other jobs' models never reach it.
        (
            "[models]\ncodex = \"agent-x\"\n[models.judge]\ncodex = \"judge-x\"\n\
             [models.worker]\nclaude = \"worker-c\"\n",
            None,
        ),
        ("", None),
    ];
    for (computer, expected) in cases {
        let ran = judged(computer);

        assert_eq!(*ran.result.as_ref().unwrap(), 0, "{computer}");
        assert_eq!(model(&ran).as_deref(), expected, "{computer}");
        let line = format!(
            "judge (claude, {}):",
            expected.unwrap_or("its default model")
        );
        assert!(ran.out.contains(&line), "{computer}: {}", ran.out);
    }
}

#[test]
fn a_bad_model_refuses_the_judge_before_anything() {
    let ran = judged("[models.judge]\nclaude = \"\"\n");

    let err = format!("{:#}", ran.result.unwrap_err());
    assert!(err.contains("models.judge.claude"), "{err}");
    assert!(ran.backend.log().is_empty(), "{:?}", ran.backend.log());
    assert!(ran.github.calls().is_empty(), "{:?}", ran.github.calls());
}
