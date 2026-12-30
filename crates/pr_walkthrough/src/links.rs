//! What the walkthrough draws inside editors: line numbers and buttons in a piece, and the light on
//! the lines that belong together.

use std::ops::Range;

use collections::HashSet;
use editor::{
    Anchor, Editor, HighlightKey, Inlay, MultiBuffer, MultiBufferSnapshot, RowHighlightOptions,
    display_map::{BlockPlacement, BlockProperties, BlockStyle, CustomBlockId, RenderBlock},
    hover_links::InlayHighlight,
    scroll::Autoscroll,
};
use gpui::{App, Context, Entity, HighlightStyle, Hsla, WeakEntity, rgba};
use language::{Buffer, Point};
use project::InlayId;
use std::sync::Arc;
use ui::{ActiveTheme as _, Button, ButtonSize, LabelSize, prelude::*};

use crate::{
    Guide,
    tour::{Block, LabelKind, Side, Tour},
};

/// Away from the ids that the debugger gives its own values.
const FIRST_LABEL: usize = 1 << 40;

struct Light;

fn light_color(_: &App) -> Hsla {
    rgba(0xffbf002e).into()
}

/// Lights up rows (0-based, inclusive) of the file an editor shows.
pub fn light(editor: &mut Editor, rows: &[(u32, u32)], reveal: bool, cx: &mut Context<Editor>) {
    editor.clear_row_highlights::<Light>();
    let ranges = rows
        .iter()
        .filter_map(|(first, last)| row_range(editor, *first, *last, cx))
        .collect::<Vec<_>>();
    for range in &ranges {
        let options = RowHighlightOptions::default();
        editor.highlight_rows::<Light>(range.clone(), light_color, options, cx);
    }
    if reveal
        && let Some(first) = ranges.first()
        && !is_visible(editor, first, cx)
    {
        editor.request_autoscroll(Autoscroll::center().for_anchor(first.start), cx);
    }
    cx.notify();
}

pub fn clear_light(editor: &mut Editor, cx: &mut Context<Editor>) {
    editor.clear_row_highlights::<Light>();
    cx.notify();
}

#[cfg(test)]
pub fn lit_rows(editor: &Editor, cx: &mut App) -> Vec<(u32, u32)> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    editor
        .highlighted_rows::<Light>(cx)
        .filter_map(|(range, _)| {
            let (_, first) = snapshot.point_to_buffer_point(to_point(&range.start, &snapshot))?;
            let (_, last) = snapshot.point_to_buffer_point(to_point(&range.end, &snapshot))?;
            Some((first.row, last.row))
        })
        .collect()
}

fn to_point(anchor: &Anchor, snapshot: &MultiBufferSnapshot) -> Point {
    use editor::ToPoint as _;
    anchor.to_point(snapshot)
}

/// The old side of a diff holds one file too, but not as a singleton.
pub fn only_buffer(multi_buffer: &MultiBuffer) -> Option<Entity<Buffer>> {
    let mut buffers = multi_buffer.all_buffers().into_iter();
    buffers.next().filter(|_| buffers.next().is_none())
}

fn row_range(editor: &Editor, first: u32, last: u32, cx: &App) -> Option<Range<Anchor>> {
    let multi_buffer = editor.buffer().read(cx);
    let buffer = only_buffer(multi_buffer)?;
    let text = buffer.read(cx).snapshot();
    let last_row = text.max_point().row;
    if first > last_row {
        return None;
    }
    let last = last.min(last_row);
    // An end at column 0 leaves its row out, so an empty last line has to end on the next row.
    let end = match text.line_len(last) {
        0 if last < last_row => Point::new(last + 1, 0),
        len => Point::new(last, len),
    };
    let anchor = |point| multi_buffer.buffer_point_to_anchor(&buffer, point, cx);
    Some(anchor(Point::new(first, 0))?..anchor(end)?)
}

fn is_visible(editor: &mut Editor, range: &Range<Anchor>, cx: &mut Context<Editor>) -> bool {
    use editor::display_map::ToDisplayPoint as _;
    let Some(rows) = editor.visible_line_count() else {
        return false;
    };
    let snapshot = editor.display_snapshot(cx);
    let top = editor.scroll_position(cx).y;
    let row = |anchor: &Anchor| f64::from(anchor.to_display_point(&snapshot).row().0);
    top <= row(&range.start)
        && (row(&range.end) + 1. <= top + rows || row(&range.start) <= top + rows / 3.)
}

