//! Issue 39: this computer's default models, per agent and per job, in lathe's `config.toml`.

use lathe::settings::{Dirs, Job, Settings};
use lathe::task::config::{FILE_NAME, TaskConfig};
use lathe::task::record::{ModelFrom, ModelUse};
use sbxm::harness::Harness;
use tempfile::TempDir;

use crate::common::{lathe_dir, write_lathe_config};

fn load(config: &str) -> anyhow::Result<Settings> {
    let tmp = TempDir::new().unwrap();
    write_lathe_config(tmp.path(), config);
    Settings::load(&lathe_dir(tmp.path()))
}

fn refusal(config: &str) -> String {
    let err = format!("{:#}", load(config).unwrap_err());
    assert!(err.contains("config.toml"), "{err}");
    assert!(!err.contains('\n'), "{err}");
    err
}

const EXAMPLE: &str = "[models]\nclaude = \"model-x\"\ncodex = \"model-y\"\n\
                       [models.reviewer]\nclaude = \"model-z\"\n";

#[test]
fn a_jobs_model_wins_over_the_agents_and_never_reaches_another_agent() {
    let models = load(EXAMPLE).unwrap().models;
    let get = |job, harness| models.get(job, harness);

    assert_eq!(
        get(Job::Reviewer, Harness::Claude),
        Some(("model-z", ModelFrom::ComputerJob))
    );
    assert_eq!(
        get(Job::Worker, Harness::Claude),
        Some(("model-x", ModelFrom::ComputerAgent))
    );
    assert_eq!(
        get(Job::Reviewer, Harness::Codex),
        Some(("model-y", ModelFrom::ComputerAgent))
    );
    assert_eq!(get(Job::Worker, Harness::Antigravity), None);
}

#[test]
fn every_job_and_agent_is_accepted() {
    for job in ["worker", "fix", "reviewer", "judge"] {
        for agent in ["claude", "codex", "antigravity"] {
            load(&format!("[models.{job}]\n{agent} = \"m\"\n")).unwrap();
        }
    }
}

#[test]
fn an_empty_model_name_is_refused_naming_the_key() {
    for (config, key) in [
        ("[models]\nclaude = \"\"\n", "models.claude"),
        ("[models.judge]\ncodex = \"  \"\n", "models.judge.codex"),
    ] {
        let err = refusal(config);
        assert!(err.contains(&format!("{key} ")), "{err}");
        assert!(err.contains("is empty"), "{err}");
    }
}

/// Review S-1: what applies without the line is whatever comes next in the order, not always the
/// agent's default.
#[test]
fn an_empty_models_hint_names_no_particular_fallback() {
    let computer = "[models.worker]\nclaude = \"worker-c\"\n[models.fix]\nclaude = \"\"\n";
    let err = refusal(computer);
    let hint = "delete the line to use the next applicable default";
    assert!(err.contains(hint), "{err}");

    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join(FILE_NAME), "[worker]\nmodel = \"\"\n").unwrap();
    let err = format!("{:#}", TaskConfig::load(tmp.path()).unwrap_err());
    let hint = "remove the key to use the next applicable default";
    assert!(err.contains(hint), "{err}");
}

#[test]
fn an_unknown_agent_or_job_is_refused_naming_it() {
    for (config, key) in [
        ("[models]\ngpt = \"m\"\n", "models.gpt"),
        ("[models]\npi = \"m\"\n", "models.pi"),
        ("[models.planner]\nclaude = \"m\"\n", "models.planner"),
        ("[models.reviewer]\ngpt = \"m\"\n", "models.reviewer.gpt"),
        // A key holding a line break is quoted on one line.
        ("[models]\n\"a\\nb\" = \"m\"\n", "models.a\\nb"),
    ] {
        let err = refusal(config);
        assert!(err.contains(&format!("{key} ")), "{err}");
    }
}

#[test]
fn a_value_of_the_wrong_kind_is_refused_naming_the_key() {
    for (config, key) in [
        ("models = \"m\"\n", "models"),
        ("models = [\"m\"]\n", "models"),
        ("[models]\nclaude = 5\n", "models.claude"),
        ("[models]\nworker = \"m\"\n", "models.worker"),
        ("[models.claude]\nworker = \"m\"\n", "models.claude"),
        ("[models.fix]\nclaude = [\"m\"]\n", "models.fix.claude"),
    ] {
        let err = refusal(config);
        assert!(err.contains(&format!("{key} in ")), "{config}: {err}");
    }
}

// The order a task's models are taken in.

use ModelFrom::{AgentDefault, ComputerAgent, ComputerJob, Flag, Repo};

fn used(model: &str, from: ModelFrom) -> ModelUse {
    ModelUse {
        model: (!model.is_empty()).then(|| model.to_owned()),
        from,
    }
}

