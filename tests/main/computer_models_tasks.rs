//! Issue 39: the models a task's commands run their agents with, and what `task.json` records.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::cloud_task::{cloud_backend_for, identity};
use crate::common::task_fixture::{
    CLAUDE_DONE, CODEX_DONE, Fixture, Play, Probe, fixture_with, issue_text, ok, play_reviews,
    play_tasks, source,
};
use crate::common::{fix_task, write_lathe_config};
use lathe::commands::task_loop::child::{Child, Exit, Spawner};
use lathe::commands::task_loop::{Steps, TaskSteps};
use lathe::commands::{task_fix, task_resume, task_review, task_run};
use lathe::github::fake::FakeGitHub;
use lathe::github::{Issue, PrInfo};
use lathe::task::gates::FakeHostRunner;
use lathe::task::record::{self, ModelFrom, ModelUse, Record, SandboxRole, TaskModels};
use sbxm::backend::{ExecOutput, FakeBackend, Location};

use ModelFrom::{AgentDefault, ComputerJob, Flag, Repo};

const SANDBOX_AND_GATE: &str =
    "[sandbox]\nprofile = \"default\"\n[gates]\nsandbox = [\"cargo test\"]\n";

const CLEAN: &str = "Must-fix findings: 0\n\nRisk: low\n\nNothing found.\n";
const ONE: &str = "Must-fix findings: 1\n\nRisk: low\n\n## Must fix\n\n### M-1 - a.txt:1 does the \
                   wrong thing.\n";

/// A model for each job of a task, and one per agent that the jobs' own win over.
const COMPUTER: &str = "[models]\nclaude = \"agent-c\"\ncodex = \"agent-x\"\n\
                        [models.worker]\nclaude = \"worker-c\"\n\
                        [models.fix]\nclaude = \"fix-c\"\n\
                        [models.reviewer]\ncodex = \"reviewer-x\"\n";

fn used(model: &str, from: ModelFrom) -> Option<ModelUse> {
    Some(ModelUse {
        model: (!model.is_empty()).then(|| model.to_owned()),
        from,
    })
}

fn computer_models() -> TaskModels {
    TaskModels {
        worker: used("worker-c", ComputerJob),
        fix: used("fix-c", ComputerJob),
        reviewer: used("reviewer-x", ComputerJob),
    }
}

fn task(f: &Fixture, id: &str) -> Record {
    record::read(&record::task_dir(&f.env.base_dir(), id).join("task.json")).unwrap()
}

/// A local fake that plays the worker of `id` and the reviews in turn.
fn local(f: &Fixture, id: &str, reviews: &[&str]) -> FakeBackend {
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
        id,
        reviews.iter().map(|s| (*s).to_owned()).collect(),
    );
    FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("claude", ok(CLAUDE_DONE))
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(move |sandbox, spec| {
            worker(sandbox, spec);
            reviewer(sandbox, spec);
        })
}

/// The model each agent run was given (`""` for none), in order: the worker's sandbox or the
/// reviewer's.
fn runs(backend: &FakeBackend, reviewer: bool) -> Vec<String> {
    backend
        .execs()
        .iter()
        .filter(|(sandbox, spec)| {
            spec.argv[0] == "timeout"
                && sandbox.contains("-review-") == reviewer
                && spec.argv.iter().any(|a| a == "claude" || a == "codex")
        })
        .map(|(_, spec)| {
            let flag = spec.argv.iter().position(|a| a == "--model" || a == "-m");
            flag.map_or_else(String::new, |at| spec.argv[at + 1].clone())
        })
        .collect()
}

fn github() -> FakeGitHub {
    FakeGitHub::default()
        .with_default_branch("main")
        .with_issue_text(issue_text(41))
        .with_open_issues(vec![Issue {
            number: 41,
            open: true,
            title: "Fix 41".into(),
            labels: vec![],
            body: String::new(),
        }])
}

#[derive(Default)]
struct Flags {
    worker: Option<&'static str>,
    reviewer: Option<&'static str>,
}

