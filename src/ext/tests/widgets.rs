//! The later widgets read, refused and gathered into an action's values.

use std::path::Path;

use serde_json::{Value, json};

use crate::ext::{
    index::Index,
    tree::{
        Confirm, Kind, Node,
        more::{LOG, typed_ok},
        parse,
    },
    view::held::{self, Held},
};

fn error(value: Value) -> String {
    match parse(&value) {
        Node::Error(why) => why,
        other => panic!("{other:?} is no error"),
    }
}

#[test]
fn each_later_widget_reads() {
    let tree = json!({"type": "column", "children": [
        {"type": "input", "id": "note", "kind": "textarea", "rows": 4, "mono": true, "submit": "save"},
        {"type": "input", "id": "sheet", "kind": "file", "accept": [".XLSX", "csv"], "action": "load"},
        {"type": "checkbox", "id": "dry", "label": "Dry run", "value": true, "action": "toggle"},
        {"type": "progress", "value": 0.25, "text": "a quarter"},
        {"type": "progress"},
        {"type": "log", "lines": ["a", "b"], "follow": true},
        {"type": "section", "title": "More", "collapsed": true, "children": [{"type": "text", "text": "in"}]},
        {"type": "tabs", "id": "tab", "value": "b", "items": [{"value": "a", "label": "A"}, {"value": "b"}], "action": "tab"},
        {"type": "button", "label": "Drop", "action": "drop", "confirm": {"message": "Drop it?", "typed": "prod", "danger": true}},
        {"type": "table", "id": "t", "multiSelect": true, "selected": ["r1"], "cellAction": "flip",
         "columns": [{"key": "on", "kind": "toggle"}, {"key": "n"}], "rows": [{"key": "r1", "cells": {"on": true}}]}
    ]});
    let Node::Column(parts) = parse(&tree) else {
        panic!("a column");
    };
    assert!(
        matches!(&parts[0], Node::Input { kind: Kind::Textarea, rows: 4, mono: true, submit: Some(s), .. } if s == "save")
    );
    assert!(
        matches!(&parts[1], Node::Input { kind: Kind::File, accept, action: Some(a), .. } if *accept == ["xlsx", "csv"] && a == "load")
    );
    assert!(
        matches!(&parts[2], Node::Checkbox { value: Some(true), label, .. } if label == "Dry run")
    );
    assert!(matches!(&parts[3], Node::Progress { value: Some(v), text: Some(_) } if *v == 0.25));
    assert!(matches!(&parts[4], Node::Progress { value: None, .. }));
    assert!(matches!(&parts[5], Node::Log(log) if log.follow && log.lines.len() == 2));
    assert!(
        matches!(&parts[6], Node::Section { collapsed: Some(true), children, .. } if children.len() == 1)
    );
    assert!(
        matches!(&parts[7], Node::Tabs { value, items, .. } if value == "b" && items[1] == ("b".into(), "b".into()))
    );
    let Node::Button { confirm, .. } = &parts[8] else {
        panic!("a button");
    };
    assert_eq!(
        *confirm,
        Some(Confirm {
            message: "Drop it?".into(),
            typed: Some("prod".into()),
            danger: true
        })
    );
    let Node::Table(table) = &parts[9] else {
        panic!("a table");
    };
    assert!(table.multi && table.columns[0].toggle && !table.columns[1].toggle);
    assert_eq!(
        (table.selected.clone(), table.cell_action.as_deref()),
        (Some(vec!["r1".to_string()]), Some("flip"))
    );
    let plain = parse(&json!({"type": "button", "label": "a", "action": "b", "confirm": "Sure?"}));
    assert!(matches!(
        plain,
        Node::Button {
            confirm: Some(Confirm {
                typed: None,
                danger: false,
                ..
            }),
            ..
        }
    ));
}

#[test]
fn a_log_keeps_its_last_lines() {
    let lines: Vec<String> = (0..LOG + 5).map(|at| at.to_string()).collect();
    let Node::Log(log) = parse(&json!({"type": "log", "lines": lines})) else {
        panic!("a log");
    };
    assert_eq!(log.lines.len(), LOG);
    assert_eq!(log.lines[0], "5");
    let Node::Log(log) = parse(&json!({"type": "log", "lines": ["a\tb\u{7f}"]})) else {
        panic!("a log");
    };
    assert_eq!(log.lines[0], "a\u{2409}b\u{2421}");
    let mut lines = vec![Value::from(1)];
    lines.extend((0..LOG).map(|_| Value::from("x")));
    let late = json!({"type": "log", "lines": lines});
    assert!(
        error(late).contains("no string"),
        "every line is checked, not only those kept"
    );
}

