//! Extensions' own settings: declared, merged, kept in settings.json and the secret store, handed over, and links added and removed.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::Temp;
use crate::{
    ext::{
        control,
        fields::{Kind, accounts, merged},
        install,
        manifest::{self, parse},
        vault::{Files, Vault, secrets},
    },
    settings::{ExtChoice, Settings, load, save},
};

fn declared(settings: Value) -> Value {
    json!({"id": "logs", "name": "Logs", "version": "1", "protocol": 1,
        "command": ["sh", "main.sh"], "settings": settings})
}

fn sample() -> Value {
    json!([
        {"key": "host", "label": "Host", "kind": "text", "default": "localhost", "group": "Server"},
        {"key": "port", "label": "Port", "kind": "number", "default": 8080, "group": "Server"},
        {"key": "token", "label": "Token", "kind": "password"},
        {"key": "env", "label": "Env", "kind": "select",
            "options": [{"value": "dev", "label": "Dev"}, {"value": "prd"}], "default": "dev"},
        {"key": "debug", "label": "Debug", "kind": "toggle", "help": "More logs"},
        {"key": "root", "label": "Root", "kind": "path", "placeholder": "/srv", "later": 1}
    ])
}

#[test]
fn declared_settings_read_and_a_bad_one_says_why() {
    let folder = Path::new("/x/logs");
    let read = parse(&declared(sample()).to_string(), folder).expect("sound settings");
    let kinds: Vec<Kind> = read.settings.iter().map(|field| field.kind).collect();
    let all = [
        Kind::Text,
        Kind::Number,
        Kind::Password,
        Kind::Select,
        Kind::Toggle,
        Kind::Path,
    ];
    assert_eq!(kinds, all);
    assert_eq!(read.settings[3].options[1], ("prd".into(), "prd".into()));
    assert_eq!(read.settings[0].group.as_deref(), Some("Server"));
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut settings = sample();
        change(&mut settings);
        let manifest = declared(settings).to_string();
        format!("{:#}", parse(&manifest, folder).expect_err("refused"))
    };
    assert!(broken(&|s| s[0]["key"] = json!("a b")).contains("no sound key"));
    assert!(broken(&|s| s[0]["key"] = json!("x".repeat(65))).contains("no sound key"));
    assert!(broken(&|s| s[1]["key"] = json!("host")).contains("twice"));
    assert!(broken(&|s| s[0]["label"] = json!(" ")).contains("no label"));
    assert!(broken(&|s| s[3]["options"] = json!([])).contains("without options"));
    assert!(broken(&|s| s[3]["default"] = json!("qa")).contains("default"));
    assert!(broken(&|s| s[1]["default"] = json!("8080")).contains("default"));
    assert!(broken(&|s| s[4]["kind"] = json!("slider")).contains("no manifest"));
    assert!(broken(&|s| s[2]["default"] = json!("x")).contains("password with a default"));
}

#[test]
fn values_merge_with_the_defaults() {
    let read = parse(&declared(sample()).to_string(), Path::new("/x/logs")).expect("a manifest");
    let mut saved = Map::new();
    saved.insert("port".into(), json!(9090));
    saved.insert("env".into(), json!("qa"));
    saved.insert("debug".into(), json!("yes"));
    saved.insert("token".into(), json!("not here"));
    saved.insert("gone".into(), json!(1));
    let mut kept = Map::new();
    kept.insert("token".into(), json!("s3cret"));
    let all = merged(&read.settings, &saved, &kept);
    assert_eq!(
        all,
        json!({"host": "localhost", "port": 9090, "token": "s3cret", "env": "dev",
            "debug": false, "root": ""}),
        "an unfit value takes the default, a password comes from the store, an undeclared key passes by"
    );
    let none = merged(&read.settings, &Map::new(), &Map::new());
    assert_eq!(none["token"], json!(""));
}