fn run_issue(f: &Fixture, backend: &FakeBackend, location: Option<Location>, flags: Flags) {
    try_run_issue(f, backend, location, flags, &mut Vec::new()).unwrap();
}

fn try_run_issue(
    f: &Fixture,
    backend: &FakeBackend,
    location: Option<Location>,
    flags: Flags,
    out: &mut Vec<u8>,
) -> anyhow::Result<()> {
    let opts = task_run::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        issue: 41,
        worker_harness: None,
        worker_model: flags.worker.map(str::to_owned),
        reviewer_harness: None,
        reviewer_model: flags.reviewer.map(str::to_owned),
        time_limit: None,
        reviewer_time_limit: None,
        profile: None,
        base: None,
        repo: Some("o/r".into()),
        clone_source: Some(source(f)),
        identity: Some(identity()),
        disk: Default::default(),
        location,
    };
    task_run::run(
        f.env.dirs(),
        &opts,
        None,
        backend,
        &github(),
        &Probe,
        &FakeHostRunner::default(),
        out,
        &mut Vec::new(),
    )
}

fn resume(f: &Fixture, backend: &FakeBackend) {
    try_resume(f, backend).unwrap();
}

fn try_resume(f: &Fixture, backend: &FakeBackend) -> anyhow::Result<()> {
    let opts = task_resume::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        target: task_resume::Target::Issue(41),
        rounds: Some(1),
        should_fix: false,
        disk: Default::default(),
        identity: Some(identity()),
        forget_ambiguous: false,
    };
    task_resume::run(
        f.env.dirs(),
        &opts,
        backend,
        &github(),
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

#[test]
fn a_run_uses_the_computers_model_for_each_job_and_records_them() {
    for location in [Location::Local, Location::Cloud] {
        let f = fixture_with(SANDBOX_AND_GATE);
        write_lathe_config(&f.env.config_dir(), COMPUTER);
        let root = f.env.tmp.path().join("cloud-fs");
        let backend = match location {
            Location::Local => local(&f, "issue-41", &[ONE, CLEAN]),
            Location::Cloud => cloud_backend_for(&root, &["issue-41"], &[ONE, CLEAN], true),
        };

        run_issue(&f, &backend, Some(location), Flags::default());

        assert_eq!(runs(&backend, false), ["worker-c", "fix-c"]);
        assert_eq!(runs(&backend, true), ["reviewer-x"; 3]);
        let record = task(&f, "issue-41");
        assert_eq!(record.models, Some(computer_models()));
        // The worker's entry stays the worker's: a resume runs it again with that model.
        assert_eq!(record.worker.unwrap().model.as_deref(), Some("worker-c"));
        assert_eq!(
            record.reviewer.unwrap().model.as_deref(),
            Some("reviewer-x")
        );
    }
}

/// Point 5: where the worker's model came from, with and without a model for fix rounds.
#[test]
fn a_fix_round_takes_the_computers_fix_model_only_when_no_flag_or_repo_named_the_workers() {
    const REPO: &str = "[worker]\nmodel = \"repo-w\"\n";
    const WORKER: &str = "[models.worker]\nclaude = \"worker-c\"\n";
    const FIX: &str = "[models.fix]\nclaude = \"fix-c\"\n";
    // (lathe.toml, the flag, the computer's worker model, the worker's model, the fix round's
    // when the computer names one)
    let cases = [
        ("", Some("flag-w"), WORKER, "flag-w", ("flag-w", Flag)),
        (REPO, None, WORKER, "repo-w", ("repo-w", Repo)),
        ("", None, WORKER, "worker-c", ("fix-c", ComputerJob)),
        ("", None, "", "", ("fix-c", ComputerJob)),
    ];
    for (toml, flag, computer, worker, with_fix) in cases {
        for fix_set in [false, true] {
            let f = fixture_with(&format!("{SANDBOX_AND_GATE}{toml}"));
            let fix_table = if fix_set { FIX } else { "" };
            write_lathe_config(&f.env.config_dir(), &format!("{computer}{fix_table}"));
            let backend = local(&f, "issue-41", &[ONE, CLEAN]);
            let flags = Flags {
                worker: flag,
                ..Flags::default()
            };

            run_issue(&f, &backend, None, flags);

            let recorded = task(&f, "issue-41").models.unwrap();
            let expected = match fix_set {
                true => used(with_fix.0, with_fix.1),
                false => recorded.worker.clone(),
            };
            let case = format!("{toml:?} {flag:?} {computer:?} {fix_set}");
            assert_eq!(recorded.fix, expected, "{case}");
            let fix = expected.unwrap().model.unwrap_or_default();
            assert_eq!(runs(&backend, false), [worker, fix.as_str()], "{case}");
        }
    }
}

#[test]
fn with_no_computer_model_a_task_runs_as_before() {
    for computer in [None, Some("[models]\nantigravity = \"agy\"\n")] {
        let f = fixture_with(SANDBOX_AND_GATE);
        if let Some(computer) = computer {
            write_lathe_config(&f.env.config_dir(), computer);
        }
        let backend = local(&f, "issue-41", &[ONE, CLEAN]);

        run_issue(&f, &backend, None, Flags::default());

        assert_eq!(runs(&backend, false), ["", ""]);
        assert_eq!(runs(&backend, true), [""; 3]);
        let default = used("", AgentDefault);
        assert_eq!(
            task(&f, "issue-41").models,
            Some(TaskModels {
                worker: default.clone(),
                fix: default.clone(),
                reviewer: default,
            })
        );
    }
}

#[test]
fn an_empty_model_flags_hint_names_no_particular_fallback() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = local(&f, "issue-41", &[CLEAN]);
    let opts = task_review::Options {
        reviewer_model: Some(String::new()),
        ..review_options(&f)
    };

    let ran = run_review(&f, &backend, &opts);

    let err = format!("{:#}", ran.unwrap_err());
    let hint = "omit the flag to use the next applicable default";
    assert!(err.contains(hint), "{err}");
    assert!(backend.log().is_empty(), "{:?}", backend.log());
}

