//! `lathe`'s own `config.toml` (issue 812, decision 387): the settings only the factory uses, and
//! the folder they are in. sbxm's `config.toml` keeps the rest and refuses these by name.
//!
//! The library never looks the folder up by itself: the binary's entry points do, with
//! [`config_dir`], and pass it down, as [`Dirs`].

use std::ffi::OsStr;
use std::io::Write as _;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::config;
use crate::harness::Harness;
use crate::run::config::parse_duration;
use crate::slot::Provider;
use crate::task::record::ModelFrom;

/// The variable naming lathe's config folder.
pub const DIR_ENV: &str = "LATHE_CONFIG_DIR";

/// Lathe's folder: `LATHE_CONFIG_DIR` if set, else `~/.config/lathe`, from the two variables'
/// values. `SBXM_CONFIG_DIR` set without it is refused, so a test setup never mixes with the real
/// settings.
pub fn choose_dir(
    lathe: Option<&OsStr>,
    sbxm: Option<&OsStr>,
    home: impl FnOnce() -> Result<PathBuf>,
) -> Result<PathBuf> {
    match (lathe, sbxm) {
        (Some(dir), _) => Ok(PathBuf::from(dir)),
        (None, Some(_)) => bail!(
            "SBXM_CONFIG_DIR is set but {DIR_ENV} isn't; set {DIR_ENV} to the folder of lathe's \
             config.toml"
        ),
        (None, None) => Ok(home()?.join(".config").join("lathe")),
    }
}

/// [`choose_dir`] of this process's environment. For the binary's entry points only.
pub fn config_dir() -> Result<PathBuf> {
    choose_dir(
        std::env::var_os(DIR_ENV).as_deref(),
        std::env::var_os("SBXM_CONFIG_DIR").as_deref(),
        config::home_dir,
    )
}

/// The two config folders a `lathe` command works with. It reads as sbxm's folder (`&Path`), which
/// is what almost everything below needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// The folder of sbxm's `config.toml`.
    pub sbxm: PathBuf,
    /// The folder of lathe's `config.toml`.
    pub lathe: PathBuf,
}

impl Dirs {
    /// Lathe's settings as they are on disk now.
    pub fn settings(&self) -> Result<Settings> {
        Settings::load(&self.lathe)
    }

    /// Lathe's settings for a command that needs only this computer's default time limits and
    /// models: no `config.toml` sets none, so such a command works without one (decision 1003).
    pub fn settings_if_any(&self) -> Result<Settings> {
        let path = self.lathe.join("config.toml");
        if !path.exists() {
            return Ok(Settings {
                path,
                ..Settings::default()
            });
        }
        self.settings()
    }
}

impl Deref for Dirs {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.sbxm
    }
}

/// Which free slot the loop fills first with the next issue (issue 648); only read while
/// `cloud_slots` is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
    /// The first free slot, local first, takes the first issue in the queue's order (decision
    /// 317(4)).
    LocalFirst,
    /// A free cloud slot takes the largest issue that may run there, a free local slot the
    /// first in the queue's order (decision 326).
    #[default]
    CloudFirst,
}

impl Placement {
    pub fn as_str(self) -> &'static str {
        match self {
            Placement::LocalFirst => "local-first",
            Placement::CloudFirst => "cloud-first",
        }
    }
}

/// `[review_slots]` (issue 757): one count per provider, read as given so a 0 or a negative
/// number can be refused naming its key ([`Settings::load`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReviewSlots {
    pub openai: i64,
    pub google: i64,
    pub anthropic: i64,
}

impl ReviewSlots {
    /// The count for `provider`; at least 1, as [`Settings::load`] refuses less.
    pub fn get(&self, provider: Provider) -> u32 {
        let count = match provider {
            Provider::OpenAi => self.openai,
            Provider::Google => self.google,
            Provider::Anthropic => self.anthropic,
        };
        // Only a value built by hand can be out of range, and gets one.
        u32::try_from(count).ok().filter(|&n| n > 0).unwrap_or(1)
    }
}

impl Default for ReviewSlots {
    fn default() -> Self {
        ReviewSlots {
            openai: 1,
            google: 1,
            anthropic: 3,
        }
    }
}