/// The config of a repo whose `lathe.toml` adds `toml`, on a computer with `computer`.
fn merged(toml: &str, computer: &str) -> TaskConfig {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join(FILE_NAME),
        format!("[sandbox]\nprofile = \"default\"\n{toml}[gates]\nsandbox = []\n"),
    )
    .unwrap();
    write_lathe_config(tmp.path(), computer);
    let dirs = Dirs {
        lathe: lathe_dir(tmp.path()),
        sbxm: tmp.path().to_owned(),
    };
    TaskConfig::load_on(tmp.path(), &dirs).unwrap()
}

/// The worker's, fix rounds' and reviewer's models.
fn uses(config: &TaskConfig) -> [ModelUse; 3] {
    [
        config.worker_model_use(),
        config.fix_model_use(),
        config.reviewer_model_use(),
    ]
}

const EVERY_JOB: &str = "[models]\nclaude = \"agent-c\"\ncodex = \"agent-x\"\n\
                         [models.worker]\nclaude = \"worker-c\"\n\
                         [models.fix]\nclaude = \"fix-c\"\n\
                         [models.reviewer]\ncodex = \"reviewer-x\"\n";
const REPO_MODELS: &str = "[worker]\nmodel = \"repo-w\"\n[reviewer]\nmodel = \"repo-r\"\n";

#[test]
fn with_nothing_set_every_job_runs_its_agents_default() {
    let default = used("", AgentDefault);
    assert_eq!(
        uses(&merged("", "")),
        [default.clone(), default.clone(), default]
    );
}

#[test]
fn a_computers_model_for_the_job_wins_over_its_model_for_the_agent() {
    assert_eq!(
        uses(&merged("", EVERY_JOB)),
        [
            used("worker-c", ComputerJob),
            used("fix-c", ComputerJob),
            used("reviewer-x", ComputerJob),
        ]
    );
    let agents = "[models]\nclaude = \"agent-c\"\ncodex = \"agent-x\"\n";
    assert_eq!(
        uses(&merged("", agents)),
        [
            used("agent-c", ComputerAgent),
            used("agent-c", ComputerAgent),
            used("agent-x", ComputerAgent),
        ]
    );
}

#[test]
fn the_fix_rounds_keep_the_workers_model_without_one_of_their_own() {
    let config = merged("", "[models.worker]\nclaude = \"worker-c\"\n");
    assert_eq!(config.fix_model_use(), used("worker-c", ComputerJob));
    let config = merged("", "[models.fix]\nclaude = \"fix-c\"\n");
    assert_eq!(config.worker_model_use(), used("", AgentDefault));
    assert_eq!(config.fix_model_use(), used("fix-c", ComputerJob));
}

#[test]
fn the_repos_model_wins_and_covers_the_fix_rounds() {
    for computer in [EVERY_JOB, ""] {
        assert_eq!(
            uses(&merged(REPO_MODELS, computer)),
            [
                used("repo-w", Repo),
                used("repo-w", Repo),
                used("repo-r", Repo),
            ],
            "{computer}"
        );
    }
}

#[test]
fn a_flags_model_wins_over_the_repo_and_the_computer_and_covers_the_fix_rounds() {
    for toml in [REPO_MODELS, ""] {
        let mut config = merged(toml, EVERY_JOB);
        config.set_worker_model_flag("flag-w");
        config.set_reviewer_model_flag("flag-r");
        assert_eq!(
            uses(&config),
            [
                used("flag-w", Flag),
                used("flag-w", Flag),
                used("flag-r", Flag),
            ]
        );
        assert_eq!(config.worker.model.as_deref(), Some("flag-w"));
        assert_eq!(config.reviewer.model.as_deref(), Some("flag-r"));
    }
}

#[test]
fn a_flag_that_changes_the_agent_takes_that_agents_model() {
    let mut config = merged("", EVERY_JOB);
    config.set_worker_harness(Harness::Codex);
    // The reviewer, chosen by nobody, moves to the other agent.
    assert_eq!(config.reviewer.harness, Harness::Claude);
    assert_eq!(
        uses(&config),
        [
            used("agent-x", ComputerAgent),
            used("agent-x", ComputerAgent),
            used("agent-c", ComputerAgent),
        ]
    );
    assert_eq!(config.worker.model.as_deref(), Some("agent-x"));
    config.set_reviewer_harness(Harness::Codex);
    assert_eq!(config.reviewer.model.as_deref(), Some("reviewer-x"));
}

#[test]
fn a_model_for_an_agent_no_job_uses_has_no_effect() {
    let config = merged("", "[models]\nantigravity = \"agy\"\n");
    assert_eq!(config.worker.model, None);
    assert_eq!(config.reviewer.model, None);
}

#[test]
fn an_agent_with_a_default_of_its_own_records_it() {
    let config = merged("[worker]\nharness = \"antigravity\"\n", "");
    let used = config.worker_model_use();
    assert_eq!(used.from, AgentDefault);
    assert_eq!(used.model, Harness::Antigravity.model_or_default(None),);
    assert_eq!(config.worker.model, None);
}
