//! The host's side of a fake extension, a shell script in a temp folder.

use std::{
    ffi::OsString,
    sync::{Arc, mpsc},
    time::Duration,
};

use serde_json::{Value, json};

use super::Temp;
use crate::ext::{
    manifest::parse,
    process::{Heard, Process, resolve},
    rpc::{self, Incoming, Line},
    tree::{Node, parse as tree},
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

    fn message(&self) -> Incoming {
        match self.next() {
            Heard::Line(Line::Text(line)) => rpc::read(&line).expect("a message"),
            other => panic!("{other:?} is no message"),
        }
    }

    fn call(&self, id: u64, method: &str, params: Value) -> Value {
        assert!(self.process.send(rpc::call(id, method, &params)));
        loop {
            if let Incoming::Answer {
                id: answered,
                result,
            } = self.message()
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
    assert_eq!(
        fake.call(0, "initialize", json!({"protocol": 1})),
        json!({"protocol": 1})
    );
    assert!(fake.process.send(rpc::call(
        1,
        "view/open",
        &json!({"view": "v", "instance": "v1"})
    )));
    assert!(
        matches!(fake.message(), Incoming::Notice { method, params } if method == "notify" && params["message"] == "hi")
    );
    assert!(matches!(fake.message(), Incoming::Call { method, .. } if method == "host/thing"));
    let Incoming::Answer {
        id: 1,
        result: Ok(opened),
    } = fake.message()
    else {
        panic!("view/open's answer");
    };
    assert_eq!(
        tree(&opened),
        Node::Text {
            text: "hello".into(),
            style: crate::ext::tree::Style::Plain
        }
    );
    let values = json!({"instance": "v1", "action": "go", "values": {"q": "a", "$value": "3"}});
    let acted = fake.call(2, "view/action", values);
    assert_eq!(tree(&acted), Node::Json(json!({"q": "a", "$value": "3"})));
    fake.process.stop(Duration::from_secs(5));
    assert!(
        matches!(fake.next(), Heard::Gone(why) if why.contains("exit")),
        "a closed input ends it"
    );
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
}

fn fake_deaf() -> Fake {
    fake("deaf", "trap '' HUP\nwhile :; do sleep 1; done\n")
}

#[test]
fn a_program_resolves_by_path_folder_or_search() {
    let temp = Temp::new("resolve");
    std::fs::write(temp.0.join("tool"), "").expect("a file");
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
}