/// The buffer rows on screen, 1-based, for the state file.
pub fn visible_lines(editor: &mut Editor, cx: &mut Context<Editor>) -> Option<(u32, u32)> {
    use editor::{DisplayPoint, display_map::DisplayRow};
    let rows = editor.visible_line_count()?;
    let snapshot = editor.display_snapshot(cx);
    let top = editor.scroll_position(cx).y;
    let line = |row: f64| {
        let row = DisplayRow(row as u32).min(snapshot.max_point().row());
        let point =
            snapshot.display_point_to_point(DisplayPoint::new(row, 0), language::Bias::Left);
        let (_, point) = snapshot.buffer_snapshot().point_to_buffer_point(point)?;
        Some(point.row + 1)
    };
    Some((line(top.floor())?, line(top + rows - 1.)?))
}

/// The rows of the file under the selections, and whether they are in the text from before the pull
/// request, which a diff mixes into the same editor.
pub fn selected_rows(editor: &Editor, cx: &mut App) -> Vec<(u32, bool)> {
    let snapshot = editor.display_snapshot(cx);
    let points = snapshot.buffer_snapshot();
    let main = only_buffer(editor.buffer().read(cx));
    let main = main.map(|buffer| buffer.read(cx).remote_id());
    let mut rows = Vec::new();
    for selection in editor.selections.all_adjusted(&snapshot) {
        let ends_before = selection.end.row > selection.start.row && selection.end.column == 0;
        let last = selection.end.row - u32::from(ends_before);
        for row in selection.start.row..=last {
            if let Some((buffer, point)) = points.point_to_buffer_point(Point::new(row, 0)) {
                rows.push((point.row, Some(buffer.remote_id()) != main));
            }
        }
    }
    rows
}

/// The row of the cursor, like [`selected_rows`].
pub fn cursor_row(editor: &Editor, cx: &mut App) -> Option<(u32, bool)> {
    let snapshot = editor.display_snapshot(cx);
    let head = editor.selections.newest::<Point>(&snapshot).head();
    let (buffer, point) = snapshot.buffer_snapshot().point_to_buffer_point(head)?;
    let main = only_buffer(editor.buffer().read(cx))?;
    Some((point.row, buffer.remote_id() != main.read(cx).remote_id()))
}

/// What was added to the editor of a piece, to take it out again.
pub struct Decoration {
    editor: WeakEntity<Editor>,
    labels: Vec<InlayId>,
    blocks: HashSet<CustomBlockId>,
}

impl Decoration {
    pub fn remove(self, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| {
                editor.splice_inlays(&self.labels, Vec::new(), cx);
                editor.remove_blocks(self.blocks, None, cx);
            })
            .ok();
    }

    pub fn new(
        editor: &Entity<Editor>,
        buffer: &Entity<Buffer>,
        tour: &Arc<Tour>,
        index: usize,
        guide: WeakEntity<Guide>,
        cx: &mut App,
    ) -> Self {
        let last_row = buffer.read(cx).max_point().row;
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let labels = add_labels(editor, &snapshot, last_row, tour, index, cx);
            let blocks = buttons(tour, index, &guide)
                .into_iter()
                .filter(|(row, _)| *row <= last_row)
                .map(|(row, render)| BlockProperties {
                    placement: BlockPlacement::Above(snapshot.anchor_before(Point::new(row, 0))),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render,
                    priority: 0,
                })
                .collect::<Vec<_>>();
            let blocks = editor.insert_blocks(blocks, None, cx);
            Self {
                editor: cx.weak_entity(),
                labels,
                blocks: blocks.into_iter().collect(),
            }
        })
    }

    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        (self.labels.len(), self.blocks.len())
    }
}

