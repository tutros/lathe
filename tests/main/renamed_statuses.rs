//! Issue 4: the commit statuses are `lathe/review` and `lathe/real-check`, and the old ones are
//! neither posted nor accepted (decision 1002). The real check's pair is in `task_loop_real_check`.

use lathe::github::fake::FakeGitHub;
use lathe::github::{CommitStatus, GitHubBackend, PostedStatus, StatusState};
use lathe::task::risk::Level;
use lathe::task::{real_check, review, window};

const REPO: &str = "o/r";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

fn posted(context: &str) -> FakeGitHub {
    let github = FakeGitHub::default();
    let status = CommitStatus {
        state: StatusState::Success,
        context: context.into(),
        description: "d".into(),
    };
    github.commit_status(REPO, HEAD, &status).unwrap();
    github
}

#[test]
fn a_head_with_only_the_old_review_status_is_not_reviewed() {
    let github = posted("sbxm/review");

    assert_eq!(review::still_reviewed(&github, REPO, HEAD), None);
}

#[test]
fn a_head_with_the_lathe_review_status_is_reviewed() {
    let github = posted("lathe/review");

    assert_eq!(
        review::still_reviewed(&github, REPO, HEAD),
        Some(String::new())
    );
}

#[test]
fn the_veto_window_starts_only_at_the_lathe_review_status() {
    let status = |context: &str| PostedStatus {
        context: context.into(),
        state: "success".into(),
        at: 100,
    };

    assert!(window::start(&[status("sbxm/review")]).is_err());
    assert_eq!(window::start(&[status("lathe/review")]), Ok(100));
}

#[test]
fn a_review_posts_the_lathe_context_and_points_at_the_lathe_comment() {
    let status = review::status(0, "", Level::Low);

    assert_eq!(status.context, "lathe/review");
    assert!(
        status.description.ends_with("see the lathe review comment"),
        "{status:?}"
    );
    assert_eq!(real_check::CONTEXT, "lathe/real-check");
}
