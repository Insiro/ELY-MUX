//! An extension's view in a tab: opened when first shown, its fields kept across trees, its actions sent.

use std::collections::{HashMap, HashSet};

use ely_gpui_component::{
    forms::{InputEvent, TextInput},
    i18n::text,
    primitives::Severity,
    theme::Theme,
};
use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, UniformListScrollHandle,
    Window,
};
use serde_json::{Map, Value, json};

use super::{
    draw::Sweep,
    heard::{Reply, short},
    index::Index,
    json::JsonPane,
    tree::{Confirm, Kind, Node},
};

pub mod held;
mod widgets;

use held::Held;

/// Where the view stands.
pub enum Phase {
    /// Restored, not shown yet: nothing has started.
    Idle,
    Loading,
    Shown(Node),
    /// Why it failed, and whether Retry may help.
    Failed(String, bool),
    /// Its extension is turned off; Enable opens it.
    Disabled,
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
    index: Index,
    pub(super) inputs: HashMap<String, (Kind, Entity<TextInput>)>,
    pub(super) panes: HashMap<String, Entity<JsonPane>>,
    pub(super) held: Held,
    pub(super) logs: HashMap<String, UniformListScrollHandle>,
    /// A button waiting on its question.
    pub(super) confirm: Option<Pressed>,
    /// The field a typed question asks into.
    pub(super) typed: Option<Entity<TextInput>>,
    /// Each unknown progress's sweep by its path, stepping only while it shows.
    pub(super) sweeps: HashMap<String, Entity<Sweep>>,
    /// The system's file chooser is open.
    choosing: bool,
    visible: bool,
    pub(super) banner: Option<(Severity, String)>,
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
                super::close(&instance, true, cx);
            }
        })
        .detach();
        // Reduced motion may change while it shows.
        cx.observe_global::<Theme>(|this, cx| this.step(cx))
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
            index: Index::default(),
            inputs: HashMap::new(),
            panes: HashMap::new(),
            held: Held::default(),
            logs: HashMap::new(),
            confirm: None,
            typed: None,
            sweeps: HashMap::new(),
            choosing: false,
            visible: false,
            banner: None,
            focus: cx.focus_handle(),
        }
    }

    /// Shown, an idle view opens; hidden, it keeps what it shows.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.step(cx);
        if visible && matches!(self.phase, Phase::Idle) {
            self.open(cx);
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.phase, Phase::Failed(..))
    }

    /// Asks the extension for the view, starting it if it does not run; before the manifests are read, it waits for them.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.busy = 0;
        self.banner = None;
        if !super::discovered(cx) {
            self.set_phase(Phase::Loading, cx);
            super::wait_for_list(cx.entity().downgrade(), cx);
            return cx.notify();
        }
        if super::find(&self.ext, cx).is_none() {
            log::warn!(
                "ext: {} is not installed; view {} stays shut",
                self.ext,
                self.view
            );
            let why = text(cx, "et.ext.missing", &[("id", &self.ext)]).to_string();
            self.set_phase(Phase::Failed(why, false), cx);
            cx.emit(ExtEvent::Changed);
            return cx.notify();
        }
        if !super::control::enabled(&self.ext, cx) {
            log::info!("ext: {} is disabled; view {} waits", self.ext, self.view);
            return self.disable(cx);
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
        self.set_phase(Phase::Loading, cx);
        self.serial += 1;
        let serial = self.serial;
        let params = json!({"view": self.view, "instance": instance});
        let asked = super::call(&self.ext, "view/open", &params, cx);
        cx.spawn(async move |this, cx| {
            let answer = asked
                .await
                .unwrap_or_else(|_| Err("the call was dropped".into()));
            let _ = this.update(cx, |this, cx| {
                if this.serial != serial {
                    return;
                }
                match answer {
                    Ok(Reply {
                        tree: Some(tree), ..
                    }) => this.replace(tree, cx),
                    Ok(_) => this.fail("its view/open gave no tree".into(), cx),
                    Err(why) => this.fail(why, cx),
                }
            });
        })
        .detach();
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// Its extension turned off: the instance closes and the view waits to be enabled.
    pub fn disable(&mut self, cx: &mut Context<Self>) {
        if let Some(instance) = self.instance.take() {
            super::close(&instance, true, cx);
        }
        self.serial += 1;
        self.busy = 0;
        self.set_phase(Phase::Disabled, cx);
        super::wait_for_list(cx.entity().downgrade(), cx);
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// Closes the instance and opens the view afresh.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(instance) = self.instance.take() {
            super::close(&instance, false, cx);
        }
        self.open(cx);
    }

    fn fail(&mut self, why: String, cx: &mut Context<Self>) {
        log::warn!(
            "ext: {}'s view {} failed: {}",
            self.ext,
            self.view,
            short(&why)
        );
        self.set_phase(Phase::Failed(why, true), cx);
        self.busy = 0;
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// The extension ended: an open view shows why, with Retry.
    pub fn crashed(&mut self, why: &str, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Idle | Phase::Disabled) {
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

    /// Every phase change goes here, so the sweeps follow it.
    fn set_phase(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        self.step(cx);
    }

    /// Shows `node` in place of what showed; fields gone from it are dropped.
    pub fn replace(&mut self, node: Node, cx: &mut Context<Self>) {
        let index = Index::of(&node);
        self.held.carry(&index);
        let inputs: HashSet<&str> = index.inputs.iter().map(|field| field.id.as_str()).collect();
        self.inputs.retain(|id, _| inputs.contains(id.as_str()));
        let jsons: HashSet<&str> = index.jsons.iter().map(|(path, _)| path.as_str()).collect();
        self.panes.retain(|path, _| jsons.contains(path.as_str()));
        let logs: HashSet<&str> = index.logs.iter().map(|(path, _)| path.as_str()).collect();
        self.logs.retain(|path, _| logs.contains(path.as_str()));
        self.sweeps.retain(|path, _| index.sweeps.contains(path));
        for path in &index.sweeps {
            (self.sweeps.entry(path.clone())).or_insert_with(|| cx.new(|_| Sweep::default()));
        }
        self.index = index;
        self.fresh = true;
        self.set_phase(Phase::Shown(node), cx);
        cx.emit(ExtEvent::Changed);
        cx.notify();
    }

    /// Makes the fields the tree holds, and gives them the tree's values once after each replace.
    pub(super) fn fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.fresh {
            return;
        }
        self.fresh = false;
        let mut made = Vec::new();
        for field in &self.index.inputs {
            let old = (self.inputs.get(&field.id))
                .filter(|(kind, _)| *kind == field.kind)
                .map(|(_, input)| input.clone());
            let kept = old
                .clone()
                .filter(|input| input.read(cx).rows().map_or(0, |(least, _)| least) == field.rows);
            let input = match kept {
                Some(input) => input,
                None => {
                    let input = cx.new(|cx| match field.kind {
                        Kind::Number => TextInput::new(window, cx)
                            .filter(|c| c.is_ascii_digit() || matches!(c, '-' | '.')),
                        Kind::Textarea => {
                            TextInput::new(window, cx).multi_line(field.rows, field.rows)
                        }
                        _ => TextInput::new(window, cx),
                    });
                    // A textarea of new rows keeps what was typed.
                    if let Some(old) = old {
                        let typed = old.read(cx).text().to_string();
                        input.update(cx, |input, cx| input.set_text(typed, cx));
                    }
                    made.push((field.id.clone(), input.clone()));
                    self.inputs
                        .insert(field.id.clone(), (field.kind, input.clone()));
                    input
                }
            };
            let hint = (field.placeholder.clone()).unwrap_or_else(|| hint(field.kind).to_string());
            let value = field.value.clone();
            input.update(cx, |input, cx| {
                if input.placeholder_text().as_ref() != hint {
                    input.set_placeholder(hint, cx);
                }
                if let Some(value) = value.filter(|value| value != input.text()) {
                    input.set_text(value, cx);
                }
            });
        }
        for (path, json) in &self.index.jsons {
            match self.panes.get(path) {
                Some(pane) => pane.update(cx, |pane, cx| pane.set(json.clone(), cx)),
                None => {
                    let pane = cx.new(|cx| JsonPane::new(json.clone(), window, cx));
                    self.panes.insert(path.clone(), pane);
                }
            }
        }
        for (path, follow) in &self.index.logs {
            let handle = self.logs.entry(path.clone()).or_default();
            if *follow {
                handle.scroll_to_bottom();
            }
        }
        for (id, input) in made {
            cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                let submit = this.index.inputs.iter().find(|field| field.id == id);
                if *event == InputEvent::Submit
                    && let Some(action) = submit.and_then(|field| field.submit.clone())
                {
                    this.act(&action, Vec::new(), cx);
                }
            })
            .detach();
        }
    }

    /// Every field's value by its id.
    fn values(&self, cx: &gpui::App) -> Map<String, Value> {
        held::values(&self.index, &self.held, |id| {
            (self.inputs.get(id)).map(|(_, input)| input.read(cx).text().to_string())
        })
    }

    /// Sends `action` with every value, `extra` over them; a tree answered replaces the view, answers applied as they arrive.
    pub fn act(&mut self, action: &str, extra: Vec<(String, Value)>, cx: &mut Context<Self>) {
        self.act_undo(action, extra, None, cx);
    }

    /// As `act`; an answer that is no tree drops the toggle cell `undo` drew changed.
    pub(super) fn act_undo(
        &mut self,
        action: &str,
        extra: Vec<(String, Value)>,
        undo: Option<(String, String, String)>,
        cx: &mut Context<Self>,
    ) {
        let shown = matches!(self.phase, Phase::Shown(_));
        let Some(instance) = self.instance.clone().filter(|_| shown) else {
            return log::debug!("ext: an action waits for no shown view");
        };
        let mut values = self.values(cx);
        values.extend(extra);
        log::info!(
            "ext: {}'s view {} acts, {} characters named",
            self.ext,
            self.view,
            action.chars().count()
        );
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
                let tree = matches!(answer, Ok(Reply { tree: Some(_), .. }));
                if let Some(cell) = undo.filter(|_| !tree) {
                    this.held.cells.remove(&cell);
                }
                match answer {
                    Ok(Reply {
                        tree: Some(tree), ..
                    }) => this.replace(tree, cx),
                    Ok(Reply {
                        value: Value::Null, ..
                    }) => cx.notify(),
                    Ok(_) => this.tell("error", "the action's answer is no tree", cx),
                    Err(why) => {
                        log::warn!("ext: {}'s action failed: {}", this.ext, short(&why));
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
        self.held.selects.insert(id.to_string(), value.to_string());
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
        let multi = (self.index.tables.iter()).any(|picked| picked.id == table && picked.multi);
        let selected = self.held.tables.entry(table.to_string()).or_default();
        if multi {
            held::flip(selected, key);
        } else {
            *selected = vec![key.to_string()];
        }
        match action {
            Some(action) => self.act(action, Vec::new(), cx),
            None => cx.notify(),
        }
    }

    /// A button pressed: its question first when it asks one; its value goes as `$value`.
    pub(super) fn press(&mut self, button: Pressed, cx: &mut Context<Self>) {
        match button.confirm {
            Some(_) => {
                self.typed = None;
                self.confirm = Some(button);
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
    pub confirm: Option<Confirm>,
    pub danger: bool,
}

/// What a field of `kind` shows while empty.
fn hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::Number | Kind::Textarea | Kind::File => "",
        Kind::Date => "YYYY-MM-DD",
        Kind::DateTime => "YYYY-MM-DD HH:MM:SS",
    }
}