/// Review M-4: a run that never launched used no model.
#[test]
fn a_fix_round_that_cannot_launch_records_no_model() {
    let fix_table = |model: &str| format!("[models.fix]\nclaude = \"{model}\"\n");
    // A first fix round.
    let f = fixture_with(SANDBOX_AND_GATE);
    drop(crate::common::task_fixture::worked_task(
        &f,
        &local(&f, "issue-41", &[ONE]),
    ));
    write_lathe_config(&f.env.config_dir(), &fix_table("first-fix"));
    let failing = local(&f, "issue-41", &[ONE]).with_failing_exec_matching("first-fix");

    run_review(&f, &failing, &review_options(&f)).unwrap_err();

    assert_eq!(task(&f, "issue-41").models.unwrap().fix, None);

    // A later one keeps the last round's.
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), &fix_table("first-fix"));
    let backend = local(&f, "issue-41", &[ONE; 5]);
    run_issue(&f, &backend, None, Flags::default());
    write_lathe_config(&f.env.config_dir(), &fix_table("second-fix"));
    let failing = local(&f, "issue-41", &[ONE]).with_failing_exec_matching("second-fix");

    try_resume(&f, &failing).unwrap_err();

    let recorded = task(&f, "issue-41").models.unwrap();
    assert_eq!(recorded.fix, used("first-fix", ComputerJob));
}

