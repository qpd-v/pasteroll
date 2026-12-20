//! Choosing several clips in the Complete carousel and pasting or copying them together.
//!
//! Ctrl+click chooses text/file clips; with Multi-paste on it also chooses images. Outside a
//! selection, Ctrl+click on an image opens Advanced Image Paste.
//! Ctrl+Shift+click chooses everything from the last clip chosen to the one clicked. The Multi-paste button switches on the same thing for plain clicks
//! (Shift+click for a range). The chosen text clips are joined, one per line, in the order they were
//! chosen. Clicking where the text should go pastes it, Ctrl+C (or Copy in the right-click menu)
//! puts it on the clipboard instead. Attachment batches offer chat delivery, inline content,
//! attachments, or paths, using the destination's remembered mode. No Bloat
//! has none of this: it shows one clip at a time.

use super::joinpanel::{compose, JoinOptions};
use super::*;
use pasteroll_render::MenuView;

/// At most this many clips can be chosen at once.
const PICKS_MAX: usize = 500;


/// The right-click menu: where it was opened (DIP) and the entry under the pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuKind {
    /// The chosen clips: Copy, Clear selection.
    Picks,
    /// A pinned clip's tile.
    Pin(i64),
    /// Where to move the chosen clips: Back, then the rolls (see `rolls.rs`).
    MoveTo,
}

#[derive(Clone, Copy)]
pub(super) struct Menu {
    pub at: (f32, f32),
    pub hover: Option<usize>,
    pub kind: MenuKind,
    /// The clip the menu was opened on, when it is not one of the chosen clips: the menu acts on that
    /// clip alone and the choice is left as it was. `None`: it acts on the chosen clips.
    pub target: Option<i64>,
}

/// What a line of the Copy menu does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuEntry {
    RetryAttachments,
    ReplayBatch,
    EditBatch,
    Copy,
    SaveAs,
    ClearChoice,
    ShareWithAgent,
    ClearShared,
    MoveToRoll,
}

impl MenuEntry {
    /// The lines, in order: "Save as..." only for a single clip, "Clear selection" only while
    /// something is chosen. "Share with agent..." is always available (and "Clear shared items"
    /// appears while a handoff is active), leaving "Move to roll >" at the bottom.
    pub(super) fn all(has_picks: bool, clips: usize, retry: bool, replay: bool, has_handoff: bool) -> Vec<MenuEntry> {
        let mut v = vec![MenuEntry::Copy];
        if retry { v.push(MenuEntry::RetryAttachments); }
        if replay { v.extend([MenuEntry::ReplayBatch, MenuEntry::EditBatch]); }
        if clips == 1 {
            v.push(MenuEntry::SaveAs);
        }
        if has_picks {
            v.push(MenuEntry::ClearChoice);
        }
        v.push(MenuEntry::ShareWithAgent);
        if has_handoff {
            v.push(MenuEntry::ClearShared);
        }
        v.push(MenuEntry::MoveToRoll);
        v
    }
}

impl Menu {
    /// `clips` is how many clips the menu acts on, `has_picks` whether any are chosen, `move_items`
    /// the lines of the "Move to roll" menu.
    pub(super) fn view(self, clips: usize, has_picks: bool, move_items: &[String], retry: bool, replay: bool, has_handoff: bool) -> MenuView {
        if let MenuKind::Pin(_) = self.kind {
            let (items, dots) = super::pins::menu_entries();
            return MenuView { items, at: self.at, hover: self.hover, dots };
        }
        if self.kind == MenuKind::MoveTo {
            return MenuView { items: move_items.to_vec(), at: self.at, hover: self.hover, dots: Vec::new() };
        }
        let items = MenuEntry::all(has_picks, clips, retry, replay, has_handoff)
            .into_iter()
            .map(|e| match e {
                MenuEntry::Copy if clips > 1 => format!("Copy {clips} clips"),
                MenuEntry::Copy => "Copy".to_owned(),
                MenuEntry::ReplayBatch => "Replay last batch".to_owned(),
                MenuEntry::EditBatch => "Edit last batch...".to_owned(),
                MenuEntry::RetryAttachments => "Retry attachments only".to_owned(),
                MenuEntry::SaveAs => "Save as...".to_owned(),
                MenuEntry::ClearChoice => "Clear selection".to_owned(),
                MenuEntry::ShareWithAgent if clips > 1 => format!("Share {clips} clips with agent..."),
                MenuEntry::ShareWithAgent => "Share with agent...".to_owned(),
                MenuEntry::ClearShared => "Clear shared items".to_owned(),
                MenuEntry::MoveToRoll => "Move to roll >".to_owned(),
            })
            .collect();
        MenuView { items, at: self.at, hover: self.hover, dots: Vec::new() }
    }
}

