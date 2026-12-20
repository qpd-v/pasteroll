//! Session-local replay and editing for the most recently dispatched Multi-paste.
use super::joinpanel::{compose, preview_of, BatchRecipe, Sep, Style};
use super::*;
use crate::batchpaste::BatchMode;
use pasteroll_render::{panel_hit_at, PanelGroup, PanelHit, PanelView};
use zeroize::{Zeroize, Zeroizing};

pub(super) struct ReplayDraft {
    recipe: BatchRecipe,
    clip: usize,
    replacement: Option<Replacement>,
    preview: Zeroizing<String>,
    focus: usize,
    hover: Option<PanelHit>,
}

struct Replacement {
    ids: Vec<i64>,
    cursor: usize,
}

impl ReplayDraft {
    fn groups(&self) -> Vec<PanelGroup> {
        let actions = |label: String, names: &[&str]| PanelGroup {
            label,
            options: names.iter().map(|name| (*name).into()).collect(),
            selected: usize::MAX,
            toggled: Vec::new(),
        };
        if let Some(picker) = &self.replacement {
            return vec![actions(
                format!("Recent text {} of {}", picker.cursor + 1, picker.ids.len()),
                &["Previous", "Next"],
            )];
        }
        let mut groups = vec![
            actions(
                format!(
                    "Clip {} of {}",
                    (self.clip + 1).min(self.recipe.ids.len()),
                    self.recipe.ids.len()
                ),
                &["Previous", "Next", "Remove"],
            ),
            actions("Move selected clip".into(), &["Earlier", "Later"]),
        ];
        if let Some(mode) = self.recipe.mode {
            groups.push(PanelGroup {
                label: "Paste as".into(),
                options: ["Auto", "Chat", "Inline", "Files", "Paths"]
                    .map(String::from)
                    .to_vec(),
                selected: BatchMode::ALL.iter().position(|m| *m == mode).unwrap_or(0),
                toggled: Vec::new(),
            });
        } else {
            groups.push(PanelGroup {
                label: "Join with".into(),
                options: Sep::ALL.iter().map(|s| s.label().into()).collect(),
                selected: Sep::ALL
                    .iter()
                    .position(|s| *s == self.recipe.opts.sep)
                    .unwrap_or(0),
                toggled: Vec::new(),
            });
            groups.push(PanelGroup {
                label: "List style".into(),
                options: Style::ALL.iter().map(|s| s.label().into()).collect(),
                selected: Style::ALL
                    .iter()
                    .position(|s| *s == self.recipe.opts.style)
                    .unwrap_or(0),
                toggled: Vec::new(),
            });
        }
        groups
    }

    pub(super) fn view(&self, note: Option<&str>) -> PanelView {
        let groups = self.groups();
        let focus = if self.focus < groups.len() {
            self.focus
        } else {
            self.focus.min(groups.len() + 2)
        };
        PanelView {
            title: if self.replacement.is_some() {
                "Choose replacement text"
            } else {
                "Edit last batch"
            }
            .into(),
            groups,
            preview: self.preview.to_string(),
            note: note.unwrap_or("").into(),
            focus,
            hover: self.hover,
            secondary_label: Some(if self.replacement.is_some() {
                "Back"
            } else {
                "Replace"
            }),
            primary_label: Some(if self.replacement.is_some() {
                "Use clip"
            } else {
                "Paste"
            }),
        }
    }

    fn current_id(&self) -> Option<i64> {
        if let Some(picker) = &self.replacement {
            picker.ids.get(picker.cursor).copied()
        } else {
            self.recipe.ids.get(self.clip).copied()
        }
    }
}

impl Controller {
    pub(super) fn sync_replay_history(&mut self) {
        let revision = self.store.borrow().history_clear_revision().ok();
        if revision != self.history_clear_revision {
            self.history_clear_revision = revision;
            self.last_batch = None;
            self.close_replay();
        }
    }

