//! A project dragged in the left column: the pointer picks its place among projects and groups, never above Others, a group's row or a project's middle takes it in, a release anywhere lands it.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use ely_gpui_component::theme::{ActiveTheme, Elevation, Radius};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::FluentBuilder,
};

use super::{
    Workspace,
    groups::{Entry, Placed, Spot, Target, aim, end_row, landing, settled},
};

/// A project's row on its way, by id.
struct ProjectDrag(u64);

/// What follows the pointer: the project's name.
struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .bg(theme.colors.overlay)
            .text_color(theme.colors.fg)
            .border_1()
            .border_color(theme.colors.border)
            .rounded(theme.radius(Radius::Md))
            .shadow(theme.elevation(Elevation::Floating))
            .child(self.0.clone())
    }
}

/// The project held, and where it would land.
#[derive(Clone, Copy)]
struct Held {
    id: u64,
    target: Target,
}

/// The held project, and each row's bounds and each project's head row's height from the last paint.
#[derive(Default)]
pub(in crate::workspace) struct Hold {
    held: Option<Held>,
    bounds: Rc<RefCell<HashMap<Spot, Bounds<Pixels>>>>,
    heads: Rc<RefCell<HashMap<u64, Pixels>>>,
}

/// The accent ring around a row that would take the held project in.
fn ring(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border_1()
        .border_color(theme.colors.accent)
        .rounded(theme.radius(Radius::Md))
}

/// The accent line where a drop lands.
fn line(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .absolute()
        .left_0()
        .right_0()
        .h(theme.tab_indicator())
        .rounded_full()
        .bg(theme.colors.accent)
}

/// The place a pointer at `at` picks on one axis: before the first span whose middle lies past it, else last.
pub(in crate::workspace) fn place(spans: &[(Pixels, Pixels)], at: Pixels) -> usize {
    spans
        .iter()
        .position(|(start, end)| *start + (*end - *start) / 2.0 > at)
        .unwrap_or(spans.len())
}

/// Where the block at `from` goes for place `target`, or none when it stays.
pub(in crate::workspace) fn moved(from: usize, target: usize) -> Option<usize> {
    let to = if target > from { target - 1 } else { target };
    (to != from).then_some(to)
}

impl Workspace {
    /// Each project's id, group, parent and openness, in order.
    pub(super) fn placed(&self) -> Vec<Placed> {
        let placed = |p: &super::super::projects::Project| Placed {
            id: p.id,
            group: p.group,
            parent: p.parent,
            open: p.open,
            ext: p.ext.is_some(),
            hidden: !self.row_shown(p),
        };
        self.projects.iter().map(placed).collect()
    }

    /// Where a drag would land a project, while it would move one.
    fn drop_target(&self, cx: &App) -> Option<Target> {
        let held = self.hold.held.filter(|_| cx.has_active_drag())?;
        landing(&self.placed(), held.id, held.target).map(|_| held.target)
    }

    fn lift(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.project(id).is_none() {
            return;
        }
        log::info!("app: project {id} lifted");
        let target = Target::Before(Spot::Project(id));
        self.hold.held = Some(Held { id, target });
        cx.notify();
    }

    fn aim(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(held) = self.hold.held else { return };
        let bounds = self.hold.bounds.borrow();
        let spots: Option<Vec<_>> = (self.spots().into_iter())
            .map(|spot| bounds.get(&spot).map(|b| (spot, (b.top(), b.bottom()))))
            .collect();
        let Some(spots) = spots else { return };
        let placed = self.placed();
        let takes = |spot| {
            let target = match spot {
                Spot::Group(id) => Target::Into(id),
                Spot::Project(id) => Target::Under(id),
            };
            landing(&placed, held.id, target).is_some()
        };
        let heads = self.hold.heads.borrow();
        let target = aim(&spots, y, takes, |id| heads.get(&id).copied());
        let target = settled(&placed, held.id, target);
        drop((bounds, heads));
        if target != held.target {
            log::debug!("app: project drag at {y:?} aims at {target:?}");
            self.hold.held = Some(Held { target, ..held });
            cx.notify();
        }
    }

    /// A release anywhere lands the held project where it aims.
    fn land(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.hold.held.take() else {
            return;
        };
        cx.notify();
        if !cx.has_active_drag() {
            log::debug!("app: a project drag ended before its release");
            return;
        }
        match landing(&self.placed(), held.id, held.target) {
            Some(landed) => self.land_project(held.id, landed, cx),
            None => log::info!(
                "app: project {} stays: dropped in its place or too deep there",
                held.id
            ),
        }
    }