/// The footer while clips are chosen.
pub(super) fn footer_text(n: usize, multi_on: bool, kept: bool) -> String {
    // pinned open: no keyboard, and the Paste button stands in for the click where to paste
    if kept {
        return match n {
            0 => "Multi-paste: click clips to choose them, then press Paste.".to_owned(),
            1 => "1 chosen. Click more, then press Paste. Right-click for Copy or Clear.".to_owned(),
            _ => format!("{n} chosen. Press Paste (Ctrl+click for options). Right-click for Copy or Clear."),
        };
    }
    match (n, multi_on) {
        (0, _) => "Multi-paste: click clips, or hold Shift and press Down. Ctrl+A chooses all.".to_owned(),
        (1, true) => "1 chosen. Click or Shift+Down for more. Click where to paste.".to_owned(),
        (1, false) => "1 chosen. Ctrl+click text or files. Click where to paste, Ctrl+C copies.".to_owned(),
        _ => format!("{n} chosen. Click where to paste (hold Ctrl for options), Ctrl+C copies."),
    }
}

/// Chosen clips joined into one text.
struct Joined {
    text: String,
    /// How many clips went into `text`.
    used: usize,
    /// How many were left out because they are pictures.
    skipped: usize,
    /// How many were left out because they could not be read (gone, or damaged).
    unreadable: usize,
}

impl Drop for Joined {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.text.zeroize();
    }
}

impl Controller {
    fn multi_allowed(&self) -> bool {
        self.ui_mode == UiMode::Complete && self.viewer.is_none() && self.editor.is_none()
    }

    /// Two or more clips are chosen (for the options card).
    pub(super) fn multi_picks_two(&self) -> bool {
        self.multi_allowed() && self.open.as_ref().is_some_and(|o| o.ui.picks.len() >= 2)
    }

    /// Ids of the rows drawn (the loaded stretch of history around the shown clip), and the index
    /// of the shown clip among them.
    pub(super) fn row_ids(&self) -> (Vec<i64>, usize) {
        let Some(s) = self.open.as_ref().and_then(|o| o.session.as_ref()) else { return (Vec::new(), 0) };
        let (items, cur) = s.window_items();
        // No Bloat shows the one clip, not the list around it
        let (before, after) = if self.ui_mode == UiMode::NoBloat { (0, 0) } else { self.rows_span() };
        let lo = cur.saturating_sub(before);
        let hi = (cur + 1 + after).min(items.len());
        (items[lo..hi].iter().map(|i| i.id).collect(), cur - lo)
    }

    /// The content of clip `id`, as what would be put on the clipboard.
    pub(super) fn clip_payload(&self, id: i64) -> Option<Payload> {
        let st = self.store.borrow();
        match st.kind(id) {
            Ok(Some(Kind::Text)) => st.text(id).ok().flatten().map(Payload::Text),
            Ok(Some(Kind::Files)) => st.files(id).ok().flatten().map(Payload::Files),
            Ok(Some(Kind::Image)) => st.image_png(id).ok().flatten().map(Payload::Image),
            _ => None,
        }
    }

    /// Is the right-click menu closed by this? (`true` if one was open.)
    /// Opens a menu of `kind` where the last one was.
    fn open_menu(&mut self, at: (f32, f32), kind: MenuKind, target: Option<i64>) {
        if let Some(o) = self.open.as_mut() {
            o.ui.menu = Some(Menu { at, hover: None, kind, target });
            self.dirty = true;
        }
    }

    pub(super) fn close_menu(&mut self) -> bool {
        let closed = self.open.as_mut().is_some_and(|o| o.ui.menu.take().is_some());
        if closed {
            self.dirty = true;
        }
        closed
    }

