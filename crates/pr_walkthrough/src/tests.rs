use std::{cell::Cell, path::Path, rc::Rc};

use editor::{Editor, SelectionEffects, SplittableEditor};
use fs::FakeFs;
use gpui::{BorrowAppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use language::Point;
use project::Project;
use serde_json::{Value, json};
use settings::{DiffViewStyle, SettingsStore};
use util::path;
use workspace::{MultiWorkspace, OpenOptions, Workspace};

use crate::{
    GoToPiece, NextPiece, PreviousPiece,
    guide::Guide,
    links,
    status::WalkthroughStatus,
    tour::{Side, Tour},
};

const DIR: &str = path!("/project/walkthrough");
const MANIFEST: &str = path!("/project/walkthrough/walkthrough.json");

struct Setup<'a> {
    fs: std::sync::Arc<FakeFs>,
    workspace: Entity<Workspace>,
    guide: Entity<Guide>,
    cx: &'a mut VisualTestContext,
}

fn init(style: DiffViewStyle, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        // Otherwise the tests remember each other's progress.
        cx.set_global(db::AppDatabase::test_new());
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.diff_view_style = Some(style);
            });
        });
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        crate::init(cx);
    });
}

fn example(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("example");
    std::fs::read_to_string(dir.join(name)).unwrap()
}

async fn setup<'a>(change: impl FnOnce(&mut Value), cx: &'a mut TestAppContext) -> Setup<'a> {
    let mut manifest: Value = serde_json::from_str(&example("walkthrough.json")).unwrap();
    change(&mut manifest);
    let fs = FakeFs::new(cx.executor());
    let tree = json!({
        "notes.txt": "mine\n",
        "walkthrough": {
            "walkthrough.json": manifest.to_string(),
            "00-start-here.pwpy": example("00-start-here.pwpy"),
            "01-discount-rule.pwpy": example("01-discount-rule.pwpy"),
            "02-total.pwpy": example("02-total.pwpy"),
            "03-tests.pwpy": example("03-tests.pwpy"),
            "base": { "price.pwpy": example("base/price.pwpy"), "test.pwpy": example("base/test.pwpy") },
            "repo": {
                "shop": { "price.py": example("repo/shop/price.py") },
                "tests": { "test_price.py": example("repo/tests/test_price.py") },
            },
        },
    });
    fs.insert_tree(path!("/project"), tree).await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (window, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window.read_with(cx, |window, _| window.workspace().clone());
    let guide = guide_of(&workspace, cx);
    Setup {
        fs,
        workspace,
        guide,
        cx,
    }
}

fn guide_of(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Guide> {
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        let status = workspace.status_bar().read(cx);
        let status = status.item_of_type::<WalkthroughStatus>().unwrap();
        status.read(cx).guide().clone()
    })
}

impl Setup<'_> {
    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        self.cx.run_until_parked();
    }

    fn open(&mut self, index: usize) {
        self.guide.update_in(self.cx, |guide, window, cx| {
            guide.open_piece(index, window, cx)
        });
        self.settle();
    }

    fn load(&mut self) {
        self.guide.update_in(self.cx, |guide, window, cx| {
            guide.test_load(Path::new(MANIFEST), window, cx);
        });
        self.settle();
    }

    /// Opens a file the way the command line and the project panel do.
    async fn open_path(&mut self, path: &str) {
        let options = OpenOptions::default();
        self.workspace
            .update_in(self.cx, |workspace, window, cx| {
                workspace.open_abs_path(path.into(), options, window, cx)
            })
            .await
            .unwrap();
        self.settle();
    }

    fn piece(&mut self) -> Entity<Editor> {
        self.guide
            .read_with(self.cx, |guide, _| guide.test_state().1.unwrap())
    }

    fn current(&mut self) -> Option<usize> {
        self.guide
            .read_with(self.cx, |guide, _| guide.test_state().0)
    }

    fn shown(&mut self, file: &str, side: Side) -> Entity<Editor> {
        let shown = self.guide.read_with(self.cx, |guide, _| guide.test_shown());
        let find = shown.iter().find(|(f, s, _)| f == file && *s == side);
        find.unwrap_or_else(|| panic!("{file} is not open"))
            .2
            .clone()
    }

    /// Puts the cursor on a row of the file, as a click does.
    fn click(&mut self, editor: &Entity<Editor>, row: u32) {
        editor.update_in(self.cx, |editor, window, cx| {
            window.focus(&editor.focus_handle(cx), cx);
            let buffer = links::only_buffer(editor.buffer().read(cx)).unwrap();
            let point = Point::new(row, 0);
            let at = editor
                .buffer()
                .read(cx)
                .buffer_point_to_anchor(&buffer, point, cx)
                .unwrap();
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_anchor_ranges([at..at]);
            });
        });
        self.settle();
    }

    fn lit(&mut self, editor: &Entity<Editor>) -> Vec<(u32, u32)> {
        editor.update(self.cx, |editor, cx| links::lit_rows(editor, cx))
    }

    /// The titles of the tabs in each pane, left to right.
    fn tabs(&mut self) -> Vec<Vec<String>> {
        let left = self
            .guide
            .read_with(self.cx, |guide, cx| guide.test_left(cx));
        self.workspace.update(self.cx, |workspace, cx| {
            let mut panes = workspace.panes().to_vec();
            panes.sort_by_key(|pane| Some(pane) != left.as_ref());
            let titles = |pane: &Entity<workspace::Pane>| {
                let items = pane.read(cx).items();
                items
                    .map(|item| item.tab_content_text(0, cx).to_string())
                    .collect()
            };
            panes.iter().map(titles).collect()
        })
    }
}

