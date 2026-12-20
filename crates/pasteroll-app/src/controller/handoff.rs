//! Compact "Share with agent..." review panel and temporary handoff controls in the carousel.
//!
//! Works for a single clip, an active Multi-paste selection (in selection order), or a saved Batch
//! (decoded into its parts). Defaults strictly to text and file names only; full paths, OCR,
//! pictures, and source-app metadata each require separate opt-in toggles. Confirming freezes an
//! encrypted snapshot in SQLite with a 30-minute (configurable) expiry.

use super::*;
use pasteroll_core::brain::{self, ReviewItem};
use pasteroll_core::store::HandoffPermissions;
use pasteroll_render::{panel_hit_at, PanelGroup, PanelHit, PanelView};
use zeroize::Zeroizing;

pub(super) struct ShareDraft {
    items: Vec<ReviewItem>,
    warnings: Vec<String>,
    cursor: usize,
    perms: HandoffPermissions,
    perm_cursor: usize,
    replacing_count: usize,
    needs_enable: bool,
    legacy_consent_pending: bool,
    ttl_minutes: u32,
    focus: usize,
    hover: Option<PanelHit>,
    note: Option<String>,
}

const SHARE_GROUPS: usize = 2;

impl ShareDraft {
    fn current(&self) -> Option<&ReviewItem> {
        self.items.get(self.cursor)
    }

    fn groups(&self) -> Vec<PanelGroup> {
        let item_label = if self.items.is_empty() {
            "No items remaining".to_owned()
        } else {
            let cur = &self.items[self.cursor];
            let kind = match cur.kind {
                Kind::Text => "Text",
                Kind::Files => "Files",
                Kind::Image => "Picture",
            };
            format!("Item {} of {} ({kind})", self.cursor + 1, self.items.len())
        };
        vec![
            PanelGroup {
                label: item_label,
                options: vec!["Previous".into(), "Next".into(), "Remove".into()],
                selected: usize::MAX,
                toggled: Vec::new(),
            },
            PanelGroup {
                label: "Optional permissions (text & file names on by default)".into(),
                options: vec![
                    if self.perms.include_paths { "Paths: On".into() } else { "Paths: Off".into() },
                    if self.perms.include_ocr { "OCR: On".into() } else { "OCR: Off".into() },
                    if self.perms.include_images { "Pictures: On".into() } else { "Pictures: Off".into() },
                    if self.perms.include_source_app { "App: On".into() } else { "App: Off".into() },
                ],
                selected: self.perm_cursor,
                toggled: vec![
                    self.perms.include_paths,
                    self.perms.include_ocr,
                    self.perms.include_images,
                    self.perms.include_source_app,
                ],
            },
        ]
    }

    fn preview_text(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        if let Some(item) = self.current() {
            let mut head = item.label.clone();
            if let Some(origin) = &item.part_origin {
                head.push_str(&format!(" [{origin}]"));
            }
            if self.perms.include_source_app && !item.source_app.is_empty() {
                head.push_str(&format!(" · from {}", item.source_app));
            }
            lines.push(head);

            if let Some(reason) = &item.secret_reason {
                lines.push(format!("Withheld by secret protection ({reason}). Remove item or leave withheld."));
            } else {
                match item.kind {
                    Kind::Text => {
                        if let Some(t) = &item.text {
                            let flat: String = t
                                .chars()
                                .take(140)
                                .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
                                .collect();
                            lines.push(format!("Visible text ({} chars): {}", item.char_count, flat.trim()));
                        }
                    }
                    Kind::Files => {
                        if self.perms.include_paths {
                            let shown = item.file_paths.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
                            lines.push(format!("Visible paths: {shown}"));
                            lines.push("File contents are never shared by Pasteroll; clients with disk access may open paths independently.".into());
                        } else {
                            let shown = item.file_names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                            lines.push(format!("Visible file names only: {shown} (full paths hidden)."));
                        }
                    }
                    Kind::Image => {
                        let ocr_line = if item.ocr_from_batch_unavailable {
                            "OCR: unavailable for embedded Batch image."
                        } else if !self.perms.include_ocr {
                            if item.ocr_pending {
                                "OCR: off (local OCR still pending)."
                            } else if item.ocr_text.is_some() {
                                "OCR: off (toggle OCR On to share existing text)."
                            } else {
                                "OCR: off (none stored)."
                            }
                        } else if let Some(reason) = &item.ocr_secret_reason {
                            lines.push(format!("OCR withheld ({reason})."));
                            ""
                        } else if let Some(ocr) = &item.ocr_text {
                            let flat: String = ocr
                                .chars()
                                .take(100)
                                .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
                                .collect();
                            lines.push(format!("Visible OCR: {}", flat.trim()));
                            ""
                        } else if item.ocr_pending {
                            "OCR: pending (confirming freezes what is ready now)."
                        } else {
                            "OCR: none stored (agent sharing never triggers scans)."
                        };
                        if !ocr_line.is_empty() {
                            lines.push(ocr_line.to_owned());
                        }
                        if self.perms.include_images {
                            if item.image_png.is_some() {
                                lines.push("Pictures: ON (screenshots may show secrets OCR misses).".into());
                            } else {
                                lines.push("Pictures: ON, but this image exceeded the handoff size cap.".into());
                            }
                        } else {
                            lines.push("Pictures: OFF (image bytes will not be sent).".into());
                        }
                    }
                }
            }
        } else {
            lines.push("No items left in this draft. Cancel or clear the active handoff.".into());
        }

        let scope_note = format!(
            "Scope: any local MCP client on this profile can read frozen items for {}m. Clearing stops future reads only.",
            self.ttl_minutes
        );
        lines.push(scope_note);
        lines.join("\n")
    }