    /// Esc: forget the chosen clips. `false` when none were chosen.
    pub(super) fn clear_picks(&mut self) -> bool {
        match self.open.as_mut() {
            Some(o) if !o.ui.picks.is_empty() => {
                o.ui.picks.clear();
                o.ui.pick_anchor = None;
                self.dirty = true;
                self.withdraw_warning();
                true
            }
            _ => false,
        }
    }

    /// The image editor opens for the shown picture unless several clips are chosen. One chosen clip
    /// that is the picture itself still counts as "no choice".
    pub(super) fn picks_allow_editor(&self) -> bool {
        self.open.as_ref().is_some_and(|o| {
            o.ui.picks.is_empty() || (o.ui.picks.len() == 1 && Some(o.ui.picks[0]) == o.current_id())
        })
    }

    /// Mouse handling for choosing clips and for the right-click menu. `true` = the event is used.
    pub(super) fn multi_mouse(&mut self, p: &mut dyn Platform, m: MouseEvent, hit: Hit, scale: f32, now: u64) -> bool {
        if !self.multi_allowed() || self.open.is_none() {
            return false;
        }
        let row_id = |s: &Self| {
            let (ids, active) = s.row_ids();
            match hit {
                Hit::Row(i) => ids.get(i).copied(),
                Hit::Body { .. } => ids.get(active).copied(),
                _ => None,
            }
        };
        match m.kind {
            MouseKind::RightDown => {
                self.close_menu();
                if let Hit::Pin(i) = hit {
                    if let (Some(id), Some(o)) = (self.pin_menu_target(i), self.open.as_mut()) {
                        o.ui.menu = Some(Menu { at: (m.x / scale, m.y / scale), hover: None, kind: MenuKind::Pin(id), target: None });
                        self.dirty = true;
                    }
                    return true;
                }
                let Some(id) = row_id(self) else { return true };
                if let Some(o) = self.open.as_mut() {
                    // a right click on a clip that is not chosen opens the menu for that clip alone: it
                    // does not choose it (that would turn on the multiple-paste look), the card stays
                    let target = if o.ui.picks.contains(&id) { None } else { Some(id) };
                    o.ui.menu = Some(Menu { at: (m.x / scale, m.y / scale), hover: None, kind: MenuKind::Picks, target });
                    self.dirty = true;
                }
                self.withdraw_warning();
                true
            }
            MouseKind::Down | MouseKind::DoubleClick => {
                if self.open.as_ref().is_some_and(|o| o.ui.menu.is_some()) {
                    let shown = self.open.as_ref().and_then(|o| o.ui.menu);
                    let (kind, at) = (shown.map(|m| m.kind), shown.map_or((0.0, 0.0), |m| m.at));
                    let target = shown.and_then(|m| m.target);
                    let has_picks = self.open.as_ref().is_some_and(|o| !o.ui.picks.is_empty());
                    let ids = self.menu_ids(target);
                    self.close_menu();
                    if let (Hit::MenuItem(i), Some(MenuKind::Pin(id))) = (hit, kind) {
                        self.pin_menu_pick(p, id, i, now);
                        return true;
                    }
                    if let (Hit::MenuItem(i), Some(MenuKind::MoveTo)) = (hit, kind) {
                        if i == 0 {
                            self.open_menu(at, MenuKind::Picks, target);
                        } else {
                            match self.move_targets().get(i - 1).copied() {
                                Some(super::rolls::MoveTarget::Roll(roll)) => self.move_clips_to(p, ids, roll, now),
                                Some(super::rolls::MoveTarget::NewRoll(side)) => self.begin_new_roll(p, ids, side, now),
                                None => {}
                            }
                        }
                        return true;
                    }
                    if let (Hit::MenuItem(i), Some(MenuKind::Picks)) = (hit, kind) {
                        match MenuEntry::all(has_picks, ids.len(), self.attachment_retry.is_some(), self.last_batch.is_some(), self.has_handoff).get(i) {
                            Some(MenuEntry::RetryAttachments) => self.retry_attachments(p),
                            Some(MenuEntry::ReplayBatch) => self.open_last_batch(p, true),
                            Some(MenuEntry::EditBatch) => self.open_last_batch(p, false),
                            Some(MenuEntry::Copy) => self.copy_ids(p, ids, None, now),
                            Some(MenuEntry::SaveAs) => {
                                if let Some(id) = ids.first().copied() {
                                    self.save_clip(p, id, None, now, false);
                                }
                            }
                            Some(MenuEntry::ClearChoice) => {
                                self.clear_picks();
                            }
                            Some(MenuEntry::ShareWithAgent) => self.open_share_panel(p, ids, now),
                            Some(MenuEntry::ClearShared) => self.clear_active_handoff(p, now),
                            Some(MenuEntry::MoveToRoll) => self.open_menu(at, MenuKind::MoveTo, target),
                            None => {}
                        }
                    }
                    // a click that only closes the menu does nothing else
                    return true;
                }
                if hit == Hit::MultiButton {
                    self.toggle_multi_mode();
                    return true;
                }
                let mods = p.modifiers_now();
                let multi_on = self.open.as_ref().is_some_and(|o| o.ui.multi_on);
                // with Multi-paste on a plain click chooses; otherwise it takes Ctrl
                if mods.alt || !(mods.ctrl || multi_on) {
                    return false;
                }
                let Some(id) = row_id(self) else { return false };
                if mods.ctrl && !multi_on {
                    let current = self.current_id();
                    if let Some(o) = self.open.as_mut() {
                        o.ui.multi_on = true;
                        o.ui.dropdown_open = false;
                        // Ctrl+click extends the current clip into a selection. The button has
                        // its own empty-selection entry path below.
                        if o.ui.picks.is_empty() && current != Some(id) {
                            if let Some(active) = current { o.ui.picks.push(active); o.ui.pick_anchor = Some(active); }
                        }
                    }
                    self.dirty = true;
                }
                if mods.shift {
                    self.pick_range(id, now);
                } else {
                    self.pick_toggle(id, now);
                }
                true
            }
            _ => false,
        }
    }