/// A run that fails or times out did use its model.
#[test]
fn a_fix_round_or_review_that_times_out_or_fails_records_its_model() {
    let cases = [
        (
            124,
            "timeout: sending signal TERM to command 'agent'\n",
            "timed-out",
        ),
        (1, "no\n", "failed: "),
    ];
    for (exit_code, stderr, status) in cases {
        for (job, agent) in [("fix", "claude"), ("reviewer", "codex")] {
            let f = fixture_with(SANDBOX_AND_GATE);
            drop(crate::common::task_fixture::worked_task(
                &f,
                &local(&f, "issue-41", &[ONE]),
            ));
            write_lathe_config(
                &f.env.config_dir(),
                &format!("[models.{job}]\n{agent} = \"used-model\"\n"),
            );
            let reviews = play_reviews(&f.env.base_dir(), "issue-41", vec![ONE.to_owned()]);
            let ended = ExecOutput {
                stdout: String::new(),
                stderr: stderr.into(),
                exit_code: Some(exit_code),
            };
            let backend = FakeBackend::with_secrets(&["anthropic", "openai"])
                .with_exec_output_matching("used-model", ended)
                .with_exec_output_matching("claude", ok(CLAUDE_DONE))
                .with_exec_output_matching("codex", ok(CODEX_DONE))
                .with_exec_hook(reviews);

            let _ = run_review(&f, &backend, &review_options(&f));

            let record = task(&f, "issue-41");
            let recorded = record.models.unwrap();
            let (got, role) = match job {
                "fix" => (recorded.fix, SandboxRole::Fix),
                _ => (recorded.reviewer, SandboxRole::Reviewer),
            };
            let run = record.runs.iter().rfind(|r| r.role == role).unwrap();
            assert!(run.status.starts_with(status), "{job}: {}", run.status);
            assert_eq!(got, used("used-model", ComputerJob), "{job} {exit_code}");
        }
    }
}

#[test]
fn a_reviewers_flag_wins_over_the_computer() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let backend = local(&f, "issue-41", &[CLEAN]);
    let flags = Flags {
        reviewer: Some("flag-r"),
        ..Flags::default()
    };

    run_issue(&f, &backend, None, flags);

    assert_eq!(runs(&backend, true), ["flag-r"]);
    let recorded = task(&f, "issue-41").models.unwrap();
    assert_eq!(recorded.reviewer, used("flag-r", Flag));
}

/// A resume keeps the model the worker used and where it came from, so a flag given at the start
/// still covers the fix rounds; the computer's other models are read again.
#[test]
fn a_resume_keeps_the_workers_model_and_reads_the_others_again() {
    let cases = [
        (Some("flag-w"), "flag-w", used("flag-w", Flag)),
        (None, "agent-c", used("fix-c", ComputerJob)),
    ];
    for (flag, worker, fix) in cases {
        let f = fixture_with(SANDBOX_AND_GATE);
        write_lathe_config(&f.env.config_dir(), "[models]\nclaude = \"agent-c\"\n");
        let backend = local(&f, "issue-41", &[ONE, ONE, ONE, ONE, ONE, CLEAN]);
        let flags = Flags {
            worker: flag,
            ..Flags::default()
        };
        run_issue(&f, &backend, None, flags);
        let before = runs(&backend, false).len();
        write_lathe_config(&f.env.config_dir(), COMPUTER);

        resume(&f, &backend);

        let resumed = runs(&backend, false).split_off(before);
        let expected = fix.clone().unwrap().model.unwrap();
        assert_eq!(resumed, [expected], "{flag:?}");
        let record = task(&f, "issue-41");
        assert_eq!(record.worker.unwrap().model.as_deref(), Some(worker));
        let recorded = record.models.unwrap();
        assert_eq!(recorded.fix, fix);
        assert_eq!(recorded.reviewer, used("reviewer-x", ComputerJob));
    }
}