/// Real line numbers in front of every row, as a column of fixed width.
fn add_labels(
    editor: &mut Editor,
    snapshot: &MultiBufferSnapshot,
    last_row: u32,
    tour: &Tour,
    index: usize,
    cx: &mut Context<Editor>,
) -> Vec<InlayId> {
    let labels = tour.labels(index);
    let width = labels
        .values()
        .map(|(_, label)| label.chars().count())
        .max();
    let Some(width) = width.map(|width| width + 2) else {
        return Vec::new();
    };
    let mut inlays = Vec::new();
    let mut colored = [Vec::new(), Vec::new()];
    for row in 0..=last_row {
        let (kind, label) = labels
            .get(&row)
            .cloned()
            .unwrap_or((LabelKind::ThisFile, String::new()));
        let position = snapshot.anchor_before(Point::new(row, 0));
        let inlay = Inlay::debugger(
            FIRST_LABEL + row as usize,
            position,
            format!("{label:width$}"),
        );
        let highlight = InlayHighlight {
            inlay: inlay.id,
            inlay_position: position,
            range: 0..label.len(),
        };
        match kind {
            LabelKind::ThisFile => {}
            LabelKind::OtherFile => colored[0].push(highlight),
            LabelKind::Base => colored[1].push(highlight),
        }
        inlays.push(inlay);
    }
    let ids = inlays.iter().map(|inlay| inlay.id).collect();
    editor.splice_inlays(&[], inlays, cx);
    let colors = [cx.theme().colors().text_accent, cx.theme().status().deleted];
    for (key, (highlights, color)) in colored.into_iter().zip(colors).enumerate() {
        let style = HighlightStyle {
            color: Some(color),
            ..Default::default()
        };
        editor.highlight_inlays(HighlightKey::WalkthroughLabel(key), highlights, style, cx);
    }
    ids
}

type Action = Arc<dyn Fn(&mut Guide, &mut Window, &mut Context<Guide>) + Send + Sync>;

/// The rows that get a line of buttons above them.
fn buttons(tour: &Arc<Tour>, index: usize, guide: &WeakEntity<Guide>) -> Vec<(u32, RenderBlock)> {
    let piece = &tour.pieces[index];
    let mut top: Vec<(SharedString, Action)> = Vec::new();
    if let Some(previous) = index.checked_sub(1) {
        let label = format!("◀ {}", tour.pieces[previous].label());
        top.push((
            label.into(),
            Arc::new(move |p, window, cx| p.open_piece(previous, window, cx)),
        ));
    }
    top.push(("☰ All pieces".into(), Arc::new(Guide::pick)));
    if piece.diff.is_some() {
        top.push((
            "⟳ Reset layout".into(),
            Arc::new(move |p, window, cx| p.open_piece(index, window, cx)),
        ));
    }
    if let Some(next) = tour.pieces.get(index + 1) {
        let label = format!("{} ▶", next.label());
        top.push((
            label.into(),
            Arc::new(move |p, window, cx| p.open_piece(index + 1, window, cx)),
        ));
    }

    let ask =
        |label: &'static str, Block { start, end }: Block| -> (u32, Vec<(SharedString, Action)>) {
            (
                start,
                vec![(
                    label.into(),
                    Arc::new(move |p, window, cx| p.ask(start, end, window, cx)),
                )],
            )
        };
    let sections = piece
        .sections
        .iter()
        .map(|section| ask("💬 Ask about this block", *section));
    let question = piece.question.iter();
    let question = question.map(|question| {
        ask(
            "💬 Send this question to the agent, then type your answer",
            *question,
        )
    });
    std::iter::once((0, top))
        .chain(sections)
        .chain(question)
        .map(|(row, buttons)| (row, render_buttons(row, buttons, guide.clone())))
        .collect()
}

fn render_buttons(
    row: u32,
    buttons: Vec<(SharedString, Action)>,
    guide: WeakEntity<Guide>,
) -> RenderBlock {
    Arc::new(move |cx| {
        h_flex()
            .block_mouse_except_scroll()
            .h_full()
            .pl(cx.margins.gutter.full_width())
            .gap_1()
            .children(buttons.iter().enumerate().map(|(i, (label, action))| {
                let (guide, action) = (guide.clone(), action.clone());
                let id = ElementId::NamedInteger(
                    "pr-walkthrough-button".into(),
                    u64::from(row) << 8 | i as u64,
                );
                Button::new(id, label.clone())
                    .size(ButtonSize::None)
                    .label_size(LabelSize::Small)
                    .color(Color::Muted)
                    .on_click(move |_, window, cx| {
                        let (guide, action) = (guide.clone(), action.clone());
                        window.defer(cx, move |window, cx| {
                            guide.update(cx, |guide, cx| action(guide, window, cx)).ok();
                        });
                    })
            }))
            .into_any_element()
    })
}

/// Which side an editor row is on, given the side its file is on.
pub fn side_of(editor_side: Side, in_old_text: bool) -> Side {
    if in_old_text { Side::Base } else { editor_side }
}