    /// Explicitly toggling Multi-paste starts with no clips selected.
    fn toggle_multi_mode(&mut self) {
        if let Some(o) = self.open.as_mut() {
            o.ui.multi_on = !o.ui.multi_on;
            o.ui.picks.clear();
            o.ui.pick_anchor = None;
            o.ui.dropdown_open = false;
            self.dirty = true;
        }
        // pinned open there is no Esc to forget the choice: switching Multi-paste off does it
        if self.open.as_ref().is_some_and(|o| o.kept && !o.ui.multi_on) {
            self.clear_picks();
        }
        self.withdraw_warning();
    }

    /// Ctrl+M: Multi-paste on or off. Switching it on starts the keyboard choosing from the clip shown:
    /// Shift+Down then chooses it and the next one, and so on.
    pub(super) fn toggle_multi_key(&mut self) {
        if !self.multi_allowed() || self.open.is_none() {
            return;
        }
        self.toggle_multi_mode();
        if let Some(o) = self.open.as_mut() {
            if o.ui.multi_on && o.ui.pick_anchor.is_none() {
                o.ui.pick_anchor = o.current_id();
            }
        }
    }

    /// Ctrl+A: chooses every clip in the list (the loaded stretch of history that matches the search).
    pub(super) fn pick_all(&mut self, now: u64) {
        if !self.multi_allowed() || self.open.is_none() {
            return;
        }
        let ids = self.history_ids();
        let mut full = false;
        if let Some(o) = self.open.as_mut() {
            for id in ids {
                if o.ui.picks.contains(&id) {
                    continue;
                }
                if o.ui.picks.len() >= PICKS_MAX {
                    full = true;
                    break;
                }
                o.ui.picks.push(id);
            }
            if o.ui.pick_anchor.is_none() {
                o.ui.pick_anchor = o.ui.picks.first().copied();
            }
            self.dirty = true;
        }
        self.withdraw_warning();
        if full {
            self.flash(&format!("At most {PICKS_MAX} clips can be chosen at once"), now);
        }
    }

    /// Space, with Multi-paste on and nothing typed in the search box: chooses the clip shown, or takes
    /// it out again.
    pub(super) fn space_chooses(&self) -> bool {
        self.multi_allowed() && self.open.as_ref().is_some_and(|o| o.ui.multi_on && o.query.is_empty() && !o.adding_filter)
    }

