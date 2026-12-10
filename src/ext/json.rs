//! A JSON widget in an entity of its own: its tree read once per tree sent, its search and a copy of the whole.

use ely_gpui_component::{buttons::CopyButton, forms::TextInput};
use gpui::{
    AppContext, Context, ElementId, Entity, IntoElement, ParentElement, Render, Styled, Window, div,
};

use super::tree::Json;

pub struct JsonPane {
    json: Json,
    search: Entity<TextInput>,
}

impl JsonPane {
    pub fn new(json: Json, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(window, cx));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self { json, search }
    }

    /// Shows `json` in place of what showed, the search kept.
    pub fn set(&mut self, json: Json, cx: &mut Context<Self>) {
        if self.json != json {
            self.json = json;
            cx.notify();
        }
    }
}

impl Render for JsonPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let key = cx.entity_id().as_u64();
        let id = |part: &str| ElementId::Name(format!("ext-json{key}-{part}").into());
        let tree = crate::docs::tree::read(id("tree"), &self.json.datum, &self.search, window, cx);
        let copy = CopyButton::new(id("copy"), self.json.pretty.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex().justify_end().child(copy))
            .child(div().flex_1().min_h_0().child(tree))
    }
}
