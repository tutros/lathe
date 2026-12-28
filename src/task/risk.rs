//! The risk assessment of a task's change (decision 176, issue 123): the reviewer assesses in
//! `review.md`, and sbxm raises the level to a minimum from path rules, but never lowers it.
//! Information only: the level changes nothing else sbxm does.

use serde::{Deserialize, Serialize};

/// `low`, `medium` or `high`, as the reviewer writes it; `unknown` is sbxm's own value for a
/// review whose `Risk:` line is missing or unparseable (never silently `low`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Unknown,
    Low,
    Medium,
    High,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// GitHub Markdown cannot color text (decision 176(b)), so the level is shown with a marker.
    pub fn marker(self) -> &'static str {
        match self {
            Self::Unknown => "\u{26aa}", // ⚪
            Self::Low => "\u{1f7e2}",    // 🟢
            Self::Medium => "\u{1f7e1}", // 🟡
            Self::High => "\u{1f534}",   // 🔴
        }
    }

    /// `low`, `medium` or `high` only: a reviewer never writes `unknown` itself (decision 176(e)).
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// A path-rule floor (decision 176(d)): any changed path containing `pattern` (matched
/// case-insensitively) raises the level to at least `level`.
#[derive(Debug, Clone)]
pub struct PathRule {
    pub level: Level,
    pub pattern: String,
    /// Shown in the reasons when this rule raises the level, naming the category (e.g. "a CI or
    /// workflow file").
    pub category: String,
}

/// Language-neutral defaults (decision 176(d)): CI and workflow files, dependency manifests and
/// lockfiles, and files named like secrets. All are a `Medium` floor; a repo's own especially
/// sensitive paths go in its `lathe.toml` `[risk]` (often at `high`).
pub fn built_in_rules() -> Vec<PathRule> {
    let ci = [
        ".github/workflows/",
        ".github/actions/",
        ".gitlab-ci.yml",
        ".circleci/",
        "azure-pipelines.yml",
        "jenkinsfile",
    ];
    let dependencies = [
        "cargo.lock",
        "cargo.toml",
        "package.json",
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "go.mod",
        "go.sum",
        "gemfile",
        "requirements.txt",
        "pipfile",
        "poetry.lock",
        "composer.json",
        "composer.lock",
        "pom.xml",
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "uv.lock",
        "pdm.lock",
        "build.gradle",
        "settings.gradle",
        "gradle.lockfile",
        "package.swift",
        "package.resolved",
        "podfile",
        ".csproj",
        "packages.lock.json",
        "directory.packages.props",
        "pubspec.yaml",
        "pubspec.lock",
        "mix.exs",
        "mix.lock",
        "bun.lockb",
        "bun.lock",
        "flake.lock",
        "vcpkg.json",
        "conanfile",
    ];
    let secrets = [".env", "secret", "credential", "password", "apikey"];
    let mut rules = Vec::new();
    for (patterns, category) in [
        (&ci[..], "a CI or workflow file"),
        (&dependencies[..], "a dependency manifest or lockfile"),
        (&secrets[..], "a file named like a secret"),
    ] {
        for pattern in patterns {
            rules.push(PathRule {
                level: Level::Medium,
                pattern: pattern.to_string(),
                category: category.to_owned(),
            });
        }
    }
    rules
}

/// The highest level any of `rules` floors `paths` to, and one reason per matching category
/// (several files, or several rules, matching the same category still give one reason: the
/// highest level that category reached and a path that matched it, so the reason never
/// understates what the level ended up being). `Level::Unknown` (no rule matched anything)
/// carries no reasons.
pub fn floor(paths: &[String], rules: &[PathRule]) -> (Level, Vec<String>) {
    let mut level = Level::Unknown;
    // One (category, level, reason) entry per category, in first-seen order; a later match in
    // the same category only replaces the reason when its level is higher than what's recorded.
    let mut by_category: Vec<(String, Level, String)> = Vec::new();
    for path in paths {
        let lower = path.to_lowercase();
        for rule in rules {
            if !lower.contains(&rule.pattern) {
                continue;
            }
            level = level.max(rule.level);
            let reason = format!(
                "`{path}` is {} (at least {})",
                rule.category,
                rule.level.word()
            );
            match by_category.iter_mut().find(|(c, ..)| c == &rule.category) {
                Some(entry) if entry.1 < rule.level => {
                    *entry = (rule.category.clone(), rule.level, reason)
                }
                Some(_) => {}
                None => by_category.push((rule.category.clone(), rule.level, reason)),
            }
        }
    }
    let reasons = by_category
        .into_iter()
        .map(|(_, _, reason)| reason)
        .collect();
    (level, reasons)
}