    pub(super) fn pick_current(&mut self, now: u64) {
        if let Some(id) = self.current_id() {
            self.pick_toggle(id, now);
        }
    }

    /// Ctrl or Shift with Up or Down. With Multi-paste on they move to the neighbouring clip and choose:
    /// Ctrl adds each clip it lands on, Shift grows the chosen stretch from where it started, and
    /// walking back shrinks it. Otherwise they are the plain arrows.
    pub(super) fn pick_key(&mut self, p: &mut dyn Platform, key: Key, now: u64) {
        let down = matches!(key, Key::CtrlDown | Key::ShiftDown);
        let on = self.multi_allowed() && self.open.as_ref().is_some_and(|o| o.ui.multi_on);
        let before = self.current_id();
        self.step(p, down);
        if !on {
            return;
        }
        let (Some(before), Some(after)) = (before, self.current_id()) else { return };
        if before == after {
            return; // the end of the list
        }
        let ids = self.history_ids();
        let mut full = false;
        if let Some(o) = self.open.as_mut() {
            let add = |o: &mut Open, id: i64, full: &mut bool| {
                if o.ui.picks.contains(&id) {
                    return;
                }
                if o.ui.picks.len() >= PICKS_MAX {
                    *full = true;
                } else {
                    o.ui.picks.push(id);
                }
            };
            if matches!(key, Key::CtrlUp | Key::CtrlDown) {
                if o.ui.picks.is_empty() {
                    add(o, before, &mut full);
                }
                add(o, after, &mut full);
                o.ui.pick_anchor = Some(after);
            } else {
                let anchor = o.ui.pick_anchor.filter(|a| ids.contains(a)).unwrap_or(before);
                o.ui.pick_anchor = Some(anchor);
                let pos = |id: i64| ids.iter().position(|k| *k == id);
                let away = match (pos(anchor), pos(before), pos(after)) {
                    (Some(a), Some(b), Some(c)) => c.abs_diff(a) > b.abs_diff(a),
                    _ => true,
                };
                if away {
                    add(o, before, &mut full);
                    add(o, after, &mut full);
                } else if before != anchor {
                    o.ui.picks.retain(|k| *k != before);
                }
            }
            self.dirty = true;
        }
        self.withdraw_warning();
        if full {
            self.flash(&format!("At most {PICKS_MAX} clips can be chosen at once"), now);
        }
    }

    /// Ctrl+click: chooses the clip, or takes it out again.
    fn pick_toggle(&mut self, id: i64, now: u64) {
        let Some(o) = self.open.as_mut() else { return };
        if let Some(at) = o.ui.picks.iter().position(|k| *k == id) {
            o.ui.picks.remove(at);
        } else if o.ui.picks.len() >= PICKS_MAX {
            self.flash(&format!("At most {PICKS_MAX} clips can be chosen at once"), now);
            return;
        } else {
            o.ui.picks.push(id);
        }
        o.ui.pick_anchor = Some(id);
        self.dirty = true;
        self.withdraw_warning();
    }

    /// Ctrl+Shift+click: chooses every clip from the anchor to `id`, in the order walked from the
    /// anchor. Only the stretch of history that is loaded can be walked (around 300 clips about the
    /// one shown); with no anchor, or one outside it, this is a plain Ctrl+click.
    fn pick_range(&mut self, id: i64, now: u64) {
        let Some(o) = self.open.as_ref() else { return };
        let ids: Vec<i64> = o
            .session
            .as_ref()
            .map(|s| s.window_items().0.iter().map(|i| i.id).collect())
            .unwrap_or_default();
        let ends = o
            .ui
            .pick_anchor
            .and_then(|a| Some((ids.iter().position(|k| *k == a)?, ids.iter().position(|k| *k == id)?)));
        let Some((from, to)) = ends else {
            self.pick_toggle(id, now);
            return;
        };
        let span: Vec<i64> = if from <= to {
            ids[from..=to].to_vec()
        } else {
            ids[to..=from].iter().rev().copied().collect()
        };
        let Some(o) = self.open.as_mut() else { return };
        let mut full = false;
        for k in span {
            if o.ui.picks.contains(&k) {
                continue;
            }
            if o.ui.picks.len() >= PICKS_MAX {
                full = true;
                break;
            }
            o.ui.picks.push(k);
        }
        // the anchor stays: a second Ctrl+Shift+click grows or shrinks the walk from the same clip
        self.dirty = true;
        self.withdraw_warning();
        if full {
            self.flash(&format!("At most {PICKS_MAX} clips can be chosen at once"), now);
        }
    }

