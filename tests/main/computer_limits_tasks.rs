//! Issue 30: the limits a task runs with, from a flag, the repo's `lathe.toml`, this computer's
//! config or the built-in default, in every command that uses them and in `task.json`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use crate::common::cloud_task::{cloud_backend_for, identity};
use crate::common::task_fixture::{
    CLAUDE_DONE, CODEX_DONE, Fixture, Play, Probe, backend as plain_backend, fixture_with,
    issue_text, ok, play_reviews, play_tasks, source, worked_task,
};
use crate::common::{fix_task, lathe_dir, write_lathe_config};
use lathe::commands::task_loop::child::{Child, Exit, Spawner};
use lathe::commands::task_loop::{Steps, TaskSteps};
use lathe::commands::{task_fix, task_gates, task_resume, task_review, task_run, task_start};
use lathe::github::fake::FakeGitHub;
use lathe::github::{Issue, PrInfo};
use lathe::settings::Dirs;
use lathe::task::config::{FILE_NAME, TaskConfig};
use lathe::task::gates::FakeHostRunner;
use lathe::task::lifetime;
use lathe::task::record::{self, Limit, LimitFrom, Record, Stage, TimeLimits};
use sbxm::backend::{FakeBackend, Location};
use tempfile::TempDir;

use LimitFrom::{BuiltIn, Computer, Flag, Repo};

const MINUTE: u64 = 60;
const HOUR: u64 = 3600;

/// This computer's config with all three limits: 3h, 1h, 40m.
const COMPUTER: &str =
    "[worker]\ntime_limit = \"3h\"\n[reviewer]\ntime_limit = \"1h\"\n[gates]\ntimeout = \"40m\"\n";

const SANDBOX: &str = "[sandbox]\nprofile = \"default\"\n";

fn limits(
    worker: (u64, LimitFrom),
    reviewer: (u64, LimitFrom),
    gates: (u64, LimitFrom),
) -> TimeLimits {
    let limit = |(seconds, from)| Limit { seconds, from };
    TimeLimits {
        worker: limit(worker),
        reviewer: limit(reviewer),
        gates: limit(gates),
    }
}

fn computer_limits() -> TimeLimits {
    limits(
        (3 * HOUR, Computer),
        (HOUR, Computer),
        (40 * MINUTE, Computer),
    )
}

fn built_in_limits() -> TimeLimits {
    limits(
        (2 * HOUR, BuiltIn),
        (45 * MINUTE, BuiltIn),
        (20 * MINUTE, BuiltIn),
    )
}

/// A repo holding `toml` and lathe's config folder holding `computer` (no file for `None`).
fn folders(toml: &str, computer: Option<&str>) -> (TempDir, PathBuf, Dirs) {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join(FILE_NAME),
        format!("{SANDBOX}[gates]\nsandbox = []\n{toml}"),
    )
    .unwrap();
    let sbxm = tmp.path().join("config");
    let dirs = Dirs {
        lathe: lathe_dir(&sbxm),
        sbxm,
    };
    if let Some(computer) = computer {
        write_lathe_config(&dirs.sbxm, computer);
    }
    (tmp, repo, dirs)
}

/// `toml`'s limits without its `[gates]` header, as [`folders`] already opens that table.
fn repo_toml(worker: bool, reviewer: bool, gates: bool) -> String {
    let mut toml = String::new();
    if gates {
        toml.push_str("timeout = \"50m\"\n");
    }
    if worker {
        toml.push_str("[worker]\ntime_limit = \"4h\"\n");
    }
    if reviewer {
        toml.push_str("[reviewer]\ntime_limit = \"2h\"\n");
    }
    toml
}

fn merged(repo_limits: &str, computer: Option<&str>) -> TimeLimits {
    let (_tmp, repo, dirs) = folders(repo_limits, computer);
    TaskConfig::load_on(&repo, &dirs).unwrap().limits()
}

#[test]
fn with_nothing_set_the_built_in_limits_apply() {
    // An empty config file, and none at all.
    for computer in [Some(""), None] {
        assert_eq!(merged("", computer), built_in_limits(), "{computer:?}");
    }
}

#[test]
fn the_computers_config_wins_over_the_built_in_default() {
    assert_eq!(merged("", Some(COMPUTER)), computer_limits());
}

