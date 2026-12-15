//! The host's side of a fake extension, a shell script in a temp folder.

use std::{
    ffi::OsString,
    sync::{Arc, mpsc},
    time::Duration,
};

use serde_json::{Value, json};

use super::Temp;
use crate::ext::{
    heard::{Heard, Reply},
    manifest::parse,
    process::{Process, resolve},
    rpc,
    tree::Node,
};

/// Answers initialize, view/open and view/action, notifies, calls the host, and crashes when asked.
const SCRIPT: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocol":1}}\n' "$id" ;;
    *'"view/open"'*)
      echo 'said on stderr' >&2
      printf '{"jsonrpc":"2.0","method":"notify","params":{"level":"info","message":"hi"}}\n'
      printf '{"jsonrpc":"2.0","id":"ask","method":"host/thing"}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"type":"text","text":"hello"}}\n' "$id" ;;
    *'"crash"'*) exit 3 ;;
    *'"view/action"'*)
      values=$(printf '%s' "$line" | sed -n 's/.*"values":\({[^}]*}\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"type":"json","value":%s}}\n' "$id" "$values" ;;
  esac
done
"#;

struct Fake {
    _temp: Temp,
    process: Process,
    heard: mpsc::Receiver<Heard>,
}

fn fake(name: &str, script: &str) -> Fake {
    let temp = Temp::new(name);
    let folder = temp.0.join("fake");
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("main.sh"), script).expect("a script");
    let manifest = json!({"id": "fake", "name": "Fake", "version": "1", "protocol": 1,
        "command": ["sh", "main.sh"], "sections": []});
    let manifest = parse(&manifest.to_string(), &folder).expect("a manifest");
    let (sent, heard) = mpsc::channel();
    let sent = std::sync::Mutex::new(sent);
    let sink = Arc::new(move |said| {
        let _ = sent.lock().expect("the sink").send(said);
    });
    let path = std::env::var_os("PATH").unwrap_or_default();
    let process = Process::start(&manifest, move || path, sink);
    Fake {
        _temp: temp,
        process,
        heard,
    }
}

impl Fake {
    fn next(&self) -> Heard {
        self.heard
            .recv_timeout(Duration::from_secs(10))
            .expect("the fake said something")
    }

    fn call(&self, id: u64, method: &str, params: Value) -> Reply {
        assert!(self.process.send(rpc::call(id, method, &params)));
        loop {
            if let Heard::Answer {
                id: answered,
                result,
            } = self.next()
            {
                assert_eq!(answered, id);
                return result.expect("an answer");
            }
        }
    }
}

#[test]
fn a_fake_extension_answers_notifies_and_ends() {
    let fake = fake("talk", SCRIPT);
    let init = fake.call(0, "initialize", json!({"protocol": 1}));
    assert_eq!((init.value, init.tree), (json!({"protocol": 1}), None));
    let opening = json!({"view": "v", "instance": "v1"});
    assert!(fake.process.send(rpc::call(1, "view/open", &opening)));
    let notified = Heard::Notify {
        level: "info".into(),
        message: "hi".into(),
    };
    assert_eq!(fake.next(), notified);
    assert!(matches!(fake.next(), Heard::Call { method, .. } if method == "host/thing"));
    let Heard::Answer {
        id: 1,
        result: Ok(opened),
    } = fake.next()
    else {
        panic!("view/open's answer");
    };
    let hello = Node::Text {
        text: "hello".into(),
        style: crate::ext::tree::Style::Plain,
    };
    assert_eq!(opened.tree, Some(hello), "the reader thread reads the tree");
    let values = json!({"instance": "v1", "action": "go", "values": {"q": "a", "$value": "3"}});
    let acted = fake.call(2, "view/action", values);
    let echoed = crate::ext::tree::Json::new(&json!({"q": "a", "$value": "3"}));
    assert_eq!(acted.tree, Some(Node::Json(echoed)));
    fake.process.stop(Duration::from_secs(5));
    assert!(
        matches!(fake.next(), Heard::Gone(why) if why.contains("exit")),
        "a closed input ends it"
    );
}

#[test]
fn updates_wait_coalesced_the_latest_per_instance() {
    let script = r#"
read -r line
for n in 1 2 3; do
  printf '{"jsonrpc":"2.0","method":"view/update","params":{"instance":"v1","tree":{"type":"text","text":"%s"}}}\n' "$n"
done
printf '{"jsonrpc":"2.0","method":"view/update","params":{"instance":"v2","tree":{"type":"loading"}}}\n'
printf '{"jsonrpc":"2.0","id":9,"result":null}\n'
read -r line
"#;
    let fake = fake("updates", script);
    assert!(fake.process.send("go".into()));
    assert_eq!(fake.next(), Heard::Updated, "only the first update says so");
    assert!(matches!(fake.next(), Heard::Answer { id: 9, .. }));
    let updates = fake.process.updates();
    assert_eq!(updates.len(), 2);
    assert_eq!(
        updates["v1"],
        Node::Text {
            text: "3".into(),
            style: crate::ext::tree::Style::Plain
        }
    );
    assert!(fake.process.updates().is_empty(), "taken once");
    fake.process.stop(Duration::from_secs(5));
}

