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
        "It has no upstream yet; origin's becomes it.",
    ),
    ("et.git.publish", "Push"),
    ("et.git.no_upstream", "Pull: the branch has no upstream"),
    ("et.git.branches_failed", "Branches did not read"),
    ("et.git.switch_failed", "Switch failed"),
    (
        "et.git.branch_in_worktree",
        "The branch is checked out in another worktree",
    ),
    ("et.git.bad_branch", "Not a valid branch name"),
    ("et.git.switch_title", "Switch to {branch}?"),
    (
        "et.git.switch_body",
        "Uncommitted changes go along where git allows.",
    ),
    ("et.git.switch", "Switch"),
    (
        "et.git.amend_pushed",
        "A remote branch holds this commit. Amending rewrites it, and the branch will need a force push.",
    ),
    ("et.git.undo", "Undo last commit"),
    ("et.git.undo_title", "Undo the last commit?"),
    (
        "et.git.undo_body",
        "Its changes stay staged, its message in the box.",
    ),
    (
        "et.git.undo_pushed",
        "A remote holds it: the branch needs a force push.",
    ),
    ("et.git.undo_failed", "Undo failed"),
    ("et.git.merge", "Merge a branch"),
    ("et.git.merge_failed", "Merge failed"),
    (
        "et.git.merge_dirty",
        "Commit or stash your changes before merging",
    ),
    ("et.git.merging", "Merging {branch}"),
    (
        "et.git.merge_ready",
        "All conflicts are resolved. Commit to finish the merge.",
    ),
    (
        "et.git.merge_conflict",
        "1 conflicted file left. Stage it once resolved.",
    ),
    (
        "et.git.merge_conflicts",
        "{count} conflicted files left. Stage each once resolved.",
    ),
    ("et.git.abort", "Abort merge"),
    ("et.git.abort_title", "Abort the merge?"),
    (
        "et.git.abort_body",
        "The tree goes back to before the merge.",
    ),
    ("et.git.abort_failed", "Abort failed"),
    ("et.git.stage_resolved", "Stage resolved"),
    (
        "et.git.markers_title",
        "{count} files still hold conflict markers",
    ),
    (
        "et.git.markers_body",
        "Staging marks them resolved as they are.",
    ),
    ("et.git.stage_anyway", "Stage anyway"),
    ("et.git.load_more", "Load more"),
    ("et.git.reading", "Reading…"),
    ("et.git.no_files", "No file changed."),
    ("et.git.pull_amend", "Pull: untick amend first"),
    ("et.git.busy", "Wait for the network call to finish"),
];