#[test]
fn the_repo_wins_over_the_computers_config_and_the_built_in_default() {
    let repo = limits((4 * HOUR, Repo), (2 * HOUR, Repo), (50 * MINUTE, Repo));
    for computer in [Some(COMPUTER), Some(""), None] {
        assert_eq!(merged(&repo_toml(true, true, true), computer), repo);
    }
}

#[test]
fn each_limit_is_taken_from_its_own_place() {
    let one = repo_toml(true, false, false);
    let computer = "[reviewer]\ntime_limit = \"1h\"\n";
    assert_eq!(
        merged(&one, Some(computer)),
        limits((4 * HOUR, Repo), (HOUR, Computer), (20 * MINUTE, BuiltIn))
    );
    assert_eq!(
        merged(&repo_toml(false, false, true), Some(computer)),
        limits((2 * HOUR, BuiltIn), (HOUR, Computer), (50 * MINUTE, Repo))
    );
}

#[test]
fn a_flag_wins_over_the_repo_and_the_computer() {
    for repo_limits in [repo_toml(true, true, true), String::new()] {
        let (_tmp, repo, dirs) = folders(&repo_limits, Some(COMPUTER));
        let mut config = TaskConfig::load_on(&repo, &dirs).unwrap();
        let gates = config.limits().gates;

        config
            .set_time_limit_flags(Some("5h"), Some("90m"))
            .unwrap();

        let got = config.limits();
        assert_eq!((got.worker.seconds, got.worker.from), (5 * HOUR, Flag));
        assert_eq!(
            (got.reviewer.seconds, got.reviewer.from),
            (90 * MINUTE, Flag)
        );
        assert_eq!(got.gates, gates);
        assert_eq!(config.worker.time_limit, Duration::from_secs(5 * HOUR));
        assert_eq!(config.reviewer.time_limit, Duration::from_secs(90 * MINUTE));
    }
}

#[test]
fn a_repo_value_outside_the_computers_range_is_accepted() {
    let toml =
        "timeout = \"30s\"\n[worker]\ntime_limit = \"20h\"\n[reviewer]\ntime_limit = \"1s\"\n";
    assert_eq!(
        merged(toml, Some(COMPUTER)),
        limits((20 * HOUR, Repo), (1, Repo), (30, Repo))
    );
}

#[test]
fn a_value_out_of_range_refuses_the_task_before_anything() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), "[worker]\ntime_limit = \"59s\"\n");
    let backend = local(&f, "issue-41", &[CLEAN]);

    let ran = start(&f, &backend, None, None);

    let err = format!("{:#}", ran.unwrap_err());
    assert!(err.contains("worker.time_limit"), "{err}");
    assert!(backend.log().is_empty(), "{:?}", backend.log());
    assert!(!task_dir(&f, "issue-41").exists());
}

// The commands.

const SANDBOX_AND_GATE: &str =
    "[sandbox]\nprofile = \"default\"\n[gates]\nsandbox = [\"cargo test\"]\n";

const CLEAN: &str = "Must-fix findings: 0\n\nRisk: low\n\nNothing found.\n";
const ONE: &str = "Must-fix findings: 1\n\nRisk: low\n\n## Must fix\n\n### M-1 - a.txt:1 does the \
                   wrong thing.\n";

fn task_dir(f: &Fixture, id: &str) -> PathBuf {
    record::task_dir(&f.env.base_dir(), id)
}