/// A task recorded before its models were: its worker's model was a flag's or the repo's, or the
/// agent's default.
#[test]
fn an_older_record_counts_a_named_worker_model_as_a_flags_or_the_repos() {
    let cases = [
        (Some("flag-w"), "", ("flag-w", Flag)),
        (None, "[worker]\nmodel = \"repo-w\"\n", ("repo-w", Repo)),
        (None, "", ("fix-c", ComputerJob)),
    ];
    for (flag, toml, (model, from)) in cases {
        let f = fixture_with(&format!("{SANDBOX_AND_GATE}{toml}"));
        let backend = local(&f, "issue-41", &[ONE, ONE, ONE, ONE, ONE, CLEAN]);
        let flags = Flags {
            worker: flag,
            ..Flags::default()
        };
        run_issue(&f, &backend, None, flags);
        let path = record::task_dir(&f.env.base_dir(), "issue-41").join("task.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        json.as_object_mut().unwrap().remove("models").unwrap();
        std::fs::write(&path, json.to_string()).unwrap();
        assert_eq!(task(&f, "issue-41").models, None);
        write_lathe_config(&f.env.config_dir(), COMPUTER);
        let before = runs(&backend, false).len();

        resume(&f, &backend);

        assert_eq!(runs(&backend, false)[before..], [model]);
        let recorded = task(&f, "issue-41").models.unwrap();
        assert_eq!(recorded.fix, used(model, from));
    }
}

fn review_options(f: &Fixture) -> task_review::Options {
    task_review::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        target: task_review::Target::Issue(41),
        repo: Some("o/r".into()),
        base: None,
        clone_source: Some(source(f)),
        reviewer_harness: None,
        reviewer_model: None,
        reviewer_time_limit: None,
        time_limit: None,
        profile: None,
        resolved_spec_id: None,
        force: false,
        disk: Default::default(),
        location: None,
        identity: Some(identity()),
    }
}

fn run_review(
    f: &Fixture,
    backend: &FakeBackend,
    opts: &task_review::Options,
) -> anyhow::Result<()> {
    task_review::run(
        f.env.dirs(),
        opts,
        backend,
        &github(),
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

#[test]
fn a_review_run_by_hand_uses_the_computers_models_in_it_and_in_its_fix_round() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = local(&f, "issue-41", &[ONE, CLEAN]);
    drop(crate::common::task_fixture::worked_task(&f, &backend));
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let before = runs(&backend, false).len();

    run_review(&f, &backend, &review_options(&f)).unwrap();

    assert_eq!(runs(&backend, false)[before..], ["fix-c"]);
    assert_eq!(runs(&backend, true)[0], "reviewer-x");
}

/// The loop's `task run` child, run here: its arguments are all the loop says about the task.
struct LoopChild<'a> {
    f: &'a Fixture,
    backend: &'a FakeBackend,
    args: RefCell<Vec<Vec<String>>>,
}

impl Spawner for LoopChild<'_> {
    fn run(&self, child: &Child, _tick: &dyn Fn()) -> anyhow::Result<Exit> {
        self.args.borrow_mut().push(child.args.clone());
        let location = match child.args.iter().any(|a| a == "--cloud") {
            true => Location::Cloud,
            false => Location::Local,
        };
        run_issue(self.f, self.backend, Some(location), Flags::default());
        Ok(Exit {
            success: true,
            how: "exited with code 0".into(),
            errors: String::new(),
        })
    }

    fn stop(&self) {}
}

/// The loop's steps over `f`, handed to `run`.
fn in_the_loop(f: &Fixture, backend: &FakeBackend, github: &FakeGitHub, run: impl Fn(&TaskSteps)) {
    let child = LoopChild {
        f,
        backend,
        args: RefCell::default(),
    };
    let host = FakeHostRunner::default();
    run(&TaskSteps {
        config_dir: f.env.dirs(),
        repo_root: f.env.tmp.path().join("target-repo"),
        repo: Some("o/r".into()),
        backend,
        github,
        probe: &Probe,
        host: &host,
        disk: Default::default(),
        stop: None,
        spawner: &child,
    });
    let args = child.args.borrow();
    assert!(
        !args.iter().flatten().any(|a| a.contains("model")),
        "{args:?}"
    );
}

