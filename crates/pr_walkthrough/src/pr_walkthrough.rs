//! A guided tour of a pull request, driven by a `walkthrough.json`.
//!
//! The left pane shows the real diff, the right pane one short pseudo-code file per piece. Moving
//! through either side lights up the matching lines on the other. Opening a piece in any way, also
//! from the command line, starts the tour there.

mod guide;
mod links;
mod piece_picker;
mod status;
mod tour;

#[cfg(test)]
mod tests;

use gpui::{App, AppContext as _, Context, Window, actions};
use workspace::Workspace;

use guide::Guide;
use status::WalkthroughStatus;

actions!(
    pr_walkthrough,
    [
        /// Starts the walkthrough, or goes back to the piece you were on.
        Resume,
        /// Opens the next piece.
        NextPiece,
        /// Opens the previous piece.
        PreviousPiece,
        /// Picks a piece from a list.
        GoToPiece,
        /// Opens a walkthrough.json.
        LoadWalkthrough,
        /// Opens a small example walkthrough.
        OpenExample,
    ]
);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        workspace
            .register_action(|workspace, _: &Resume, window, cx| {
                with_guide(workspace, window, cx, Guide::resume);
            })
            .register_action(|workspace, _: &NextPiece, window, cx| {
                with_guide(workspace, window, cx, |guide, window, cx| {
                    guide.step(1, window, cx)
                });
            })
            .register_action(|workspace, _: &PreviousPiece, window, cx| {
                with_guide(workspace, window, cx, |guide, window, cx| {
                    guide.step(-1, window, cx)
                });
            })
            .register_action(|workspace, _: &GoToPiece, window, cx| {
                with_guide(workspace, window, cx, Guide::pick);
            })
            .register_action(|workspace, _: &LoadWalkthrough, window, cx| {
                with_guide(workspace, window, cx, Guide::prompt_for_manifest);
            })
            .register_action(|workspace, _: &OpenExample, window, cx| {
                with_guide(workspace, window, cx, Guide::open_example);
            });
        if let Some(window) = window {
            // Later, so that it comes after the items that are always there.
            cx.defer_in(window, |workspace, window, cx| {
                let guide = Guide::new(workspace, window, cx);
                let status = cx.new(|cx| WalkthroughStatus::new(guide, cx));
                workspace.status_bar().clone().update(cx, |bar, cx| {
                    bar.add_left_item(status, window, cx);
                });
            });
        }
    })
    .detach();
}

/// The guide changes the workspace, so it can only run once the workspace is free again.
fn with_guide(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
    update: impl FnOnce(&mut Guide, &mut Window, &mut Context<Guide>) + 'static,
) {
    let status = workspace.status_bar().read(cx);
    if let Some(status) = status.item_of_type::<WalkthroughStatus>() {
        let guide = status.read(cx).guide().clone();
        window.defer(cx, move |window, cx| {
            guide.update(cx, |guide, cx| update(guide, window, cx));
        });
    }
}