#[test]
fn a_later_widget_that_does_not_read_is_an_error() {
    assert!(
        error(json!({"type": "input", "id": "i", "kind": "textarea", "rows": 0})).contains("rows")
    );
    assert!(
        error(json!({"type": "input", "id": "i", "kind": "file", "accept": "csv"}))
            .contains("accept")
    );
    assert!(
        error(json!({"type": "input", "id": "i", "kind": "file", "accept": ["."]}))
            .contains("empty")
    );
    let dotted = json!({"type": "input", "id": "i", "kind": "file", "accept": ["tar.gz"]});
    assert!(error(dotted).contains("dot"));
    assert!(error(json!({"type": "checkbox", "id": "c"})).contains("label is missing"));
    assert!(
        error(json!({"type": "checkbox", "id": "c", "label": "l", "value": "yes"}))
            .contains("boolean")
    );
    assert!(error(json!({"type": "progress", "value": 1.5})).contains("0 to 1"));
    assert!(error(json!({"type": "log", "lines": [1]})).contains("no string"));
    assert!(error(json!({"type": "log"})).contains("lines"));
    assert!(error(json!({"type": "section", "children": []})).contains("title is missing"));
    assert!(
        error(json!({"type": "tabs", "id": "t", "value": "a", "items": [], "action": "a"}))
            .contains("no item")
    );
    assert!(
        error(json!({"type": "tabs", "id": "t", "value": "a", "items": [{"value": "a"}]}))
            .contains("action")
    );
    assert!(
        error(json!({"type": "button", "label": "a", "action": "b", "confirm": 3}))
            .contains("confirm")
    );
    assert!(
        error(json!({"type": "button", "label": "a", "action": "b", "confirm": {"typed": "x"}}))
            .contains("message")
    );
    assert!(
        error(json!({"type": "button", "label": "a", "action": "b", "confirm": {"message": "m", "typed": ""}}))
            .contains("empty")
    );
    let toggle = json!({"type": "table", "id": "t", "columns": [{"key": "a", "kind": "toggle"}]});
    assert!(error(toggle).contains("cellAction"));
    let kind = json!({"type": "table", "id": "t", "columns": [{"key": "a", "kind": "chart"}]});
    assert!(error(kind).contains("kind"));
    let many = json!({"type": "table", "id": "t", "selected": ["a"], "columns": [{"key": "a"}]});
    assert!(error(many).contains("selected"));
}

#[test]
fn values_gather_every_later_field() {
    let tree = parse(&json!({"type": "section", "title": "s", "children": [
        {"type": "input", "id": "note", "kind": "textarea", "value": "one\ntwo"},
        {"type": "input", "id": "sheet", "kind": "file"},
        {"type": "checkbox", "id": "dry", "label": "Dry"},
        {"type": "tabs", "id": "tab", "value": "a", "items": [{"value": "a"}, {"value": "b"}], "action": "t"},
        {"type": "table", "id": "many", "multiSelect": true, "selected": ["r1"], "columns": [{"key": "a"}],
         "rows": [{"key": "r1"}, {"key": "r2"}]},
        {"type": "table", "id": "one", "columns": [{"key": "a"}]}
    ]}));
    let index = Index::of(&tree);
    let mut held = Held::default();
    held.carry(&index);
    let values = held::values(&index, &held, |_| None);
    assert_eq!(values["note"], json!("one\ntwo"));
    assert_eq!(values["sheet"], json!(""));
    assert_eq!(values["dry"], json!(false));
    assert_eq!(values["tab"], json!("a"));
    assert_eq!(values["many"], json!(["r1"]));
    assert_eq!(values["one"], Value::Null);
    held.files.insert("sheet".into(), "/data/a.xlsx".into());
    held.checks.insert("dry".into(), true);
    held.selects.insert("tab".into(), "b".into());
    held::flip(held.tables.get_mut("many").expect("held"), "r2");
    held::flip(held.tables.get_mut("many").expect("held"), "r1");
    let values = held::values(&index, &held, |id| (id == "note").then(|| "typed".into()));
    assert_eq!(values["note"], json!("typed"));
    assert_eq!(values["sheet"], json!("/data/a.xlsx"));
    assert_eq!(values["dry"], json!(true));
    assert_eq!(values["tab"], json!("b"));
    assert_eq!(values["many"], json!(["r2"]));
    assert_eq!(
        held::cell("r1", "on", true),
        (
            "$cell".into(),
            json!({"row": "r1", "col": "on", "value": true})
        )
    );
    held.cells
        .insert(("many".into(), "r1".into(), "on".into()), true);
    held.carry(&Index::of(&parse(&json!({"type": "text", "text": "gone"}))));
    assert!(held.files.is_empty() && held.checks.is_empty() && held.cells.is_empty());
}