#[test]
fn extension_choices_round_trip_and_an_old_file_loads() {
    let temp = Temp::new("choices");
    let path = temp.0.join("settings.json");
    let mut settings = Settings::default();
    let mut choice = ExtChoice {
        enabled: false,
        ..ExtChoice::default()
    };
    choice.values.insert("port".into(), json!(9090));
    choice.values.insert("debug".into(), json!(true));
    settings.extensions.insert("logs".into(), choice);
    save(&path, &settings).expect("saves");
    assert_eq!(load(&path).expect("loads"), settings);
    std::fs::write(&path, r#"{ "font_size": 14.0 }"#).expect("an old file");
    let old = load(&path).expect("an old file loads");
    assert!(old.extensions.is_empty());
    let named = |text: &str, part: &str| {
        std::fs::write(&path, text).expect("write");
        let error = format!("{:#}", load(&path).expect_err(text));
        assert!(error.contains(part), "{error}");
    };
    named(r#"{"extensions": {"logs": {"on": true}}}"#, "on");
    named(r#"{"extensions": {"a b": {}}}"#, "no sound id");
    named(
        r#"{"extensions": {"logs": {"values": {"a b": 1}}}}"#,
        "no sound key",
    );
    named(
        r#"{"extensions": {"logs": {"values": {"k": [1]}}}}"#,
        "k[0] is no object",
    );
    let enabled: ExtChoice = serde_json::from_str("{}").expect("an empty choice");
    assert!(enabled.enabled, "an extension is on unless turned off");
}

#[test]
fn the_secret_file_is_the_user_s_alone_and_whole() {
    let temp = Temp::new("secrets");
    let folder = temp.0.join("extensions-secrets");
    let store = Files::new(folder.clone());
    assert_eq!(store.read("logs", "token").expect("none yet"), None);
    store.write("logs", "token", "s3cret").expect("kept");
    store.write("logs", "other", "two").expect("kept");
    assert_eq!(
        store
            .read("logs", "token")
            .expect("read")
            .as_deref()
            .map(String::as_str),
        Some("s3cret")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |path: &Path| std::fs::metadata(path).expect("there").permissions().mode() & 0o777;
        assert_eq!(mode(&folder.join("logs.json")), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }
    let left: Vec<_> = std::fs::read_dir(&folder).expect("folder").collect();
    assert_eq!(left.len(), 1, "no temp file stays");
    store.write("logs", "token", "").expect("forgotten");
    assert_eq!(store.read("logs", "token").expect("read"), None);
    let read = parse(&declared(sample()).to_string(), Path::new("/x/logs")).expect("a manifest");
    let found = secrets(&store, "logs", &accounts(&read.settings, &Map::new())).expect("read");
    assert!(found.is_empty(), "only declared passwords are asked");
    std::fs::write(folder.join("bad.json"), "[").expect("a bad file");
    assert!(format!("{:#}", store.read("bad", "k").expect_err("bad")).contains("bad.json"));
}

/// A folder holding a sound manifest of `id`.
fn extension(at: &Path, id: &str) {
    std::fs::create_dir_all(at).expect("a folder");
    let text = json!({"id": id, "name": id, "version": "1", "protocol": 1, "command": ["sh"]});
    std::fs::write(at.join(manifest::FILE), text.to_string()).expect("a manifest");
}

#[test]
fn an_extension_is_linked_in_and_out_and_a_real_folder_stays() {
    let temp = Temp::new("install");
    let root = temp.0.join("extensions");
    let mine = temp.0.join("mine");
    extension(&mine, "logs");
    let added = install::add(&root, &mine).expect("linked");
    assert_eq!(added.id, "logs");
    let made = std::fs::symlink_metadata(root.join("logs")).expect("a link");
    assert!(made.file_type().is_symlink());
    let (found, _) = manifest::discover(&root);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].link.as_deref(),
        Some(mine.canonicalize().expect("real").as_path())
    );
    let twice = format!("{:#}", install::add(&root, &mine).expect_err("taken"));
    assert!(twice.contains("installed already"), "{twice}");
    let empty = temp.0.join("empty");
    std::fs::create_dir_all(&empty).expect("a folder");
    assert!(install::add(&root, &empty).is_err(), "no manifest, no link");
    install::remove(&root, "logs").expect("unlinked");
    assert!(
        mine.join(manifest::FILE).is_file(),
        "the user's folder stays whole"
    );
    assert!(std::fs::symlink_metadata(root.join("logs")).is_err());
    extension(&root.join("own"), "own");
    let refused = format!(
        "{:#}",
        install::remove(&root, "own").expect_err("a real folder")
    );
    assert!(refused.contains("not a link"), "{refused}");
    assert!(
        root.join("own").join(manifest::FILE).is_file(),
        "nothing is deleted"
    );
    assert!(install::remove(&root, "../x").is_err());
    let inside = root.join("own");
    let refused = format!("{:#}", install::add(&root, &inside).expect_err("inside"));
    assert!(refused.contains("extensions folder"), "{refused}");
    assert!(install::add(&root, &root).is_err(), "the folder itself");
    assert!(install::add(&root, &temp.0).is_err(), "a folder holding it");
}

#[test]
fn initialize_carries_the_settings_and_a_change_follows() {
    let params = control::initialize("en-US", json!({"port": 8080}));
    assert_eq!(params["settings"], json!({"port": 8080}));
    assert_eq!(params["protocol"], json!(1));
    assert_eq!(
        control::changed(json!({"port": 1})),
        json!({"settings": {"port": 1}})
    );
}

#[test]
fn windows_device_names_are_no_ids() {
    for name in ["CON", "con", "Nul.txt", "com1", "LPT9.x", "aux"] {
        assert!(!manifest::sound_id(name), "{name}");
    }
    for name in ["console", "com0", "com10", "lpt", "nuls", "logs"] {
        assert!(manifest::sound_id(name), "{name}");
    }
}
