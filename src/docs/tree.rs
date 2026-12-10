//! JSON, YAML and XML as a tree that fills its tab, as Ely's viewers draw them, whose tree stops at a list's 280 px.

use ely_gpui_component::{
    devtools::{Datum, Unread, XmlElement, XmlNode, read_json, read_xml, read_yaml},
    feedback::InlineMessage,
    forms::{Input, TextInput},
    i18n::text,
    lists::{Tree, TreeNode},
    primitives::{Icon, IconName, Severity},
    theme::{ActiveTheme, IconSize, TextSize},
};
use gpui::{
    AnyElement, App, ClipboardItem, ElementId, Entity, IntoElement, ParentElement, SharedString,
    Styled, Window, div,
};

/// A scalar as a row shows it.
fn preview(datum: &Datum) -> SharedString {
    match datum {
        Datum::Null => "null".into(),
        Datum::Bool(on) => on.to_string().into(),
        Datum::Number(number) => number.clone(),
        Datum::Text(text) => format!("\"{text}\"").into(),
        Datum::List(items) => format!("[{}]", items.len()).into(),
        Datum::Map(entries) => format!("{{{}}}", entries.len()).into(),
    }
}

/// The path to a key under `path`, in JSONPath.
fn keyed(path: &str, key: &str) -> String {
    let plain = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_');
    if plain {
        format!("{path}.{key}")
    } else {
        format!("{path}[\"{key}\"]")
    }
}

fn children<'a>(datum: &'a Datum, path: &str) -> Vec<(SharedString, String, &'a Datum)> {
    match datum {
        Datum::Map(entries) => entries
            .iter()
            .map(|(key, value)| (key.clone(), keyed(path, key), value))
            .collect(),
        Datum::List(items) => items
            .iter()
            .enumerate()
            .map(|(ix, item)| (format!("[{ix}]").into(), format!("{path}[{ix}]"), item))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a key or a value at or under `datum` holds `query`.
fn holds(label: &str, datum: &Datum, query: &str) -> bool {
    label.to_lowercase().contains(query)
        || match datum {
            Datum::Map(_) | Datum::List(_) => children(datum, "")
                .iter()
                .any(|(label, _, child)| holds(label, child, query)),
            scalar => preview(scalar).to_lowercase().contains(query),
        }
}

/// Rows under `datum`, keyed by path; with a query only those that hold it or lead to it, each kept listed in `open`.
pub(super) fn nodes(
    datum: &Datum,
    path: &str,
    query: &str,
    open: &mut Vec<SharedString>,
) -> Vec<TreeNode> {
    children(datum, path)
        .into_iter()
        .filter(|(label, _, child)| query.is_empty() || holds(label, child, query))
        .map(|(label, path, child)| {
            let node = TreeNode::new(path.clone(), label.clone()).note(preview(child));
            match child {
                Datum::Map(_) | Datum::List(_) => {
                    let whole = label.to_lowercase().contains(query);
                    if !query.is_empty() {
                        open.push(path.clone().into());
                    }
                    node.children(nodes(child, &path, if whole { "" } else { query }, open))
                }
                _ => node,
            }
        })
        .collect()
}

/// Rows for what `element` holds, each element's path listed in `open`.
fn xml_nodes(element: &XmlElement, path: &str, open: &mut Vec<SharedString>) -> Vec<TreeNode> {
    let mut counts: Vec<(SharedString, usize)> = Vec::new();
    let mut texts = 0;
    element
        .children
        .iter()
        .map(|child| match child {
            XmlNode::Text(text) => {
                texts += 1;
                TreeNode::new(format!("{path}/text()[{texts}]"), text.clone())
            }
            XmlNode::Element(child) => {
                let seen = match counts.iter_mut().find(|(name, _)| *name == child.name) {
                    Some((_, count)) => {
                        *count += 1;
                        *count
                    }
                    None => {
                        counts.push((child.name.clone(), 1));
                        1
                    }
                };
                let here = format!("{path}/{}[{seen}]", child.name);
                open.push(here.clone().into());
                let attributes: Vec<String> = child
                    .attributes
                    .iter()
                    .map(|(key, value)| format!("{key}=\"{value}\""))
                    .collect();
                TreeNode::new(here.clone(), format!("<{}>", child.name))
                    .note(attributes.join(" "))
                    .children(xml_nodes(child, &here, open))
            }
        })
        .collect()
}

/// The path last copied, shown under the tree.
#[derive(Default)]
struct Copied(Option<SharedString>);

/// A column of the find field, if any, the tree filling what is left, and the copied path.
fn column(
    id: ElementId,
    search: Option<&Entity<TextInput>>,
    tree: Result<(TreeNode, Vec<SharedString>), Unread>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let copied = window.use_keyed_state((id.clone(), "copied"), cx, |_, _| Copied::default());
    let body = match tree {
        Err(unread) => InlineMessage::new(Severity::Danger, unread.to_string()).into_any_element(),
        Ok((root, open)) => {
            let copy = copied.clone();
            let tree = Tree::new((id, "tree"), [root])
                .open(open)
                .on_activate(move |path, _, cx| {
                    log::info!("docs: copied {path}");
                    cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
                    copy.update(cx, |copied, cx| {
                        copied.0 = Some(path.clone());
                        cx.notify();
                    });
                })
                .size_full();
            div().flex_1().min_h_0().child(tree).into_any_element()
        }
    };
    let theme = cx.theme();
    let (size, color) = (theme.text_size(TextSize::Xs), theme.colors.fg_subtle);
    let note = copied.read(cx).0.clone().map(|path| {
        div().text_size(size).text_color(color).child(text(
            cx,
            "et.doc.path_copied",
            &[("path", &path)],
        ))
    });
    let field = search
        .map(|search| Input::new(search).prefix(Icon::new(IconName::Search).size(IconSize::Sm)));
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .children(field)
        .child(body)
        .children(note)
        .into_any_element()
}

/// JSON or YAML, as `yaml` says, read into a tree the search filters.
pub fn datum(
    id: ElementId,
    body: &str,
    yaml: bool,
    search: &Entity<TextInput>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let query = search.read(cx).text().trim().to_lowercase();
    let read = if yaml {
        read_yaml(body)
    } else {
        read_json(body)
    };
    let tree = read.map(|datum| rooted(&datum, &query));
    column(id, Some(search), tree, window, cx)
}

/// The root of `datum`'s tree, with the rows that hold `query` open.
fn rooted(datum: &Datum, query: &str) -> (TreeNode, Vec<SharedString>) {
    let mut open = vec![SharedString::from("$")];
    let rows = nodes(datum, "$", query, &mut open);
    (
        TreeNode::new("$", "$").note(preview(datum)).children(rows),
        open,
    )
}

/// A datum read already, as `datum` draws one.
pub fn read(
    id: ElementId,
    datum: &Datum,
    search: &Entity<TextInput>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let query = search.read(cx).text().trim().to_lowercase();
    column(id, Some(search), Ok(rooted(datum, &query)), window, cx)
}

/// XML read into a tree of its elements, every one open.
pub fn xml(id: ElementId, body: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let tree = read_xml(body).map(|root| {
        let path = format!("/{}", root.name);
        let mut open = vec![SharedString::from(path.clone())];
        let rows = xml_nodes(&root, &path, &mut open);
        let node = TreeNode::new(path, format!("<{}>", root.name)).children(rows);
        (node, open)
    });
    column(id, None, tree, window, cx)
}
