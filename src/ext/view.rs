//! An extension's view in a tab: opened when first shown, its fields kept across trees, its actions sent.

use std::collections::HashMap;

use ely_gpui_component::{forms::InputEvent, forms::TextInput, primitives::Severity};
use gpui::{AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, Window};
use serde_json::{Map, Value, json};

use super::tree::{self, Kind, Node};

/// Where the view stands.
pub enum Phase {
    /// Restored, not shown yet: nothing has started.
    Idle,
    Loading,
    Shown(Node),
    Failed(String),
}

/// What the view tells its tab.
pub enum ExtEvent {
    /// Its title or state changed.
    Changed,
}

/// One opened view of extension `ext`.
pub struct ExtView {
    pub ext: String,
    pub view: String,
    pub label: String,
    pub(super) instance: Option<String>,
    pub(super) phase: Phase,
    /// Actions under way, which run side by side.
    pub(super) busy: usize,
    /// Counts opens, so an answer to an instance closed since passes by.
    serial: u64,
    /// The tree was replaced, so its values go into the fields at the next draw.
    fresh: bool,
    pub(super) inputs: HashMap<String, Entity<TextInput>>,
    pub(super) searches: HashMap<String, Entity<TextInput>>,
    pub(super) selects: HashMap<String, String>,
    pub(super) tables: HashMap<String, String>,
    submits: HashMap<String, String>,
    /// A button's question waiting, and the button.
    pub(super) confirm: Option<(String, Pressed)>,
    pub(super) banner: Option<(Severity, String)>,
    visible: bool,
    focus: FocusHandle,
}

impl EventEmitter<ExtEvent> for ExtView {}

