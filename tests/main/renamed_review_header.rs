//! Issue 4: a review comment's header starts with `lathe`, `task fix --pr` finds only those, and a
//! comment with one of sbxm's old headers doesn't count.

use lathe::github::{PrComment, PrInfo, PrState};
use lathe::task::pr_fix::review_to_fix;
use lathe::task::review::{
    in_task_fix_comment, in_task_pr_comment, in_task_spec_pr_comment, pr_comment,
};

const HEAD: &str = "1234567890abcdef1234567890abcdef12345678";

/// Every comment lathe posts a review as, each covering [`HEAD`] with one must-fix finding.
fn posted() -> [String; 4] {
    let review = format!(
        "Must-fix findings: 1\n\nScope: `0000000..{HEAD}`\n\n## Must fix\n\n\
         ### M-1 - The lock is never released\n\n**Where:** `src/lock.rs:1`\n\
         **What happens:** it stays held\n**Why it matters:** decision 1\n**Fix:** release it\n"
    );
    [
        pr_comment(7, "", &review),
        in_task_pr_comment(3, HEAD, "", &review),
        in_task_spec_pr_comment("spec-x", HEAD, "", &review),
        in_task_fix_comment(7, HEAD, "", &review),
    ]
}

fn found(body: &str) -> bool {
    let pr = PrInfo {
        number: 7,
        head_ref: "feature-x".into(),
        head_oid: HEAD.into(),
        is_cross_repository: false,
        head_repo: "o/r".into(),
        state: PrState::Open,
        title: "t".into(),
        body: String::new(),
        closing_issues: vec![],
        base_moved: false,
    };
    let comments = [PrComment {
        author: "me".into(),
        body: body.into(),
    }];
    review_to_fix(&pr, "o/r", None, "me", &comments).is_ok()
}

/// The line that names the review, after the risk section.
fn header(comment: &str) -> &str {
    comment
        .lines()
        .find(|line| line.contains(" review of "))
        .unwrap()
}

#[test]
fn each_comment_lathe_posts_is_found_again() {
    for comment in posted() {
        let header = header(&comment);
        assert!(
            header.starts_with("lathe review of PR #7")
                || header.starts_with("lathe in-task review of "),
            "{header}"
        );
        assert!(found(&comment), "{comment}");
    }
}

#[test]
fn a_comment_with_an_old_header_is_not_found() {
    for comment in posted() {
        let header = header(&comment);
        let old = comment.replace(header, &header.replacen("lathe", "sbxm", 1));

        assert!(!found(&old), "{old}");
    }
}