/// `[notify]`: the loop's toasts (issue 530, decision 311).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Notify {
    /// `toasts = false` turns the loop's toasts off on this machine; on when unset.
    pub toasts: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Self { toasts: true }
    }
}

/// The range of a limit set in lathe's `config.toml` (issue 30), both ends included.
const LIMIT_RANGE: std::ops::RangeInclusive<Duration> =
    Duration::from_secs(60)..=Duration::from_secs(12 * 3600);

/// This computer's default time limits (issue 30): each applies to the tasks of a repo whose
/// `lathe.toml` doesn't set its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// `[worker] time_limit`.
    pub worker: Option<Duration>,
    /// `[reviewer] time_limit`.
    pub reviewer: Option<Duration>,
    /// `[gates] timeout`, per gate command.
    pub gates: Option<Duration>,
}

/// `[worker]` and `[reviewer]` as written; [`Settings::load`] parses them into [`Limits`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct RoleTable {
    time_limit: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct GatesTable {
    timeout: Option<String>,
}

/// The tables a limit is set in, each with its key.
const LIMIT_TABLES: [(&str, &str); 3] = [
    ("worker", "time_limit"),
    ("reviewer", "time_limit"),
    ("gates", "timeout"),
];

/// The tables of `lathe.toml` this file has none of.
const REPO_TABLES: [&str; 7] = [
    "sandbox", "prompts", "finish", "fix", "risk", "warm", "loop",
];

/// The keys of `lathe.toml`'s tables that this file shares which stay the repo's.
const REPO_KEYS: [(&str, &[&str]); 3] = [
    ("worker", &["harness", "model", "fix_rounds"]),
    ("reviewer", &["harness", "model"]),
    ("gates", &["sandbox", "host"]),
];

/// A job whose model this computer can set (issue 39).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Worker,
    /// The worker's fix rounds.
    Fix,
    Reviewer,
    /// The model call of `task ready-check --judge`.
    Judge,
}

/// The jobs, by their key in `[models]`.
const JOBS: [(&str, Job); 4] = [
    ("worker", Job::Worker),
    ("fix", Job::Fix),
    ("reviewer", Job::Reviewer),
    ("judge", Job::Judge),
];

/// The agents a model can be set for: those `lathe.toml` can name.
const AGENTS: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::Antigravity];

/// This computer's default models (issue 39): `[models]` holds one per agent, and
/// `[models.<job>]` one per agent for that job alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Models(Vec<(Option<Job>, Harness, String)>);

impl Models {
    /// The model of `harness` for `job`: the job's own, else the agent's. Never another agent's.
    pub fn get(&self, job: Job, harness: Harness) -> Option<(&str, ModelFrom)> {
        self.for_job(job, harness)
            .map(|model| (model, ModelFrom::ComputerJob))
            .or_else(|| {
                self.entry(None, harness)
                    .map(|model| (model, ModelFrom::ComputerAgent))
            })
    }

    /// The model set for `job` itself.
    pub fn for_job(&self, job: Job, harness: Harness) -> Option<&str> {
        self.entry(Some(job), harness)
    }

    fn entry(&self, job: Option<Job>, harness: Harness) -> Option<&str> {
        self.0
            .iter()
            .find(|(j, h, _)| *j == job && *h == harness)
            .map(|(_, _, model)| model.as_str())
    }

    /// `[models]` as written in the file at `path`.
    fn parse(value: Option<&toml::Value>, path: &Path) -> Result<Self> {
        let mut models = Models::default();
        let Some(value) = value else {
            return Ok(models);
        };
        for (name, value) in model_table("models", value, path)? {
            // A quoted key can hold a line break: keep the message on one line.
            let key = format!("models.{}", name.escape_debug());
            match JOBS.iter().find(|(job, _)| job == name) {
                Some(&(_, job)) => {
                    for (name, value) in model_table(&key, value, path)? {
                        let key = format!("{key}.{}", name.escape_debug());
                        let harness = agent(name).with_context(|| {
                            format!(
                                "{key} in {} isn't an agent; use claude, codex or antigravity",
                                path.display()
                            )
                        })?;
                        models.add(Some(job), harness, &key, value, path)?;
                    }
                }
                None => {
                    let harness = agent(name).with_context(|| {
                        format!(
                            "{key} in {} isn't an agent or a job; use claude, codex or \
                             antigravity, or a [models.worker], [models.fix], \
                             [models.reviewer] or [models.judge] table",
                            path.display()
                        )
                    })?;
                    models.add(None, harness, &key, value, path)?;
                }
            }
        }
        Ok(models)
    }