#[gpui::test]
async fn every_link_works_in_both_directions(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    let tour = Tour::load(t.fs.as_ref(), Path::new(MANIFEST))
        .await
        .unwrap();
    t.load();
    let mut links = 0;
    for (index, piece) in tour.pieces.iter().enumerate() {
        t.open(index);
        assert_eq!(t.current(), Some(index));
        let diff = piece.diff.as_deref().unwrap();
        let name = |path: &str| {
            Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string()
        };
        let base = if diff.contains("test") {
            "test.pwpy"
        } else {
            "price.pwpy"
        };
        let expected = [
            vec![format!("{base} ↔ {}", name(diff))],
            vec![piece.file.clone()],
        ];
        assert_eq!(t.tabs(), expected, "only the piece and its diff are open");

        let focus = piece.focus.as_ref().unwrap();
        let code = t.shown(diff, Side::Now);
        assert_eq!(
            t.lit(&code),
            [(focus.first - 1, focus.last - 1)],
            "the start of piece {index}"
        );

        for row in tour.labels(index).into_keys() {
            links += 1;
            let target = piece.target(&[row]).unwrap();
            let piece_editor = t.piece();
            t.click(&piece_editor, row);
            let code = t.shown(&target.file, target.side);
            let (first, last) = target.lines[0];
            assert_eq!(
                t.lit(&code),
                [(first - 1, last - 1)],
                "piece {index}, row {row}"
            );
            assert_eq!(
                t.lit(&piece_editor),
                [],
                "only one side is lit from a piece"
            );

            t.click(&code, first - 1);
            let rows = piece.explaining(&target.file, target.side, first);
            let rows = rows
                .into_iter()
                .map(|(row, _)| (row, row))
                .collect::<Vec<_>>();
            assert!(!rows.is_empty());
            // Rows next to each other are lit as one band.
            let lit = t.lit(&piece_editor);
            let covers = |row: u32| {
                lit.iter()
                    .any(|(first, last)| *first <= row && row <= *last)
            };
            assert!(
                rows.iter().all(|(row, _)| covers(*row)),
                "back to piece {index}, row {row}"
            );
        }
    }
    assert_eq!(links, 18);
}

#[gpui::test]
async fn a_line_that_nothing_explains_turns_the_light_off(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.open(1);
    let (piece, code) = (t.piece(), t.shown("shop/price.py", Side::Now));
    t.click(&code, 6);
    assert_eq!(t.lit(&piece), [(11, 11)]);
    t.click(&code, 0);
    assert_eq!(t.lit(&piece), []);
    assert_eq!(t.lit(&code), []);
}

#[gpui::test]
async fn opening_a_piece_like_any_file_starts_there(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.open_path(path!("/project/notes.txt")).await;
    t.open_path(path!("/project/walkthrough/02-total.pwpy"))
        .await;
    assert_eq!(t.current(), Some(2));
    let expected = [
        vec!["notes.txt", "price.pwpy ↔ price.py"],
        vec!["02-total.pwpy"],
    ];
    assert_eq!(t.tabs(), expected, "files that were open keep their place");

    // Another piece, opened while the cursor is in the code.
    let code = t.shown("shop/price.py", Side::Now);
    t.click(&code, 11);
    t.open_path(path!("/project/walkthrough/03-tests.pwpy"))
        .await;
    assert_eq!(t.current(), Some(3));
    assert_eq!(
        t.tabs(),
        [
            vec!["notes.txt", "test.pwpy ↔ test_price.py"],
            vec!["03-tests.pwpy"]
        ]
    );
}