    pub(super) fn open_last_batch(&mut self, p: &mut dyn Platform, paste: bool) {
        self.sync_replay_history();
        let Some(recipe) = self.last_batch.clone() else {
            return;
        };
        let Some(open) = self.open.as_mut() else {
            return;
        };
        open.ui.join = None;
        open.ui.dropdown_open = false;
        let focus = if recipe.mode.is_some() { 3 } else { 4 };
        open.ui.replay = Some(ReplayDraft {
            recipe,
            clip: 0,
            replacement: None,
            preview: Zeroizing::new(String::new()),
            focus,
            hover: None,
        });
        self.withdraw_warning();
        self.status = None;
        self.refresh_replay_preview();
        if paste {
            self.paste_replay(p);
        }
    }

    fn replay_draft(&mut self) -> Option<&mut ReplayDraft> {
        self.open.as_mut()?.ui.replay.as_mut()
    }

    pub(super) fn close_replay(&mut self) {
        if let Some(open) = self.open.as_mut() {
            open.ui.replay = None;
            self.withdraw_warning();
            self.dirty = true;
        }
    }

    /// Validate live history rather than substituting or skipping an item from the saved batch.
    fn missing_replay_clip(&self, ids: &[i64]) -> Option<usize> {
        let store = self.store.borrow();
        ids.iter()
            .position(|&id| !replay_clip_available(&store, id))
    }

    fn refresh_replay_preview(&mut self) {
        let id = self.replay_draft().and_then(|draft| draft.current_id());
        let preview = match id {
            Some(id) => {
                let store = self.store.borrow();
                if !replay_clip_available(&store, id) {
                    "Unavailable clip. Remove or replace it before pasting.".into()
                } else if let Ok(Some(mut info)) = store.info(id) {
                    let heading = match info.kind {
                        Kind::Text => "Text",
                        Kind::Files => "Files",
                        Kind::Image => "Image",
                    };
                    let detail = preview_of(&info.search);
                    info.search.zeroize();
                    format!("{heading}\n{detail}")
                } else {
                    "Unavailable clip".into()
                }
            }
            None => "No clips in this batch.".into(),
        };
        if let Some(draft) = self.replay_draft() {
            draft.preview = Zeroizing::new(preview);
        }
        self.dirty = true;
    }

    fn paste_replay(&mut self, p: &mut dyn Platform) {
        self.sync_replay_history();
        let Some(mut recipe) = self.replay_draft().map(|draft| draft.recipe.clone()) else {
            return;
        };
        if recipe.ids.is_empty() {
            self.flash("There are no clips to paste", p.now_ms());
            return;
        }
        if let Some(index) = self.missing_replay_clip(&recipe.ids) {
            if let Some(draft) = self.replay_draft() {
                draft.clip = index;
            }
            self.refresh_replay_preview();
            self.flash(
                "Part of the batch is unavailable. Review it before pasting.",
                p.now_ms(),
            );
            return;
        }
        if let Some(mode) = recipe.mode {
            if self.attachments_chosen(&recipe.ids) {
                self.start_batch_with_mode(p, recipe.ids, false, mode);
                return;
            }
            if matches!(mode, BatchMode::Files | BatchMode::Paths) {
                self.flash(
                    "This batch has only text. Choose Auto or Inline.",
                    p.now_ms(),
                );
                return;
            }
            recipe.mode = None;
        }
        let pieces = match self.load_pieces(&recipe.ids, p.line_break()) {
            Ok(pieces) if pieces.unreadable == 0 && pieces.skipped == 0 => pieces,
            Ok(_) => {
                self.flash("Part of the batch could not be read", p.now_ms());
                return;
            }
            Err(message) => {
                self.flash(message, p.now_ms());
                return;
            }
        };
        let text = compose(&pieces.items, &recipe.opts, &[], p.line_break());
        let warned = self.open.as_ref().is_some_and(|o| o.ui.warned);
        let snapshot = Zeroizing::new(text.clone());
        let result = self.paste_item(p, recipe.ids[0], Some(text), warned);
        self.joined_paste = None;
        match result {
            PasteCheck::Sent => {
                self.remember_batch(p, recipe, Some(&snapshot));
                self.close_replay();
            }
            PasteCheck::Warn(lines) => {
                if let Some(o) = self.open.as_mut() {
                    o.ui.warned = true;
                }
                self.flash(
                    &format!(
                        "{lines} lines may run commands in this terminal. Paste again to confirm."
                    ),
                    p.now_ms(),
                );
            }
            PasteCheck::Done => {}
        }
    }

