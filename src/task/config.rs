//! `lathe.toml` at the target repo's root (spec §2, decisions 148, 151,
//! 155, 160): parsed and checked without touching `sbx`, `gh` or the profiles.
//! Every struct denies unknown keys, as in the run-config.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::backend::Location;
use crate::config::resolve_inside;
use crate::harness::Harness;
use crate::run::config::{headless_harness, parse_duration};
use crate::settings::{Dirs, Job, Models};
pub(crate) use crate::shared::gates::DEFAULT_GATE_TIMEOUT;
use crate::task::record::{
    DEFAULT_FIX_ROUNDS, Limit, LimitFrom, ModelFrom, ModelUse, Record, TimeLimits,
};
use crate::task::risk::{self, Level, PathRule};
use crate::task::shape::{self, Shape};
pub use crate::template::Warm;

pub const FILE_NAME: &str = "lathe.toml";
/// What the file was called in sbxm. It is never read (decision 1002).
const OLD_FILE_NAME: &str = "sbxm-task.toml";

const DEFAULT_WORKER_LIMIT: Duration = Duration::from_secs(2 * 3600);
const DEFAULT_REVIEWER_LIMIT: Duration = Duration::from_secs(45 * 60);
/// `[loop] usage_wait` and `usage_wait_total` when absent (issue 320, decision 6).
const DEFAULT_USAGE_WAIT: Duration = Duration::from_secs(30 * 60);
const DEFAULT_USAGE_WAIT_TOTAL: Duration = Duration::from_secs(5 * 3600);
/// Applied when the repo has a `Cargo.toml` and `[gates] sandbox` is absent.
const RUST_GATES: [&str; 3] = [
    "cargo fmt --check",
    "cargo clippy --all-targets -- -D warnings",
    "cargo test",
];
/// The reviewer default is the first of these that differs from the worker's [148].
const REVIEWER_ORDER: [Harness; 3] = [Harness::Codex, Harness::Claude, Harness::Antigravity];

/// The first of [`REVIEWER_ORDER`] that differs from the worker's harness [148].
fn default_reviewer(worker: Harness) -> Harness {
    REVIEWER_ORDER
        .into_iter()
        .find(|h| *h != worker)
        .expect("the order has several harnesses")
}

const SAME_HARNESS: &str = "worker and reviewer use the same harness";

fn same_harness_warning(harness: Harness) -> String {
    format!(
        "{SAME_HARNESS} ({}); the review is less independent, set [reviewer] harness to another \
         to avoid it",
        harness.as_str()
    )
}

#[derive(Debug, Clone)]
pub struct TaskConfig {
    /// The repo root this was read from (issue 574): a task started from it records it.
    pub repo_root: PathBuf,
    pub worker: Role,
    pub reviewer: Role,
    /// `[worker] fix_rounds` (decision 173(a)): the worker's round budget for `task review`; 0
    /// means the first review that finds anything stops the task at once.
    pub fix_rounds: u32,
    /// `[fix] resume` (issue 418, decision 285): a fix round of a Claude worker resumes the
    /// worker's own session instead of starting a fresh one; off when absent.
    pub fix_resume: bool,
    /// Whether the reviewer's harness was chosen (in the file or by a flag) rather than defaulted.
    reviewer_chosen: bool,
    pub sandbox: Sandbox,
    pub gates: Gates,
    pub prompts: Prompts,
    /// `[finish] sink` (decision 174(e)): where a spec task's result lands at `task finish`.
    pub sink: Sink,
    /// The path-rule floor (decision 176(d)): the built-in defaults, plus `[risk]`'s own rules
    /// (or, with `[risk] replace = true`, only those).
    pub risk: Vec<PathRule>,
    /// Things to say once and carry on (the same harness for both roles).
    pub warnings: Vec<String>,
    /// `[warm]`, read by `template build --warm` (decision 207).
    pub warm: Option<Warm>,
    /// `[loop]`, read by `task loop` (issue 320).
    pub task_loop: Loop,
    /// Where each time limit came from (decision 1003).
    limit_sources: LimitSources,
    /// What each role's `model` is worked out from (issue 39).
    model_sources: ModelSources,
}

