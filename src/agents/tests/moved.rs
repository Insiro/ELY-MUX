//! A hook of an older or moved ELY Mux pointed at this one.

use super::*;
use crate::agents::install::moved;

#[test]
fn moved_points_an_old_or_stale_command_at_this_exe() {
    let folder = folder("moved");
    let (claude, codex) = (folder.join("claude"), folder.join("codex"));
    fs::create_dir_all(&claude).unwrap();
    fs::create_dir_all(&codex).unwrap();
    let (settings, hooks) = (claude.join("settings.json"), codex.join("hooks.json"));
    let places = Places {
        claude: Some(settings.clone()),
        codex: Some(hooks.clone()),
        codex_home: None,
    };
    let now = exe(&folder.join("new"));
    let mut fake = Fake::new(hooks.clone());
    assert!(
        !moved(&places, &now, 1, &mut |m, p| fake.call(m, p)).unwrap(),
        "no files, nothing"
    );
    let group =
        |command: &str| json!({"hooks": [{"type": "command", "command": command, "timeout": 10}]});
    let old = format!("'{}' claude", folder.join("old/ely-hook.sh").display());
    let stale = command(&exe(&folder.join("gone")), Agent::Codex).unwrap();
    let theirs = group("orca-hook");
    let claude_start = json!({"hooks": {"SessionStart": [theirs.clone(), group(&old)]}});
    fs::write(&settings, claude_start.to_string()).unwrap();
    fs::write(
        &hooks,
        json!({"hooks": {"SessionStart": [group(&stale), theirs.clone()]}}).to_string(),
    )
    .unwrap();
    assert!(moved(&places, &now, 2, &mut |m, p| fake.call(m, p)).unwrap());
    let read =
        |path: &Path| serde_json::from_str::<Value>(&fs::read_to_string(path).unwrap()).unwrap();
    let (new_claude, new_codex) = (
        command(&now, Agent::Claude).unwrap(),
        command(&now, Agent::Codex).unwrap(),
    );
    assert_eq!(
        read(&settings),
        json!({"hooks": {"SessionStart": [theirs.clone(), group(&new_claude)]}})
    );
    assert_eq!(
        read(&hooks),
        json!({"hooks": {"SessionStart": [group(&new_codex), theirs.clone()]}})
    );
    assert!(
        fake.trusted
            .values()
            .any(|hash| *hash == format!("h:{new_codex}"))
    );
    assert!(verify(&places, &now, &mut |m, p| fake.call(m, p)).is_empty());
    assert!(
        !moved(&places, &now, 3, &mut |m, p| fake.call(m, p)).unwrap(),
        "once moved, nothing"
    );
    // A stale copy beside the current one only goes.
    fs::write(
        &settings,
        json!({"hooks": {"SessionStart": [group(&new_claude), group(&old)]}}).to_string(),
    )
    .unwrap();
    assert!(moved(&places, &now, 4, &mut |m, p| fake.call(m, p)).unwrap());
    assert_eq!(
        read(&settings),
        json!({"hooks": {"SessionStart": [group(&new_claude)]}})
    );
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_build_or_a_mount_is_no_place_to_point_hooks_at() {
    use crate::agents::transient;
    let temp = std::env::temp_dir();
    assert!(transient(&temp.join(".mount_ELYxyz").join("elyterminal")));
    let built = Path::new("/d/ELYTerminal/target/release/elyterminal");
    assert!(transient(built));
    let debug = Path::new("/d/ELYTerminal/target/debug/elyterminal");
    assert!(transient(debug));
    let moved = Path::new(
        "/private/var/folders/x/AppTranslocation/Y/d/ELY Mux.app/Contents/MacOS/elyterminal",
    );
    assert!(transient(moved));
    let installed = Path::new("/c/Users/u/AppData/Local/Programs/ELY Mux/elyterminal.exe");
    assert!(!transient(installed));
    assert!(
        !transient(Path::new("/opt/target/bin/elyterminal")),
        "a folder named target alone"
    );
}