    fn add(
        &mut self,
        job: Option<Job>,
        harness: Harness,
        key: &str,
        value: &toml::Value,
        path: &Path,
    ) -> Result<()> {
        let Some(model) = value.as_str() else {
            bail!(
                "{key} in {} isn't a model name; write it in quotes, or delete it",
                path.display()
            );
        };
        if model.trim().is_empty() {
            bail!(
                "{key} in {} is empty; name a model, or delete the line for {}'s default",
                path.display(),
                harness.as_str()
            );
        }
        self.0.push((job, harness, model.to_owned()));
        Ok(())
    }
}

fn agent(name: &str) -> Option<Harness> {
    AGENTS.into_iter().find(|harness| harness.as_str() == name)
}

fn model_table<'a>(key: &str, value: &'a toml::Value, path: &Path) -> Result<&'a toml::Table> {
    value.as_table().with_context(|| {
        format!(
            "{key} in {} isn't a table; write [{key}] with an agent's model below it, or delete it",
            path.display()
        )
    })
}

/// The checks of the file's tables that the parse which follows can't make: a limit's section is
/// a table (serde would read an array into its fields by position and drop the rest), and no
/// setting of a repo's `lathe.toml` is here. A text these checks can't read is refused here, so
/// none reaches that parse unchecked.
fn check_tables(text: &str, path: &Path) -> Result<()> {
    let file: toml::Table =
        toml::from_str(text).with_context(|| format!("invalid config {}", path.display()))?;
    for (table, key) in LIMIT_TABLES {
        if file.get(table).is_some_and(|value| !value.is_table()) {
            bail!(
                "{table} in {} isn't a table; write [{table}] with its {key} below it, or delete \
                 it",
                path.display()
            );
        }
    }
    let table = REPO_TABLES
        .into_iter()
        .find(|table| file.contains_key(*table))
        .map(|table| format!("[{table}]"));
    let key = || {
        REPO_KEYS.into_iter().find_map(|(table, keys)| {
            let set = file.get(table)?.as_table()?;
            let key = keys.iter().find(|key| set.contains_key(**key))?;
            Some(format!("{table}.{key}"))
        })
    };
    match table.or_else(key) {
        Some(setting) => bail!(
            "{setting} in {} is a repo setting; put it in the repo's lathe.toml and remove it from \
             this file",
            path.display()
        ),
        None => Ok(()),
    }
}

/// The limit `key` of the file at `path`, within [`LIMIT_RANGE`].
fn limit(key: &str, text: Option<&str>, path: &Path) -> Result<Option<Duration>> {
    let Some(text) = text else {
        return Ok(None);
    };
    // The text is quoted back, and a TOML string can hold a line break: keep the message on one
    // line.
    let limit = parse_duration(key, text).map_err(|problem| {
        let problem = problem.replace('\n', "\\n").replace('\r', "\\r");
        anyhow::anyhow!("invalid config {}: {problem}", path.display())
    })?;
    if !LIMIT_RANGE.contains(&limit) {
        bail!(
            "{key} \"{text}\" in {} is outside 1m to 12h; set a limit in that range, or delete \
             the line",
            path.display()
        );
    }
    Ok(Some(limit))
}