/// What the models of a [`TaskConfig`] are worked out from. A role's `model` is the named one,
/// else this computer's for its job and harness, so it is worked out again when either changes.
#[derive(Debug, Clone, Default)]
struct ModelSources {
    /// The worker's model and where it came from, once a flag, the repo or the task's record
    /// settled it.
    worker: Option<ModelUse>,
    /// The reviewer's, from a flag or the repo.
    reviewer: Option<ModelUse>,
    /// This computer's models, once merged in.
    computer: Models,
}

impl ModelSources {
    fn named(model: Option<&String>, from: ModelFrom) -> Option<ModelUse> {
        model.map(|model| ModelUse {
            model: Some(model.clone()),
            from,
        })
    }

    /// The model `job` names to `harness`, `None` for the agent's own default, and where it came
    /// from: `named` when something settled it, else this computer's.
    fn resolve(&self, named: Option<&ModelUse>, job: Job, harness: Harness) -> ModelUse {
        if let Some(named) = named {
            return named.clone();
        }
        match self.computer.get(job, harness) {
            Some((model, from)) => ModelUse {
                model: Some(model.to_owned()),
                from,
            },
            None => ModelUse {
                model: None,
                from: ModelFrom::AgentDefault,
            },
        }
    }
}

/// `used` as `task.json` records it: with the agent's own default model named, if it has one.
fn with_default(used: ModelUse, harness: Harness) -> ModelUse {
    ModelUse {
        model: harness.model_or_default(used.model.as_deref()),
        ..used
    }
}

/// Where the three time limits of a [`TaskConfig`] came from.
#[derive(Debug, Clone)]
struct LimitSources {
    worker: LimitFrom,
    reviewer: LimitFrom,
    gates: LimitFrom,
    /// This computer's config file, once its limits were merged in.
    computer_file: Option<PathBuf>,
}

impl LimitSources {
    fn of(set_in_repo: bool) -> LimitFrom {
        match set_in_repo {
            true => LimitFrom::Repo,
            false => LimitFrom::BuiltIn,
        }
    }
}

/// How `task loop` waits out a harness's usage limit (issue 320, decision 6): `usage_wait` before
/// each `task resume`, and the loop stops once the waits in a row reach `usage_wait_total`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loop {
    pub usage_wait: Duration,
    pub usage_wait_total: Duration,
    /// `should_fix` (issue 510, decision 306): what the loop does with a clean task's should-fix
    /// findings sized S.
    pub should_fix: ShouldFix,
}

/// `[loop] should_fix` (issue 510, decision 306).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShouldFix {
    /// Every should-fix finding of a clean task is filed as an issue after `task finish`.
    #[default]
    File,
    /// A clean task with should-fix findings sized S gets one more fix round on them (`task
    /// resume --rounds 1 --should-fix`) before `task finish`; the rest are filed.
    Fix,
}

#[derive(Debug, Clone)]
pub struct Role {
    pub harness: Harness,
    /// The harness's own default when absent.
    pub model: Option<String>,
    pub time_limit: Duration,
}

#[derive(Debug, Clone)]
pub struct Sandbox {
    pub profile: String,
    /// `[sandbox] location` (decision 262(a)): where a new task's sandboxes run unless a flag
    /// says otherwise; local when absent.
    pub location: Location,
    pub cpus: Option<u32>,
    pub memory: Option<String>,
    /// `[sandbox] cloud_shape` (issue 559): the shape of every cloud sandbox of a task, in place
    /// of the local cpus/memory; see [`super::shape`].
    pub cloud_shape: Option<Shape>,
}

#[derive(Debug, Clone)]
pub struct Gates {
    /// Run inside the sandbox; empty means none.
    pub sandbox: Vec<String>,
    /// The optional Windows tier; empty means off (decision 160).
    pub host: Vec<String>,
    /// Per command.
    pub timeout: Duration,
}

