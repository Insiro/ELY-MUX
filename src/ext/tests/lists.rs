//! List settings: declared, merged entry by entry, kept in settings.json, their passwords by account, and handed over.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::Temp;
use crate::{
    ext::{
        control,
        fields::{Kind, accounts, drop_passwords, entry_accounts, merged, shows},
        manifest::parse,
        vault::{Files, Vault, secrets},
    },
    settings::{ExtChoice, Settings, load, save},
};

fn declared(settings: Value) -> Value {
    json!({"id": "omd", "name": "OMD", "icon": "server", "version": "1", "protocol": 1,
        "command": ["sh"], "settings": settings})
}

fn servers() -> Value {
    json!([{"key": "servers", "label": "Servers", "kind": "list", "itemLabel": "name",
    "help": "Each target", "group": "Connections",
    "fields": [
        {"key": "name", "label": "Name", "kind": "text"},
        {"key": "host", "label": "Host", "kind": "text", "default": "localhost"},
        {"key": "port", "label": "Port", "kind": "number", "default": 5432},
        {"key": "secret", "label": "Password", "kind": "password"},
        {"key": "env", "label": "Env", "kind": "select",
            "options": [{"value": "dev"}, {"value": "prd"}], "default": "dev"},
        {"key": "tls", "label": "TLS", "kind": "toggle", "when": {"field": "env", "is": ["prd"]}},
        {"key": "ca", "label": "CA", "kind": "path"}
    ]}])
}

fn read() -> crate::ext::manifest::Manifest {
    parse(&declared(servers()).to_string(), Path::new("/x/omd")).expect("a sound list")
}

#[test]
fn a_list_declares_its_fields_and_a_bad_one_says_why() {
    let manifest = read();
    let list = &manifest.settings[0];
    assert_eq!(list.kind, Kind::List);
    assert_eq!(list.item_label.as_deref(), Some("name"));
    assert_eq!(list.fields.len(), 7);
    assert_eq!(list.fields[3].kind, Kind::Password);
    assert_eq!(
        manifest.icon,
        ely_gpui_component::primitives::IconName::Server
    );
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut settings = servers();
        change(&mut settings);
        let text = declared(settings).to_string();
        format!(
            "{:#}",
            parse(&text, Path::new("/x/omd")).expect_err("refused")
        )
    };
    assert!(broken(&|s| s[0]["fields"] = json!([])).contains("without fields"));
    assert!(broken(&|s| s[0]["fields"][1]["key"] = json!("name")).contains("twice"));
    assert!(broken(&|s| s[0]["itemLabel"] = json!("secret")).contains("itemLabel"));
    assert!(broken(&|s| s[0]["itemLabel"] = json!("gone")).contains("itemLabel"));
    assert!(broken(&|s| s[0]["itemLabel"] = Value::Null).contains("itemLabel"));
    assert!(broken(&|s| s[0]["fields"][0]["key"] = json!("id")).contains("id"));
    assert!(broken(&|s| s[0]["fields"][3]["default"] = json!("x")).contains("password"));
    assert!(broken(&|s| s[0]["default"] = json!([])).contains("default"));
    let nested = |s: &mut Value| s[0]["fields"][1] = servers()[0].clone();
    assert!(broken(&nested).contains("list inside a list"));
    let named = broken(&|s| s[0]["fields"][2]["default"] = json!("x"));
    assert!(named.contains("servers.port"), "{named}");
    let stray = |s: &mut Value| {
        s.as_array_mut().expect("a list").push(json!(
        {"key": "x", "label": "X", "kind": "text", "fields": [{"key": "a", "label": "A", "kind": "text"}]}))
    };
    assert!(broken(&stray).contains("only a list"));
    let when = |field: &str, is: Value| {
        let field = field.to_string();
        broken(&move |s: &mut Value| s[0]["fields"][5]["when"] = json!({"field": field, "is": is}))
    };
    assert!(when("name", json!(["x"])).contains("no other select"));
    assert!(when("gone", json!(["dev"])).contains("no other select"));
    assert!(when("tls", json!(["dev"])).contains("no other select"));
    assert!(when("env", json!([])).contains("lists no value"));
    assert!(when("env", json!(["qa"])).contains("\"qa\""));
    let top = |s: &mut Value| {
        let field = json!({"key": "x", "label": "X", "kind": "text",
            "when": {"field": "env", "is": ["dev"]}});
        s.as_array_mut().expect("a list").push(field);
    };
    assert!(broken(&top).contains("only a list's field"));
}

#[test]
fn a_field_shows_while_its_select_holds_a_value_named() {
    let manifest = read();
    let list = &manifest.settings[0];
    let tls = &list.fields[5];
    let entry = |value: Value| value.as_object().cloned().expect("an object");
    assert!(
        !shows(tls, &list.fields, &entry(json!({"id": "a"}))),
        "dev by default"
    );
    assert!(shows(
        tls,
        &list.fields,
        &entry(json!({"id": "a", "env": "prd"}))
    ));
    assert!(!shows(
        tls,
        &list.fields,
        &entry(json!({"id": "a", "env": "qa"}))
    ));
    assert!(shows(
        &list.fields[0],
        &list.fields,
        &entry(json!({"id": "a"}))
    ));
}

