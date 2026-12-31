//! Issue 39: this computer's default models, per agent and per job, in lathe's `config.toml`.

use lathe::settings::{Job, Settings};
use lathe::task::record::ModelFrom;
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