/// Where `task finish` puts a spec task's branch (decisions 174(e), 301); an issue task always opens
/// a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sink {
    /// The branch stays in the task's host-owned `repo.git`; `finish` prints how to fetch it.
    #[default]
    Local,
    /// The branch is pushed to `origin`, and no PR is opened.
    Push,
    /// The branch is pushed and a PR opened, with the in-task review posted as its review, as
    /// for an issue task (issue 438, decision 301); the spec's `Fixes:` line names the issues it
    /// closes.
    Pr,
}

/// Override files, as absolute paths inside the repo, checked to exist.
#[derive(Debug, Clone, Default)]
pub struct Prompts {
    pub worker: Option<PathBuf>,
    pub reviewer: Option<PathBuf>,
    pub fix: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    worker: RawWorkerRole,
    #[serde(default)]
    reviewer: RawRole,
    sandbox: Option<RawSandbox>,
    #[serde(default)]
    gates: RawGates,
    #[serde(default)]
    prompts: RawPrompts,
    #[serde(default)]
    finish: RawFinish,
    #[serde(default)]
    fix: RawFix,
    risk: Option<RawRisk>,
    warm: Option<RawWarm>,
    #[serde(default, rename = "loop")]
    task_loop: RawLoop,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawLoop {
    usage_wait: Option<String>,
    usage_wait_total: Option<String>,
    #[serde(default)]
    should_fix: ShouldFix,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWarm {
    commands: Option<Vec<String>>,
    lock_files: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFinish {
    #[serde(default)]
    sink: Sink,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFix {
    #[serde(default)]
    resume: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawRole {
    harness: Option<String>,
    model: Option<String>,
    time_limit: Option<String>,
}

/// `[worker]`: like `RawRole`, plus `fix_rounds`, which only the worker has (a reviewer never
/// fixes its own findings, decision 148).
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawWorkerRole {
    harness: Option<String>,
    model: Option<String>,
    time_limit: Option<String>,
    fix_rounds: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSandbox {
    profile: Option<String>,
    #[serde(default)]
    location: Location,
    cpus: Option<u32>,
    memory: Option<String>,
    cloud_shape: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawGates {
    sandbox: Option<Vec<String>>,
    host: Option<Vec<String>>,
    timeout: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawPrompts {
    worker: Option<PathBuf>,
    reviewer: Option<PathBuf>,
    fix: Option<PathBuf>,
}

/// `[risk]` (decision 176(d)): path-rule entries that raise the floor at least to `medium` or
/// `high`; `replace` drops the built-in defaults instead of adding to them.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawRisk {
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    medium: Vec<String>,
    #[serde(default)]
    high: Vec<String>,
}

/// Refuses a `repo_root` that holds the old file and no `lathe.toml` (decision 1002): without
/// this, the repo would only be told there is no config. With both files, the old one is ignored.
pub fn refuse_old_file(repo_root: &Path) -> Result<()> {
    let old = repo_root.join(OLD_FILE_NAME);
    if old.exists() && !repo_root.join(FILE_NAME).exists() {
        bail!(
            "{} is not read: lathe reads {FILE_NAME} now; rename {OLD_FILE_NAME} to {FILE_NAME}",
            old.display()
        );
    }
    Ok(())
}

impl TaskConfig {
    /// A flag changed the worker's harness: a reviewer nobody chose is chosen again to differ from
    /// it, and the same-harness warning follows.
    pub fn set_worker_harness(&mut self, harness: Harness) {
        self.worker.harness = harness;
        if !self.reviewer_chosen {
            self.reviewer.harness = default_reviewer(harness);
        }
        self.resolve_models();
        self.refresh_warning();
    }

    /// A flag chose the reviewer's harness (it is kept from now on).
    pub fn set_reviewer_harness(&mut self, harness: Harness) {
        self.reviewer.harness = harness;
        self.reviewer_chosen = true;
        self.resolve_models();
        self.refresh_warning();
    }

    /// `--worker-model`, which wins over every file.
    pub fn set_worker_model_flag(&mut self, model: &str) {
        self.model_sources.worker = ModelSources::named(Some(&model.to_owned()), ModelFrom::Flag);
        self.resolve_models();
    }

    /// `--reviewer-model`, which wins over every file.
    pub fn set_reviewer_model_flag(&mut self, model: &str) {
        self.model_sources.reviewer = ModelSources::named(Some(&model.to_owned()), ModelFrom::Flag);
        self.resolve_models();
    }

    /// The worker of a task that has one is the one it recorded, whatever the files or a flag say
    /// now: its harness, its model and where that came from.
    pub fn keep_recorded_worker(&mut self, record: &Record) {
        let Some(worker) = &record.worker else {
            return;
        };
        if let Ok(harness) = <Harness as clap::ValueEnum>::from_str(&worker.harness, true) {
            self.set_worker_harness(harness);
        }
        let recorded = record.models.as_ref().and_then(|m| m.worker.as_ref());
        let from = match recorded {
            Some(used) => used.from,
            // A task from before its models were recorded, when a computer set none.
            None if worker.model == self.worker.harness.model_or_default(None) => {
                ModelFrom::AgentDefault
            }
            None => match &self.model_sources.worker {
                Some(repo) if repo.model == worker.model => repo.from,
                _ => ModelFrom::Flag,
            },
        };
        self.model_sources.worker = Some(ModelUse {
            model: worker.model.clone(),
            from,
        });
        self.resolve_models();
    }

    fn resolve_models(&mut self) {
        self.worker.model = self.worker_model().model;
        self.reviewer.model = self.reviewer_model().model;
    }

    fn worker_model(&self) -> ModelUse {
        let sources = &self.model_sources;
        sources.resolve(sources.worker.as_ref(), Job::Worker, self.worker.harness)
    }

    fn reviewer_model(&self) -> ModelUse {
        let sources = &self.model_sources;
        sources.resolve(
            sources.reviewer.as_ref(),
            Job::Reviewer,
            self.reviewer.harness,
        )
    }

    /// The worker's model, as `task.json` records it.
    pub fn worker_model_use(&self) -> ModelUse {
        with_default(self.worker_model(), self.worker.harness)
    }

    /// The reviewer's model, as `task.json` records it.
    pub fn reviewer_model_use(&self) -> ModelUse {
        with_default(self.reviewer_model(), self.reviewer.harness)
    }

    /// The fix rounds' model, as `task.json` records it.
    pub fn fix_model_use(&self) -> ModelUse {
        with_default(self.fix_model(), self.worker.harness)
    }

    /// The fix rounds' model: the worker's when a flag or the repo named it, else this computer's
    /// for fix rounds, else the worker's.
    pub fn fix_model(&self) -> ModelUse {
        let worker = self.worker_model();
        if matches!(worker.from, ModelFrom::Flag | ModelFrom::Repo) {
            return worker;
        }
        match self
            .model_sources
            .computer
            .for_job(Job::Fix, self.worker.harness)
        {
            Some(model) => ModelUse {
                model: Some(model.to_owned()),
                from: ModelFrom::ComputerJob,
            },
            None => worker,
        }
    }

    /// Exactly one same-harness warning while the two roles match, none otherwise.
    fn refresh_warning(&mut self) {
        self.warnings.retain(|w| !w.starts_with(SAME_HARNESS));
        if self.worker.harness == self.reviewer.harness {
            self.warnings
                .push(same_harness_warning(self.worker.harness));
        }
    }

    /// [`Self::load`] with this computer's default time limits and models for what the repo
    /// leaves unset: what every command that runs a task reads.
    pub fn load_on(repo_root: &Path, dirs: &Dirs) -> Result<Self> {
        let mut config = Self::load(repo_root)?;
        config.merge_computer_config(dirs)?;
        Ok(config)
    }

    /// Takes this computer's limit and model wherever neither a flag nor the repo set one.
    pub fn merge_computer_config(&mut self, dirs: &Dirs) -> Result<()> {
        let settings = dirs.settings_if_any()?;
        let (limits, file) = (settings.limits, settings.path);
        self.model_sources.computer = settings.models;
        self.resolve_models();
        let sources = &mut self.limit_sources;
        for (limit, value, from) in [
            (
                &mut self.worker.time_limit,
                limits.worker,
                &mut sources.worker,
            ),
            (
                &mut self.reviewer.time_limit,
                limits.reviewer,
                &mut sources.reviewer,
            ),
            (&mut self.gates.timeout, limits.gates, &mut sources.gates),
        ] {
            if let Some(value) = value
                && *from == LimitFrom::BuiltIn
            {
                *limit = value;
                *from = LimitFrom::Computer;
            }
        }
        sources.computer_file = Some(file);
        Ok(())
    }

    /// `--time-limit` and `--reviewer-time-limit`, which win over every file.
    pub fn set_time_limit_flags(
        &mut self,
        worker: Option<&str>,
        reviewer: Option<&str>,
    ) -> Result<()> {
        if let Some(text) = worker {
            self.worker.time_limit =
                parse_duration("--time-limit", text).map_err(|e| anyhow::anyhow!(e))?;
            self.limit_sources.worker = LimitFrom::Flag;
        }
        if let Some(text) = reviewer {
            self.reviewer.time_limit =
                parse_duration("--reviewer-time-limit", text).map_err(|e| anyhow::anyhow!(e))?;
            self.limit_sources.reviewer = LimitFrom::Flag;
        }
        Ok(())
    }

    /// The limits and their sources, as `task.json` records them.
    pub fn limits(&self) -> TimeLimits {
        let limit = |duration: Duration, from| Limit {
            seconds: duration.as_secs(),
            from,
        };
        let sources = &self.limit_sources;
        TimeLimits {
            worker: limit(self.worker.time_limit, sources.worker),
            reviewer: limit(self.reviewer.time_limit, sources.reviewer),
            gates: limit(self.gates.timeout, sources.gates),
        }
    }

    /// Where each limit came from, for a refusal that says to lower one:
    /// `worker.time_limit in lathe.toml, ...`.
    pub fn limit_places(&self) -> String {
        [
            self.worker_limit_place(),
            self.reviewer_limit_place(),
            self.place("gates.timeout", self.limit_sources.gates, ""),
        ]
        .join(", ")
    }

    fn worker_limit_place(&self) -> String {
        self.place(
            "worker.time_limit",
            self.limit_sources.worker,
            "--time-limit",
        )
    }

    /// The reviewer's limit and where it came from.
    pub fn reviewer_limit_place(&self) -> String {
        self.place(
            "reviewer.time_limit",
            self.limit_sources.reviewer,
            "--reviewer-time-limit",
        )
    }

    /// `key` and the place its value came from; `flag` is the key's command-line flag.
    fn place(&self, key: &str, from: LimitFrom, flag: &str) -> String {
        match (from, &self.limit_sources.computer_file) {
            (LimitFrom::Flag, _) => format!("{key} from {flag}"),
            (LimitFrom::Repo, _) => format!("{key} in {FILE_NAME}"),
            (LimitFrom::Computer, Some(file)) => format!("{key} in {}", file.display()),
            // A computer's limit is only ever merged in with its file.
            (LimitFrom::Computer, None) => format!("{key} in this computer's config.toml"),
            (LimitFrom::BuiltIn, _) => format!("{key} at its built-in default"),
        }
    }

    /// Reads and validates `<repo_root>/lathe.toml`.
    pub fn load(repo_root: &Path) -> Result<Self> {
        refuse_old_file(repo_root)?;
        let path = repo_root.join(FILE_NAME);
        if !path.exists() {
            bail!(
                "there is no {FILE_NAME} in {}; run this from the root of the task's repo, or \
                 create one with `sbxm task init`",
                repo_root.display()
            );
        }
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "cannot read {}; create one with `sbxm task init` or run from the repo's root",
                path.display()
            )
        })?;
        let raw: RawConfig = parse(&path, &text)?;
        Validator {
            path: &path,
            repo_root,
        }
        .validate(raw)
    }
}

/// [`TaskConfig::load`] for a command on the existing task `id` (issue 574): when `repo_root` has
/// no `lathe.toml` and the task's record names the checkout it was started in, the error
/// names that checkout, and so does the block that says where to run the command again.
pub fn load_for_task(repo_root: &Path, config_dir: &Path, id: Option<&str>) -> Result<TaskConfig> {
    refuse_old_file(repo_root)?;
    if !repo_root.join(FILE_NAME).exists()
        && let Some(id) = id
        && let Some(checkout) = recorded_checkout(config_dir, id)
        && checkout != repo_root
    {
        crate::hint::set_dir(&checkout);
        bail!(
            "there is no {FILE_NAME} in {}; task {id} was started in {}: run this from there",
            repo_root.display(),
            checkout.display()
        );
    }
    TaskConfig::load(repo_root)
}

/// The checkout task `id`'s record names, if the config, the record and the field are all there.
fn recorded_checkout(config_dir: &Path, id: &str) -> Option<PathBuf> {
    let base_dir = crate::config::GlobalConfig::load(config_dir).ok()?.base_dir;
    let path = crate::task::record::task_dir(&base_dir, id).join("task.json");
    crate::task::record::read(&path)
        .ok()?
        .checkout
        .map(PathBuf::from)
}

/// `[warm]` of `<repo_root>/lathe.toml`, or `None` when there is no such file or table
/// (decision 207). Only that table is checked, so a repo that is not a task target can hold just
/// `[warm]`.
pub fn load_warm(repo_root: &Path) -> Result<Option<Warm>> {
    #[derive(Deserialize)]
    struct WarmOnly {
        warm: Option<RawWarm>,
    }
    refuse_old_file(repo_root)?;
    let path = repo_root.join(FILE_NAME);
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let raw: WarmOnly = parse(&path, &text)?;
    raw.warm
        .map(|warm| {
            Validator {
                path: &path,
                repo_root,
            }
            .warm(warm)
        })
        .transpose()
}

/// `text` as `T`, or `task config <file> (line n): <problem>`.
fn parse<T: serde::de::DeserializeOwned>(path: &Path, text: &str) -> Result<T> {
    toml::from_str(text).map_err(|e| {
        let line = e
            .span()
            .map(|s| format!(" (line {})", text[..s.start].matches('\n').count() + 1))
            .unwrap_or_default();
        anyhow::anyhow!(
            "task config {}{line}: {}",
            path.display(),
            e.message().replace('\n', " ")
        )
    })
}

struct Validator<'a> {
    path: &'a Path,
    repo_root: &'a Path,
}

impl Validator<'_> {
    /// `task config <file>: <problem>; <fix>`, on one line (decision 48).
    fn err(&self, problem: impl std::fmt::Display) -> anyhow::Error {
        anyhow::anyhow!("task config {}: {problem}", self.path.display())
    }

    fn validate(&self, raw: RawConfig) -> Result<TaskConfig> {
        let mut warnings = Vec::new();

        let worker_harness = self.harness("worker.harness", raw.worker.harness.as_deref())?;
        let worker_harness = worker_harness.unwrap_or(Harness::Claude);
        let chosen_reviewer = self.harness("reviewer.harness", raw.reviewer.harness.as_deref())?;
        let reviewer_harness = match chosen_reviewer {
            Some(h) => {
                if h == worker_harness {
                    warnings.push(same_harness_warning(h));
                }
                h
            }
            None => default_reviewer(worker_harness),
        };
        let fix_rounds = raw.worker.fix_rounds.unwrap_or(DEFAULT_FIX_ROUNDS);
        let limit_sources = LimitSources {
            worker: LimitSources::of(raw.worker.time_limit.is_some()),
            reviewer: LimitSources::of(raw.reviewer.time_limit.is_some()),
            gates: LimitSources::of(raw.gates.timeout.is_some()),
            computer_file: None,
        };
        let model_sources = ModelSources {
            worker: ModelSources::named(raw.worker.model.as_ref(), ModelFrom::Repo),
            reviewer: ModelSources::named(raw.reviewer.model.as_ref(), ModelFrom::Repo),
            computer: Models::default(),
        };
        let worker = self.role(
            "worker",
            worker_harness,
            raw.worker.model,
            raw.worker.time_limit,
            DEFAULT_WORKER_LIMIT,
        )?;
        let reviewer = self.role(
            "reviewer",
            reviewer_harness,
            raw.reviewer.model,
            raw.reviewer.time_limit,
            DEFAULT_REVIEWER_LIMIT,
        )?;

        let sandbox = self.sandbox(raw.sandbox)?;
        let gates = self.gates(raw.gates)?;
        let prompts = Prompts {
            worker: self.prompt("worker", raw.prompts.worker)?,
            reviewer: self.prompt("reviewer", raw.prompts.reviewer)?,
            fix: self.prompt("fix", raw.prompts.fix)?,
        };
        let risk = self.risk(raw.risk)?;
        let warm = raw.warm.map(|w| self.warm(w)).transpose()?;
        let task_loop = self.task_loop(raw.task_loop)?;
        Ok(TaskConfig {
            repo_root: self.repo_root.to_owned(),
            worker,
            reviewer,
            fix_rounds,
            fix_resume: raw.fix.resume,
            reviewer_chosen: chosen_reviewer.is_some(),
            sandbox,
            gates,
            prompts,
            sink: raw.finish.sink,
            risk,
            warnings,
            warm,
            task_loop,
            limit_sources,
            model_sources,
        })
    }

    /// `[loop]`: both waits are durations, and one wait can't be longer than the waits in a row
    /// the loop allows.
    fn task_loop(&self, raw: RawLoop) -> Result<Loop> {
        let usage_wait = self.duration("loop.usage_wait", raw.usage_wait, DEFAULT_USAGE_WAIT)?;
        let usage_wait_total = self.duration(
            "loop.usage_wait_total",
            raw.usage_wait_total,
            DEFAULT_USAGE_WAIT_TOTAL,
        )?;
        if usage_wait > usage_wait_total {
            return Err(self.err(
                "loop.usage_wait is longer than loop.usage_wait_total; shorten the one or \
                 lengthen the other",
            ));
        }
        Ok(Loop {
            usage_wait,
            usage_wait_total,
            should_fix: raw.should_fix,
        })
    }

    /// The path-rule floor: the built-in defaults plus `[risk]`'s own patterns at `medium` and
    /// `high`, or, with `replace = true`, only those. An empty pattern is refused, naming the key.
    fn risk(&self, raw: Option<RawRisk>) -> Result<Vec<PathRule>> {
        let raw = raw.unwrap_or_default();
        let mut rules = if raw.replace {
            Vec::new()
        } else {
            risk::built_in_rules()
        };
        for (key, level, patterns) in [
            ("risk.medium", Level::Medium, &raw.medium),
            ("risk.high", Level::High, &raw.high),
        ] {
            for (i, pattern) in patterns.iter().enumerate() {
                if pattern.trim().is_empty() {
                    return Err(self.err(format!(
                        "{key}[{i}] is empty; write a path pattern or remove it"
                    )));
                }
                rules.push(PathRule {
                    level,
                    pattern: pattern.to_lowercase(),
                    category: format!("named in [risk] of {}", FILE_NAME),
                });
            }
        }
        Ok(rules)
    }

    fn harness(&self, at: &str, name: Option<&str>) -> Result<Option<Harness>> {
        name.map(|n| headless_harness(at, n))
            .transpose()
            .map_err(|problem| self.err(problem))
    }

    fn role(
        &self,
        table: &str,
        harness: Harness,
        model: Option<String>,
        time_limit: Option<String>,
        default_limit: Duration,
    ) -> Result<Role> {
        if model.as_deref().is_some_and(|m| m.trim().is_empty()) {
            return Err(self.err(format!(
                "{table}.model is empty; name a model or remove the key for {}'s default",
                harness.as_str()
            )));
        }
        Ok(Role {
            harness,
            model,
            time_limit: self.duration(&format!("{table}.time_limit"), time_limit, default_limit)?,
        })
    }

    fn sandbox(&self, raw: Option<RawSandbox>) -> Result<Sandbox> {
        let missing = || {
            self.err(
                "sandbox.profile is missing; name a profile from your profiles dir in \
                 [sandbox] profile (see `sbxm config profiles-dir`)",
            )
        };
        let raw = raw.ok_or_else(missing)?;
        let profile = raw
            .profile
            .filter(|p| !p.trim().is_empty())
            .ok_or_else(missing)?;
        if raw.cpus == Some(0) {
            return Err(self.err("sandbox.cpus is 0; it must be at least 1"));
        }
        let cloud_shape = match raw.cloud_shape {
            None => None,
            Some(name) => Some(Shape::parse(&name).ok_or_else(|| {
                self.err(format!(
                    "sandbox.cloud_shape {name:?} isn't a cloud shape; use {}",
                    shape::NAMES
                ))
            })?),
        };
        Ok(Sandbox {
            profile,
            location: raw.location,
            cpus: raw.cpus,
            memory: raw.memory,
            cloud_shape,
        })
    }

    fn gates(&self, raw: RawGates) -> Result<Gates> {
        let sandbox = match raw.sandbox {
            Some(commands) => commands,
            None if self.repo_root.join("Cargo.toml").is_file() => {
                RUST_GATES.map(str::to_owned).into()
            }
            None => {
                return Err(self.err(
                    "no gates configured for this repo; list the commands in [gates] sandbox \
                     in lathe.toml",
                ));
            }
        };
        let host = raw.host.unwrap_or_default();
        self.commands("gates.sandbox", &sandbox)?;
        self.commands("gates.host", &host)?;
        Ok(Gates {
            sandbox,
            host,
            timeout: self.duration("gates.timeout", raw.timeout, DEFAULT_GATE_TIMEOUT)?,
        })
    }

    /// Refuses an empty command or one with a line break in `key`'s list.
    fn commands(&self, key: &str, commands: &[String]) -> Result<()> {
        for (i, command) in commands.iter().enumerate() {
            if command.trim().is_empty() {
                return Err(self.err(format!("{key}[{i}] is empty; write a command or remove it")));
            }
            // `sh -c` would run every line, `cmd /C` only the first: refuse instead.
            if command.contains(['\n', '\r']) {
                return Err(self.err(format!(
                    "{key}[{i}] contains a line break; put one command in each list entry"
                )));
            }
        }
        Ok(())
    }

    /// `[warm]` (decision 207): commands to run and lock files to hash, both required; each lock
    /// file a relative path inside the repo that exists.
    fn warm(&self, raw: RawWarm) -> Result<Warm> {
        let commands = raw.commands.filter(|c| !c.is_empty()).ok_or_else(|| {
            self.err("warm.commands is missing or empty; list the commands that fill the caches")
        })?;
        self.commands("warm.commands", &commands)?;
        let lock_files = raw.lock_files.ok_or_else(|| {
            self.err(
                "warm.lock_files is missing; list the files whose change needs a new template, \
                 or write lock_files = [] for none",
            )
        })?;
        for file in &lock_files {
            let inside = !file.is_empty()
                && Path::new(file)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)));
            if !inside {
                return Err(self.err(format!(
                    "warm.lock_files entry `{file}` is not a relative path inside the repo; name \
                     it from the repo's root, without `..`"
                )));
            }
            let path = self.repo_root.join(file);
            if !path.is_file() {
                return Err(self.err(format!(
                    "lock file {} does not exist; create it or remove it from warm.lock_files",
                    path.display()
                )));
            }
        }
        Ok(Warm {
            commands,
            lock_files,
        })
    }

    /// An override file: inside the repo, no links, and it must exist.
    fn prompt(&self, name: &str, relative: Option<PathBuf>) -> Result<Option<PathBuf>> {
        let Some(relative) = relative else {
            return Ok(None);
        };
        let key = format!("prompts.{name}");
        let path = resolve_inside(&key, &relative, self.repo_root, FILE_NAME, self.path)?;
        if !path.is_file() {
            bail!(
                "{key} file {} is missing or not a file; create it or fix {}",
                path.display(),
                self.path.display()
            );
        }
        Ok(Some(path))
    }

    fn duration(&self, at: &str, text: Option<String>, default: Duration) -> Result<Duration> {
        match text {
            Some(text) => parse_duration(at, &text).map_err(|problem| self.err(problem)),
            None => Ok(default),
        }
    }
}