fn task(f: &Fixture, id: &str) -> Record {
    record::read(&task_dir(f, id).join("task.json")).unwrap()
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

/// The seconds of `timeout` of every exec whose sandbox and arguments `wanted` accepts.
fn timeouts(backend: &FakeBackend, wanted: impl Fn(&str, &[String]) -> bool) -> Vec<u64> {
    backend
        .execs()
        .iter()
        .filter(|(sandbox, spec)| spec.argv[0] == "timeout" && wanted(sandbox, &spec.argv))
        .map(|(_, spec)| spec.argv[3].parse().unwrap())
        .collect()
}

fn worker_runs(backend: &FakeBackend) -> Vec<u64> {
    timeouts(backend, |sandbox, argv| {
        !sandbox.contains("-review-") && argv.iter().any(|a| a == "claude")
    })
}

fn reviewer_runs(backend: &FakeBackend) -> Vec<u64> {
    timeouts(backend, |sandbox, argv| {
        sandbox.contains("-review-") && argv.iter().any(|a| a == "codex")
    })
}

fn gate_runs(backend: &FakeBackend) -> Vec<u64> {
    timeouts(backend, |_, argv| {
        argv.iter().any(|a| a.contains("cargo test"))
    })
}

/// Every run of each kind had `expected`'s limit, and there was at least one.
fn assert_ran_with(backend: &FakeBackend, expected: &TimeLimits) {
    for (what, runs, limit) in [
        ("worker", worker_runs(backend), expected.worker),
        ("reviewer", reviewer_runs(backend), expected.reviewer),
        ("gates", gate_runs(backend), expected.gates),
    ] {
        assert!(!runs.is_empty(), "no {what} run");
        assert!(
            runs.iter().all(|&s| s == limit.seconds),
            "{what}: {runs:?}, expected {}",
            limit.seconds
        );
    }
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

fn start(
    f: &Fixture,
    backend: &FakeBackend,
    time_limit: Option<&str>,
    location: Option<Location>,
) -> anyhow::Result<()> {
    let opts = task_start::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        issues: vec![41],
        workers: None,
        worker_harness: None,
        worker_model: None,
        time_limit: time_limit.map(str::to_owned),
        reviewer_harness: None,
        reviewer_time_limit: None,
        profile: None,
        base: None,
        repo: Some("o/r".into()),
        clone_source: Some(source(f)),
        identity: Some(identity()),
        disk: Default::default(),
        location,
    };
    task_start::run(
        f.env.dirs(),
        &opts,
        backend,
        &github(),
        &Probe,
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

fn run_issue(f: &Fixture, backend: &FakeBackend, location: Option<Location>) -> anyhow::Result<()> {
    let opts = task_run::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        issue: 41,
        worker_harness: None,
        worker_model: None,
        reviewer_harness: None,
        reviewer_model: None,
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
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

fn review(
    f: &Fixture,
    backend: &FakeBackend,
    time_limit: Option<&str>,
    reviewer_time_limit: Option<&str>,
) -> anyhow::Result<()> {
    let opts = task_review::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        target: task_review::Target::Issue(41),
        repo: Some("o/r".into()),
        base: None,
        clone_source: Some(source(f)),
        reviewer_harness: None,
        reviewer_model: None,
        reviewer_time_limit: reviewer_time_limit.map(str::to_owned),
        time_limit: time_limit.map(str::to_owned),
        profile: None,
        resolved_spec_id: None,
        force: false,
        disk: Default::default(),
        location: None,
        identity: Some(identity()),
    };
    task_review::run(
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
fn a_local_run_uses_the_computers_limits_in_its_review_and_fix_round_too() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let backend = local(&f, "issue-41", &[ONE, CLEAN]);

    run_issue(&f, &backend, None).unwrap();

    assert_eq!(
        worker_runs(&backend).len(),
        2,
        "the worker and its fix round"
    );
    // The first review, the fix round's narrow one and the full one that follows it.
    assert_eq!(reviewer_runs(&backend).len(), 3);
    assert_ran_with(&backend, &computer_limits());
    assert_eq!(task(&f, "issue-41").limits, Some(computer_limits()));
}

#[test]
fn a_cloud_run_uses_the_computers_limits_in_its_review_and_fix_round_too() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let root = f.env.tmp.path().join("cloud-fs");
    let backend = cloud_backend_for(&root, &["issue-41"], &[ONE, CLEAN], true);

    run_issue(&f, &backend, Some(Location::Cloud)).unwrap();

    assert_eq!(
        worker_runs(&backend).len(),
        2,
        "the worker and its fix round"
    );
    assert_ran_with(&backend, &computer_limits());
    assert_eq!(task(&f, "issue-41").limits, Some(computer_limits()));
}

/// The loop's `task run` child, run here: its arguments are all the loop says about the task, and
/// the clone source and identity stand in for GitHub and the user's git config.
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
        run_issue(self.f, self.backend, Some(location))?;
        Ok(Exit {
            success: true,
            how: "exited with code 0".into(),
            errors: String::new(),
        })
    }

    fn stop(&self) {}
}

#[test]
fn a_task_the_loop_starts_uses_the_computers_limits_here_and_in_the_cloud() {
    for location in [Location::Local, Location::Cloud] {
        let f = fixture_with(SANDBOX_AND_GATE);
        write_lathe_config(&f.env.config_dir(), COMPUTER);
        let root = f.env.tmp.path().join("cloud-fs");
        let backend = match location {
            Location::Local => local(&f, "issue-41", &[ONE, CLEAN]),
            Location::Cloud => cloud_backend_for(&root, &["issue-41"], &[ONE, CLEAN], true),
        };
        let child = LoopChild {
            f: &f,
            backend: &backend,
            args: RefCell::default(),
        };
        let github = github();
        let host = FakeHostRunner::default();
        let steps = TaskSteps {
            config_dir: f.env.dirs(),
            repo_root: f.env.tmp.path().join("target-repo"),
            repo: Some("o/r".into()),
            backend: &backend,
            github: &github,
            probe: &Probe,
            host: &host,
            disk: Default::default(),
            stop: None,
            spawner: &child,
        };

        // How the child's end is read back is not what is tested here.
        let _ = steps.run_at(41, Some(location), &mut Vec::new(), &mut Vec::new());

        let args = child.args.borrow();
        assert_eq!(args.len(), 1, "{args:?}");
        assert!(
            !args[0].iter().any(|a| a.contains("time-limit")),
            "{args:?}"
        );
        assert_eq!(
            worker_runs(&backend).len(),
            2,
            "the worker and its fix round"
        );
        assert_ran_with(&backend, &computer_limits());
        assert_eq!(task(&f, "issue-41").limits, Some(computer_limits()));
    }
}

#[test]
fn a_review_reads_the_limits_again_and_records_them() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = local(&f, "issue-41", &[CLEAN]);
    start(&f, &backend, Some("5h"), None).unwrap();
    let started = task(&f, "issue-41").limits.unwrap();
    assert_eq!(started.worker, limits_of_flag(5 * HOUR));
    assert_eq!(started.reviewer, built_in_limits().reviewer);
    write_lathe_config(&f.env.config_dir(), COMPUTER);

    review(&f, &backend, None, Some("90m")).unwrap();

    let expected = limits(
        (3 * HOUR, Computer),
        (90 * MINUTE, Flag),
        (40 * MINUTE, Computer),
    );
    assert_eq!(task(&f, "issue-41").limits, Some(expected));
    assert_eq!(reviewer_runs(&backend), [90 * MINUTE]);
}