#[test]
fn what_an_extension_leaves_running_is_terminated() {
    let fake = fake(
        "orphan",
        "sleep 30 >/dev/null 2>&1 &\necho $! > left\nexit 0\n",
    );
    assert!(matches!(fake.next(), Heard::Gone(_)));
    let left = std::fs::read_to_string(fake._temp.0.join("fake/left")).expect("its pid");
    let left: i32 = left.trim().parse().expect("a pid");
    let gone = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: signal 0 only asks whether the process exists.
        let asked = unsafe { libc::kill(left, 0) };
        asked != 0
    });
    assert!(gone, "the sleep its group left is gone");
}

#[test]
fn a_crash_and_a_deaf_extension_end() {
    let fake = fake("crash", SCRIPT);
    fake.call(0, "initialize", json!({}));
    assert!(fake.process.send(rpc::call(1, "crash", &json!({}))));
    assert!(matches!(fake.next(), Heard::Gone(why) if why.contains('3')));
    let deaf = fake_deaf();
    deaf.process.stop(Duration::from_millis(200));
    assert!(
        matches!(deaf.next(), Heard::Gone(_)),
        "terminated past its grace"
    );
    let quitting = fake_deaf();
    quitting.process.quit(Duration::from_secs(5));
    assert!(
        matches!(quitting.next(), Heard::Gone(_)),
        "terminated at once as the app quits"
    );
}

fn fake_deaf() -> Fake {
    fake("deaf", "trap '' HUP\nwhile :; do sleep 1; done\n")
}

#[test]
fn a_program_resolves_by_path_folder_or_search() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Temp::new("resolve");
    std::fs::write(temp.0.join("plain"), "").expect("a file");
    std::fs::write(temp.0.join("tool"), "").expect("a file");
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(temp.0.join("tool"), mode).expect("a mode");
    let search = OsString::from(temp.0.as_os_str());
    assert_eq!(
        resolve("tool", std::path::Path::new("/nowhere"), &search).expect("found"),
        temp.0.join("tool")
    );
    assert_eq!(
        resolve("./tool", &temp.0, &OsString::new()).expect("found"),
        temp.0.join("./tool")
    );
    let full = temp.0.join("tool");
    assert!(resolve(full.to_str().expect("UTF-8"), &temp.0, &OsString::new()).is_ok());
    assert!(resolve("absent", &temp.0, &search).is_err());
    assert!(
        resolve("plain", &temp.0, &search).is_err(),
        "a file without the run bit"
    );
}

#[test]
fn a_fake_extension_hears_its_settings_at_initialize_and_each_change() {
    let script = r#"
while IFS= read -r line; do
  printf '%s\n' "$line" >> heard
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocol":1}}\n' "$id" ;;
    *'"view/open"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"type":"loading"}}\n' "$id" ;;
  esac
done
"#;
    let fake = fake("settings", script);
    let first = json!({"host": "localhost", "token": "s3cret"});
    let init = crate::ext::control::initialize("en-US", first.clone());
    fake.call(0, "initialize", init);
    let changed = crate::ext::control::changed(json!({"host": "remote", "token": "s3cret"}));
    assert!(fake.process.send(rpc::notice("settings/changed", &changed)));
    fake.call(1, "view/open", json!({"view": "v", "instance": "v1"}));
    let heard = std::fs::read_to_string(fake._temp.0.join("fake/heard")).expect("what it heard");
    let heard: Vec<Value> = (heard.lines())
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect();
    assert_eq!(heard[0]["params"]["settings"], first);
    assert_eq!(heard[1]["method"], "settings/changed");
    assert!(heard[1].get("id").is_none(), "a notification");
    assert_eq!(heard[1]["params"]["settings"]["host"], "remote");
    fake.process.stop(Duration::from_secs(5));
}

#[test]
fn a_halted_extension_is_waited_on_until_it_leaves() {
    let deaf = fake("leave", "trap '' HUP\nwhile :; do sleep 1; done\n");
    let exit = deaf.process.exit();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        exit.wait(Duration::from_millis(100)).is_err(),
        "it still runs"
    );
    deaf.process.stop(Duration::from_millis(200));
    exit.wait(Duration::from_secs(8)).expect("it leaves");
}
