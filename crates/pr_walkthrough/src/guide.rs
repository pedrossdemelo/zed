use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use db::kvp::KeyValueStore;
use editor::{Editor, EditorEvent, SelectionEffects, SplittableEditor};
use fs::Fs;
use futures::StreamExt as _;
use git_ui_core::file_diff_view::{FileDiffView, build_buffer_diff};
use gpui::{
    Action, AsyncWindowContext, Entity, EntityId, Focusable, PathPromptOptions, Subscription, Task,
    WeakEntity,
};
use language::Point;
use project::Project;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::{
    ItemHandle, Pane, SplitDirection, Toast, Workspace, notifications::NotificationId,
};

use crate::{
    links::{self, Decoration},
    piece_picker::PiecePicker,
    tour::{self, Role, Side, Target, Tour},
};

const STORE_KEY: &str = "pr_walkthrough";
const STATE_FILE: &str = ".state.json";
/// Moving fast through a file should not open every other file on the way.
const FOLLOW_DELAY: Duration = Duration::from_millis(50);
const RELOAD_DELAY: Duration = Duration::from_millis(300);

#[derive(RustEmbed)]
#[folder = "example"]
struct Example;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Current,
    Read,
    Unread,
}

impl Progress {
    pub fn icon(self) -> Icon {
        let (icon, color) = match self {
            Self::Current => (IconName::ArrowRight, Color::Accent),
            Self::Read => (IconName::TodoComplete, Color::Success),
            Self::Unread => (IconName::TodoPending, Color::Muted),
        };
        Icon::new(icon).size(IconSize::Small).color(color)
    }
}

/// Kept between sessions.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    manifest: PathBuf,
    current: Option<u32>,
    read: BTreeSet<u32>,
}

/// The last light, on either side. Written to the state file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub file: String,
    pub side: Side,
    pub lines: Vec<(u32, u32)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pseudo_lines: Vec<u32>,
}

/// A file opened on the left by the walkthrough.
struct Shown {
    file: String,
    side: Side,
    item: EntityId,
    editor: WeakEntity<Editor>,
}

struct Followed {
    editor: WeakEntity<Editor>,
    _subscription: Subscription,
}

pub struct Guide {
    workspace: WeakEntity<Workspace>,
    project: Entity<Project>,
    fs: Arc<dyn Fs>,
    tour: Option<Arc<Tour>>,
    current: Option<usize>,
    read: BTreeSet<u32>,
    left: Option<WeakEntity<Pane>>,
    right: Option<WeakEntity<Pane>>,
    piece_editor: Option<WeakEntity<Editor>>,
    decoration: Option<Decoration>,
    shown: Vec<Shown>,
    followed: HashMap<EntityId, Followed>,
    pub(crate) last_hit: Option<Hit>,
    opening: bool,
    open_task: Task<()>,
    follow_task: Task<()>,
    state_task: Task<()>,
    save_task: Task<()>,
    watch_task: Task<()>,
    _subscription: Option<Subscription>,
}

impl Guide {
    pub fn new(
        workspace: &Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let project = workspace.project().clone();
        let fs = project.read(cx).fs().clone();
        let workspace = cx.entity();
        cx.new(|cx| {
            let on_event = |this: &mut Self,
                            _: &Entity<Workspace>,
                            event: &workspace::Event,
                            window: &mut Window,
                            cx: &mut Context<Self>| {
                if matches!(event, workspace::Event::ActiveItemChanged) {
                    this.active_item_changed(window, cx);
                }
            };
            let subscription = cx.subscribe_in(&workspace, window, on_event);
            // A piece can already be open: from the last session, or from the command line.
            cx.defer_in(window, |this: &mut Self, window, cx| {
                this.active_item_changed(window, cx);
                this.restore(window, cx);
            });
            Self {
                workspace: workspace.downgrade(),
                project,
                fs,
                tour: None,
                current: None,
                read: BTreeSet::new(),
                left: None,
                right: None,
                piece_editor: None,
                decoration: None,
                shown: Vec::new(),
                followed: HashMap::new(),
                last_hit: None,
                opening: false,
                open_task: Task::ready(()),
                follow_task: Task::ready(()),
                state_task: Task::ready(()),
                save_task: Task::ready(()),
                watch_task: Task::ready(()),
                _subscription: Some(subscription),
            }
        })
    }