fn limits_of_flag(seconds: u64) -> Limit {
    Limit {
        seconds,
        from: Flag,
    }
}

#[test]
fn a_resume_reads_the_limits_again_records_them_and_is_not_refused() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = local(&f, "issue-41", &[ONE, ONE, ONE, ONE, ONE, CLEAN]);
    run_issue(&f, &backend, None).unwrap();
    assert_eq!(task(&f, "issue-41").limits, Some(built_in_limits()));
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let before = (worker_runs(&backend).len(), reviewer_runs(&backend).len());

    let opts = task_resume::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        target: task_resume::Target::Issue(41),
        rounds: Some(2),
        should_fix: false,
        disk: Default::default(),
        identity: Some(identity()),
        forget_ambiguous: false,
    };
    task_resume::run(
        f.env.dirs(),
        &opts,
        &backend,
        &github(),
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();

    assert_eq!(task(&f, "issue-41").limits, Some(computer_limits()));
    assert!(
        worker_runs(&backend)[before.0..]
            .iter()
            .all(|&s| s == 3 * HOUR)
    );
    assert!(
        reviewer_runs(&backend)[before.1..]
            .iter()
            .all(|&s| s == HOUR)
    );
    assert!(worker_runs(&backend).len() > before.0);
}

#[test]
fn gates_run_with_the_computers_timeout_and_record_it() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = local(&f, "issue-41", &[CLEAN]);
    drop(worked_task(&f, &backend));
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let opts = task_gates::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        issue: 41,
        tiers: lathe::task::pipeline::Tiers::ALL,
        dry_run: false,
        disk: Default::default(),
        identity: None,
    };

    task_gates::run(
        f.env.dirs(),
        &opts,
        &backend,
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
    )
    .unwrap();

    assert_eq!(gate_runs(&backend), [40 * MINUTE]);
    assert_eq!(task(&f, "issue-41").limits, Some(computer_limits()));
}

#[test]
fn a_task_fix_uses_the_computers_limits() {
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

    assert_ran_with(&backend, &computer_limits());
    assert_eq!(task(&f, &id).limits, Some(computer_limits()));
}

#[test]
fn a_record_without_limits_still_reads() {
    let f = fixture_with(SANDBOX_AND_GATE);
    let backend = plain_backend();
    drop(worked_task(&f, &backend));
    let path = task_dir(&f, "issue-41").join("task.json");
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(json["limits"].is_object());
    json.as_object_mut().unwrap().remove("limits");
    std::fs::write(&path, json.to_string()).unwrap();

    assert_eq!(task(&f, "issue-41").limits, None);
}

