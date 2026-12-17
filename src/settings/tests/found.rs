//! A program, folder or picture outside the file: its form at load, that it is there once set anew.

use super::*;

#[test]
fn a_shell_names_a_program_or_none() {
    let shell = |shell: &str| Settings {
        shell: shell.into(),
        ..Settings::default()
    };
    let new = |value: &str| {
        let settings = shell(value);
        settings
            .validate()
            .and_then(|()| settings.found(&Settings::default()))
    };
    assert!(new("").is_ok(), "the login shell");
    let named = if cfg!(windows) { "cmd" } else { "sh" };
    assert!(new(named).is_ok(), "a name on PATH");
    let missing = env::temp_dir().join(format!("elyterminal-no-shell-{}", std::process::id()));
    let missing = missing.to_str().expect("UTF-8");
    let gone = shell(missing);
    gone.validate()
        .expect("a program that left does not stop the start");
    gone.found(&gone)
        .expect("an unchanged one blocks no other edit");
    let error = new(missing).expect_err("no file");
    let said = format!("shell is {missing:?}, which names no program");
    assert_eq!(error.to_string(), said);
    for relative in ["bin/sh", ".", "..", "bin/", "bin/."] {
        let error = shell(relative).validate().expect_err(relative).to_string();
        assert!(
            error.contains("neither a full path nor a bare name"),
            "{error}"
        );
    }
    #[cfg(unix)]
    {
        let sh = find("sh", OsStr::new("/bin"), false).expect("sh");
        assert_eq!(sh, "/bin/sh");
        let root = OsStr::new("/");
        assert!(
            find("bin/sh", root, false).is_err(),
            "a relative path, though / holds bin/sh"
        );
        assert!(new("/bin/sh").is_ok());
        assert!(new("/bin").is_err(), "a folder");
        assert!(new("/etc/hosts").is_err(), "a file that does not run");
    }
}

#[test]
fn start_in_a_folder_needs_one_that_exists_at_a_full_path() {
    let mut settings: Settings =
        serde_json::from_str(r#"{"start_in": "folder"}"#).expect("a known choice");
    assert!(settings.validate().is_err(), "Folder with none named");
    let gone = env::temp_dir().join(format!("elyterminal-gone-{}", std::process::id()));
    let was = Settings::default();
    settings.start_folder = "relative/folder".into();
    assert!(settings.validate().is_err(), "a relative folder");
    settings.start_folder = gone.display().to_string();
    settings
        .validate()
        .expect("a folder that left does not stop the start");
    assert!(settings.found(&was).is_err(), "a gone folder typed anew");
    settings
        .found(&settings.clone())
        .expect("an unchanged one blocks no other edit");
    settings.start_folder = env::temp_dir().display().to_string();
    settings.validate().expect("a folder that exists");
    settings.found(&was).expect("a folder that exists");
    settings.start_in = StartIn::Home;
    settings.start_folder = gone.display().to_string();
    assert!(
        settings.found(&was).is_err(),
        "a folder kept for later is checked too"
    );
    settings.start_folder.clear();
    settings.validate().expect("home, no folder");
}

#[test]
fn a_background_image_is_a_file_at_a_full_path() {
    let image = |path: &str| Settings {
        background_image: path.into(),
        ..Settings::default()
    };
    assert_eq!(
        image("a.png").validate().expect_err("relative").to_string(),
        "background_image is \"a.png\", not a full path"
    );
    let dir = std::env::temp_dir();
    let missing = dir.join("elyterminal-no-such-image.png");
    let missing = missing.to_str().expect("utf-8");
    image(missing)
        .validate()
        .expect("a picture that left does not stop the start");
    let was = Settings::default();
    assert!(image(missing).found(&was).is_err(), "no file there");
    let folder = dir.to_str().expect("utf-8");
    assert!(image(folder).found(&was).is_err(), "a folder is no picture");
    let file = dir.join("elyterminal-background.png");
    std::fs::write(&file, b"\x89PNG").expect("a file");
    image(file.to_str().expect("utf-8"))
        .validate()
        .expect("a file at a full path");
}