    // ── Loading ──────────────────────────────────────────────────────────

    /// Loads a walkthrough and opens one of its pieces, if asked to.
    fn load_tour(
        &mut self,
        manifest: PathBuf,
        open: impl FnOnce(&Tour, Option<usize>) -> Option<usize> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fs = self.fs.clone();
        self.opening = true;
        self.open_task = cx.spawn_in(window, async move |this, cx| {
            let tour = Tour::load(fs.as_ref(), &manifest).await;
            this.update_in(cx, |this, window, cx| {
                this.opening = false;
                match tour {
                    Ok(tour) => {
                        this.set_tour(Arc::new(tour), window, cx);
                        let tour = this.tour.clone();
                        let index = tour.and_then(|tour| open(&tour, this.current));
                        if let Some(index) = index {
                            this.open_piece(index, window, cx);
                        }
                    }
                    Err(error) => this.report(error, cx),
                }
            })
            .ok();
        });
    }

    fn set_tour(&mut self, tour: Arc<Tour>, window: &mut Window, cx: &mut Context<Self>) {
        let is_same = self
            .tour
            .as_ref()
            .is_some_and(|old| old.manifest == tour.manifest);
        let saved = Self::saved(cx).filter(|saved| saved.manifest == tour.manifest);
        if !is_same {
            // Another walkthrough starts from the beginning, with nothing read yet.
            let saved = saved.unwrap_or_default();
            self.read = saved.read;
            self.current = tour.pieces.iter().position(|p| Some(p.n) == saved.current);
            self.last_hit = None;
            self.watch(&tour, window, cx);
        } else {
            let last = tour.pieces.len() - 1;
            self.current = self.current.map(|current| current.min(last));
        }
        self.tour = Some(tour);
        cx.notify();
    }