    fn note_text(&self, status_override: Option<&str>) -> String {
        if let Some(n) = &self.note {
            return n.clone();
        }
        if let Some(s) = status_override {
            return s.to_owned();
        }
        if let Some(first_warn) = self.warnings.first() {
            return first_warn.clone();
        }
        if self.legacy_consent_pending {
            return "Legacy rolls are paused; confirming shares only this handoff (clears legacy rolls).".into();
        }
        if self.needs_enable {
            return "Agent access is off; confirming enables local MCP access (0 rolls shared).".into();
        }
        if self.replacing_count > 0 {
            return format!("Replaces active handoff ({} item(s)).", self.replacing_count);
        }
        String::new()
    }

    pub(super) fn view(&self, status_override: Option<&str>) -> PanelView {
        let title = if self.needs_enable || self.legacy_consent_pending {
            format!("Enable & share {} item(s) ({}m)", self.items.len(), self.ttl_minutes)
        } else if self.replacing_count > 0 {
            format!("Replace handoff: {} item(s) ({}m)", self.items.len(), self.ttl_minutes)
        } else {
            format!("Share {} item(s) with agent ({}m)", self.items.len(), self.ttl_minutes)
        };
        let primary = if self.needs_enable || self.legacy_consent_pending {
            "Enable & Share"
        } else if self.replacing_count > 0 {
            "Replace"
        } else {
            "Share"
        };
        let secondary = if self.replacing_count > 0 {
            "Clear active"
        } else {
            "Remove item"
        };
        PanelView {
            title,
            groups: self.groups(),
            preview: Zeroizing::new(self.preview_text()).to_string(),
            note: self.note_text(status_override),
            focus: self.focus.min(SHARE_GROUPS + 2),
            hover: self.hover,
            primary_label: Some(primary),
            secondary_label: Some(secondary),
        }
    }
}

impl Controller {
    /// Refreshes cached handoff indicator state for the carousel footer and context menu.
    /// Returns `true` if the visible state changed.
    pub(super) fn refresh_handoff_ui(&mut self, p: &dyn Platform, now_ms: u64) -> bool {
        self.handoff_checked_ms = now_ms;
        let cfg = p.brain_settings();
        let (badge, has) = if brain::access_state(&cfg) != brain::AccessState::Active {
            (String::new(), false)
        } else {
            let now = p.now_secs();
            match self.store.borrow().active_handoff(now) {
                Ok(Some(h)) => {
                    let mins = (h.remaining_secs(now) + 59) / 60;
                    (format!("Shared: {} · {}m", h.item_count, mins), true)
                }
                _ => (String::new(), false),
            }
        };
        let changed = badge != self.agent_badge || has != self.has_handoff;
        self.agent_badge = badge;
        self.has_handoff = has;
        changed
    }