#[gpui::test]
async fn a_restored_piece_and_the_command_line_do_not_get_in_each_others_way(
    cx: &mut TestAppContext,
) {
    init(DiffViewStyle::Unified, cx);
    // Two panes, of which the left one lost its diff, because a diff is not restored.
    for piece_is_active in [true, false] {
        let mut t = setup(|_| {}, cx).await;
        let piece: std::path::PathBuf = path!("/project/walkthrough/02-total.pwpy").into();
        let (restored, opened) = t.workspace.update_in(t.cx, |workspace, window, cx| {
            let left = workspace.active_pane().clone();
            let right = workspace.adjacent_pane_of(&left, window, cx);
            let project = workspace.project().read(cx);
            let path = project.project_path_for_absolute_path(&piece, cx).unwrap();
            let restored = workspace.open_path(path, Some(right.downgrade()), true, window, cx);
            let active = if piece_is_active { &right } else { &left };
            window.focus(&active.focus_handle(cx), cx);
            let options = OpenOptions::default();
            (
                restored,
                workspace.open_abs_path(piece, options, window, cx),
            )
        });
        restored.await.unwrap();
        opened.await.unwrap();
        t.settle();
        assert_eq!(t.current(), Some(2));
        assert_eq!(t.tabs(), [["price.pwpy ↔ price.py"], ["02-total.pwpy"]]);
    }
}

#[gpui::test]
async fn other_files_do_not_start_anything(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.open_path(path!("/project/notes.txt")).await;
    t.open_path(path!("/project/walkthrough/base/price.pwpy"))
        .await;
    assert_eq!(t.current(), None);
    assert_eq!(t.tabs(), [["notes.txt", "price.pwpy"]]);
}

#[gpui::test]
async fn the_next_and_previous_piece_stop_at_the_ends(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    for expected in [0, 1, 2, 3, 3] {
        assert_eq!(t.current(), Some(expected));
        t.cx.dispatch_action(NextPiece);
        t.settle();
    }
    t.open(1);
    for expected in [0, 0] {
        t.cx.dispatch_action(PreviousPiece);
        t.settle();
        assert_eq!(t.current(), Some(expected));
    }
}

#[gpui::test]
async fn the_picker_finds_a_piece_by_its_title(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.cx.dispatch_action(GoToPiece);
    t.settle();
    t.cx.simulate_input("total uses");
    t.settle();
    t.cx.dispatch_action(menu::Confirm);
    t.settle();
    assert_eq!(t.current(), Some(2));
}

#[gpui::test]
async fn labels_and_buttons_are_not_added_twice(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.open(2);
    let text = |t: &mut Setup| {
        let editor = t.piece();
        editor.update(t.cx, |editor, cx| editor.display_text(cx))
    };
    let counts = |t: &mut Setup| {
        t.guide
            .read_with(t.cx, |guide, _| guide.test_state().2.unwrap().counts())
    };
    let before = text(&mut t);
    assert!(before.contains("L11-13  "), "{before}");
    let rows = example("02-total.pwpy").lines().count();
    let (labels, blocks) = counts(&mut t);
    assert!(
        labels == rows || labels == rows + 1,
        "a label column in front of every row"
    );
    assert_eq!(blocks, 4, "the top, two blocks and the question");

    let top = |t: &mut Setup| {
        let editor = t.piece();
        editor.update(t.cx, |editor, cx| editor.scroll_position(cx).y)
    };
    assert_eq!(
        top(&mut t),
        0.,
        "the buttons above the first line are in view"
    );

    t.open(2);
    assert_eq!(top(&mut t), 0.);
    assert_eq!(text(&mut t), before);
    assert_eq!(counts(&mut t), (labels, blocks));
}

fn with_old_code(manifest: &mut Value) {
    let piece = &mut manifest["pieces"][1];
    piece["refs"].as_object_mut().unwrap().remove("10");
    piece["baseRefs"] = json!({ "10": { "file": "shop/price.py", "first": 4, "last": 8 } });
}

#[gpui::test]
async fn old_code_opens_in_its_own_tab(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(with_old_code, cx).await;
    t.load();
    t.open(1);
    let piece = t.piece();
    assert!(
        piece
            .update(t.cx, |editor, cx| editor.display_text(cx))
            .contains("old L4-8")
    );
    t.click(&piece, 10);
    let old = t.shown("shop/price.py", Side::Base);
    assert_eq!(t.lit(&old), [(3, 7)]);
    assert_eq!(t.tabs()[0], ["price.pwpy ↔ price.py", "price.pwpy"]);
    t.click(&old, 5);
    assert_eq!(t.lit(&piece), [(10, 10)]);

    t.open(2);
    assert_eq!(
        t.tabs()[0],
        ["price.pwpy ↔ price.py"],
        "the old code is closed with its piece"
    );
}

