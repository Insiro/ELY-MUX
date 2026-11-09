use std::{cell::Cell, rc::Rc, time::Duration};

use ely_gpui_component::layout::resize_handle;
use gpui::{
    AnyElement, App, AppContext, Axis, Bounds, Context, DragMoveEvent, EmptyView, EntityId,
    IntoElement, ParentElement, Pixels, StatefulInteractiveElement, Styled, Task, Window, canvas,
    div, relative,
};

use super::GitPanel;
use crate::settings::{GIT_SPLIT, SettingsStore};

/// How long a dragged divider rests before its share is saved.
const SETTLE: Duration = Duration::from_millis(500);

/// The least height of each area, in rems: about three rows.
const FLOOR: f32 = 4.5;

/// The changes area's share as a drag shows it, and the boxes it is measured by.
#[derive(Default)]
pub(super) struct Split {
    dragged: Option<f32>,
    saving: Option<Task<()>>,
    changes: Rc<Cell<Option<Bounds<Pixels>>>>,
    commits: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The divider held: its panel, the share it set off from, and the pointer's first place.
pub(super) struct SplitDrag {
    owner: EntityId,
    start: f32,
    anchor: Rc<Cell<Option<Pixels>>>,
}

/// `share` inside the settings' range, and leaving each area `floor` pixels of `free`.
pub(crate) fn clamp(share: f32, free: f32, floor: f32) -> f32 {
    let (low, high) = (*GIT_SPLIT.start(), *GIT_SPLIT.end());
    let least = match free > 0.0 {
        true => (floor / free).clamp(low, 0.5),
        false => low,
    };
    share.clamp(least.max(low), (1.0 - least).min(high))
}

/// A canvas that records its box into `slot`.
fn measure(slot: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(
        move |bounds, _, _: &mut App| slot.set(Some(bounds)),
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

impl GitPanel {
    /// The changes area's share, as dragged or saved.
    pub(super) fn share(&self, cx: &App) -> f32 {
        (self.split.dragged).unwrap_or(SettingsStore::get(cx).git_split)
    }

    /// `area`, the changes or the commits, growing by `grow`, its box measured.
    pub(super) fn split_area(
        &self,
        commits: bool,
        grow: f32,
        area: impl IntoElement,
    ) -> AnyElement {
        let slot = match commits {
            true => &self.split.commits,
            false => &self.split.changes,
        };
        let mut cell = div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_basis(relative(0.0));
        cell.style().flex_grow = Some(grow);
        cell.child(area)
            .child(measure(slot.clone()))
            .into_any_element()
    }

    /// The divider under the changes: a drag moves it, a double press sets it back to half.
    pub(super) fn divider(&self, cx: &mut Context<Self>) -> AnyElement {
        let drag = SplitDrag {
            owner: cx.entity_id(),
            start: self.share(cx),
            anchor: Rc::new(Cell::new(None)),
        };
        let reset = cx.entity();
        resize_handle("git-split", Axis::Vertical, cx)
            .on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(move |event, _, cx| {
                if event.click_count() == 2 {
                    reset.update(cx, |panel, cx| {
                        log::debug!("git panel: the divider goes back to half");
                        panel.drag_split(0.5, cx)
                    })
                }
            })
            .into_any_element()
    }

    /// Follows a drag of this panel's divider.
    pub(super) fn on_split_move(
        &mut self,
        event: &DragMoveEvent<SplitDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        if drag.owner != cx.entity_id() {
            return;
        }
        let (Some(changes), Some(commits)) = (self.split.changes.get(), self.split.commits.get())
        else {
            log::error!("git panel: a divider drag before its areas were measured");
            return;
        };
        let free = f32::from(changes.size.height + commits.size.height);
        let along = event.event.position.y;
        let anchor = match drag.anchor.get() {
            Some(anchor) => anchor,
            None => {
                drag.anchor.set(Some(along));
                along
            }
        };
        let floor = f32::from(window.rem_size()) * FLOOR;
        let share = clamp(drag.start + f32::from(along - anchor) / free, free, floor);
        if self.split.dragged != Some(share) {
            self.drag_split(share, cx);
        }
    }

    /// Shows `share` at once and saves it once the drag rests.
    fn drag_split(&mut self, share: f32, cx: &mut Context<Self>) {
        self.split.dragged = Some(share);
        self.split.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if let Err(error) = this.update(cx, |this, cx| this.save_split(cx)) {
                log::error!("git panel: the divider's share was not saved: {error:#}");
            }
        }));
        cx.notify();
    }

    fn save_split(&mut self, cx: &mut Context<Self>) {
        let Some(share) = self.split.dragged.take() else {
            return;
        };
        match SettingsStore::update(cx, |settings| settings.git_split = share) {
            Ok(()) => log::info!("git panel: the changes take {share:.3} of the height"),
            // The divider goes back to the saved share.
            Err(error) => log::error!("git panel: git_split is not kept: {error:#}"),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::clamp;

    #[test]
    fn a_share_stays_in_range_and_leaves_each_area_its_floor() {
        let near = |share: f32, want: f32| (share - want).abs() < 1e-6;
        assert!(near(clamp(0.5, 600.0, 72.0), 0.5));
        assert!(near(clamp(0.01, 600.0, 30.0), 0.15));
        assert!(near(clamp(0.99, 600.0, 30.0), 0.85));
        assert!(near(clamp(0.1, 300.0, 72.0), 0.24), "72 of 300 pixels");
        assert!(near(clamp(0.9, 300.0, 72.0), 0.76));
        let even = clamp(0.9, 100.0, 72.0);
        assert!(near(even, 0.5), "too little room splits it even");
        assert!(
            near(clamp(0.3, 0.0, 72.0), 0.3),
            "unmeasured, the range alone"
        );
    }
}