    /// The text of `picks`, one clip per line.
    fn join_picks(&self, picks: &[i64], line_break: &str) -> Result<Joined, &'static str> {
        let pieces = self.load_pieces(picks, line_break)?;
        let text = compose(&pieces.items, &JoinOptions::default(), &[], line_break);
        Ok(Joined { text, used: pieces.items.len(), skipped: pieces.skipped, unreadable: pieces.unreadable })
    }

    /// Keeps a multi-paste in history as one text clip (shown with the multi-paste badge), unless
    /// recording is paused. Failing to keep it never stops the paste.
    pub(super) fn record_joined(&mut self, p: &mut dyn Platform, text: &str, clips: usize) {
        if self.is_paused() {
            return;
        }
        let now = p.now_secs();
        let kept = self.store.borrow_mut().add_joined_text(text, now, clips);
        match kept {
            Ok(_) => p.log(&format!("kept a multi-paste of {clips} clips in history")),
            Err(e) => p.log(&format!("could not keep the multi-paste in history: {e}")),
        }
    }

    pub(super) fn remember_batch(&mut self, p: &mut dyn Platform, recipe: super::joinpanel::BatchRecipe, text: Option<&str>) {
        if !self.is_paused() && recipe.ids.len() > 1 {
            let mut st = self.store.borrow_mut();
            let snapshot = zeroize::Zeroizing::new(text.map(str::to_owned).unwrap_or_else(|| {
                recipe.ids.iter().filter_map(|&id| {
                    if let Some(text) = st.text(id).ok().flatten() {
                        Some(text)
                    } else {
                        st.files(id).ok().flatten().map(|files| files.join("\n"))
                    }
                }).collect::<Vec<_>>().join(p.line_break())
            }));
            if let Err(error) = st.add_batch(&recipe.ids, &snapshot, p.now_secs()) {
                p.log(&format!("could not keep the batch in history: {error}"));
            }
        }
        self.last_batch = Some(recipe);
    }

    /// Enter, or a click where the text should go, with clips chosen.
    pub(super) fn confirm_picks(&mut self, p: &mut dyn Platform) {
        let Some(open) = self.open.as_ref() else { return };
        let (picks, warned) = (open.ui.picks.clone(), open.ui.warned);
        if picks.len()>1 && self.attachments_chosen(&picks) {self.start_image_batch(p,picks,false,false);return;}
        let now = p.now_ms();
        let mut joined = None;
        let (id, selection) = match picks.as_slice() {
            [] => return,
            // one clip: pasted as itself, so a picture stays a picture
            [only] => (*only, None),
            many => match self.join_picks(many, p.line_break()) {
                Ok(j) if j.used > 0 => {
                    if j.skipped + j.unreadable > 0 {
                        p.log(&format!("{} clip(s) left out of a multiple paste", j.skipped + j.unreadable));
                    }
                    joined = (j.used > 1).then_some(j.used);
                    (many[0], Some(j.text.clone()))
                }
                Ok(_) => {
                    self.flash("Pictures cannot be joined into text. Choose text clips.", now);
                    return;
                }
                Err(why) => {
                    self.flash(why, now);
                    return;
                }
            },
        };
        let snapshot = zeroize::Zeroizing::new(selection.as_ref().cloned().unwrap_or_default());
        // The batch entry replaces the plain joined-text history entry for a complete batch.
        self.joined_paste = joined.filter(|n| *n != picks.len());
        let checked = self.paste_item(p, id, selection, warned);
        self.joined_paste = None;
        if matches!(checked, PasteCheck::Sent) && joined == Some(picks.len()) {
            self.remember_batch(p, super::joinpanel::BatchRecipe {
                ids: picks,
                mode: None,
                opts: super::joinpanel::JoinOptions::default(),
            }, Some(&snapshot));
        }
        if let PasteCheck::Warn(lines) = checked {
            if let Some(o) = self.open.as_mut() {
                o.ui.warned = true;
            }
            // Stays up until the user decides: Enter to paste, anything else to back out.
            let kept = self.open.as_ref().is_some_and(|o| o.kept);
            self.status = Some(Status {
                text: if kept {
                    format!("{lines} line(s) into a terminal may run commands. Press Paste again to go ahead.")
                } else {
                    format!("{lines} line(s) into a terminal may run commands. Enter pastes, Esc cancels.")
                },
                until_ms: if kept { p.now_ms() + 8_000 } else { u64::MAX },
            });
            self.dirty = true;
        }
    }

    /// Ctrl+C or Copy in the menu: the chosen clips (or the one shown, when none are chosen) go on
    /// the clipboard, nothing is pasted, and the carousel closes. Pasteroll's own writes are not
    /// recorded again.
    pub(super) fn copy_picks(&mut self, p: &mut dyn Platform, now: u64) {
        let Some(o) = self.open.as_ref() else { return };
        let ids: Vec<i64> = if o.ui.picks.is_empty() { o.current_id().into_iter().collect() } else { o.ui.picks.clone() };
        let highlighted = if o.ui.picks.is_empty() { self.selected_text() } else { None };
        self.copy_ids(p, ids, highlighted, now);
    }

    /// Copies these clips (joined, when there are several), or `highlighted`, the part of the shown
    /// clip that is selected.
    pub(super) fn copy_ids(&mut self, p: &mut dyn Platform, ids: Vec<i64>, highlighted: Option<String>, now: u64) {
        if highlighted.is_none() && self.attachments_chosen(&ids)
            && (ids.len() > 1 || ids.first().is_some_and(|&id| {
                self.store.borrow().info(id).ok().flatten().is_some_and(|info| info.is_attachment_batch())
            }))
        {
            self.start_image_batch(p, ids, true, false);
            return;
        }
        let (payload, used, skipped) = match ids.as_slice() {
            _ if highlighted.is_some() => (Payload::Text(highlighted.unwrap_or_default()), 1, 0),
            [] => return, // nothing matches the search
            [one] => match self.clip_payload(*one) {
                Some(pl) => (pl, 1, 0),
                None => {
                    self.flash("That clip could not be read", now);
                    return;
                }
            },
            many => match self.join_picks(many, p.line_break()) {
                Ok(j) if j.used > 0 => (Payload::Text(j.text.clone()), j.used, j.skipped + j.unreadable),
                Ok(_) => {
                    self.flash("Pictures cannot be joined into text. Choose text clips.", now);
                    return;
                }
                Err(why) => {
                    self.flash(why, now);
                    return;
                }
            },
        };
        self.finish_copy(p, payload, used, skipped, now);
    }

    /// Puts `payload` (what `used` clips made, with `skipped` left out) on the clipboard, records a
    /// multi-paste in history, and closes the carousel with a word about it. Pasteroll's own writes are
    /// not recorded again by the clipboard monitor.
    pub(super) fn finish_copy(&mut self, p: &mut dyn Platform, payload: Payload, used: usize, skipped: usize, now: u64) {
        let payload = WipeOnDrop(payload);
        if let Err(e) = p.write_clipboard(&payload.0) {
            p.log(&format!("could not write clipboard: {e}"));
            self.flash("Could not copy to the clipboard", now);
            return;
        }
        p.log(&format!("copied {used} clip(s) to the clipboard without pasting"));
        if used > 1 {
            if let Payload::Text(t) = &payload.0 {
                self.record_joined(p, t, used);
            }
        }
        let message = match (used, skipped) {
            (1, _) => "Copied".to_owned(),
            (n, 0) => format!("Copied {n} clips"),
            (n, s) => format!("Copied {n} clips ({s} left out: pictures or unreadable)"),
        };
        if self.open.as_ref().is_some_and(|o| o.kept) {
            // pinned open: it stays, and the word about it goes in the footer
            self.finish_kept_picks();
            self.flash(&message, now);
            return;
        }
        self.end_session(p);
        self.notify(p, &message, now);
    }
}