    /// Picks up a walkthrough that is built again while it is open.
    fn watch(&mut self, tour: &Tour, window: &mut Window, cx: &mut Context<Self>) {
        let (fs, manifest) = (self.fs.clone(), tour.manifest.clone());
        self.watch_task = cx.spawn_in(window, async move |this, cx| {
            let (mut events, _watcher) = fs.watch(&manifest, RELOAD_DELAY).await;
            while events.next().await.is_some() {
                cx.background_executor().timer(RELOAD_DELAY).await;
                let Some(tour) = Tour::load(fs.as_ref(), &manifest).await.log_err() else {
                    continue;
                };
                let updated = this.update_in(cx, |this, window, cx| {
                    this.set_tour(Arc::new(tour), window, cx);
                    this.decorate(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });
    }

    fn saved(cx: &App) -> Option<Saved> {
        let text = KeyValueStore::global(cx).read_kvp(STORE_KEY).log_err()??;
        serde_json::from_str(&text).log_err()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(tour) = &self.tour else { return };
        let saved = Saved {
            manifest: tour.manifest.clone(),
            current: self.current.map(|index| tour.pieces[index].n),
            read: self.read.clone(),
        };
        let store = KeyValueStore::global(cx);
        self.save_task = cx.background_spawn(async move {
            if let Some(text) = serde_json::to_string(&saved).log_err() {
                store.write_kvp(STORE_KEY.into(), text).await.log_err();
            }
        });
    }

    /// Remembers the walkthrough from the last session, if it is about the project in this window.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saved) = Self::saved(cx) else { return };
        if self.tour.is_some() || self.opening {
            return;
        }
        let project = self.project.read(cx);
        let mut roots = project
            .visible_worktrees(cx)
            .map(|tree| tree.read(cx).abs_path());
        if roots.any(|root| saved.manifest.starts_with(&root)) {
            let fs = self.fs.clone();
            cx.spawn_in(window, async move |this, cx| {
                // It can be gone, which is no reason to bother anyone.
                let Ok(tour) = Tour::load(fs.as_ref(), &saved.manifest).await else {
                    return;
                };
                this.update_in(cx, |this, window, cx| {
                    if this.tour.is_none() {
                        this.set_tour(Arc::new(tour), window, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    pub fn prompt_for_manifest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open walkthrough.json".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = paths.await else {
                return;
            };
            let Some(manifest) = paths.pop() else { return };
            this.update_in(cx, |this, window, cx| {
                this.load_tour(
                    manifest,
                    |_, current| Some(current.unwrap_or(0)),
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// Opened from a copy, because the original is inside the app.
    pub fn open_example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = paths::data_dir().join("pr-walkthrough-example");
        let fs = self.fs.clone();
        cx.spawn_in(window, async move |this, cx| {
            let written = async {
                for name in Example::iter() {
                    let file = Example::get(&name).context("a file of the example is missing")?;
                    let path = dir.join(name.as_ref());
                    fs.create_dir(path.parent().context("no folder")?).await?;
                    fs.write(&path, &file.data).await?;
                }
                anyhow::Ok(dir.join(tour::MANIFEST))
            };
            let written = written.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(manifest) => this.load_tour(manifest, |_, _| Some(0), window, cx),
                Err(error) => this.report(error, cx),
            })
            .ok();
        })
        .detach();
    }

    pub fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tour.is_some() {
            self.open_piece(self.current.unwrap_or(0), window, cx);
        } else {
            self.say_there_is_none(cx);
        }
    }

    fn say_there_is_none(&self, cx: &mut Context<Self>) {
        let message = "No walkthrough yet. Ask Claude Code to walk you through a pull request, or \
                       run \"pr walkthrough: open example\".";
        self.workspace
            .update(cx, |workspace, cx| {
                let id = NotificationId::unique::<Self>();
                workspace.show_toast(Toast::new(id, message).autohide(), cx);
            })
            .ok();
    }

    fn report(&self, error: anyhow::Error, cx: &mut Context<Self>) {
        log::error!("PR Walkthrough: {error:?}");
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_error(format!("PR Walkthrough: {error:#}"), cx);
            })
            .ok();
    }

    // ── Opening a piece ──────────────────────────────────────────────────

    /// Opening a piece in any way starts the walkthrough there: from the project panel, with the
    /// file finder, or from the command line.
    fn active_item_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening {
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(item) = workspace.read(cx).active_item(cx) else {
            return;
        };
        let (Some(editor), Some(path)) = (item.downcast::<Editor>(), self.path_of(&*item, cx))
        else {
            return;
        };
        match self
            .tour
            .as_ref()
            .and_then(|tour| tour.role(&path))
            .cloned()
        {
            Some(Role::Piece(index)) => {
                let is_current = self.current == Some(index);
                let is_shown = self.piece_editor.as_ref() == Some(&editor.downgrade());
                if !is_current || !is_shown {
                    self.open_piece(index, window, cx);
                }
            }
            Some(Role::Code { side, .. }) => self.follow(&editor, side, window, cx),
            None if path
                .extension()
                .is_some_and(|extension| extension == "pwpy") =>
            {
                let Some(manifest) = path.parent().map(|dir| dir.join(tour::MANIFEST)) else {
                    return;
                };
                let fs = self.fs.clone();
                cx.spawn_in(window, async move |this, cx| {
                    if !fs.is_file(&manifest).await {
                        return;
                    }
                    let path = tour::real(fs.as_ref(), &path).await;
                    let piece = move |tour: &Tour, _| match tour.role(&path) {
                        Some(Role::Piece(index)) => Some(*index),
                        _ => None,
                    };
                    this.update_in(cx, |this, window, cx| {
                        this.load_tour(manifest, piece, window, cx);
                    })
                    .ok();
                })
                .detach();
            }
            None => {}
        }
    }

    fn path_of(&self, item: &dyn ItemHandle, cx: &App) -> Option<PathBuf> {
        let path = item.project_path(cx)?;
        let path = self.project.read(cx).absolute_path(&path, cx)?;
        // The roles of a walkthrough use resolved paths, and the project keeps the path as given.
        Some(path.canonicalize().unwrap_or(path))
    }

    pub fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = &self.tour else { return };
        let last = tour.pieces.len() - 1;
        let index = self
            .current
            .map_or(0, |current| current.saturating_add_signed(delta).min(last));
        self.open_piece(index, window, cx);
    }

    pub fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.tour.clone() else {
            return self.say_there_is_none(cx);
        };
        let progress = (0..tour.pieces.len())
            .map(|i| self.progress(&tour, i))
            .collect();
        let guide = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.toggle_modal(window, cx, |window, cx| {
                    PiecePicker::new(guide, tour, progress, window, cx)
                });
            })
            .ok();
    }

    pub fn open_piece(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tour) = self.tour.clone() else {
            return;
        };
        self.current = Some(index);
        self.read.insert(tour.pieces[index].n);
        self.save(cx);
        self.follow_task = Task::ready(());
        self.opening = true;
        self.open_task = cx.spawn_in(window, async move |this, cx| {
            let result = Self::show_piece(&this, &tour, index, cx).await;
            this.update(cx, |this, cx| {
                this.opening = false;
                if let Err(error) = result {
                    this.report(error, cx);
                }
                this.write_state("openPiece", cx);
            })
            .ok();
        });
        cx.notify();
    }

    async fn show_piece(
        this: &WeakEntity<Self>,
        tour: &Arc<Tour>,
        index: usize,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let piece = &tour.pieces[index];
        let path = tour.piece_path(index);
        let project = this.read_with(cx, |this, _| this.project.clone())?;
        let buffer = project
            .update(cx, |project, cx| project.open_local_buffer(&path, cx))
            .await?;
        let right = this.update_in(cx, |this, window, cx| this.right_pane(window, cx))??;
        if let Some(file) = &piece.diff {
            Self::show_code(this, tour, file, Side::Now, cx).await?;
        }
        this.update_in(cx, |this, window, cx| {
            let editor = this.workspace.update(cx, |workspace, cx| {
                workspace.open_project_item::<Editor>(
                    Some(right.clone()),
                    buffer,
                    true,
                    true,
                    false,
                    false,
                    window,
                    cx,
                )
            })?;
            editor.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([Point::zero()..Point::zero()]);
                });
                // Its light bulb would cover the line numbers.
                editor.set_show_code_actions(false, cx);
            });
            this.piece_editor = Some(editor.downgrade());
            this.decorate(cx);
            // After the buttons are there, so that the ones above the first line are in view. The
            // links of a language server would push them out again, and lead to the same places.
            editor.update(cx, |editor, cx| {
                editor.disable_code_lens(cx);
                editor.set_scroll_position(gpui::Point::default(), window, cx)
            });
            this.follow(&editor, Side::Now, window, cx);
            this.clear_lights(cx);
            this.close_stale(tour, index, &right, window, cx);
            window.focus(&editor.focus_handle(cx), cx);
            anyhow::Ok(())
        })??;
        if let Some(focus) = &piece.focus {
            let target = Target {
                file: focus.file.clone(),
                side: Side::Now,
                lines: vec![(focus.first, focus.last)],
            };
            Self::light_code(this, tour, target, cx).await?;
        }
        Ok(())
    }

    fn alive(&self, pane: &Option<WeakEntity<Pane>>, cx: &App) -> Option<Entity<Pane>> {
        let pane = pane.as_ref()?.upgrade()?;
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).panes().contains(&pane).then_some(pane)
    }

    /// Where pieces go. Files that were already open keep their place on the left.
    fn right_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<Entity<Pane>> {
        if let Some(pane) = self.alive(&self.right, cx) {
            return Ok(pane);
        }
        let tour = self.tour.clone().context("no walkthrough is loaded")?;
        let is_piece = |item: &dyn ItemHandle| {
            let path = self.path_of(item, cx);
            path.is_some_and(|path| matches!(tour.role(&path), Some(Role::Piece(_))))
        };
        let workspace = self.workspace.upgrade().context("the window is gone")?;
        let active = workspace.read(cx).active_pane().clone();
        let has_other_items = active.read(cx).items().any(|item| !is_piece(&**item));
        let (left, right) = workspace.update(cx, |workspace, cx| {
            if let Some(left) = workspace.find_pane_in_direction(SplitDirection::Left, cx) {
                (Some(left), active)
            } else if has_other_items {
                let right = workspace.adjacent_pane_of(&active, window, cx);
                (Some(active), right)
            } else {
                (None, active)
            }
        });
        self.left = left.map(|left| left.downgrade());
        self.right = Some(right.downgrade());
        Ok(right)
    }

    /// Where the real code goes.
    fn left_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<Entity<Pane>> {
        let right = self.right_pane(window, cx)?;
        if let Some(left) = self.alive(&self.left, cx).filter(|left| *left != right) {
            return Ok(left);
        }
        let left = self.workspace.update(cx, |workspace, cx| {
            workspace.split_pane(right, SplitDirection::Left, window, cx)
        })?;
        self.left = Some(left.downgrade());
        Ok(left)
    }

    /// The diff of a file, or its version from before the pull request, on the left. The old text
    /// has its own tab because a narrow diff shows both versions in one column.
    async fn show_code(
        this: &WeakEntity<Self>,
        tour: &Arc<Tour>,
        file: &str,
        side: Side,
        cx: &mut AsyncWindowContext,
    ) -> Result<Entity<Editor>> {
        let left = this.update_in(cx, |this, window, cx| this.left_pane(window, cx))??;
        let open = this.update_in(cx, |this, window, cx| {
            this.shown.retain(|shown| shown.editor.upgrade().is_some());
            let shown = this
                .shown
                .iter()
                .find(|s| s.file == file && s.side == side)?;
            let (item, editor) = (shown.item, shown.editor.upgrade()?);
            let index = left.read(cx).items().position(|i| i.item_id() == item)?;
            left.update(cx, |left, cx| {
                if left.active_item_index() != index {
                    left.activate_item(index, false, false, window, cx);
                }
            });
            Some(editor)
        })?;
        if let Some(editor) = open {
            return Ok(editor);
        }

        let missing = || format!("{file} is not part of the walkthrough");
        let base = tour.code_path(file, Side::Base).with_context(missing)?;
        let now = tour.code_path(file, Side::Now).with_context(missing)?;
        let project = this.read_with(cx, |this, _| this.project.clone())?;
        let open = |path: PathBuf, cx: &mut AsyncWindowContext| {
            project.update(cx, |project, cx| project.open_local_buffer(path, cx))
        };
        let base = open(base, cx).await?;
        let now = open(now, cx).await?;
        // The old copy has another extension, so that no tool takes it for real code.
        cx.update(|_, cx| {
            let language = now.read(cx).language().cloned();
            base.update(cx, |base, cx| base.set_language(language, cx));
        })?;
        let diff = match side {
            Side::Now => Some(build_buffer_diff(&base, &now, cx).await?),
            Side::Base => None,
        };
        this.update_in(cx, |this, window, cx| {
            let workspace = this.workspace.upgrade().context("the window is gone")?;
            let item: Box<dyn ItemHandle> =
                workspace.update(cx, |workspace, cx| {
                    let project = workspace.project().clone();
                    let handle = cx.entity();
                    match diff {
                        Some(diff) => Box::new(cx.new(|cx| {
                            FileDiffView::new(base, now, diff, project, handle, window, cx)
                        })) as Box<dyn ItemHandle>,
                        None => Box::new(
                            cx.new(|cx| Editor::for_buffer(base, Some(project), window, cx)),
                        ),
                    }
                });
            let editor = item
                .act_as::<Editor>(cx)
                .context("the diff has no editor")?;
            left.update(cx, |left, cx| {
                left.add_item(item.boxed_clone(), false, false, None, window, cx);
            });
            this.shown.push(Shown {
                file: file.to_owned(),
                side,
                item: item.item_id(),
                editor: editor.downgrade(),
            });
            this.follow(&editor, side, window, cx);
            if let Some(split) = item.act_as::<SplittableEditor>(cx) {
                // The old side of the diff only exists while there is room for two columns.
                this.follow_old_side(&split, window, cx);
                cx.observe_in(&split, window, |this, split, window, cx| {
                    this.follow_old_side(&split, window, cx);
                })
                .detach();
            }
            Ok(editor)
        })?
    }

    fn follow_old_side(
        &mut self,
        split: &Entity<SplittableEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = split.read(cx).lhs_editor().cloned() {
            self.follow(&old, Side::Base, window, cx);
        }
    }

    /// Two tabs are enough: closes the other pieces and the code that this piece doesn't start on.
    fn close_stale(
        &mut self,
        tour: &Tour,
        index: usize,
        right: &Entity<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diff = tour.pieces[index].diff.as_deref();
        let is_kept = |shown: &Shown| shown.side == Side::Now && Some(shown.file.as_str()) == diff;
        let (kept, stale) = std::mem::take(&mut self.shown)
            .into_iter()
            .partition(is_kept);
        self.shown = kept;
        let stale = stale
            .iter()
            .map(|shown: &Shown| shown.item)
            .collect::<Vec<_>>();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        for pane in workspace.read(cx).panes().to_vec() {
            let items = pane.read(cx).items().filter(|item| {
                let role = self
                    .path_of(&***item, cx)
                    .and_then(|path| tour.role(&path).cloned());
                let is_stale_piece = match role {
                    Some(Role::Piece(piece)) => piece != index || pane != *right,
                    _ => false,
                };
                !item.is_dirty(cx) && (is_stale_piece || stale.contains(&item.item_id()))
            });
            let items = items.map(|item| item.item_id()).collect::<Vec<_>>();
            pane.update(cx, |pane, cx| {
                for item in items {
                    pane.remove_item(item, false, true, window, cx);
                }
            });
        }
    }

    fn decorate(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.decoration.take() {
            old.remove(cx);
        }
        let editor = self
            .piece_editor
            .as_ref()
            .and_then(|editor| editor.upgrade());
        if let (Some(tour), Some(index), Some(editor)) = (&self.tour, self.current, editor)
            && let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton()
        {
            let guide = cx.weak_entity();
            self.decoration = Some(Decoration::new(&editor, &buffer, tour, index, guide, cx));
        }
    }

    // ── Following the cursor ─────────────────────────────────────────────

    fn follow(
        &mut self,
        editor: &Entity<Editor>,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.followed
            .retain(|_, followed| followed.editor.upgrade().is_some());
        if self.followed.contains_key(&editor.entity_id()) {
            return;
        }
        let on_event = move |this: &mut Self,
                             editor: &Entity<Editor>,
                             event: &EditorEvent,
                             window: &mut Window,
                             cx: &mut Context<Self>| {
            // Only a cursor that the user moves is in the editor that has the focus.
            if matches!(event, EditorEvent::SelectionsChanged { local: true })
                && !this.opening
                && editor.focus_handle(cx).is_focused(window)
            {
                let editor = editor.downgrade();
                this.follow_task = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(FOLLOW_DELAY).await;
                    Self::cursor_moved(this, editor, side, cx).await.log_err();
                });
            }
        };
        let followed = Followed {
            editor: editor.downgrade(),
            _subscription: cx.subscribe_in(editor, window, on_event),
        };
        self.followed.insert(editor.entity_id(), followed);
    }

    async fn cursor_moved(
        this: WeakEntity<Self>,
        editor: WeakEntity<Editor>,
        side: Side,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let target = this.update(cx, |this, cx| {
            let (tour, editor) = (this.tour.clone()?, editor.upgrade()?);
            if this.piece_editor.as_ref() != Some(&editor.downgrade()) {
                this.light_piece(&tour, &editor, side, cx);
                return None;
            }
            let rows = editor.update(cx, |editor, cx| links::selected_rows(editor, cx));
            let rows = rows.into_iter().map(|(row, _)| row).collect::<Vec<_>>();
            let target = tour.pieces.get(this.current?)?.target(&rows)?;
            Some((tour, target))
        })?;
        if let Some((tour, target)) = target {
            Self::light_code(&this, &tour, target, cx).await?;
        }
        Ok(())
    }

    /// From a piece to the real lines. Opens the file if it isn't on screen.
    async fn light_code(
        this: &WeakEntity<Self>,
        tour: &Arc<Tour>,
        target: Target,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let editor = Self::show_code(this, tour, &target.file, target.side, cx).await?;
        this.update(cx, |this, cx| {
            this.clear_lights(cx);
            let rows = target
                .lines
                .iter()
                .map(|(first, last)| (first - 1, last - 1));
            let rows = rows.collect::<Vec<_>>();
            editor.update(cx, |editor, cx| links::light(editor, &rows, true, cx));
            this.last_hit = Some(Hit {
                file: target.file,
                side: target.side,
                lines: target.lines,
                pseudo_lines: Vec::new(),
            });
            this.write_state("highlight", cx);
        })
    }

    /// From a real line to the rows of the piece that explain it.
    fn light_piece(
        &mut self,
        tour: &Tour,
        editor: &Entity<Editor>,
        side: Side,
        cx: &mut Context<Self>,
    ) {
        let piece_editor = self
            .piece_editor
            .as_ref()
            .and_then(|editor| editor.upgrade());
        let file = self.file_of(tour, editor, cx);
        let (Some(piece_editor), Some(file), Some(index)) = (piece_editor, file, self.current)
        else {
            return;
        };
        let cursor = editor.update(cx, |editor, cx| links::cursor_row(editor, cx));
        let Some((row, in_old_text)) = cursor else {
            return;
        };
        let side = links::side_of(side, in_old_text);
        let hits = tour.pieces[index].explaining(&file, side, row + 1);
        self.clear_lights(cx);
        if hits.is_empty() {
            return;
        }
        let pseudo = hits.iter().map(|(row, _)| *row).collect::<Vec<_>>();
        let lines = hits.iter().map(|(_, lines)| *lines).collect::<Vec<_>>();
        let rows = pseudo.iter().map(|row| (*row, *row)).collect::<Vec<_>>();
        piece_editor.update(cx, |editor, cx| links::light(editor, &rows, true, cx));
        if !in_old_text {
            let rows = lines.iter().map(|(first, last)| (first - 1, last - 1));
            let rows = rows.collect::<Vec<_>>();
            editor.update(cx, |editor, cx| links::light(editor, &rows, false, cx));
        }
        self.last_hit = Some(Hit {
            file,
            side,
            lines,
            pseudo_lines: pseudo,
        });
        self.write_state("followReal", cx);
    }

    fn file_of(&self, tour: &Tour, editor: &Entity<Editor>, cx: &App) -> Option<String> {
        let split = |shown: &&Shown| {
            // The old side of a diff has no file of its own.
            let workspace = self.workspace.upgrade()?;
            let mut items = workspace.read(cx).items(cx);
            let item = items.find(|item| item.item_id() == shown.item)?;
            let split = item.act_as::<SplittableEditor>(cx)?;
            Some(split.read(cx).lhs_editor() == Some(editor))
        };
        let is_editor = |shown: &&Shown| shown.editor == editor.downgrade();
        let shown = self
            .shown
            .iter()
            .find(|s| is_editor(s) || split(s) == Some(true));
        if let Some(shown) = shown {
            return Some(shown.file.clone());
        }
        match tour.role(&self.path_of(editor, cx)?)? {
            Role::Code { file, .. } => Some(file.clone()),
            Role::Piece(_) => None,
        }
    }

    fn clear_lights(&mut self, cx: &mut Context<Self>) {
        for followed in self.followed.values() {
            followed.editor.update(cx, links::clear_light).ok();
        }
    }

    /// Selects a block of the piece and adds it to the conversation in the agent panel.
    pub fn ask(&mut self, start: u32, end: u32, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self
            .piece_editor
            .as_ref()
            .and_then(|editor| editor.upgrade());
        let Some(editor) = editor else { return };
        window.focus(&editor.focus_handle(cx), cx);
        editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let last = end.min(snapshot.max_point().row);
            let end = Point::new(last, snapshot.line_len(multi_buffer::MultiBufferRow(last)));
            // The button is on screen, so the block is too: scrolling would only jump sideways.
            let effects = SelectionEffects::no_scroll();
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([Point::new(start, 0)..end]);
            });
        });
        let action = zed_actions::agent::AddSelectionToThread.boxed_clone();
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    }

    // ── What the rest of the module shows ────────────────────────────────

    fn progress(&self, tour: &Tour, index: usize) -> Progress {
        match self.current == Some(index) {
            true => Progress::Current,
            false if self.read.contains(&tour.pieces[index].n) => Progress::Read,
            false => Progress::Unread,
        }
    }

    pub fn status_text(&self) -> Option<SharedString> {
        let tour = self.tour.as_ref()?;
        let text = match self.current.map(|index| &tour.pieces[index]) {
            None => "PR walkthrough".into(),
            Some(piece) if piece.n == 0 => "Start here".into(),
            Some(piece) => format!("Piece {}/{} · {}", piece.n, tour.last_n(), piece.title),
        };
        Some(text.into())
    }

    /// Writes what is on screen next to the walkthrough, so that a script can check it.
    fn write_state(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        self.state_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let state = this.update(cx, |this, cx| {
                let tour = this.tour.clone()?;
                Some((
                    tour.dir.join(STATE_FILE),
                    this.state(reason, &tour, cx),
                    this.fs.clone(),
                ))
            });
            if let Ok(Some((path, state, fs))) = state {
                fs.atomic_write(path, format!("{state:#}")).await.log_err();
            }
        });
    }

    fn state(&self, reason: &str, tour: &Tour, cx: &mut Context<Self>) -> serde_json::Value {
        let panes = [(1, &self.left), (2, &self.right)];
        let panes = panes.map(|(column, pane)| (column, self.alive(pane, cx)));
        let mut editors = Vec::new();
        let mut tabs = Vec::new();
        for (column, pane) in panes {
            let Some(pane) = pane else { continue };
            let active = pane.read(cx).active_item();
            let titles = pane.read(cx).items().map(|item| {
                let is_active = active
                    .as_ref()
                    .is_some_and(|a| a.item_id() == item.item_id());
                let title = item.tab_content_text(0, cx);
                if is_active {
                    format!("* {title}")
                } else {
                    title.to_string()
                }
            });
            tabs.push(json!({ "column": column, "tabs": titles.collect::<Vec<_>>() }));
            let Some(item) = active else { continue };
            let path = self.path_of(&*item, cx);
            if let Some(editor) = item.act_as::<Editor>(cx) {
                let (visible, cursor) = editor.update(cx, |editor, cx| {
                    (
                        links::visible_lines(editor, cx),
                        links::cursor_row(editor, cx),
                    )
                });
                editors.push(json!({
                    "path": path,
                    "column": column,
                    "visible": visible.into_iter().collect::<Vec<_>>(),
                    "selection": cursor.map(|(row, _)| row + 1),
                }));
            }
        }
        json!({
            "reason": reason,
            "at": chrono::Utc::now().to_rfc3339(),
            "current": self.current.map(|index| tour.pieces[index].n),
            "lastHit": self.last_hit,
            "editors": editors,
            "tabs": tabs,
        })
    }

    #[cfg(test)]
    pub(crate) fn test_state(
        &self,
    ) -> (Option<usize>, Option<Entity<Editor>>, Option<&Decoration>) {
        let editor = self
            .piece_editor
            .as_ref()
            .and_then(|editor| editor.upgrade());
        (self.current, editor, self.decoration.as_ref())
    }

    #[cfg(test)]
    pub(crate) fn test_left(&self, cx: &App) -> Option<Entity<Pane>> {
        self.alive(&self.left, cx)
    }

    #[cfg(test)]
    pub(crate) fn test_shown(&self) -> Vec<(String, Side, Entity<Editor>)> {
        let shown = self.shown.iter();
        shown
            .filter_map(|s| Some((s.file.clone(), s.side, s.editor.upgrade()?)))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn test_load(
        &mut self,
        manifest: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_tour(
            manifest.into(),
            |_, current| Some(current.unwrap_or(0)),
            window,
            cx,
        );
    }
}