impl Focusable for ExtView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExtView {
    /// View `view` of extension `ext`, which opens once shown.
    pub fn new(ext: String, view: String, label: String, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(instance) = this.instance.take() {
                super::close(&instance, cx);
            }
        })
        .detach();
        Self {
            ext,
            view,
            label,
            instance: None,
            phase: Phase::Idle,
            busy: 0,
            serial: 0,
            fresh: false,
            inputs: HashMap::new(),
            searches: HashMap::new(),
            selects: HashMap::new(),
            tables: HashMap::new(),
            submits: HashMap::new(),
            confirm: None,
            banner: None,
            visible: false,
            focus: cx.focus_handle(),
        }
    }

    /// Shown, an idle view opens; hidden, it keeps what it shows.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible && matches!(self.phase, Phase::Idle) {
            self.open(cx);
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.phase, Phase::Failed(_))
    }

    /// Asks the extension for the view, starting it if it does not run.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if super::find(&self.ext, cx).is_none() {
            log::warn!(
                "ext: {} is not installed; view {} stays shut",
                self.ext,
                self.view
            );
            self.phase = Phase::Failed(
                ely_gpui_component::i18n::text(cx, "et.ext.missing", &[("id", &self.ext)]).into(),
            );
            return cx.notify();
        }
        let instance = match self.instance.clone() {
            Some(instance) => instance,
            None => {
                let instance = super::enlist(&self.ext, cx.entity().downgrade(), cx);
                self.instance = Some(instance.clone());
                instance
            }
        };
        log::info!("ext: {} opens view {} as {instance}", self.ext, self.view);
        self.phase = Phase::Loading;
        self.banner = None;
        self.serial += 1;
        let serial = self.serial;
        let asked = super::call(
            &self.ext,
            "view/open",
            &json!({"view": self.view, "instance": instance}),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = asked
                .await
                .unwrap_or_else(|_| Err("the call was dropped".into()));
            let _ = this.update(cx, |this, cx| {
                if this.serial != serial {
                    return;
                }
                match answer {
                    Ok(Value::Null) => this.fail("its view/open gave no tree".into(), cx),
                    Ok(tree) => this.replace(&tree, cx),
                    Err(why) => this.fail(why, cx),
                }
            });
        })
        .detach();
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// Closes the instance and opens the view afresh.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(instance) = self.instance.take() {
            super::close(&instance, cx);
        }
        self.open(cx);
    }

    fn fail(&mut self, why: String, cx: &mut Context<Self>) {
        log::warn!("ext: {}'s view {} failed: {why}", self.ext, self.view);
        self.phase = Phase::Failed(why);
        self.busy = 0;
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// The extension ended: an open view shows why, with Retry.
    pub fn crashed(&mut self, why: &str, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Idle) {
            self.fail(why.to_string(), cx);
        }
    }

    /// A message of the extension's, over the view until dismissed.
    pub fn tell(&mut self, level: &str, message: &str, cx: &mut Context<Self>) {
        let severity = match level {
            "error" => Severity::Danger,
            "warn" => Severity::Warning,
            _ => Severity::Info,
        };
        self.banner = Some((severity, message.to_string()));
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.banner = None;
        cx.notify();
    }

    /// Shows `tree` in place of what showed.
    pub fn replace(&mut self, tree: &Value, cx: &mut Context<Self>) {
        let node = tree::parse(tree);
        self.submits.clear();
        let mut seen = Vec::new();
        walk(&node, "r".into(), &mut seen);
        for (_, node) in seen {
            match node {
                Node::Input {
                    id,
                    submit: Some(action),
                    ..
                } => {
                    self.submits.insert(id.clone(), action.clone());
                }
                Node::Select {
                    id,
                    value: Some(value),
                    ..
                } => {
                    self.selects.insert(id.clone(), value.clone());
                }
                Node::Table(table) => match &table.selected {
                    Some(key) => {
                        self.tables.insert(table.id.clone(), key.clone());
                    }
                    None => {
                        self.tables.remove(&table.id);
                    }
                },
                _ => {}
            }
        }
        self.phase = Phase::Shown(node);
        self.fresh = true;
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// Makes the fields the tree holds, and gives them the tree's values once after each replace.
    pub(super) fn fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Shown(node) = &self.phase else {
            return;
        };
        let mut seen = Vec::new();
        walk(node, "r".into(), &mut seen);
        let mut made = Vec::new();
        for (path, node) in seen {
            match node {
                Node::Input {
                    id,
                    value,
                    placeholder,
                    kind,
                    ..
                } => {
                    let input = self.inputs.entry(id.clone()).or_insert_with(|| {
                        made.push(id.clone());
                        cx.new(|cx| match kind {
                            Kind::Number => TextInput::new(window, cx)
                                .filter(|c| c.is_ascii_digit() || matches!(c, '-' | '.')),
                            _ => TextInput::new(window, cx),
                        })
                    });
                    let hint = placeholder
                        .clone()
                        .unwrap_or_else(|| hint(*kind).to_string());
                    let value = value.clone().filter(|_| self.fresh);
                    input.update(cx, |input, cx| {
                        if input.placeholder_text().as_ref() != hint {
                            input.set_placeholder(hint, cx);
                        }
                        if let Some(value) = value.filter(|value| value != input.text()) {
                            input.set_text(value, cx);
                        }
                    });
                }
                Node::Json(_) if !self.searches.contains_key(&path) => {
                    let search = cx.new(|cx| TextInput::new(window, cx));
                    cx.observe(&search, |_, _, cx| cx.notify()).detach();
                    self.searches.insert(path, search);
                }
                _ => {}
            }
        }
        self.fresh = false;
        for id in made {
            let input = self.inputs[&id].clone();
            cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                if *event == InputEvent::Submit
                    && let Some(action) = this.submits.get(&id).cloned()
                {
                    this.act(&action, Vec::new(), cx);
                }
            })
            .detach();
        }
    }

    /// Every field's value by its id: inputs' text, selects' choice, tables' selected row.
    fn values(&self, cx: &gpui::App) -> Map<String, Value> {
        let mut values = Map::new();
        let Phase::Shown(node) = &self.phase else {
            return values;
        };
        let mut seen = Vec::new();
        walk(node, "r".into(), &mut seen);
        for (_, node) in seen {
            match node {
                Node::Input { id, value, .. } => {
                    let text = match self.inputs.get(id) {
                        Some(input) => input.read(cx).text().to_string(),
                        None => value.clone().unwrap_or_default(),
                    };
                    values.insert(id.clone(), Value::String(text));
                }
                Node::Select { id, value, .. } => {
                    let chosen = self.selects.get(id).or(value.as_ref());
                    values.insert(
                        id.clone(),
                        chosen.map_or(Value::Null, |c| Value::String(c.clone())),
                    );
                }
                Node::Table(table) => {
                    let selected = self.tables.get(&table.id);
                    values.insert(
                        table.id.clone(),
                        selected.map_or(Value::Null, |key| Value::String(key.clone())),
                    );
                }
                _ => {}
            }
        }
        values
    }

    /// Sends `action` with every value, `extra` over them; a tree answered replaces the view, answers applied as they arrive.
    pub fn act(&mut self, action: &str, extra: Vec<(String, Value)>, cx: &mut Context<Self>) {
        let Some(instance) = self
            .instance
            .clone()
            .filter(|_| matches!(self.phase, Phase::Shown(_)))
        else {
            return log::debug!("ext: action {action} waits for no shown view");
        };
        let mut values = self.values(cx);
        values.extend(extra);
        log::info!("ext: {}'s view {} acts: {action}", self.ext, self.view);
        self.busy += 1;
        let serial = self.serial;
        let params = json!({"instance": instance, "action": action, "values": values});
        let asked = super::call(&self.ext, "view/action", &params, cx);
        cx.spawn(async move |this, cx| {
            let answer = asked
                .await
                .unwrap_or_else(|_| Err("the call was dropped".into()));
            let _ = this.update(cx, |this, cx| {
                if this.serial != serial || this.failed() {
                    return;
                }
                this.busy = this.busy.saturating_sub(1);
                match answer {
                    Ok(Value::Null) => cx.notify(),
                    Ok(tree) => this.replace(&tree, cx),
                    Err(why) => {
                        log::warn!("ext: {}'s action failed: {why}", this.ext);
                        this.tell("error", &why, cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A select's new choice, sent when it names an action.
    pub(super) fn choose(
        &mut self,
        id: &str,
        value: &str,
        action: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.selects.insert(id.to_string(), value.to_string());
        match action {
            Some(action) => self.act(action, Vec::new(), cx),
            None => cx.notify(),
        }
    }

    /// A table's row pressed: selected at once, and sent when the table names an action.
    pub(super) fn press_row(
        &mut self,
        table: &str,
        key: &str,
        action: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.tables.insert(table.to_string(), key.to_string());
        match action {
            Some(action) => self.act(
                action,
                vec![(table.to_string(), Value::String(key.to_string()))],
                cx,
            ),
            None => cx.notify(),
        }
    }

    /// A button pressed: its question first when it asks one; its value goes as `$value`.
    pub(super) fn press(&mut self, button: Pressed, cx: &mut Context<Self>) {
        match button.confirm.clone() {
            Some(message) => {
                self.confirm = Some((message, button));
                cx.notify();
            }
            None => self.send(&button, cx),
        }
    }

    /// Sends what `button` asks.
    pub(super) fn send(&mut self, button: &Pressed, cx: &mut Context<Self>) {
        let extra = (button.value.clone()).map(|value| (VALUE.to_string(), Value::String(value)));
        self.act(&button.action, extra.into_iter().collect(), cx);
    }
}

/// The key a button's value goes under.
pub const VALUE: &str = "$value";

/// A button as pressed: its action, value, question and whether it destroys.
#[derive(Clone)]
pub struct Pressed {
    pub action: String,
    pub value: Option<String>,
    pub confirm: Option<String>,
    pub danger: bool,
}

/// What a field of `kind` shows while empty.
fn hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::Number => "",
        Kind::Date => "YYYY-MM-DD",
        Kind::DateTime => "YYYY-MM-DD HH:MM:SS",
    }
}

/// Every node under `node` with its path, in drawing order, itself first.
pub fn walk<'a>(node: &'a Node, path: String, seen: &mut Vec<(String, &'a Node)>) {
    seen.push((path.clone(), node));
    match node {
        Node::Column(children) | Node::Row(children) => {
            for (at, child) in children.iter().enumerate() {
                walk(child, format!("{path}.{at}"), seen);
            }
        }
        Node::Split { left, right, .. } => {
            walk(left, format!("{path}.l"), seen);
            walk(right, format!("{path}.r"), seen);
        }
        _ => {}
    }
}