    /// Opens the compact "Share with agent..." review panel for the chosen clips (or current clip).
    pub(super) fn open_share_panel(&mut self, p: &mut dyn Platform, ids: Vec<i64>, now: u64) {
        if self.open.is_none() {
            return;
        }
        if ids.is_empty() {
            self.flash("Select one or more clips first to share with an agent.", now);
            return;
        }
        let cfg = p.brain_settings();
        let now_secs = p.now_secs();
        let (draft, replacing_count) = {
            let store = self.store.borrow();
            let draft = brain::prepare_handoff_draft(&store, &ids, cfg.redact_secrets);
            let active = store.active_handoff(now_secs).ok().flatten().map_or(0, |h| h.item_count);
            (draft, active)
        };
        if draft.items.is_empty() {
            let msg = draft
                .warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "Selected clip(s) are unavailable to share.".into());
            self.flash(&msg, now);
            return;
        }
        if let Some(o) = self.open.as_mut() {
            o.ui.menu = None;
            o.ui.dropdown_open = false;
            o.ui.join = None;
            o.ui.replay = None;
            o.ui.share = Some(ShareDraft {
                items: draft.items,
                warnings: draft.warnings,
                cursor: 0,
                // Always start with text and file names only; paths/OCR/images/app require explicit opt-in!
                perms: HandoffPermissions::default(),
                perm_cursor: 0,
                replacing_count,
                needs_enable: !cfg.enabled,
                legacy_consent_pending: cfg.legacy_consent_pending(),
                ttl_minutes: cfg.handoff_minutes,
                focus: SHARE_GROUPS, // focus primary Share button for fast keyboard confirmation after review
                hover: None,
                note: None,
            });
        }
        self.withdraw_warning();
        self.status = None;
        self.dirty = true;
    }

    /// Clears the active handoff immediately without touching ordinary history.
    pub(super) fn clear_active_handoff(&mut self, p: &mut dyn Platform, now: u64) {
        let cleared = self.store.borrow_mut().clear_handoff().unwrap_or(false);
        self.refresh_handoff_ui(p, now);
        p.agent_handoff_changed();
        if let Some(o) = self.open.as_mut() {
            if let Some(s) = o.ui.share.as_mut() {
                s.replacing_count = 0;
                s.note = Some("Cleared active handoff (stops future reads only).".into());
            }
        }
        self.flash(
            if cleared {
                "Cleared shared items. Revocation stops future reads only; history unchanged."
            } else {
                "No active shared items to clear."
            },
            now,
        );
        self.dirty = true;
    }

    pub(super) fn close_share_panel(&mut self) {
        if let Some(o) = self.open.as_mut() {
            o.ui.share = None;
            self.dirty = true;
        }
    }

    fn confirm_share(&mut self, p: &mut dyn Platform, now: u64) {
        let (needs_enable, legacy_pending, perms, ttl_minutes, empty) = match self
            .open
            .as_ref()
            .and_then(|o| o.ui.share.as_ref())
        {
            Some(d) => (
                d.needs_enable,
                d.legacy_consent_pending,
                d.perms,
                d.ttl_minutes,
                d.items.is_empty(),
            ),
            None => return,
        };
        if empty {
            if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                d.note = Some("No items left to share. Press Cancel.".into());
            }
            self.dirty = true;
            return;
        }
        if needs_enable || legacy_pending {
            if let Err(err) = p.enable_brain_for_handoff(legacy_pending) {
                if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                    d.note = Some(format!("Could not enable Agent access: {err}"));
                }
                self.dirty = true;
                return;
            }
        }
        let now_secs = p.now_secs();
        let commit_res = {
            let Some(draft) = self.open.as_ref().and_then(|o| o.ui.share.as_ref()) else {
                return;
            };
            let mut store = self.store.borrow_mut();
            brain::commit_handoff(&mut store, &draft.items, perms, now_secs, ttl_minutes)
        };
        match commit_res {
            Ok(header) => {
                self.refresh_handoff_ui(p, now);
                p.agent_handoff_changed();
                self.close_share_panel();
                self.flash(
                    &format!(
                        "Shared {} item(s) with local agents for {}m ({}).",
                        header.item_count, ttl_minutes, header.handoff_id
                    ),
                    now,
                );
            }
            Err(err) => {
                // Report failure AND accurately state what remains active!
                let still_active = self
                    .store
                    .borrow()
                    .active_handoff(now_secs)
                    .ok()
                    .flatten()
                    .map(|h| format!(" Previous handoff ({} item(s)) is still active.", h.item_count))
                    .unwrap_or_else(|| " No handoff is active.".into());
                if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                    d.note = Some(format!("Share failed: {err}.{still_active}"));
                }
                self.dirty = true;
            }
        }
    }

    fn share_action(&mut self, p: &mut dyn Platform, hit: PanelHit, now: u64) {
        match hit {
            PanelHit::Cancel => self.close_share_panel(),
            PanelHit::Paste => self.confirm_share(p, now),
            PanelHit::Copy => {
                let has_active = self
                    .open
                    .as_ref()
                    .and_then(|o| o.ui.share.as_ref())
                    .is_some_and(|d| d.replacing_count > 0);
                if has_active {
                    self.clear_active_handoff(p, now);
                } else {
                    self.share_remove_current();
                }
            }
            PanelHit::Option(0, choice) => {
                if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                    let len = d.items.len();
                    match choice {
                        0 if len > 0 => d.cursor = (d.cursor + len - 1) % len,
                        1 if len > 0 => d.cursor = (d.cursor + 1) % len,
                        2 if len > 0 => {
                            d.items.remove(d.cursor);
                            d.cursor = d.cursor.min(d.items.len().saturating_sub(1));
                        }
                        _ => {}
                    }
                    d.note = None;
                    self.dirty = true;
                }
            }
            PanelHit::Option(1, choice) => {
                if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                    d.perm_cursor = choice.min(3);
                    match choice {
                        0 => d.perms.include_paths = !d.perms.include_paths,
                        1 => d.perms.include_ocr = !d.perms.include_ocr,
                        2 => d.perms.include_images = !d.perms.include_images,
                        3 => d.perms.include_source_app = !d.perms.include_source_app,
                        _ => {}
                    }
                    d.note = None;
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn share_remove_current(&mut self) {
        if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
            if !d.items.is_empty() {
                d.items.remove(d.cursor);
                d.cursor = d.cursor.min(d.items.len().saturating_sub(1));
                d.note = None;
                self.dirty = true;
            }
        }
    }

    pub(super) fn share_event(&mut self, p: &mut dyn Platform, ev: Event, now: u64) -> bool {
        let Some((focus, hover, perm_cursor)) = self
            .open
            .as_ref()
            .and_then(|o| o.ui.share.as_ref())
            .map(|d| (d.focus, d.hover, d.perm_cursor))
        else {
            return false;
        };
        match ev {
            Event::Key(key, gen) => {
                if !self.live(p, gen) {
                    return true;
                }
                self.touch(p, now);
                match key {
                    Key::Escape => self.close_share_panel(),
                    Key::Delete => self.share_remove_current(),
                    Key::Tab => {
                        if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                            d.focus = (focus + 1) % (SHARE_GROUPS + 3);
                        }
                        self.dirty = true;
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down if focus < SHARE_GROUPS => {
                        let forward = matches!(key, Key::Right | Key::Down);
                        let count = if focus == 0 { 3 } else { 4 };
                        let cur = match hover {
                            Some(PanelHit::Option(g, i)) if g == focus => i,
                            _ if focus == 1 => perm_cursor,
                            _ => 0,
                        };
                        let next = if forward {
                            (cur + 1) % count
                        } else {
                            (cur + count - 1) % count
                        };
                        if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                            if focus == 1 {
                                d.perm_cursor = next;
                            }
                            d.hover = Some(PanelHit::Option(focus, next));
                        }
                        self.dirty = true;
                    }
                    Key::Enter | Key::Char(' ') => {
                        let hit = if focus == SHARE_GROUPS {
                            PanelHit::Paste
                        } else if focus == SHARE_GROUPS + 1 {
                            PanelHit::Copy
                        } else if focus == SHARE_GROUPS + 2 {
                            PanelHit::Cancel
                        } else if focus == 1 {
                            let idx = match hover {
                                Some(PanelHit::Option(1, i)) => i,
                                _ => perm_cursor,
                            };
                            PanelHit::Option(1, idx)
                        } else {
                            match hover {
                                Some(PanelHit::Option(0, i)) => PanelHit::Option(0, i),
                                _ => PanelHit::Option(0, 1),
                            }
                        };
                        self.share_action(p, hit, now);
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
                if let Some(d) = self.open.as_mut().and_then(|o| o.ui.share.as_mut()) {
                    d.hover = hit;
                }
                if mouse.kind == MouseKind::Down {
                    if let Some(hit) = hit {
                        self.share_action(p, hit, now);
                    }
                }
                self.dirty = true;
                true
            }
            Event::ClickCancel(gen) => {
                if self.live(p, gen) {
                    self.close_share_panel();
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
