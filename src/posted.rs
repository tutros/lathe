//! Text that leaves this machine (GitHub or a toast) names this tool `lathe` (issue 4).
//!
//! Local hints are written with a bare `sbxm`, which `sbxm::hint` turns into the running
//! executable as they are printed. The same hints and errors are quoted into toasts and into the
//! loop's log, which is posted; [`commands`] names the command there. A comment or a PR body that
//! carries an agent's, an issue's or a commit's text never goes through it whole, so that text is
//! posted as written. A toast and the loop log's outcome, stop and note cells do, along with
//! whatever they quote.

use crate::factory::COMMANDS;

/// `text` with the `sbxm` of every command of lathe's in it replaced by `lathe`, wherever in a
/// line it stands. `sbxm config ...` stays, being sbxm's own command, as does `sbxm` in prose, a
/// path or a name (`.sbxm`, `sbxm-task-x`).
pub fn commands(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, found) in text.match_indices("sbxm ") {
        let after = &text[at + found.len()..];
        let word = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(after.len());
        let inside_a_name = text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | '\\'));
        if inside_a_name || !COMMANDS.contains(&&after[..word]) {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str("lathe ");
        from = at + found.len();
    }
    out.push_str(&text[from..]);
    out
}