/// Lathe's `config.toml`. Every key is optional; unknown keys are errors.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// The folder of the spec files a queued `spec` job names by file name (issue 524); unset
    /// refuses every spec job.
    pub specs_dir: Option<PathBuf>,
    /// How many commands that create a cloud sandbox may run on this machine at once (decisions
    /// 304 and 317); unset means no limit.
    pub cloud_slots: Option<u32>,
    /// Where the loop starts its next issue while `cloud_slots` is set (issue 648).
    pub placement: Placement,
    /// How many reviews per provider may run on this machine at once (issue 757).
    pub review_slots: ReviewSlots,
    pub notify: Notify,
    worker: RoleTable,
    reviewer: RoleTable,
    gates: GatesTable,
    #[serde(rename = "models")]
    models_table: Option<toml::Value>,
    /// `[models]`, parsed and checked.
    #[serde(skip)]
    pub models: Models,
    /// The limits of `[worker]`, `[reviewer]` and `[gates]`, parsed and checked.
    #[serde(skip)]
    pub limits: Limits,
    /// The file this was loaded from, for messages that name it.
    #[serde(skip)]
    pub path: PathBuf,
}

impl Settings {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("config.toml");
        if !path.exists() {
            bail!(
                "no config at {}; run `lathe config init` first",
                path.display()
            );
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        check_tables(&text, &path)?;
        let mut settings: Self =
            toml::from_str(&text).with_context(|| format!("invalid config {}", path.display()))?;
        if settings.cloud_slots == Some(0) {
            bail!(
                "cloud_slots = 0 in {} leaves no command a cloud sandbox; set 1 or more, or \
                 delete the line for no limit",
                path.display()
            );
        }
        let review = &settings.review_slots;
        for (key, count) in [
            ("openai", review.openai),
            ("google", review.google),
            ("anthropic", review.anthropic),
        ] {
            if !(1..=i64::from(u32::MAX)).contains(&count) {
                bail!(
                    "{key} = {count} in [review_slots] of {} is out of range; set a number from 1 \
                     to {}, or delete the line for the default",
                    path.display(),
                    u32::MAX
                );
            }
        }
        settings.limits = Limits {
            worker: limit(
                "worker.time_limit",
                settings.worker.time_limit.as_deref(),
                &path,
            )?,
            reviewer: limit(
                "reviewer.time_limit",
                settings.reviewer.time_limit.as_deref(),
                &path,
            )?,
            gates: limit("gates.timeout", settings.gates.timeout.as_deref(), &path)?,
        };
        settings.models = Models::parse(settings.models_table.as_ref(), &path)?;
        settings.path = path;
        Ok(settings)
    }
}

/// What `lathe config init` writes: every key, commented out, with its default and one line of
/// explanation.
const STARTER: &str = r#"# lathe's settings. Every key is optional; sbxm's own settings are in its config.toml.

# The folder of the spec files a queued spec job names; unset (the default) refuses every spec job.
#specs_dir = "/path/to/specs"

# How many commands that create a cloud sandbox run at once; unset (the default) means no limit, and the loop runs no issue in the cloud by its label.
#cloud_slots = 2

# Which free slot the loop fills first while cloud_slots is set: "cloud-first" (the default) or "local-first".
#placement = "cloud-first"

# How many reviews per provider run at once, 1 or more (defaults: openai 1, google 1, anthropic 3).
#[review_slots]
#openai = 1
#google = 1
#anthropic = 3

# The loop's toasts; true is the default.
#[notify]
#toasts = true

# Default time limits for this computer's tasks, each from 1m to 12h. A command-line flag and then
# the repo's lathe.toml win over them; unset, the built-in default shown applies.
#[worker]
#time_limit = "2h"

#[reviewer]
#time_limit = "45m"

# The limit of each gate command.
#[gates]
#timeout = "20m"

# Default models for this computer's tasks. A command-line flag and then the repo's lathe.toml win
# over them; unset, each agent runs its own default. [models] names one per agent: claude, codex or
# antigravity.
#[models]
#claude = "model-x"
#codex = "model-y"

# One per agent for a single job, which wins over [models]: worker, fix (the worker's fix rounds),
# reviewer or judge (task ready-check --judge).
#[models.reviewer]
#claude = "model-z"
"#;

/// Writes the starter file in `dir`, creating the folder, and returns its path. Never overwrites.
pub fn init(dir: &Path) -> Result<PathBuf> {
    let path = dir.join("config.toml");
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut file = match std::fs::File::create_new(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("{} already exists; not overwriting it", path.display())
        }
        Err(e) => return Err(e).with_context(|| format!("cannot write {}", path.display())),
    };
    file.write_all(STARTER.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}