    fn choose_replacement(&mut self, p: &mut dyn Platform) {
        let Some(current) = self.replay_draft().and_then(|draft| draft.current_id()) else {
            return;
        };
        let kind = self.store.borrow().kind(current).ok().flatten();
        if kind.is_some_and(|kind| kind != Kind::Text)
            && replay_clip_available(&self.store.borrow(), current)
        {
            self.flash("Choose a text clip in the batch to replace", p.now_ms());
            return;
        }
        let ids = self.store.borrow().recent_text_ids(100).unwrap_or_default();
        let Some(draft) = self.replay_draft() else {
            return;
        };
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|id| !draft.recipe.ids.contains(id))
            .collect();
        if ids.is_empty() {
            self.flash(
                "Copy new text first, then reopen the batch and choose Replace",
                p.now_ms(),
            );
            return;
        }
        draft.replacement = Some(Replacement { ids, cursor: 0 });
        draft.focus = 1;
        draft.hover = None;
        self.refresh_replay_preview();
    }

    fn replay_action(&mut self, p: &mut dyn Platform, hit: PanelHit) {
        // Every edit invalidates a previous confirmation about terminal input.
        if hit != PanelHit::Paste {
            self.withdraw_warning();
        }
        if let Some(draft) = self.replay_draft() {
            if let Some(picker) = &mut draft.replacement {
                match hit {
                    PanelHit::Option(0, step) => {
                        picker.cursor = wrapped_index(picker.cursor, picker.ids.len(), step == 1);
                    }
                    PanelHit::Paste => {
                        draft.recipe.ids[draft.clip] = picker.ids[picker.cursor];
                        draft.replacement = None;
                        draft.focus = 0;
                        draft.hover = None;
                    }
                    PanelHit::Copy | PanelHit::Cancel => {
                        draft.replacement = None;
                        draft.focus = 0;
                        draft.hover = None;
                    }
                    _ => {}
                }
                self.status = None;
                self.refresh_replay_preview();
                return;
            }
        }
        match hit {
            PanelHit::Paste => self.paste_replay(p),
            PanelHit::Copy => self.choose_replacement(p),
            PanelHit::Cancel => self.close_replay(),
            PanelHit::Option(group, choice) => {
                let Some(draft) = self.replay_draft() else {
                    return;
                };
                let len = draft.recipe.ids.len();
                match (group, choice) {
                    (0, 0 | 1) if len > 0 => {
                        draft.clip = wrapped_index(draft.clip, len, choice == 1)
                    }
                    (0, 2) if len > 0 => {
                        draft.recipe.ids.remove(draft.clip);
                        draft.clip = draft.clip.min(draft.recipe.ids.len().saturating_sub(1));
                    }
                    (1, 0 | 1) if len > 0 => {
                        let next = if choice == 0 {
                            draft.clip.saturating_sub(1)
                        } else {
                            (draft.clip + 1).min(len - 1)
                        };
                        draft.recipe.ids.swap(draft.clip, next);
                        draft.clip = next;
                    }
                    (2, i) if draft.recipe.mode.is_some() => {
                        draft.recipe.mode = BatchMode::ALL.get(i).copied()
                    }
                    (2, i) if i < Sep::ALL.len() => draft.recipe.opts.sep = Sep::ALL[i],
                    (3, i) if i < Style::ALL.len() => draft.recipe.opts.style = Style::ALL[i],
                    _ => {}
                }
                self.status = None;
                self.refresh_replay_preview();
            }
        }
    }

    pub(super) fn replay_event(&mut self, p: &mut dyn Platform, event: Event, now: u64) -> bool {
        let Some(draft) = self.replay_draft() else {
            return false;
        };
        let groups = draft.groups();
        let focus = draft.focus;
        let hover = draft.hover;
        match event {
            Event::Key(key, generation) => {
                if !self.live(p, generation) {
                    return true;
                }
                self.touch(p, now);
                match key {
                    Key::Escape => self.replay_action(p, PanelHit::Cancel),
                    Key::Tab => {
                        if let Some(draft) = self.replay_draft() {
                            draft.focus = (focus + 1) % (groups.len() + 3);
                        }
                        self.dirty = true;
                    }
                    Key::Enter => {
                        let hit = if focus == groups.len() + 2 {
                            PanelHit::Cancel
                        } else if focus == groups.len() + 1 {
                            PanelHit::Copy
                        } else if focus < groups.len() {
                            hover
                                .filter(
                                    |h| matches!(h, PanelHit::Option(group, _) if *group == focus),
                                )
                                .unwrap_or(PanelHit::Option(
                                    focus,
                                    groups[focus].selected.min(groups[focus].options.len() - 1),
                                ))
                        } else {
                            PanelHit::Paste
                        };
                        self.replay_action(p, hit);
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down if focus < groups.len() => {
                        let forward = matches!(key, Key::Right | Key::Down);
                        let group = &groups[focus];
                        let current = match hover {
                            Some(PanelHit::Option(g, i)) if g == focus => i,
                            _ => group.selected,
                        };
                        let option = if current >= group.options.len() {
                            if forward {
                                0
                            } else {
                                group.options.len() - 1
                            }
                        } else {
                            wrapped_index(current, group.options.len(), forward)
                        };
                        if let Some(draft) = self.replay_draft() {
                            draft.hover = Some(PanelHit::Option(focus, option));
                        }
                        self.dirty = true;
                    }
                    _ => {}
                }
                true
            }
            Event::Mouse(mouse) => {
                self.touch(p, now);
                let mut vm = self.view_model();
                let hit = panel_hit_at(&vm, self.size_dip(), self.overlay.scale, mouse.x, mouse.y);
                vm.wipe();
                if let Some(draft) = self.replay_draft() {
                    draft.hover = hit;
                }
                if mouse.kind == MouseKind::Down {
                    if let Some(hit) = hit {
                        self.replay_action(p, hit);
                    }
                }
                self.dirty = true;
                true
            }
            Event::ClickCancel(generation) => {
                if self.live(p, generation) {
                    self.close_replay();
                }
                true
            }
            Event::ClickPaste(_)
            | Event::ClickOutside(_)
            | Event::Step(..)
            | Event::Wheel(..)
            | Event::OverlayWheel(_)
            | Event::ViewerMouse(_) => true,
            _ => false,
        }
    }
}

fn wrapped_index(index: usize, count: usize, forward: bool) -> usize {
    if forward {
        (index + 1) % count
    } else {
        (index + count - 1) % count
    }
}

fn replay_clip_available(store: &Store, id: i64) -> bool {
    if store.is_trashed(id).ok() != Some(false) {
        return false;
    }
    match store.kind(id).ok().flatten() {
        Some(Kind::Text | Kind::Image) => true, // the existing preparation path reads the body
        Some(Kind::Files) => store.files(id).ok().flatten().is_some_and(|files| {
            !files.is_empty()
                && files.iter().all(|file| {
                    let path = std::path::Path::new(file);
                    path.is_file() && std::fs::File::open(path).is_ok()
                })
        }),
        None => false,
    }
}