#[test]
fn an_issue_the_loop_starts_uses_the_computers_models_here_and_in_the_cloud() {
    for location in [Location::Local, Location::Cloud] {
        let f = fixture_with(SANDBOX_AND_GATE);
        write_lathe_config(&f.env.config_dir(), COMPUTER);
        let root = f.env.tmp.path().join("cloud-fs");
        let backend = match location {
            Location::Local => local(&f, "issue-41", &[ONE, CLEAN]),
            Location::Cloud => cloud_backend_for(&root, &["issue-41"], &[ONE, CLEAN], true),
        };

        in_the_loop(&f, &backend, &github(), |steps| {
            // How the child's end is read back is not what is tested here.
            let _ = steps.run_at(41, Some(location), &mut Vec::new(), &mut Vec::new());
        });

        assert_eq!(runs(&backend, false), ["worker-c", "fix-c"]);
        assert_eq!(task(&f, "issue-41").models, Some(computer_models()));
    }
}

/// A queued fix job of the loop: `task fix --pr`, whose first run is the task's worker.
#[test]
fn a_fix_job_of_the_loop_uses_the_computers_models() {
    let f = fix_task::config();
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let head = fix_task::new_head(&f);
    let id = record::fix_id(7, &head).unwrap();
    let backend = fix_task::worker_backend(&f, &id);
    let pr: PrInfo = fix_task::pr7(&head);
    let github = fix_task::github_at(&head)
        .with_pr(pr)
        .with_pr_comments(7, vec![fix_task::posted_review(&head)]);
    let opts = task_fix::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        pr: 7,
        repo: Some("o/r".into()),
        base: None,
        clone_source: Some(source(&f)),
        identity: Some(identity()),
        disk: Default::default(),
        check_run: None,
        location: None,
    };

    task_fix::run(
        f.env.dirs(),
        &opts,
        &backend,
        &github,
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();

    assert_eq!(runs(&backend, false)[0], "worker-c");
    let recorded = task(&f, &id).models.unwrap();
    assert_eq!(recorded.worker, used("worker-c", ComputerJob));
}

/// `task run --spec`, which a queued spec job of the loop calls.
#[test]
fn a_spec_run_uses_the_computers_models() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let spec = crate::common::task_fixture::spec_file(&f, "Build a thing.\n");
    let id = record::spec_id(&spec).unwrap().0;
    let worker = crate::common::task_fixture::play(
        &f.env.base_dir().join("tasks").join(&id),
        "main",
        &id,
        Play {
            commits: vec!["a.txt".into()],
            result_md: Some(b"done\n".to_vec()),
            bundle_bytes: None,
        },
    );
    let reviewer = play_reviews(&f.env.base_dir(), &id, vec![CLEAN.to_owned()]);
    let backend = FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("claude", ok(CLAUDE_DONE))
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(move |sandbox, spec| {
            worker(sandbox, spec);
            reviewer(sandbox, spec);
        });
    let opts = task_run::SpecOptions {
        repo_root: f.env.tmp.path().join("target-repo"),
        spec,
        worker_harness: None,
        worker_model: None,
        reviewer_harness: None,
        reviewer_model: None,
        time_limit: None,
        reviewer_time_limit: None,
        profile: None,
        base: Some("main".into()),
        repo: Some("o/r".into()),
        clone_source: Some(source(&f)),
        identity: Some(identity()),
        disk: Default::default(),
        location: None,
    };

    task_run::run_spec(
        f.env.dirs(),
        &opts,
        None,
        &backend,
        &github(),
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();

    assert_eq!(runs(&backend, false), ["worker-c"]);
    assert_eq!(runs(&backend, true), ["reviewer-x"]);
    let recorded = task(&f, &id).models.unwrap();
    assert_eq!(recorded.worker, used("worker-c", ComputerJob));
    assert_eq!(recorded.reviewer, used("reviewer-x", ComputerJob));
}

// ---- Review M-6: a run's output is kept when `task.json` can't be saved ----

