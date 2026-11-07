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
];