/// The short section at the top of a PR description or review comment (decision 176(b)): the
/// marker, the level, then one bullet per reason. A line break inside a reason (a changed path
/// can hold one) is written as `\n` or `\r`, so each bullet stays one line, which
/// [`after_section`] relies on.
pub fn render_section(level: Level, reasons: &[String]) -> String {
    let mut text = format!("{}\n\n", heading(level));
    if reasons.is_empty() {
        text.push_str(NO_REASONS);
        text.push('\n');
    } else {
        for reason in reasons {
            let reason = reason.replace('\n', "\\n").replace('\r', "\\r");
            text.push_str(&format!("- {reason}\n"));
        }
    }
    text
}

fn heading(level: Level) -> String {
    format!("## Risk: {} {}", level.marker(), level.word())
}

const NO_REASONS: &str = "(no reasons given)";

const CAP_NOTE_START: &str = "(cut: the risk section has ";

/// What follows the total in [`cap_section`]'s note.
fn cap_note_end() -> String {
    format!(" characters; the first {RISK_CAP} are shown, the rest is in the task folder)")
}

/// The lines of a comment that follow its risk section; all of them when it doesn't open with
/// one. Only what [`render_section`] writes, cut or not by [`cap_section`], counts as a
/// section: any other line ends it.
pub(crate) fn after_section<'a, 'l>(lines: &'a [&'l str]) -> &'a [&'l str] {
    section_length(lines).map_or(lines, |length| &lines[length..])
}

fn section_length(lines: &[&str]) -> Option<usize> {
    let first = *lines.first()?;
    let levels = [Level::Unknown, Level::Low, Level::Medium, Level::High];
    if !levels.into_iter().any(|level| first == heading(level)) || !lines.get(1)?.is_empty() {
        return None;
    }
    if *lines.get(2)? == NO_REASONS {
        return Some(3);
    }
    // A bare `-` is a bullet the cap cut right after its dash.
    let bullets = lines[2..]
        .iter()
        .take_while(|line| **line == "-" || line.starts_with("- "))
        .count();
    if bullets == 0 {
        return None;
    }
    let end = 2 + bullets;
    let cut = lines.get(end) == Some(&"")
        && lines.get(end + 1).is_some_and(|line| {
            line.strip_prefix(CAP_NOTE_START)
                .and_then(|rest| rest.strip_suffix(cap_note_end().as_str()))
                .is_some_and(|total| total.parse::<usize>().is_ok())
        });
    Some(if cut { end + 2 } else { end })
}

/// [`render_section`]'s output is capped well below GitHub's limit (issue 123, review finding
/// M-4): without a cap of its own, a reviewer's overlong risk reason could by itself push a PR
/// body or review comment past what GitHub accepts, even though every other section there has
/// its own cap.
pub const RISK_CAP: usize = 3_000;

/// `text` (typically [`render_section`]'s output), cut to [`RISK_CAP`] characters with a note if
/// it had to be. Returns the (possibly cut) text and, when it was cut, one line describing it
/// for the caller to report.
pub fn cap_section(text: &str) -> (String, Option<String>) {
    let text = text.trim_end();
    let total = text.chars().count();
    if total <= RISK_CAP {
        return (text.to_owned(), None);
    }
    let head: String = text.chars().take(RISK_CAP).collect();
    let capped = format!(
        "{}\n\n{CAP_NOTE_START}{total}{}\n",
        head.trim_end(),
        cap_note_end()
    );
    let note =
        format!("the risk section is {total} characters; only the first {RISK_CAP} are shown");
    (capped, Some(note))
}
