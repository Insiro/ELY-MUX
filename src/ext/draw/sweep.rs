//! An unknown progress's sweep in an entity of its own, stepped ten times a second while it runs.

use std::time::Duration;

use ely_gpui_component::theme::ActiveTheme;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, relative};

/// How often the sweep steps.
const STEP: Duration = Duration::from_millis(100);

/// How many steps it takes across its lane.
const ACROSS: u32 = 16;

#[derive(Default)]
pub struct Sweep {
    tick: u32,
    task: Option<Task<()>>,
}

impl Sweep {
    /// Steps while `on`; stopped, it holds still mid-lane.
    pub fn run(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            if self.task.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.task.is_some() {
            return;
        }
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                let stepped = this.update(cx, |this, cx| {
                    this.tick = this.tick.wrapping_add(1);
                    cx.notify();
                });
                if stepped.is_err() {
                    return;
                }
            }
        }));
    }
}

impl Render for Sweep {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let left = match self.task {
            Some(_) => -0.3 + 1.3 * (self.tick % ACROSS) as f32 / ACROSS as f32,
            None => 0.35,
        };
        let sweep = div()
            .absolute()
            .top_0()
            .h_full()
            .w(relative(0.3))
            .left(relative(left))
            .rounded_full()
            .bg(theme.colors.fg);
        div()
            .relative()
            .w_full()
            .h(theme.progress_thickness())
            .rounded_full()
            .overflow_hidden()
            .bg(theme.colors.border)
            .child(sweep)
    }
}
