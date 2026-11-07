//! English for the Git panel's fetch, pull and push.

pub const MESSAGES: &[(&str, &str)] = &[
    ("et.git.fetch", "Fetch"),
    ("et.git.pull", "Pull (fast-forward only)"),
    ("et.git.push", "Push"),
    ("et.git.fetch_failed", "Fetch failed"),
    ("et.git.pull_failed", "Pull failed"),
    ("et.git.push_failed", "Push failed"),
    (
        "et.git.auth_failed",
        "Sign-in failed. ELYTerminal cannot ask for a password: load your SSH key into the agent, or set up a credential helper, then try again.",
    ),
    (
        "et.git.pull_diverged",
        "Pull failed: the branch and its upstream have diverged. Merge or rebase in the terminal.",
    ),
    ("et.git.no_origin", "Nowhere to push"),
    ("et.git.publish_title", "Push {branch} to origin?"),
    (
        "et.git.publish_body",
        "{branch} has no upstream. `git push -u origin {branch}` pushes it and makes origin/{branch} its upstream.",
    ),
    ("et.git.publish", "Push"),
];
