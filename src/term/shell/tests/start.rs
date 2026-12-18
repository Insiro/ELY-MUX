use super::*;

#[test]
fn a_session_starts_at_home_or_in_the_folder_given() {
    let dir = Path::new("/nonexistent");
    let home = launch("/bin/sh", &[], Start::Home, dir).expect("a launch");
    assert_eq!(home.cwd, dirs::home_dir().expect("a home"));
    let there = launch("/bin/sh", &[], Start::In(PathBuf::from("/tmp")), dir).expect("a launch");
    assert_eq!(there.cwd, PathBuf::from("/tmp"));
    assert_eq!(there.program, home.program, "no other program for either");
}

#[test]
fn a_shell_named_bare_runs_from_its_full_path() {
    let started =
        launch("sh", &[], PathBuf::from("/"), Path::new("/nonexistent")).expect("a launch");
    let (program, _) = started.program.expect("a program");
    assert_eq!(program, crate::settings::program_path("sh").expect("sh"));
    assert!(Path::new(&program).is_absolute(), "{program}");
    assert!(launch("no-such-shell", &[], PathBuf::from("/"), Path::new("/")).is_err());
}

#[test]
fn a_profile_s_arguments_run_as_written_without_integration() {
    let dir = Path::new("/nonexistent");
    let args = ["-l".to_string()];
    let bash = launch("bash", &args, Start::Home, dir).expect("a launch");
    let (program, given) = bash.program.expect("bash");
    assert_eq!(
        program,
        crate::settings::program_path("bash").expect("bash")
    );
    assert_eq!(given, args, "no --rcfile beside them");
    assert!(!bash.reports && bash.env.is_empty());
    let wsl = ["-d".to_string(), "Ubuntu".to_string()];
    let sh = launch("/bin/sh", &wsl, Start::Home, dir).expect("a launch");
    assert_eq!(sh.program.expect("sh").1, wsl, "-d is wsl's alone");
    assert!(launch("", &args, Start::Home, dir).is_err());
}

#[test]
fn a_shell_or_folder_that_left_falls_to_the_default_shell_or_home() {
    let named = if cfg!(windows) { "cmd" } else { "sh" };
    assert!(matches!(shell_or_default(""), ("", None)));
    assert!(matches!(shell_or_default(named), (shell, None) if shell == named));
    let gone = std::env::temp_dir().join(format!("elyterminal-left-{}", std::process::id()));
    let gone = gone.to_str().expect("text");
    let (shell, why) = shell_or_default(gone);
    assert_eq!(shell, "", "the default shell");
    assert!(format!("{:#}", why.expect("why")).contains(&format!("{gone:?}")));
    let (start, why) = folder_or_home(gone);
    assert!(matches!(start, Start::Home));
    assert!(format!("{:#}", why.expect("why")).contains(&format!("{gone:?}")));
    let here = std::env::temp_dir();
    let (start, why) = folder_or_home(here.to_str().expect("text"));
    assert!(matches!(start, Start::In(folder) if folder == here) && why.is_none());
}