    /// Escape drops the drag under way, a project's or a tab's, moving nothing.
    pub(in crate::workspace) fn escape_drag(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "escape" {
            return;
        }
        let project = self.hold.held.take().is_some();
        if !(self.tab_hold.cancel() || project) {
            return;
        }
        log::info!("app: drag cancelled");
        cx.stop_active_drag(window);
        cx.stop_propagation();
        cx.notify();
    }

    /// `head` lifts project `id` once the pointer moves past gpui's threshold.
    pub(super) fn draggable(
        &self,
        id: u64,
        label: SharedString,
        head: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity();
        let heads = self.hold.heads.clone();
        let into = self.drop_target(cx) == Some(Target::Under(id));
        let measure = canvas(
            move |b, _, _| {
                heads.borrow_mut().insert(id, b.size.height);
            },
            |_, _, _, _| {},
        );
        div()
            .id(("project-drag", id as usize))
            .relative()
            .child(head)
            .child(measure.absolute().top_0().left_0().size_full())
            .when(into, |head| head.child(ring(cx)))
            .on_drag(ProjectDrag(id), move |drag, _, _, cx| {
                workspace.update(cx, |this, cx| this.lift(drag.0, cx));
                cx.new(|_| Ghost(label.clone()))
            })
            .into_any_element()
    }

    /// Row `spot`, its bounds kept, the place line drawn on it while a drag picks it; `last` draws the line under it for the end.
    pub(super) fn slot(
        &self,
        spot: Spot,
        block: AnyElement,
        last: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let target = self.drop_target(cx);
        let held = matches!(spot, Spot::Project(id) if self.hold.held.is_some_and(|h| h.id == id))
            && cx.has_active_drag();
        let bounds = self.hold.bounds.clone();
        let into = matches!((spot, target), (Spot::Group(id), Some(Target::Into(to))) if id == to);
        div()
            .relative()
            .child(div().when(held, |block| block.opacity(0.5)).child(block))
            .child(
                canvas(
                    move |b, _, _| {
                        bounds.borrow_mut().insert(spot, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .when(target == Some(Target::Before(spot)), |slot| {
                slot.child(line(cx).top_0())
            })
            .when(target == Some(Target::End) && last, |slot| {
                slot.child(line(cx).bottom_0())
            })
            .when(into, |slot| slot.child(ring(cx)))
            .into_any_element()
    }

    /// The place in `rows` a drop at the end draws its line under, for what is held.
    pub(super) fn end_row(&self, rows: &[Entry]) -> Option<usize> {
        let held = self.project(self.hold.held?.id)?;
        end_row(rows, &self.placed(), &self.groups, held.ext.is_some())
    }

    /// The room between the projects and the extensions at the bottom, none once the rows fill the column; `last` as a `slot`'s.
    pub(super) fn gap(&self, last: bool, cx: &Context<Self>) -> AnyElement {
        let ends = last && self.drop_target(cx) == Some(Target::End);
        div()
            .relative()
            .flex_1()
            .when(ends, |gap| gap.child(line(cx).bottom_0()))
            .into_any_element()
    }

    /// The pointer's height aims the held project wherever it goes, and any release lands it.
    pub(super) fn track(&self, list: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let (aim, up, out) = (cx.entity(), cx.entity(), cx.entity());
        list.on_drag_move::<ProjectDrag>(move |event, _, cx| {
            aim.update(cx, |this, cx| this.aim(event.event.position.y, cx))
        })
        .capture_any_mouse_up(move |event, _, cx| {
            if event.button == MouseButton::Left {
                up.update(cx, |this, cx| this.land(cx))
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            out.update(cx, |this, cx| this.land(cx))
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::{moved, place};

    #[test]
    fn the_pointer_picks_the_place_by_middles() {
        // A short row, a tall block of a project and its worktrees, a short row.
        let blocks = [
            (px(0.0), px(30.0)),
            (px(30.0), px(130.0)),
            (px(130.0), px(160.0)),
        ];
        assert_eq!(place(&blocks, px(-50.0)), 0);
        assert_eq!(place(&blocks, px(14.0)), 0);
        assert_eq!(place(&blocks, px(16.0)), 1);
        assert_eq!(place(&blocks, px(79.0)), 1);
        assert_eq!(place(&blocks, px(81.0)), 2);
        assert_eq!(place(&blocks, px(150.0)), 3);
        assert_eq!(place(&blocks, px(900.0)), 3);
        assert_eq!(place(&[], px(10.0)), 0);
    }

    #[test]
    fn a_place_beside_the_block_moves_nothing() {
        assert_eq!(moved(1, 1), None);
        assert_eq!(moved(1, 2), None);
        assert_eq!(moved(1, 0), Some(0));
        assert_eq!(moved(0, 3), Some(2));
        assert_eq!(moved(2, 0), Some(0));
    }
}
