//! Issue 4: a review comment's header starts with `lathe`, `task fix --pr` finds only those, and a
//! comment with one of sbxm's old headers doesn't count.

use lathe::github::{PrComment, PrInfo, PrState};
use lathe::task::pr_fix::review_to_fix;
use lathe::task::review::{
    in_task_fix_comment, in_task_pr_comment, in_task_spec_pr_comment, pr_comment,
};
use lathe::task::risk::{Level, RISK_CAP, built_in_rules, floor, render_section};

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

fn pr() -> PrInfo {
    PrInfo {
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
    }
}

fn found(body: &str) -> bool {
    let comments = [PrComment {
        author: "me".into(),
        body: body.into(),
    }];
    review_to_fix(&pr(), "o/r", None, "me", &comments).is_ok()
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

/// The risk sections a comment can open with: none, with reasons, without any, and one cut to the
/// cap, in the middle of a reason.
fn risk_sections() -> Vec<String> {
    let reasons = ["it touches auth".to_owned(), "it is large".to_owned()];
    let mut sections = vec![String::new()];
    for level in [Level::Unknown, Level::Low, Level::Medium, Level::High] {
        sections.push(render_section(level, &reasons));
        sections.push(render_section(level, &[]));
    }
    // The cap falls at each place from inside the first reason to inside the second.
    for length in RISK_CAP - 40..RISK_CAP + 2 {
        let reasons = ["x".repeat(length), "it is large".to_owned()];
        sections.push(render_section(Level::High, &reasons));
    }
    sections
}

#[test]
fn each_title_is_found_after_any_risk_section() {
    let review = format!(
        "Must-fix findings: 1\n\nScope: `0000000..{HEAD}`\n\n## Must fix\n\n\
         ### M-1 - x\n\n**Where:** `a:1`\n**What happens:** x\n**Why it matters:** y\n**Fix:** z\n"
    );
    for risk in risk_sections() {
        for comment in [
            pr_comment(7, &risk, &review),
            in_task_pr_comment(3, HEAD, &risk, &review),
            in_task_spec_pr_comment("spec-x", HEAD, &risk, &review),
            in_task_fix_comment(7, HEAD, &risk, &review),
        ] {
            assert!(found(&comment), "{comment}");
            // As GitHub may hand it back.
            assert!(found(&comment.replace('\n', "\r\n")), "{comment}");
        }
    }
}

/// Comments by the user that only quote a lathe review or its header: a review from before the
/// rename, with and without a risk section, and a plain comment.
fn quoting() -> Vec<String> {
    let [review, in_task, ..] = posted();
    let old = review.replacen("lathe review of", "sbxm review of", 1);
    let risk = render_section(Level::High, &["it touches auth".to_owned()]);
    let mut comments = Vec::new();
    for quoted in ["lathe review of PR #7", header(&in_task)] {
        comments.push(format!("{old}\n```\n{quoted}\n```\n"));
        comments.push(format!("{old}\n{quoted}\n"));
        comments.push(format!("{risk}{old}\n{quoted}\n"));
        comments.push(format!("It said:\n\n{quoted}\n"));
    }
    // Text that opens like a risk section but isn't one lathe writes.
    let real = render_section(Level::Medium, &["it is large".to_owned()]);
    let none = render_section(Level::Low, &[]);
    for opening in [
        "## Risk: old behavior\n\n- Example from the previous run:\n\n".to_owned(),
        "## Risk: old behavior\n\n- Example from the previous run:\n".to_owned(),
        "## Risk: \u{1f534} low\n\n- the marker is another level's\n".to_owned(),
        "## Risk: \u{1f7e1} medium\n- no blank line after the heading\n".to_owned(),
        "## Risk: \u{1f7e1} medium\n\n".to_owned(),
        format!("{real}\n"),
        format!("{real}- and then:\n\n"),
        format!("{none}- a reason after all\n"),
        format!("{real}\n(cut: by hand)\n"),
    ] {
        comments.push(format!("{opening}{review}"));
    }
    for whole in [&review, &in_task] {
        comments.push(format!("This is wrong:\n\n```\n{whole}```\n"));
        comments.push(format!("{risk}This is wrong:\n\n{whole}"));
    }
    comments
}

#[test]
fn a_comment_that_only_quotes_a_header_is_not_a_review() {
    for comment in quoting() {
        assert!(!found(&comment), "{comment}");
    }
}

#[test]
fn a_comment_that_quotes_a_header_does_not_displace_the_review_before_it() {
    let [valid, ..] = posted();
    for quote in quoting() {
        // Its findings are other ones, so choosing it would show.
        let quote = quote.replace("The lock is never released", "Quoted");
        let comments = [&valid, &quote].map(|body| PrComment {
            author: "me".into(),
            body: body.clone(),
        });

        let chosen = review_to_fix(&pr(), "o/r", None, "me", &comments).unwrap();

        assert!(!chosen.text.contains("Quoted"), "{quote}");
    }
}

/// Git keeps a line break in a file name, and the path rules put that name into a risk reason.
#[test]
fn a_review_whose_risk_reason_names_a_path_with_a_line_break_is_found() {
    let [earlier, ..] = posted();
    // Each path, and how the posted comment spells it.
    for (path, escaped) in [
        ("docs/secret\nnotes.md", "docs/secret\\nnotes.md"),
        ("docs/secret\r\nnotes.md", "docs/secret\\r\\nnotes.md"),
        ("secret\rnotes", "secret\\rnotes"),
    ] {
        let (level, reasons) = floor(&[path.to_owned()], &built_in_rules());
        assert_eq!(level, Level::Medium, "{path:?}");
        let latest = pr_comment(
            7,
            &render_section(level, &reasons),
            &format!(
                "Must-fix findings: 1\n\nScope: `0000000..{HEAD}`\n\n## Must fix\n\n\
                 ### M-1 - The latest\n\n**Where:** `a:1`\n**What happens:** x\n\
                 **Why it matters:** y\n**Fix:** z\n"
            ),
        );
        // Split on LF only: `lines()` would drop a raw carriage return at a line's end.
        let bullet = format!("- `{escaped}` is a file named like a secret (at least medium)");
        assert!(latest.split('\n').any(|line| line == bullet), "{latest:?}");
        assert!(found(&latest), "{latest:?}");
        let comments = [&earlier, &latest].map(|body| PrComment {
            author: "me".into(),
            body: body.clone(),
        });

        let chosen = review_to_fix(&pr(), "o/r", None, "me", &comments).unwrap();

        assert!(chosen.text.contains("The latest"), "{}", chosen.text);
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
