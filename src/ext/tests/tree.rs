//! Every widget read, and those that do not read.

use serde_json::json;

use crate::ext::{
    index::walk,
    tree::{Kind, Node, Pager, Style, Variant, parse},
};

#[test]
fn every_widget_reads() {
    let tree = json!({"type": "column", "children": [
        {"type": "row", "children": [
            {"type": "input", "id": "q", "label": "Query", "value": "a", "placeholder": "p", "kind": "date", "submit": "search"},
            {"type": "select", "id": "env", "value": "dev", "options": [{"value": "dev", "label": "Dev"}, {"value": "prd"}], "action": "env"},
            {"type": "button", "label": "Go", "action": "removePayload:3", "variant": "danger", "confirm": "Sure?", "value": "3"}
        ]},
        {"type": "text", "text": "Hello", "style": "title"},
        {"type": "split", "ratio": 0.4,
            "left": {"type": "table", "id": "rows", "columns": [{"key": "t", "label": "Time", "width": 120, "mono": true}, {"key": "m"}],
                     "rows": [{"key": "r1", "cells": {"t": "10:00", "m": 3}}], "selected": "r1", "rowAction": "open", "empty": "None"},
            "right": {"type": "json", "value": {"a": [1, 2]}}},
        {"type": "pager", "page": 2, "pageSize": 50, "total": 120, "action": "page"},
        {"type": "loading"}
    ]});
    let Node::Column(parts) = parse(&tree) else {
        panic!("a column");
    };
    let Node::Row(fields) = &parts[0] else {
        panic!("a row");
    };
    assert!(
        matches!(&fields[0], Node::Input { id, kind: Kind::Date, submit: Some(s), .. } if id == "q" && s == "search")
    );
    assert!(
        matches!(&fields[1], Node::Select { options, .. } if options[1] == ("prd".into(), "prd".into()))
    );
    assert!(
        matches!(&fields[2], Node::Button { variant: Variant::Danger, value: Some(v), confirm: Some(_), action, .. } if v == "3" && action == "removePayload:3")
    );
    assert_eq!(
        parts[1],
        Node::Text {
            text: "Hello".into(),
            style: Style::Title
        }
    );
    let Node::Split { left, right, ratio } = &parts[2] else {
        panic!("a split");
    };
    assert_eq!(*ratio, 0.4);
    let Node::Table(table) = left.as_ref() else {
        panic!("a table");
    };
    assert_eq!(
        (table.columns[0].width, table.columns[0].mono),
        (Some(120.0), true)
    );
    assert_eq!(table.rows[0].cells["m"], json!(3));
    assert_eq!(table.action.as_deref(), Some("open"));
    assert_eq!(
        **right,
        Node::Json(crate::ext::tree::Json::new(&json!({"a": [1, 2]})))
    );
    assert_eq!(
        parts[3],
        Node::Pager(Pager {
            page: 2,
            size: 50,
            total: Some(120),
            more: false,
            action: "page".into()
        })
    );
    assert_eq!(parts[4], Node::Loading(None));
    let (parsed, mut seen) = (parse(&tree), Vec::new());
    walk(&parsed, "r".into(), &mut seen);
    let paths: Vec<&str> = seen.iter().map(|(path, _)| path.as_str()).collect();
    assert!(paths.contains(&"r.2.l") && paths.contains(&"r.0.2"));
}

#[test]
fn a_widget_that_does_not_read_becomes_an_error_in_its_place() {
    let error = |value: serde_json::Value| match parse(&value) {
        Node::Error(why) => why,
        other => panic!("{other:?} is no error"),
    };
    assert!(error(json!({"type": "chart"})).contains("no widget is called \"chart\""));
    assert!(error(json!({"text": "a"})).contains("no type"));
    assert!(error(json!("a")).contains("no object"));
    assert!(error(json!({"type": "text"})).contains("text is missing"));
    assert!(error(json!({"type": "text", "text": "a", "style": "loud"})).contains("style"));
    assert!(error(json!({"type": "button", "label": "a"})).contains("action is missing"));
    assert!(
        error(json!({"type": "button", "label": "a", "action": "x".repeat(257)})).contains("256")
    );
    assert!(error(json!({"type": "select", "id": "s", "options": []})).contains("no option"));
    assert!(error(json!({"type": "table", "id": "t", "columns": []})).contains("no column"));
    assert!(
        error(json!({"type": "pager", "page": 1, "pageSize": 0, "action": "p"}))
            .contains("pageSize")
    );
    assert!(
        error(json!({"type": "split", "left": {"type": "loading"}})).contains("right is missing")
    );
    assert!(error(json!({"type": "input", "id": "i", "kind": "colour"})).contains("kind"));
    let kept = parse(
        &json!({"type": "column", "children": [{"type": "nope"}, {"type": "text", "text": "ok"}]}),
    );
    let Node::Column(parts) = kept else {
        panic!("a column");
    };
    assert!(
        matches!(parts[0], Node::Error(_)),
        "the bad widget alone fails"
    );
    assert_eq!(
        parts[1],
        Node::Text {
            text: "ok".into(),
            style: Style::Plain
        }
    );
    let mut deep = json!({"type": "loading"});
    for _ in 0..70 {
        deep = json!({"type": "column", "children": [deep]});
    }
    let mut seen = Vec::new();
    let parsed = parse(&deep);
    walk(&parsed, "r".into(), &mut seen);
    assert!(
        seen.iter()
            .any(|(_, node)| matches!(node, Node::Error(why) if why.contains("nests")))
    );
}