/// [`local`], where the `nth` run of an agent (a reviewer's, or else the worker's sandbox's)
/// makes `task.json.tmp` a folder, so no later save of the record can work, on any system.
fn blocking_the_record(f: &Fixture, id: &str, reviewer: bool, nth: usize) -> FakeBackend {
    let tmp = record::task_dir(&f.env.base_dir(), id).join("task.json.tmp");
    let worker = play_tasks(
        &f.env.base_dir(),
        "main",
        Play {
            commits: vec!["a.txt".into()],
            result_md: Some(b"done\n".to_vec()),
            bundle_bytes: None,
        },
    );
    let reviews = play_reviews(
        &f.env.base_dir(),
        id,
        vec![ONE.to_owned(), CLEAN.to_owned()],
    );
    let seen = AtomicUsize::new(0);
    FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("claude", ok(CLAUDE_DONE))
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(move |sandbox, spec| {
            worker(sandbox, spec);
            reviews(sandbox, spec);
            if spec.argv[0] == "timeout"
                && sandbox.contains("-review-") == reviewer
                && spec.argv.iter().any(|a| a == "claude" || a == "codex")
                && seen.fetch_add(1, Ordering::SeqCst) == nth
            {
                std::fs::create_dir(&tmp).unwrap();
            }
        })
}

#[test]
fn a_runs_output_is_kept_when_only_the_record_cannot_be_saved() {
    // (a reviewer's run, which of them, the files it must leave)
    let cases: [(bool, usize, &[&str]); 3] = [
        (false, 0, &["transcripts/worker.jsonl"]),
        (false, 1, &["transcripts/fix.jsonl"]),
        (true, 0, &["transcripts/review-1.jsonl", "review-1.md"]),
    ];
    for (reviewer, nth, files) in cases {
        let f = fixture_with(SANDBOX_AND_GATE);
        let backend = blocking_the_record(&f, "issue-41", reviewer, nth);

        let mut out = Vec::new();
        let ran = try_run_issue(&f, &backend, None, Flags::default(), &mut out);

        // A failure is returned, or printed as the task's own line.
        let out = String::from_utf8(out).unwrap();
        let err = format!("{out}{:#}", ran.unwrap_err());
        assert!(err.contains("task.json.tmp"), "{files:?}: {err}");
        let meta = record::task_dir(&f.env.base_dir(), "issue-41");
        for file in files {
            assert!(meta.join(file).is_file(), "{file}: {err}");
        }
    }
}

/// The fix round's half of review M-5 (the worker's is in `task_resume_cmd`).
#[test]
fn a_fix_rounds_model_is_saved_when_its_transcript_cannot_be() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let meta = record::task_dir(&f.env.base_dir(), "issue-41");
    drop(crate::common::task_fixture::worked_task(
        &f,
        &local(&f, "issue-41", &[ONE]),
    ));
    // A folder where the file goes can't be written, on any system.
    std::fs::create_dir_all(meta.join("transcripts").join("fix.jsonl")).unwrap();
    let backend = local(&f, "issue-41", &[ONE, CLEAN]);

    let err = run_review(&f, &backend, &review_options(&f)).unwrap_err();

    assert!(err.is::<std::io::Error>(), "{err:#}");
    let record = task(&f, "issue-41");
    assert_eq!(record.models.unwrap().fix, used("fix-c", ComputerJob));
    assert!(record.runs.iter().any(|r| r.role == SandboxRole::Fix));
}

/// Neither can be saved: both are reported.
#[test]
fn a_transcript_and_a_record_that_cannot_be_saved_are_both_reported() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let meta = record::task_dir(&f.env.base_dir(), "issue-41");
    drop(crate::common::task_fixture::worked_task(
        &f,
        &local(&f, "issue-41", &[ONE]),
    ));
    let transcript = meta.join("transcripts").join("fix.jsonl");
    std::fs::create_dir_all(&transcript).unwrap();
    let backend = blocking_the_record(&f, "issue-41", false, 0);

    let err = run_review(&f, &backend, &review_options(&f)).unwrap_err();

    assert!(err.is::<std::io::Error>(), "{err:#}");
    assert!(format!("{err:#}").contains("task.json.tmp"), "{err:#}");
}