#[gpui::test]
async fn deleted_lines_in_the_diff_lead_to_their_piece(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(with_old_code, cx).await;
    t.load();
    t.open(1);
    let (piece, code) = (t.piece(), t.shown("shop/price.py", Side::Now));
    let deleted = code.update_in(t.cx, |editor, window, cx| {
        let text = editor.buffer().read(cx).snapshot(cx).text();
        let row = text
            .lines()
            .position(|line| line == "    return result")
            .unwrap() as u32;
        window.focus(&editor.focus_handle(cx), cx);
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([Point::new(row, 0)..Point::new(row, 0)]);
        });
        row
    });
    t.settle();
    assert!(deleted > 0);
    assert_eq!(t.lit(&piece), [(10, 10)]);
}

#[gpui::test]
async fn the_old_side_of_a_wide_diff_leads_to_its_piece(cx: &mut TestAppContext) {
    init(DiffViewStyle::Split, cx);
    let mut t = setup(with_old_code, cx).await;
    t.cx.simulate_resize(gpui::size(gpui::px(3000.), gpui::px(1000.)));
    t.load();
    t.open(1);
    let split = t.workspace.read_with(t.cx, |workspace, cx| {
        let mut items = workspace.items(cx);
        items
            .find_map(|item| item.act_as::<SplittableEditor>(cx))
            .unwrap()
    });
    let old = split.read_with(t.cx, |split, _| split.lhs_editor().cloned());
    let old = old.expect("there is room for two columns");
    t.click(&old, 5);
    let piece = t.piece();
    assert_eq!(t.lit(&piece), [(10, 10)]);
    assert_eq!(t.lit(&old), [(3, 7)], "and the old lines it is about");
}

#[gpui::test]
async fn a_walkthrough_built_again_is_picked_up(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.open(1);
    let mut manifest: Value = serde_json::from_str(&example("walkthrough.json")).unwrap();
    manifest["pieces"][1]["refs"]["11"] = json!({ "file": "shop/price.py", "first": 1, "last": 1 });
    t.fs.insert_file(MANIFEST, manifest.to_string().into_bytes())
        .await;
    t.settle();
    assert_eq!(t.current(), Some(1), "you stay where you were");
    let (piece, code) = (t.piece(), t.shown("shop/price.py", Side::Now));
    t.click(&piece, 11);
    assert_eq!(t.lit(&code), [(0, 0)]);
}

#[gpui::test]
async fn progress_is_remembered(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.open(2);
    // Not on a piece any more, which would start the walkthrough by itself.
    t.open_path(path!("/project/notes.txt")).await;
    // As in a new window.
    let guide = t.workspace.update_in(t.cx, |workspace, window, cx| {
        Guide::new(workspace, window, cx)
    });
    t.settle();
    let status = guide.read_with(t.cx, |guide, _| guide.status_text());
    assert_eq!(status.unwrap(), "Piece 2/3 · The total uses it");
}

#[gpui::test]
async fn a_question_selects_its_block_for_the_agent(cx: &mut TestAppContext) {
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    let asked = Rc::new(Cell::new(false));
    let seen = asked.clone();
    t.workspace.update(t.cx, |workspace, _| {
        workspace.register_action(
            move |_, _: &zed_actions::agent::AddSelectionToThread, _, _| {
                seen.set(true);
            },
        );
    });
    t.load();
    t.open(1);
    t.guide
        .update_in(t.cx, |guide, window, cx| guide.ask(7, 11, window, cx));
    t.settle();
    assert!(asked.get());
    let piece = t.piece();
    let rows = piece.update(t.cx, |editor, cx| links::selected_rows(editor, cx));
    assert_eq!(
        rows.iter().map(|(row, _)| *row).collect::<Vec<_>>(),
        [7, 8, 9, 10, 11]
    );
    let code = t.shown("shop/price.py", Side::Now);
    let lit = [(3, 3), (4, 5), (6, 6)];
    assert_eq!(t.lit(&code), lit, "and shows the code it is about");
}

#[gpui::test]
async fn the_state_file_says_what_is_on_screen(cx: &mut TestAppContext) {
    use fs::Fs as _;
    init(DiffViewStyle::Unified, cx);
    let mut t = setup(|_| {}, cx).await;
    t.load();
    t.open(3);
    let piece = t.piece();
    t.click(&piece, 9);
    let state =
        t.fs.load(&Path::new(DIR).join(".state.json"))
            .await
            .unwrap();
    let state: Value = serde_json::from_str(&state).unwrap();
    assert_eq!(state["current"], 3);
    assert_eq!(state["lastHit"]["file"], "shop/price.py");
    assert_eq!(state["lastHit"]["lines"], json!([[4, 7]]));
    assert_eq!(state["editors"][1]["selection"], 10);
}
