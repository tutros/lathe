//! Recovery hints that say where and with what to run them (issue 574): the rewrite of a hint's
//! `sbxm` into the running executable, the context block, and the shell quoting they use.

use sbxm::hint;

#[test]
fn a_posted_pr_comment_names_lathe_and_the_hint_rewrite_leaves_it() {
    // The comment `task finish` posts names a command in backticks, as a hint would. It names
    // `lathe` (issue 4), not this machine's executable.
    let posted = lathe::task::review::in_task_pr_comment(7, "abc1234", "", "no findings");
    assert!(
        posted.contains("(this PR's head when `lathe task finish` opened it)"),
        "{posted}"
    );
    assert_eq!(hint::local(&posted), posted);
}
