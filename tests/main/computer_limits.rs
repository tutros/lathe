//! Issue 30: default time limits in lathe's `config.toml`, merged with a repo's `lathe.toml`.

use std::time::Duration;

use lathe::settings::{self, Settings};
use tempfile::TempDir;

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

/// The three keys of the computer's config, as (table, key).
const KEYS: [(&str, &str); 3] = [
    ("worker", "time_limit"),
    ("reviewer", "time_limit"),
    ("gates", "timeout"),
];

fn load(contents: &str) -> anyhow::Result<Settings> {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("config.toml"), contents).unwrap();
    Settings::load(tmp.path())
}

fn refusal(contents: &str) -> String {
    format!("{:#}", load(contents).unwrap_err())
}

fn limit_of(settings: &Settings, table: &str) -> Option<Duration> {
    match table {
        "worker" => settings.limits.worker,
        "reviewer" => settings.limits.reviewer,
        _ => settings.limits.gates,
    }
}

#[test]
fn each_limit_is_read_alone_and_all_together() {
    for (table, key) in KEYS {
        let settings = load(&format!("[{table}]\n{key} = \"3h\"\n")).unwrap();
        for (other, _) in KEYS {
            let expected = (other == table).then_some(3 * HOUR);
            assert_eq!(limit_of(&settings, other), expected, "{table} {other}");
        }
    }
    let settings = load(
        "[worker]\ntime_limit = \"3h\"\n[reviewer]\ntime_limit = \"1h\"\n[gates]\ntimeout = \"40m\"\n",
    )
    .unwrap();
    assert_eq!(settings.limits.worker, Some(3 * HOUR));
    assert_eq!(settings.limits.reviewer, Some(HOUR));
    assert_eq!(settings.limits.gates, Some(40 * MINUTE));
}

#[test]
fn no_limit_is_set_by_an_empty_file_or_empty_tables() {
    for contents in ["", "[worker]\n[reviewer]\n[gates]\n"] {
        let settings = load(contents).unwrap();
        for (table, _) in KEYS {
            assert_eq!(limit_of(&settings, table), None, "{contents:?} {table}");
        }
    }
}

#[test]
fn a_limit_runs_from_one_minute_to_twelve_hours_both_included() {
    for (table, key) in KEYS {
        for (text, expected) in [("60s", MINUTE), ("1m", MINUTE), ("12h", 12 * HOUR)] {
            let settings = load(&format!("[{table}]\n{key} = \"{text}\"\n")).unwrap();
            assert_eq!(limit_of(&settings, table), Some(expected), "{table} {text}");
        }
        for text in ["59s", "43201s", "0m", "2 hours", ""] {
            let err = refusal(&format!("[{table}]\n{key} = \"{text}\"\n"));
            assert!(err.contains(&format!("{table}.{key}")), "{text}: {err}");
            assert!(err.contains("config.toml"), "{text}: {err}");
        }
    }
}

#[test]
fn a_repo_only_setting_is_refused_naming_lathe_toml() {
    for (contents, named) in [
        ("[worker]\nharness = \"claude\"\n", "worker.harness"),
        ("[worker]\nmodel = \"m\"\n", "worker.model"),
        ("[worker]\nfix_rounds = 1\n", "worker.fix_rounds"),
        ("[reviewer]\nharness = \"codex\"\n", "reviewer.harness"),
        ("[reviewer]\nmodel = \"m\"\n", "reviewer.model"),
        ("[gates]\nsandbox = []\n", "gates.sandbox"),
        ("[gates]\nhost = []\n", "gates.host"),
        ("[sandbox]\nprofile = \"p\"\n", "[sandbox]"),
        ("[prompts]\n", "[prompts]"),
        ("[finish]\nsink = \"pr\"\n", "[finish]"),
        ("[fix]\nresume = true\n", "[fix]"),
        ("[risk]\n", "[risk]"),
        ("[warm]\n", "[warm]"),
        ("[loop]\n", "[loop]"),
    ] {
        let err = refusal(contents);
        assert!(err.contains(named), "{contents:?}: {err}");
        assert!(err.contains("repo's lathe.toml"), "{contents:?}: {err}");
        assert!(err.contains("config.toml"), "{contents:?}: {err}");
    }
}

/// Serde would read an array into a table's fields by position and drop the rest.
#[test]
fn a_section_that_is_not_a_table_is_refused_naming_it_and_the_file() {
    for (table, key) in KEYS {
        for value in ["[]", "[\"40m\"]", "[\"40m\", \"59s\"]", "\"40m\"", "40"] {
            let err = refusal(&format!("{table} = {value}\n"));
            assert!(
                err.contains(&format!("[{table}]")),
                "{table} {value}: {err}"
            );
            assert!(err.contains(key), "{table} {value}: {err}");
            assert!(err.contains("config.toml"), "{table} {value}: {err}");
        }
        let err = refusal(&format!("[[{table}]]\n{key} = \"40m\"\n"));
        assert!(err.contains(&format!("[{table}]")), "{table}: {err}");
    }
}

/// A number past `i64` fails a parse of the whole file into a table, but not one that reads only
/// an array's first element into a section's field.
#[test]
fn an_array_with_a_number_too_large_is_refused_quoting_it() {
    for (table, _) in KEYS {
        let line = format!("{table} = [\"40m\", 9223372036854775808]");
        let err = refusal(&format!("{line}\n"));
        assert!(err.contains(&line), "{table}: {err}");
        assert!(err.contains("config.toml"), "{table}: {err}");
    }
}

#[test]
fn a_table_written_dotted_or_inline_is_read() {
    for (table, key) in KEYS {
        for contents in [
            format!("{table}.{key} = \"40m\"\n"),
            format!("{table} = {{ {key} = \"40m\" }}\n"),
        ] {
            let settings = load(&contents).unwrap();
            assert_eq!(limit_of(&settings, table), Some(40 * MINUTE), "{contents}");
        }
    }
}

#[test]
fn a_key_of_neither_file_is_still_unknown() {
    let err = refusal("[worker]\nbogus = 1\n");
    assert!(err.contains("bogus"), "{err}");
    assert!(!err.contains("lathe.toml"), "{err}");
}

#[test]
fn the_starter_file_lists_the_limits_commented_out() {
    let tmp = TempDir::new().unwrap();
    let path = settings::init(tmp.path()).unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    for line in [
        "#[worker]",
        "#time_limit = \"2h\"",
        "#[reviewer]",
        "#time_limit = \"45m\"",
        "#[gates]",
        "#timeout = \"20m\"",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}: {text}");
    }
    let settings = Settings::load(tmp.path()).unwrap();
    for (table, _) in KEYS {
        assert_eq!(limit_of(&settings, table), None);
    }
}