#[test]
fn each_entry_merges_with_its_defaults_and_its_passwords() {
    let manifest = read();
    let mut saved = Map::new();
    saved.insert(
        "servers".into(),
        json!([{"id": "a", "name": "Prod", "port": "nope", "secret": "leaked"},
            {"id": "b", "host": "db", "tls": true}]),
    );
    let mut kept = Map::new();
    kept.insert("servers/a/secret".into(), json!("s3cret"));
    let all = merged(&manifest.settings, &saved, &kept);
    assert_eq!(
        all["servers"],
        json!([
            {"id": "a", "name": "Prod", "host": "localhost", "port": 5432, "secret": "s3cret",
                "env": "dev", "tls": false, "ca": ""},
            {"id": "b", "name": "", "host": "db", "port": 5432, "secret": "",
                "env": "dev", "tls": true, "ca": ""}
        ])
    );
    for malformed in [
        json!("x"),
        json!([1]),
        json!([{"name": "no id"}]),
        json!([{"id": "a"}, {"id": "a"}]),
        json!([{"id": "a b"}]),
    ] {
        saved.insert("servers".into(), malformed.clone());
        let all = merged(&manifest.settings, &saved, &kept);
        assert_eq!(all["servers"], json!([]), "{malformed}");
    }
    assert_eq!(
        merged(&manifest.settings, &Map::new(), &Map::new())["servers"],
        json!([])
    );
}

#[test]
fn a_list_round_trips_and_its_passwords_leave_settings_json() {
    let temp = Temp::new("lists");
    let path = temp.0.join("settings.json");
    let mut settings = Settings::default();
    let mut choice = ExtChoice::default();
    let listed = json!([{"id": "a", "name": "Prod", "port": 1, "tls": true}]);
    choice.values.insert("servers".into(), listed);
    settings.extensions.insert("omd".into(), choice);
    save(&path, &settings).expect("saves");
    assert_eq!(load(&path).expect("loads"), settings);
    std::fs::write(
        &path,
        r#"{"extensions": {"omd": {"values": {"servers": [1]}}}}"#,
    )
    .expect("write");
    let refused = format!("{:#}", load(&path).expect_err("no object"));
    assert!(refused.contains("servers[0] is no object"), "{refused}");
    let named = |listed: &str, part: &str| {
        let text = r#"{"extensions": {"omd": {"values": {"servers": LIST}}}}"#;
        std::fs::write(&path, text.replace("LIST", listed)).expect("write");
        let error = format!("{:#}", load(&path).expect_err(listed));
        assert!(error.contains(part), "{error}");
    };
    named(r#"[{"name": "x"}]"#, "servers[0] has no sound id");
    named(r#"[{"id": "a/b"}]"#, "servers[0] has no sound id");
    named(
        r#"[{"id": "a"}, {"id": "a"}]"#,
        "servers[1] repeats the id a",
    );
    named(r#"[{"id": "a", "b c": 1}]"#, "servers[0] holds");
    std::fs::write(
        &path,
        r#"{"extensions": {"omd": {"values": {"servers": [{"id": "a", "n": [1]}]}}}}"#,
    )
    .expect("write");
    assert!(load(&path).is_err(), "an entry holds scalars alone");
    let manifest = read();
    let mut values = Map::new();
    values.insert(
        "servers".into(),
        json!([{"id": "a", "secret": "x"}, {"id": "b"}]),
    );
    let dropped = drop_passwords(&manifest.settings, &mut values);
    assert_eq!(dropped, ["servers[0].secret"]);
    assert_eq!(values["servers"], json!([{"id": "a"}, {"id": "b"}]));
}

#[test]
fn each_entry_keeps_its_passwords_under_its_own_account_until_removed() {
    let temp = Temp::new("list-secrets");
    let store = Files::new(temp.0.join("extensions-secrets"));
    let manifest = read();
    let list = &manifest.settings[0];
    let mut saved = Map::new();
    saved.insert("servers".into(), json!([{"id": "a"}, {"id": "b"}]));
    let all = accounts(&manifest.settings, &saved);
    assert_eq!(all, ["servers/a/secret", "servers/b/secret"]);
    store.write("omd", "servers/a/secret", "one").expect("kept");
    store.write("omd", "servers/b/secret", "two").expect("kept");
    let found = secrets(&store, "omd", &all).expect("read");
    assert_eq!(found["servers/a/secret"], json!("one"));
    for account in entry_accounts(list, "a") {
        store.write("omd", &account, "").expect("forgotten");
    }
    saved.insert("servers".into(), json!([{"id": "b"}]));
    let left = secrets(&store, "omd", &accounts(&manifest.settings, &saved)).expect("read");
    assert_eq!(
        left,
        json!({"servers/b/secret": "two"})
            .as_object()
            .cloned()
            .expect("map")
    );
    assert_eq!(store.read("omd", "servers/a/secret").expect("read"), None);
    store.write("omd", "gone/z/secret", "old").expect("kept");
    store.forget("omd").expect("every secret forgotten");
    assert_eq!(store.read("omd", "servers/b/secret").expect("read"), None);
    assert_eq!(store.read("omd", "gone/z/secret").expect("read"), None);
    store.forget("omd").expect("nothing left is no error");
}

#[test]
fn initialize_and_a_change_carry_the_whole_list() {
    let manifest = read();
    let mut saved = Map::new();
    saved.insert("servers".into(), json!([{"id": "a", "name": "Prod"}]));
    let mut kept = Map::new();
    kept.insert("servers/a/secret".into(), json!("s3cret"));
    let settings = merged(&manifest.settings, &saved, &kept);
    let params = control::initialize("en-US", settings.clone());
    assert_eq!(params["settings"]["servers"][0]["secret"], json!("s3cret"));
    assert_eq!(params["settings"]["servers"][0]["port"], json!(5432));
    assert_eq!(
        control::changed(settings)["settings"]["servers"][0]["id"],
        json!("a")
    );
}