#[test]
fn a_table_keeps_its_choice_until_a_tree_names_one() {
    let tree = |selected: Option<Value>, rows: &[&str]| {
        let rows: Vec<Value> = rows.iter().map(|key| json!({"key": key})).collect();
        let mut table = json!({"type": "table", "id": "t", "multiSelect": true, "columns": [{"key": "a"}], "rows": rows});
        if let Some(selected) = selected {
            table["selected"] = selected;
        }
        Index::of(&parse(&table))
    };
    let mut held = Held::default();
    held.carry(&tree(Some(json!(["a", "b"])), &["a", "b"]));
    held.carry(&tree(None, &["a", "b"]));
    assert_eq!(held.tables["t"], ["a", "b"], "left out, the choice stays");
    held.carry(&tree(None, &["b"]));
    assert_eq!(held.tables["t"], ["b"], "a row gone leaves the choice");
    held.carry(&tree(Some(Value::Null), &["b"]));
    assert!(held.tables["t"].is_empty(), "null clears it");
    held.carry(&tree(Some(json!(["b"])), &["b"]));
    held.carry(&tree(Some(json!([])), &["b"]));
    assert!(held.tables["t"].is_empty(), "[] clears it");
}

#[test]
fn a_section_keeps_its_fold_until_a_tree_names_one() {
    let tree = |collapsed: Value| {
        parse(&json!({"type": "section", "title": "s", "collapsed": collapsed, "children": []}))
    };
    let mut held = Held::default();
    held.carry(&Index::of(&tree(json!(true))));
    assert_eq!(held.folded.get("r"), Some(&true));
    held.folded.insert("r".into(), false);
    held.carry(&Index::of(&tree(Value::Null)));
    assert_eq!(held.folded.get("r"), Some(&false), "the user's fold stays");
    held.carry(&Index::of(&tree(json!(true))));
    assert_eq!(held.folded.get("r"), Some(&true));
}

#[test]
fn a_typed_question_waits_for_its_text_exactly() {
    assert!(typed_ok(None, ""));
    assert!(typed_ok(Some("prod"), "prod"));
    assert!(!typed_ok(Some("prod"), "Prod"));
    assert!(!typed_ok(Some("prod"), "prod "));
    assert!(!typed_ok(Some("prod"), ""));
}

#[test]
fn a_file_is_accepted_by_its_extension() {
    let accept = vec!["xlsx".to_string(), "csv".to_string()];
    assert!(held::accepted(Path::new("/a/b.XLSX"), &accept));
    assert!(held::accepted(Path::new("/a/b.csv"), &accept));
    assert!(!held::accepted(Path::new("/a/b.txt"), &accept));
    assert!(!held::accepted(Path::new("/a/csv"), &accept));
    assert!(held::accepted(Path::new("/a/b"), &[]));
}

#[test]
fn a_section_with_an_id_keeps_its_fold_wherever_it_moves() {
    let tree = |at_end: bool| {
        let section = json!({"type": "section", "id": "more", "title": "s", "children": [{"type": "progress"}]});
        let children = if at_end {
            json!([{"type": "text", "text": "a"}, section])
        } else {
            json!([section])
        };
        Index::of(&parse(&json!({"type": "column", "children": children})))
    };
    let mut held = Held::default();
    let index = tree(false);
    held.carry(&index);
    assert_eq!(index.sweeps, ["r.0.0"]);
    assert!(!index.hidden("r.0.0", &held.folded));
    held.folded.insert("more".into(), true);
    assert!(
        index.hidden("r.0.0", &held.folded),
        "a folded section's progress does not sweep"
    );
    let moved = tree(true);
    held.carry(&moved);
    assert_eq!(held.folded.get("more"), Some(&true));
    assert!(moved.hidden("r.1.0", &held.folded) && !moved.hidden("r.10", &held.folded));
}
