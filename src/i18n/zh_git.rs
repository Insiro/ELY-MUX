//! Chinese for the Git panel's fetch, pull and push.

pub const MESSAGES: &[(&str, &str)] = &[
    ("et.git.fetch", "获取"),
    ("et.git.pull", "拉取（仅快进）"),
    ("et.git.push", "推送"),
    ("et.git.fetch_failed", "获取失败"),
    ("et.git.pull_failed", "拉取失败"),
    ("et.git.push_failed", "推送失败"),
    (
        "et.git.auth_failed",
        "登录失败。ELYTerminal 无法询问密码：请将 SSH 密钥加入代理，或设置凭据助手，然后重试。",
    ),
    (
        "et.git.pull_diverged",
        "拉取失败：分支与其上游已分叉。请在终端中合并或变基。",
    ),
    ("et.git.no_origin", "无处可推送"),
    ("et.git.publish_title", "将 {branch} 推送到 origin？"),
    (
        "et.git.publish_body",
        "{branch} 没有上游。`git push -u origin {branch}` 会推送它，并将 origin/{branch} 设为其上游。",
    ),
    ("et.git.publish", "推送"),
    ("et.git.no_upstream", "拉取：该分支没有上游"),
    ("et.git.branches_failed", "读取分支失败"),
    ("et.git.switch_failed", "切换失败"),
    ("et.git.branch_in_worktree", "该分支已在另一个工作树中检出"),
    ("et.git.bad_branch", "不是有效的分支名"),
    ("et.git.switch_title", "切换到 {branch}？"),
    (
        "et.git.switch_body",
        "有未提交的改动。Git 会尽量把它们带到 {branch}，若会被覆盖则拒绝切换。",
    ),
    ("et.git.switch", "切换"),
    (
        "et.git.amend_pushed",
        "远程分支已包含此提交。修改会改写它，分支需要强制推送。",
    ),
    ("et.git.undo", "撤销上次提交"),
    ("et.git.undo_title", "撤销上次提交？"),
    (
        "et.git.undo_body",
        "该提交会被移除；其改动保持暂存，提交信息回到提交框。",
    ),
    (
        "et.git.undo_pushed",
        "远程分支已包含此提交。此处会移除该提交；其改动保持暂存，分支需要强制推送。",
    ),
    ("et.git.undo_failed", "撤销失败"),
    ("et.git.merge", "合并分支"),
    ("et.git.merge_failed", "合并失败"),
    ("et.git.merge_dirty", "合并前请提交或储藏你的改动"),
    ("et.git.merging", "正在合并 {branch}"),
    ("et.git.merge_ready", "所有冲突均已解决。提交以完成合并。"),
    (
        "et.git.merge_conflicts",
        "还剩 {count} 个冲突文件。解决后逐个暂存。",
    ),
    ("et.git.abort", "中止合并"),
    ("et.git.abort_title", "中止合并？"),
    (
        "et.git.abort_body",
        "合并会停止，工作树恢复到合并之前，包括已做的解决。",
    ),
    ("et.git.abort_failed", "中止失败"),
    ("et.git.stage_resolved", "暂存已解决"),
    ("et.git.markers_title", "{count} 个文件仍有冲突标记"),
    (
        "et.git.markers_body",
        "仍有以 <<<<<<< 或 >>>>>>> 开头的行。暂存会按现状将其标记为已解决。",
    ),
    ("et.git.stage_anyway", "仍然暂存"),
];