#[test]
fn the_record_names_the_built_in_source_in_kebab_case() {
    let f = fixture_with(SANDBOX_AND_GATE);
    drop(worked_task(&f, &plain_backend()));
    let text = std::fs::read_to_string(task_dir(&f, "issue-41").join("task.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        json["limits"]["gates"],
        serde_json::json!({"seconds": 20 * MINUTE, "from": "built-in"})
    );
}

/// The worker sandbox's TTL with no fix round is the worker's limit, the gate's and 30 minutes:
/// exactly 24h, and one minute over, which is capped.
#[test]
fn a_total_over_24_hours_is_capped_at_24_hours() {
    for (gates, total) in [("690m", 24 * HOUR), ("691m", 24 * HOUR)] {
        let (_tmp, repo, dirs) = folders(
            "[worker]\nfix_rounds = 0\n",
            Some(&format!(
                "[worker]\ntime_limit = \"12h\"\n[gates]\ntimeout = \"{gates}\"\n"
            )),
        );
        std::fs::write(
            repo.join(FILE_NAME),
            format!("{SANDBOX}[worker]\nfix_rounds = 0\n[gates]\nsandbox = [\"cargo test\"]\n"),
        )
        .unwrap();
        let config = TaskConfig::load_on(&repo, &dirs).unwrap();

        let ttl = lifetime::worker_ttl(&config, config.fix_rounds).unwrap();

        assert_eq!(ttl, Duration::from_secs(total), "{gates}");
    }
}

#[test]
fn a_task_over_24_hours_starts_with_a_capped_cloud_sandbox_and_says_so() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(
        &f.env.config_dir(),
        "[worker]\ntime_limit = \"12h\"\n[reviewer]\ntime_limit = \"12h\"\n",
    );
    let root = f.env.tmp.path().join("cloud-fs");
    let backend = cloud_backend_for(&root, &["issue-41"], &[CLEAN], true);

    start(&f, &backend, None, Some(Location::Cloud)).unwrap();

    let task = task(&f, "issue-41");
    assert_eq!(task.sandboxes[0].ttl_s, 24 * HOUR);
    assert_eq!(task.stage, Stage::Gating);
}

// The refusals of a TTL too large to add up name where each limit came from.

#[test]
fn a_ttl_refusal_names_the_place_each_limit_came_from() {
    let huge = format!("{}s", u64::MAX);
    let (_tmp, repo, dirs) = folders(
        &format!("[reviewer]\ntime_limit = \"{huge}\"\n"),
        Some("[worker]\ntime_limit = \"3h\"\n"),
    );
    let mut config = TaskConfig::load_on(&repo, &dirs).unwrap();
    let computer = dirs.lathe.join("config.toml").display().to_string();

    let new = lifetime::new_task_fix(&config);
    let reviewer = format!("{:#}", lifetime::reviewer_ttl(&config).unwrap_err());

    for said in [
        format!("worker.time_limit in {computer}"),
        "reviewer.time_limit in lathe.toml".to_owned(),
        "gates.timeout at its built-in default".to_owned(),
    ] {
        assert!(new.contains(&said), "{said}: {new}");
    }
    assert!(new.contains("fix_rounds in lathe.toml"), "{new}");
    assert!(
        reviewer.contains("lower reviewer.time_limit in lathe.toml"),
        "{reviewer}"
    );

    config
        .set_time_limit_flags(Some("1h"), Some(&huge))
        .unwrap();
    let new = lifetime::new_task_fix(&config);
    let reviewer = format!("{:#}", lifetime::reviewer_ttl(&config).unwrap_err());

    assert!(new.contains("worker.time_limit from --time-limit"), "{new}");
    assert!(
        reviewer.contains("lower reviewer.time_limit from --reviewer-time-limit"),
        "{reviewer}"
    );
}

// A `lathe.toml` that leaves the limits to the computer.

#[test]
fn a_new_repos_lathe_toml_sets_no_time_limit() {
    let tmp = TempDir::new().unwrap();
    let path = lathe::commands::task_init::run(Some(tmp.path())).unwrap();
    std::fs::write(tmp.path().join("Cargo.toml"), "").unwrap();

    let limits = TaskConfig::load(tmp.path()).unwrap().limits();

    assert_eq!(limits, built_in_limits());
    // The lines stay, as comments that name the default.
    let text = std::fs::read_to_string(path).unwrap();
    for start in [
        "# time_limit = \"2h\"",
        "# time_limit = \"45m\"",
        "# timeout = \"20m\"",
    ] {
        assert!(text.lines().any(|l| l.starts_with(start)), "{start}");
    }
}

