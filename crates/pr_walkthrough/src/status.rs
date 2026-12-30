use gpui::{Context, Entity, Render, Window, div};
use ui::{Tooltip, prelude::*};
use workspace::{HideStatusItem, ItemHandle, StatusItemView};

use crate::{GoToPiece, Guide};

/// "Piece 2/5 · title" in the status bar. It also keeps the guide of its window alive.
pub struct WalkthroughStatus {
    guide: Entity<Guide>,
}

impl WalkthroughStatus {
    pub fn new(guide: Entity<Guide>, cx: &mut Context<Self>) -> Self {
        cx.observe(&guide, |_, _, cx| cx.notify()).detach();
        Self { guide }
    }

    pub fn guide(&self) -> &Entity<Guide> {
        &self.guide
    }
}

impl Render for WalkthroughStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(text) = self.guide.read(cx).status_text() else {
            return div().hidden().into_any_element();
        };
        Button::new("pr-walkthrough-status", text)
            .label_size(LabelSize::Small)
            .start_icon(Icon::new(IconName::Reader).size(IconSize::Small))
            .tooltip(|_, cx| Tooltip::for_action("PR Walkthrough: go to a piece", &GoToPiece, cx))
            .on_click(|_, window, cx| window.dispatch_action(Box::new(GoToPiece), cx))
            .into_any_element()
    }
}

impl StatusItemView for WalkthroughStatus {
    fn set_active_pane_item(
        &mut self,
        _: Option<&dyn ItemHandle>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    /// It is only there while a walkthrough is loaded.
    fn hide_setting(&self, _: &App) -> Option<HideStatusItem> {
        None
    }
}
