use std::sync::Arc;

use gpui::{DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Task, WeakEntity};
use picker::{Picker, PickerDelegate};
use ui::{ListItem, ListItemSpacing, prelude::*};
use workspace::ModalView;

use crate::{Guide, guide::Progress, tour::Tour};

/// A searchable list of the pieces.
pub struct PiecePicker {
    picker: Entity<Picker<Delegate>>,
}

impl PiecePicker {
    pub fn new(
        guide: WeakEntity<Guide>,
        tour: Arc<Tour>,
        progress: Vec<Progress>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let current = progress.iter().position(|p| *p == Progress::Current);
        let delegate = Delegate {
            modal: cx.weak_entity(),
            guide,
            matches: (0..tour.pieces.len()).collect(),
            selected: current.unwrap_or(0),
            tour,
            progress,
        };
        let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx));
        Self { picker }
    }
}

impl Render for PiecePicker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().w(rems(40.)).child(self.picker.clone())
    }
}

impl Focusable for PiecePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for PiecePicker {}
impl ModalView for PiecePicker {}

struct Delegate {
    modal: WeakEntity<PiecePicker>,
    guide: WeakEntity<Guide>,
    tour: Arc<Tour>,
    progress: Vec<Progress>,
    matches: Vec<usize>,
    selected: usize,
}

impl PickerDelegate for Delegate {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "pr walkthrough pieces"
    }

    fn placeholder_text(&self, _: &mut Window, _: &mut App) -> Arc<str> {
        self.tour.title.as_str().into()
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, index: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = index;
    }

    fn update_matches(
        &mut self,
        query: String,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let query = query.to_lowercase();
        let selected = self.matches.get(self.selected).copied();
        let pieces = self.tour.pieces.iter().enumerate();
        self.matches = pieces
            .filter(|(_, piece)| {
                let text = format!("{} {}", piece.label(), piece.why).to_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .map(|(index, _)| index)
            .collect();
        let kept = self.matches.iter().position(|m| Some(*m) == selected);
        self.selected = kept.unwrap_or(0);
        Task::ready(())
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(index) = self.matches.get(self.selected).copied() {
            let guide = self.guide.clone();
            window.defer(cx, move |window, cx| {
                guide
                    .update(cx, |guide, cx| guide.open_piece(index, window, cx))
                    .ok();
            });
        }
        self.dismissed(window, cx);
    }

    fn dismissed(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.modal.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
    }

    fn render_match(
        &self,
        index: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<ListItem> {
        let piece = *self.matches.get(index)?;
        let progress = self.progress[piece];
        let piece = &self.tour.pieces[piece];
        let item = ListItem::new(index)
            .inset(true)
            .spacing(ListItemSpacing::Sparse)
            .toggle_state(selected)
            .start_slot(progress.icon())
            .child(
                v_flex()
                    .overflow_hidden()
                    .child(Label::new(piece.label()).truncate())
                    .child(
                        Label::new(piece.why.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
            );
        Some(item)
    }
}