#[test]
fn this_repos_lathe_toml_sets_no_time_limit() {
    let limits = TaskConfig::load(crate::common::repo_root())
        .unwrap()
        .limits();

    assert_eq!(limits, built_in_limits());
}

// `--spec` runs and a PR's review.

#[test]
fn a_spec_run_uses_the_computers_limits() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let spec = crate::common::task_fixture::spec_file(&f, "Build a thing.\n");
    let id = record::spec_id(&spec).unwrap().0;
    let backend = local_spec(&f, &id);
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

    assert_ran_with(&backend, &computer_limits());
    assert_eq!(task(&f, &id).limits, Some(computer_limits()));
}

fn local_spec(f: &Fixture, id: &str) -> FakeBackend {
    let worker = crate::common::task_fixture::play(
        &f.env.base_dir().join("tasks").join(id),
        "main",
        id,
        Play {
            commits: vec!["a.txt".into()],
            result_md: Some(b"done\n".to_vec()),
            bundle_bytes: None,
        },
    );
    let reviewer = play_reviews(&f.env.base_dir(), id, vec![CLEAN.to_owned()]);
    FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("claude", ok(CLAUDE_DONE))
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(move |sandbox, spec| {
            worker(sandbox, spec);
            reviewer(sandbox, spec);
        })
}

#[test]
fn a_prs_review_uses_the_computers_limits() {
    let f = fixture_with(SANDBOX_AND_GATE);
    write_lathe_config(&f.env.config_dir(), COMPUTER);
    let head = fix_task::new_head(&f);
    let reviewer = play_reviews(&f.env.base_dir(), "pr-7", vec![CLEAN.to_owned()]);
    let backend = FakeBackend::with_secrets(&["anthropic", "openai"])
        .with_exec_output_matching("codex", ok(CODEX_DONE))
        .with_exec_hook(reviewer);
    let opts = task_review::Options {
        repo_root: f.env.tmp.path().join("target-repo"),
        target: task_review::Target::Pr(7),
        repo: Some("o/r".into()),
        base: None,
        clone_source: Some(source(&f)),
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
    };

    task_review::run(
        f.env.dirs(),
        &opts,
        &backend,
        &fix_task::github_at(&head),
        &Probe,
        &FakeHostRunner::default(),
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();

    assert_eq!(reviewer_runs(&backend), [HOUR]);
    assert_eq!(gate_runs(&backend), [40 * MINUTE]);
    assert_eq!(task(&f, "pr-7").limits, Some(computer_limits()));
}

#[test]
fn each_limit_set_in_one_place_only_is_taken_from_there() {
    let built_in = built_in_limits();
    let computer = |table: &str, key: &str| format!("[{table}]\n{key} = \"7h\"\n");
    let set = |from| Limit {
        seconds: 7 * HOUR,
        from,
    };
    for (table, key, repo) in [
        ("worker", "time_limit", "[worker]\ntime_limit = \"7h\"\n"),
        (
            "reviewer",
            "time_limit",
            "[reviewer]\ntime_limit = \"7h\"\n",
        ),
        // `folders` ends its file in the `[gates]` table.
        ("gates", "timeout", "timeout = \"7h\"\n"),
    ] {
        let expected = |from| {
            let mut limits = built_in;
            match table {
                "worker" => limits.worker = set(from),
                "reviewer" => limits.reviewer = set(from),
                _ => limits.gates = set(from),
            }
            limits
        };
        assert_eq!(merged(repo, None), expected(Repo), "{table} in the repo");
        assert_eq!(
            merged("", Some(&computer(table, key))),
            expected(Computer),
            "{table} in the computer's config"
        );
    }
    for (worker, reviewer) in [(Some("7h"), None), (None, Some("7h"))] {
        let (_tmp, repo, dirs) = folders("", None);
        let mut config = TaskConfig::load_on(&repo, &dirs).unwrap();

        config.set_time_limit_flags(worker, reviewer).unwrap();

        let mut expected = built_in;
        match worker {
            Some(_) => expected.worker = set(Flag),
            None => expected.reviewer = set(Flag),
        }
        assert_eq!(config.limits(), expected);
    }
}
