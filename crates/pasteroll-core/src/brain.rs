//! Local agent access policy, temporary handoffs, and read-only retrieval for `pasteroll mcp`.
//!
//! One unified access policy governs `brain_status`, `brain_list`, `brain_read`, `brain_search`,
//! `brain_get`, and CLI status/inspection:
//! - Disabled by default, with an empty legacy roll allowlist.
//! - Upgraded unversioned configs pause access until explicitly confirmed or cleared.
//! - Temporary handoffs store an encrypted frozen snapshot with generation-specific handles
//!   (`h<gen>:<index>`) and expiry checked on every read.
//! - Likely credentials/secrets are detected locally and withheld before search matching,
//!   truncation, or formatting.
//! - Saved Batches are decoded safely into structured parts so raw payloads never bypass policy.

use crate::config::{BrainSettings, BRAIN_CONSENT_VERSION};
use crate::secrets;
use crate::store::handoff::{
    parse_handoff_handle, HandoffDraftItem, HandoffHeader, HandoffItemMeta, HandoffOcrStatus,
    HandoffPermissions, HANDOFF_MAX_IMAGE_BYTES, HANDOFF_MAX_ITEMS, HANDOFF_MAX_TEXT_BYTES,
};
use crate::store::rolls::{LEFT_ROLL, RIGHT_ROLL};
use crate::store::{BatchPart, BatchVersion};
use crate::{Item, Kind, Store};
use std::collections::HashSet;
use zeroize::Zeroize;

/// Effective access state evaluated on every request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessState {
    Disabled,
    ConsentRequired,
    Active,
}

/// Evaluates whether agent access may proceed at all for `settings`.
pub fn access_state(settings: &BrainSettings) -> AccessState {
    if settings.legacy_consent_pending() {
        return AccessState::ConsentRequired;
    }
    if !settings.enabled {
        return AccessState::Disabled;
    }
    AccessState::Active
}

/// Which authorized sources a query inspects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// Current active handoff when one exists; otherwise confirmed legacy rolls.
    #[default]
    Auto,
    /// Current active handoff only (never falls back to legacy rolls).
    Handoff,
    /// Confirmed legacy rolls only.
    Rolls,
    /// Active handoff first, then confirmed legacy rolls.
    All,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "handoff" | "latest" | "latest_handoff" | "shared" => Some(Self::Handoff),
            "rolls" | "roll" | "history" => Some(Self::Rolls),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// Shared optional filters across list, read, and search.
#[derive(Debug, Clone, Default)]
pub struct QueryFilter {
    pub scope: Scope,
    pub roll: Option<String>,
    pub query: Option<String>,
    pub kind: Option<Kind>,
    pub source_app: Option<String>,
    pub since_minutes: Option<u64>,
    pub favorites_only: bool,
    pub limit: Option<usize>,
    pub include_preview: bool,
    /// Optional per-call override for images (`Some(false)` suppresses bytes even when permitted;
    /// `Some(true)` never overrides server/handoff denial).
    pub include_images: Option<bool>,
}

/// Identifier accepted by `brain_get`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ItemRef {
    /// Generation-scoped temporary handoff item handle, e.g. `h4:1`.
    Handoff(u64, u32),
    /// Legacy confirmed roll clip ID, e.g. `42`.
    Clip(i64),
}

impl ItemRef {
    pub fn parse_str(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if let Some((g, i)) = parse_handoff_handle(s) {
            return Some(ItemRef::Handoff(g, i));
        }
        let num = s.strip_prefix('#').unwrap_or(s);
        let id: i64 = num.parse().ok()?;
        (id > 0).then_some(ItemRef::Clip(id))
    }

    pub fn display_id(&self) -> String {
        match self {
            ItemRef::Handoff(g, i) => format!("h{g}:{i}"),
            ItemRef::Clip(id) => format!("#{id}"),
        }
    }
}

/// A place legacy clips can come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Main,
    Left,
    Right,
    MostUsed,
    Images,
    Custom(i64),
}

/// One roll that can be shared, with how many clips it holds.
#[derive(Debug, Clone)]
pub struct Choice {
    pub name: String,
    pub source: Source,
    pub count: usize,
}

/// Bounded metadata row returned by `brain_list` and `brain_search` (never includes PNG bytes).
#[derive(Clone)]
pub struct ListEntry {
    pub handle: String,
    pub handoff_id: Option<String>,
    pub origin: String,
    pub kind: Kind,
    pub is_batch: bool,
    pub copied_at: i64,
    pub source_app: Option<String>,
    pub favorite: bool,
    pub representations: Vec<&'static str>,
    pub char_count: usize,
    pub file_count: usize,
    pub image_bytes: usize,
    pub width: u32,
    pub height: u32,
    pub truncated: bool,
    pub is_preview_only: bool,
    pub ocr_status: HandoffOcrStatus,
    pub withheld_reason: Option<String>,
    pub preview: Option<String>,
    pub matched_excerpt: Option<String>,
}

impl Drop for ListEntry {
    fn drop(&mut self) {
        if let Some(s) = &mut self.source_app { s.zeroize(); }
        if let Some(p) = &mut self.preview { p.zeroize(); }
        if let Some(m) = &mut self.matched_excerpt { m.zeroize(); }
    }
}

/// One authorized item returned by `brain_read` or `brain_get`.
#[derive(Clone)]
pub struct Clip {
    pub id: i64,
    pub handle: String,
    pub handoff_id: Option<String>,
    pub kind: Kind,
    pub is_batch: bool,
    pub text: Option<String>,
    pub file_names: Vec<String>,
    pub files: Vec<String>,
    pub paths_allowed: bool,
    pub ocr_text: Option<String>,
    pub ocr_status: HandoffOcrStatus,
    pub image_png: Option<Vec<u8>>,
    pub image_allowed: bool,
    pub image_oversized: bool,
    pub image_bytes: usize,
    pub width: u32,
    pub height: u32,
    pub copied_at: i64,
    pub source_app: Option<String>,
    pub favorite: bool,
    pub roll: String,
    pub truncated: bool,
    pub is_preview_only: bool,
    pub withheld_reason: Option<String>,
}

impl Drop for Clip {
    fn drop(&mut self) {
        if let Some(t) = &mut self.text { t.zeroize(); }
        self.file_names.iter_mut().for_each(Zeroize::zeroize);
        self.files.iter_mut().for_each(Zeroize::zeroize);
        if let Some(o) = &mut self.ocr_text { o.zeroize(); }
        if let Some(b) = &mut self.image_png { b.zeroize(); }
        if let Some(s) = &mut self.source_app { s.zeroize(); }
    }
}

impl Clip {
    pub fn text_is_cut(&self) -> bool {
        self.kind == Kind::Text && self.text.as_ref().is_some_and(|t| !t.is_empty()) && self.truncated
    }
}

/// Safe status snapshot for `brain_status`.
pub struct StatusSnapshot {
    pub state: AccessState,
    pub handoff: Option<HandoffHeader>,
    pub rolls: Vec<Choice>,
    pub roll_warnings: Vec<String>,
    pub now: i64,
}

/// Output of `brain_list` / `brain_search`.
pub struct ListResult {
    pub handoff: Option<HandoffHeader>,
    pub sources: Vec<String>,
    pub entries: Vec<ListEntry>,
    pub budget_truncated: bool,
    pub now: i64,
}

/// Output of `brain_read`.
pub struct ReadResult {
    pub handoff: Option<HandoffHeader>,
    pub sources: Vec<String>,
    pub clips: Vec<Clip>,
    pub budget_truncated: bool,
    pub now: i64,
}

/// Output of `brain_get` (single or multi-ID).
pub struct GetResult {
    pub handoff: Option<HandoffHeader>,
    pub clips: Vec<Clip>,
    pub denied: Vec<String>,
    pub budget_truncated: bool,
    pub now: i64,
}

/// One candidate item shown in the compact "Share with agent..." review panel before freezing.
pub struct ReviewItem {
    pub source_clip: Option<i64>,
    pub kind: Kind,
    pub label: String,
    pub text: Option<String>,
    pub char_count: usize,
    pub file_names: Vec<String>,
    pub file_paths: Vec<String>,
    pub ocr_text: Option<String>,
    pub ocr_pending: bool,
    pub ocr_from_batch_unavailable: bool,
    pub ocr_secret_reason: Option<String>,
    pub image_png: Option<Vec<u8>>,
    pub image_bytes: usize,
    pub width: u32,
    pub height: u32,
    pub copied_at: i64,
    pub source_app: String,
    pub favorite: bool,
    pub is_preview_only: bool,
    pub part_origin: Option<String>,
    pub secret_reason: Option<String>,
}

impl Drop for ReviewItem {
    fn drop(&mut self) {
        self.label.zeroize();
        if let Some(t) = &mut self.text { t.zeroize(); }
        self.file_names.iter_mut().for_each(Zeroize::zeroize);
        self.file_paths.iter_mut().for_each(Zeroize::zeroize);
        if let Some(o) = &mut self.ocr_text { o.zeroize(); }
        if let Some(b) = &mut self.image_png { b.zeroize(); }
        self.source_app.zeroize();
    }
}

/// Result of inspecting selected clip IDs for the Share review UI.
pub struct HandoffDraft {
    pub items: Vec<ReviewItem>,
    pub warnings: Vec<String>,
}

/// Every roll a person could share, in the carousel's order.
pub fn choices(store: &Store) -> Result<Vec<Choice>, String> {
    let rolls = store.rolls().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    out.push(Choice {
        name: "LEFT".to_owned(),
        source: Source::Left,
        count: store.roll_len(LEFT_ROLL).map_err(|e| e.to_string())?,
    });
    for r in rolls.iter().filter(|r| r.side == crate::store::RollSide::Left) {
        out.push(Choice {
            name: r.name.clone(),
            source: Source::Custom(r.id),
            count: store.roll_len(r.id).map_err(|e| e.to_string())?,
        });
    }
    out.push(Choice {
        name: "Main".to_owned(),
        source: Source::Main,
        count: store.main_len().map_err(|e| e.to_string())?,
    });
    for r in rolls.iter().filter(|r| r.side == crate::store::RollSide::Right) {
        out.push(Choice {
            name: r.name.clone(),
            source: Source::Custom(r.id),
            count: store.roll_len(r.id).map_err(|e| e.to_string())?,
        });
    }
    out.push(Choice {
        name: "RIGHT".to_owned(),
        source: Source::Right,
        count: store.roll_len(RIGHT_ROLL).map_err(|e| e.to_string())?,
    });
    out.push(Choice {
        name: "Most used".to_owned(),
        source: Source::MostUsed,
        count: store.most_used_items().map_err(|e| e.to_string())?.len(),
    });
    out.push(Choice {
        name: "Images".to_owned(),
        source: Source::Images,
        count: store.image_items().map_err(|e| e.to_string())?.len(),
    });
    Ok(out)
}

fn normalized(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn file_name_of(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
        .to_owned()
}

fn find_source<'a>(choices: &'a [Choice], name: &str) -> Option<&'a Choice> {
    let name = normalized(name);
    choices.iter().find(|c| {
        let builtin = c.name.to_lowercase();
        if builtin == name {
            return true;
        }
        match c.source {
            Source::MostUsed => matches!(name.as_str(), "most-used" | "most_used" | "mostused"),
            Source::Images => name == "image",
            _ => false,
        }
    })
}

/// Resolves confirmed legacy rolls strictly, refusing unconfirmed configs, unknown rolls,
/// and deleted-then-recreated custom rolls whose stored grant binding does not match.
pub fn selected_rolls(store: &Store, settings: &BrainSettings) -> Result<(Vec<Choice>, Vec<String>), String> {
    if settings.consent_version < BRAIN_CONSENT_VERSION || settings.rolls.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let all = choices(store)?;
    let mut out: Vec<Choice> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for name in &settings.rolls {
        let Some(c) = find_source(&all, name) else {
            warnings.push(format!("Configured legacy roll is no longer available and was skipped."));
            continue;
        };
        if let Source::Custom(roll_id) = c.source {
            if let Ok(Some(bound_id)) = store.roll_grant_id(&c.name) {
                if bound_id != roll_id {
                    warnings.push(format!(
                        "A custom roll named {:?} was recreated with a new identity and requires re-confirmation.",
                        c.name
                    ));
                    continue;
                }
            }
        }
        if !out.iter().any(|o| o.source == c.source) {
            out.push(c.clone());
        }
    }
    Ok((out, warnings))
}

/// Convenience helper preserved for local CLI inspection of explicitly configured rolls.
pub fn selected(store: &Store, settings: &BrainSettings) -> Result<Vec<Choice>, String> {
    if settings.legacy_consent_pending() {
        return Err("Legacy roll sharing is paused until you review and confirm it with `pasteroll brain confirm` or clear it with `pasteroll brain clear-rolls`.".into());
    }
    if settings.rolls.is_empty() {
        return Ok(Vec::new());
    }
    let (rolls, warnings) = selected_rolls(store, settings)?;
    if rolls.is_empty() && !warnings.is_empty() {
        return Err(warnings.join(" "));
    }
    Ok(rolls)
}

/// Evaluates status without revealing private history, unshared rolls, or local paths.
pub fn status_summary(store: Option<&Store>, settings: &BrainSettings, now: i64) -> Result<StatusSnapshot, String> {
    let state = access_state(settings);
    if state != AccessState::Active {
        return Ok(StatusSnapshot {
            state,
            handoff: None,
            rolls: Vec::new(),
            roll_warnings: Vec::new(),
            now,
        });
    }
    let Some(store) = store else {
        return Err("Could not open history.".into());
    };
    let handoff = store.active_handoff(now).map_err(|e| e.to_string())?;
    let (rolls, roll_warnings) = selected_rolls(store, settings)?;
    Ok(StatusSnapshot { state, handoff, rolls, roll_warnings, now })
}

// ------------------------------------------------------------------ handoff drafting & freezing

/// Builds a reviewable draft for "Share with agent..." from selected clip IDs (single clip,
/// Multi-paste selection, or saved Batch), preserving selection order and expanding Batches.
pub fn prepare_handoff_draft(store: &Store, ids: &[i64], redact_secrets: bool) -> HandoffDraft {
    let mut items: Vec<ReviewItem> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if ids.is_empty() {
        warnings.push("No clips selected to share.".into());
        return HandoffDraft { items, warnings };
    }
    let mut total_text = 0usize;
    let mut total_images = 0usize;
    let mut missing = 0usize;
    let mut over_count = 0usize;
    let mut over_size = 0usize;
    let mut has_v1_preview = false;
    let mut has_pending_ocr = false;
    let mut has_batch_ocr_gap = false;

    for &id in ids {
        let info = match store.info(id) {
            Ok(Some(i)) if i.trashed.is_none() => i,
            _ => {
                missing += 1;
                continue;
            }
        };

        if info.is_batch() {
            match store.batch_contents(id) {
                Ok(Some(batch)) => {
                    let preview_only = batch.version == BatchVersion::V1PreviewOnly;
                    if preview_only {
                        has_v1_preview = true;
                    }
                    let origin = Some(if preview_only {
                        "Saved Batch (preview-only older format)".to_owned()
                    } else {
                        "Saved Batch".to_owned()
                    });
                    for part in &batch.parts {
                        if items.len() >= HANDOFF_MAX_ITEMS {
                            over_count += 1;
                            continue;
                        }
                        match part {
                            BatchPart::Text(t) => {
                                if total_text.saturating_add(t.len()) > HANDOFF_MAX_TEXT_BYTES {
                                    over_size += 1;
                                    continue;
                                }
                                total_text += t.len();
                                let secret_reason = if redact_secrets {
                                    secrets::scan_text(t).map(|f| f.reason.to_owned())
                                } else {
                                    None
                                };
                                let label = if secret_reason.is_some() {
                                    "Text from Batch (credential detected — withheld)".to_owned()
                                } else {
                                    short_label(t, "Text from Batch")
                                };
                                items.push(ReviewItem {
                                    source_clip: Some(id),
                                    kind: Kind::Text,
                                    label,
                                    char_count: t.chars().count(),
                                    text: Some(t.clone()),
                                    file_names: Vec::new(),
                                    file_paths: Vec::new(),
                                    ocr_text: None,
                                    ocr_pending: false,
                                    ocr_from_batch_unavailable: false,
                                    ocr_secret_reason: None,
                                    image_png: None,
                                    image_bytes: 0,
                                    width: 0,
                                    height: 0,
                                    copied_at: info.copied_at,
                                    source_app: info.source.clone(),
                                    favorite: info.pinned,
                                    is_preview_only: false,
                                    part_origin: origin.clone(),
                                    secret_reason,
                                });
                            }
                            BatchPart::Files(paths) => {
                                let names: Vec<String> = paths.iter().map(|p| file_name_of(p)).collect();
                                let secret_reason = if redact_secrets {
                                    secrets::scan_paths(paths).map(|f| f.reason.to_owned())
                                } else {
                                    None
                                };
                                let label = if secret_reason.is_some() {
                                    format!("Files ({}, sensitive file — withheld)", names.len())
                                } else {
                                    file_list_label(&names)
                                };
                                items.push(ReviewItem {
                                    source_clip: Some(id),
                                    kind: Kind::Files,
                                    label,
                                    char_count: 0,
                                    text: None,
                                    file_names: names,
                                    file_paths: paths.clone(),
                                    ocr_text: None,
                                    ocr_pending: false,
                                    ocr_from_batch_unavailable: false,
                                    ocr_secret_reason: None,
                                    image_png: None,
                                    image_bytes: 0,
                                    width: 0,
                                    height: 0,
                                    copied_at: info.copied_at,
                                    source_app: info.source.clone(),
                                    favorite: info.pinned,
                                    is_preview_only: false,
                                    part_origin: origin.clone(),
                                    secret_reason,
                                });
                            }
                            BatchPart::Image(png) => {
                                has_batch_ocr_gap = true;
                                if total_images.saturating_add(png.len()) > HANDOFF_MAX_IMAGE_BYTES {
                                    over_size += 1;
                                    continue;
                                }
                                total_images += png.len();
                                let (w, h) = crate::record::png_dimensions(png).unwrap_or((0, 0));
                                let label = if preview_only {
                                    format!("Batch image preview ({w}x{h}, {} KB)", png.len().div_ceil(1024))
                                } else {
                                    format!("Batch image ({w}x{h}, {} KB)", png.len().div_ceil(1024))
                                };
                                items.push(ReviewItem {
                                    source_clip: Some(id),
                                    kind: Kind::Image,
                                    label,
                                    char_count: 0,
                                    text: None,
                                    file_names: Vec::new(),
                                    file_paths: Vec::new(),
                                    ocr_text: None,
                                    ocr_pending: false,
                                    ocr_from_batch_unavailable: true,
                                    ocr_secret_reason: None,
                                    image_png: Some(png.clone()),
                                    image_bytes: png.len(),
                                    width: w,
                                    height: h,
                                    copied_at: info.copied_at,
                                    source_app: info.source.clone(),
                                    favorite: info.pinned,
                                    is_preview_only: preview_only,
                                    part_origin: origin.clone(),
                                    secret_reason: None,
                                });
                            }
                        }
                    }
                }
                _ => {
                    missing += 1;
                }
            }
            continue;
        }

        if items.len() >= HANDOFF_MAX_ITEMS {
            over_count += 1;
            continue;
        }

        match info.kind {
            Kind::Text => {
                let Ok(Some(t)) = store.text(id) else {
                    missing += 1;
                    continue;
                };
                if total_text.saturating_add(t.len()) > HANDOFF_MAX_TEXT_BYTES {
                    over_size += 1;
                    continue;
                }
                total_text += t.len();
                let secret_reason = if redact_secrets {
                    secrets::scan_text(&t).map(|f| f.reason.to_owned())
                } else {
                    None
                };
                let label = if secret_reason.is_some() {
                    "Text clip (credential detected — withheld)".to_owned()
                } else {
                    short_label(&t, "Text clip")
                };
                items.push(ReviewItem {
                    source_clip: Some(id),
                    kind: Kind::Text,
                    label,
                    char_count: t.chars().count(),
                    text: Some(t),
                    file_names: Vec::new(),
                    file_paths: Vec::new(),
                    ocr_text: None,
                    ocr_pending: false,
                    ocr_from_batch_unavailable: false,
                    ocr_secret_reason: None,
                    image_png: None,
                    image_bytes: 0,
                    width: 0,
                    height: 0,
                    copied_at: info.copied_at,
                    source_app: info.source,
                    favorite: info.pinned,
                    is_preview_only: false,
                    part_origin: None,
                    secret_reason,
                });
            }
            Kind::Files => {
                let Ok(Some(paths)) = store.files(id) else {
                    missing += 1;
                    continue;
                };
                let names: Vec<String> = paths.iter().map(|p| file_name_of(p)).collect();
                let secret_reason = if redact_secrets {
                    secrets::scan_paths(&paths).map(|f| f.reason.to_owned())
                } else {
                    None
                };
                let label = if secret_reason.is_some() {
                    format!("Files ({}, sensitive file — withheld)", names.len())
                } else {
                    file_list_label(&names)
                };
                items.push(ReviewItem {
                    source_clip: Some(id),
                    kind: Kind::Files,
                    label,
                    char_count: 0,
                    text: None,
                    file_names: names,
                    file_paths: paths,
                    ocr_text: None,
                    ocr_pending: false,
                    ocr_from_batch_unavailable: false,
                    ocr_secret_reason: None,
                    image_png: None,
                    image_bytes: 0,
                    width: 0,
                    height: 0,
                    copied_at: info.copied_at,
                    source_app: info.source,
                    favorite: info.pinned,
                    is_preview_only: false,
                    part_origin: None,
                    secret_reason,
                });
            }
            Kind::Image => {
                let Ok(Some(png)) = store.image_png(id) else {
                    missing += 1;
                    continue;
                };
                let ocr_text = store.recognized_text(id).ok().flatten().filter(|s| !s.trim().is_empty());
                let ocr_pending = ocr_text.is_none() && store.ocr_pending(id).unwrap_or(false);
                if ocr_pending {
                    has_pending_ocr = true;
                }
                let ocr_secret_reason = match (&ocr_text, redact_secrets) {
                    (Some(t), true) => secrets::scan_text(t).map(|f| f.reason.to_owned()),
                    _ => None,
                };
                let fits_image_budget = total_images.saturating_add(png.len()) <= HANDOFF_MAX_IMAGE_BYTES;
                if fits_image_budget {
                    total_images += png.len();
                } else {
                    over_size += 1;
                }
                let image_bytes = png.len();
                let label = format!("Image ({}x{}, {} KB)", info.width, info.height, image_bytes.div_ceil(1024));
                items.push(ReviewItem {
                    source_clip: Some(id),
                    kind: Kind::Image,
                    label,
                    char_count: 0,
                    text: None,
                    file_names: Vec::new(),
                    file_paths: Vec::new(),
                    ocr_text,
                    ocr_pending,
                    ocr_from_batch_unavailable: false,
                    ocr_secret_reason,
                    image_png: fits_image_budget.then_some(png),
                    image_bytes,
                    width: info.width,
                    height: info.height,
                    copied_at: info.copied_at,
                    source_app: info.source,
                    favorite: info.pinned,
                    is_preview_only: false,
                    part_origin: None,
                    secret_reason: None,
                });
            }
        }
    }

    if missing > 0 {
        warnings.push(format!("{missing} selected clip(s) are unavailable or deleted and were skipped."));
    }
    if over_count > 0 {
        warnings.push(format!("Handoff limit is {HANDOFF_MAX_ITEMS} items ({over_count} extra item(s) omitted)."));
    }
    if over_size > 0 {
        warnings.push(format!("{over_size} item(s) exceeded the handoff size cap (4 MB text / 24 MB images)."));
    }
    if has_v1_preview {
        warnings.push("An older Batch contains preview-only thumbnails rather than full images.".into());
    }
    if has_pending_ocr {
        warnings.push("Local OCR is still pending on at least one image; confirming freezes what is ready now.".into());
    }
    if has_batch_ocr_gap {
        warnings.push("Individual OCR is unavailable for images embedded in a saved Batch; allow Pictures to share them.".into());
    }
    if items.iter().any(|it| it.secret_reason.is_some() || it.ocr_secret_reason.is_some()) {
        warnings.push("Likely credential withheld. Remove flagged item if unsure.".into());
    }
    HandoffDraft { items, warnings }
}

/// Freezes the reviewed items with the owner's explicit permissions into the encrypted SQLite store.
pub fn commit_handoff(
    store: &mut Store,
    items: &[ReviewItem],
    permissions: HandoffPermissions,
    now: i64,
    ttl_minutes: u32,
) -> Result<HandoffHeader, String> {
    if items.is_empty() {
        return Err("There are no items left to share.".into());
    }
    let mut frozen: Vec<HandoffDraftItem> = Vec::with_capacity(items.len());
    for item in items {
        let ocr_status = match item.kind {
            Kind::Image => {
                if item.ocr_from_batch_unavailable {
                    HandoffOcrStatus::BatchPartUnavailable
                } else if !permissions.include_ocr {
                    if item.ocr_pending {
                        HandoffOcrStatus::PendingAtShare
                    } else {
                        HandoffOcrStatus::NotAllowed
                    }
                } else if item.ocr_secret_reason.is_some() {
                    HandoffOcrStatus::WithheldSecret
                } else if item.ocr_text.is_some() {
                    HandoffOcrStatus::Included
                } else if item.ocr_pending {
                    HandoffOcrStatus::PendingAtShare
                } else {
                    HandoffOcrStatus::Unavailable
                }
            }
            _ => HandoffOcrStatus::NotApplicable,
        };

        let text = if item.secret_reason.is_some() { None } else { item.text.clone() };
        let file_names = if item.secret_reason.is_some() { Vec::new() } else { item.file_names.clone() };
        let file_paths = if item.secret_reason.is_some() || !permissions.include_paths {
            Vec::new()
        } else {
            item.file_paths.clone()
        };
        let ocr_text = if ocr_status == HandoffOcrStatus::Included {
            item.ocr_text.clone()
        } else {
            None
        };
        let image_png = if permissions.include_images {
            item.image_png.clone()
        } else {
            None
        };
        let secret_reason = item.secret_reason.clone().or_else(|| {
            (ocr_status == HandoffOcrStatus::WithheldSecret)
                .then(|| item.ocr_secret_reason.clone())
                .flatten()
        });

        frozen.push(HandoffDraftItem {
            source_clip: item.source_clip,
            kind: item.kind,
            text,
            char_count: item.char_count,
            file_names,
            file_paths,
            ocr_text,
            ocr_status,
            image_png,
            image_bytes: item.image_bytes,
            width: item.width,
            height: item.height,
            copied_at: item.copied_at,
            source_app: if permissions.include_source_app { item.source_app.clone() } else { String::new() },
            favorite: item.favorite,
            is_preview_only: item.is_preview_only,
            part_origin: item.part_origin.clone(),
            secret_reason,
        });
    }
    let ttl_secs = i64::from(ttl_minutes.clamp(1, 1_440)) * 60;
    store.replace_handoff(&frozen, permissions, now, ttl_secs).map_err(|e| e.to_string())
}

fn short_label(text: &str, fallback: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(fallback);
    let cut: String = first.chars().take(64).collect();
    if first.chars().count() > 64 {
        format!("{cut}...")
    } else {
        cut
    }
}

fn file_list_label(names: &[String]) -> String {
    match names {
        [] => "Files".to_owned(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} (+{} more)", rest.len()),
    }
}

// ------------------------------------------------------------------ query & matching helpers

fn query_terms(query: Option<&str>) -> Vec<String> {
    query
        .map(|q| q.split_whitespace().map(str::to_lowercase).collect())
        .unwrap_or_default()
}

fn matches_all_terms(haystacks: &[&str], terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let combined = haystacks.join("\n").to_lowercase();
    terms.iter().all(|t| combined.contains(t.as_str()))
}

fn build_excerpt(haystack: &str, terms: &[String], max_chars: usize) -> Option<String> {
    if terms.is_empty() || haystack.is_empty() {
        return None;
    }
    // Prefer the first line containing any query term; preserve original text casing.
    let best_line = haystack
        .lines()
        .find(|line| {
            let low = line.to_lowercase();
            terms.iter().all(|t| low.contains(t.as_str()))
        })
        .or_else(|| {
            haystack.lines().find(|line| {
                let low = line.to_lowercase();
                terms.iter().any(|t| low.contains(t.as_str()))
            })
        })
        .unwrap_or(haystack);
    let trimmed = best_line.trim();
    if trimmed.chars().count() <= max_chars {
        return Some(trimmed.to_owned());
    }
    let lower = trimmed.to_lowercase();
    let hit_byte = terms
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .unwrap_or(0);
    let hit_char = trimmed[..hit_byte.min(trimmed.len())].chars().count();
    let start_char = hit_char.saturating_sub(max_chars / 3);
    let mut out: String = trimmed.chars().skip(start_char).take(max_chars).collect();
    if start_char > 0 {
        out = format!("...{out}");
    }
    if start_char + max_chars < trimmed.chars().count() {
        out.push_str("...");
    }
    Some(out)
}

fn cap(settings: &BrainSettings, limit: Option<usize>) -> usize {
    limit.unwrap_or(settings.max_clips).clamp(1, settings.max_clips)
}

fn passes_metadata_filters(
    kind: Kind,
    copied_at: i64,
    source_app: Option<&str>,
    favorite: bool,
    filter: &QueryFilter,
    now: i64,
) -> bool {
    if let Some(k) = filter.kind {
        if kind != k {
            return false;
        }
    }
    if filter.favorites_only && !favorite {
        return false;
    }
    if let Some(mins) = filter.since_minutes {
        let cutoff = now.saturating_sub(mins.saturating_mul(60) as i64);
        if copied_at <= 0 || copied_at < cutoff {
            return false;
        }
    }
    if let Some(app_q) = filter.source_app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        // Never match on hidden source_app metadata (prevents filter-oracle leakage).
        let Some(actual) = source_app else {
            return false;
        };
        if !actual.to_lowercase().contains(&app_q.to_lowercase()) {
            return false;
        }
    }
    true
}

fn ensure_active(settings: &BrainSettings) -> Result<(), String> {
    match access_state(settings) {
        AccessState::Active => Ok(()),
        AccessState::Disabled => Err(
            "Pasteroll agent access is off. Enable it in Settings -> Agent access or with `pasteroll brain on`, then share specific clips using \"Share with agent...\"."
                .into(),
        ),
        AccessState::ConsentRequired => Err(
            "Pasteroll agent access is paused after upgrade until you review and confirm your sharing settings in Pasteroll (Settings -> Agent access, or `pasteroll brain status` then `pasteroll brain confirm` / `pasteroll brain clear-rolls`)."
                .into(),
        ),
    }
}

fn source_items(store: &Store, source: Source, fetch: usize) -> Result<Vec<Item>, String> {
    let mut items = match source {
        Source::Main => store.main_items(fetch).map_err(|e| e.to_string())?,
        Source::Left => store.roll_items(LEFT_ROLL).map_err(|e| e.to_string())?,
        Source::Right => store.roll_items(RIGHT_ROLL).map_err(|e| e.to_string())?,
        Source::Custom(id) => store.roll_items(id).map_err(|e| e.to_string())?,
        Source::MostUsed => store.most_used_items().map_err(|e| e.to_string())?,
        Source::Images => store.image_items().map_err(|e| e.to_string())?,
    };
    items.truncate(fetch);
    Ok(items)
}

fn resolve_roll_sources(
    store: &Store,
    settings: &BrainSettings,
    only_roll: Option<&str>,
) -> Result<Vec<Choice>, String> {
    let (mut rolls, _) = selected_rolls(store, settings)?;
    if let Some(name) = only_roll {
        let all = choices(store)?;
        let Some(wanted) = find_source(&all, name) else {
            return Err("That roll is not shared with agents.".into());
        };
        if !rolls.iter().any(|s| s.source == wanted.source) {
            return Err("That roll is not shared with agents.".into());
        }
        rolls.retain(|s| s.source == wanted.source);
    }
    Ok(rolls)
}

// ------------------------------------------------------------------ building authorized Clips & ListEntries

fn handoff_item_representations(m: &HandoffItemMeta, perms: HandoffPermissions, settings: &BrainSettings) -> Vec<&'static str> {
    if m.secret_reason.is_some() && m.kind != Kind::Image {
        return vec!["withheld_secret"];
    }
    match m.kind {
        Kind::Text => vec!["text"],
        Kind::Files => {
            if perms.include_paths && !m.file_paths.is_empty() {
                vec!["file_names", "file_paths"]
            } else {
                vec!["file_names"]
            }
        }
        Kind::Image => {
            let mut reps = vec!["image_metadata"];
            if perms.include_ocr && m.ocr_status == HandoffOcrStatus::Included && m.ocr_text.is_some() {
                reps.push("ocr");
            }
            if perms.include_images && m.has_image_bytes {
                if m.image_bytes <= settings.max_image_kb * 1024 {
                    reps.push("image_png");
                } else {
                    reps.push("image_oversized");
                }
            }
            reps
        }
    }
}

fn handoff_meta_to_list_entry(
    header: &HandoffHeader,
    m: &HandoffItemMeta,
    settings: &BrainSettings,
    include_preview: bool,
    terms: &[String],
) -> Option<ListEntry> {
    // Re-check secret protection on searchable fields if enabled.
    let mut secret_reason = m.secret_reason.clone();
    if secret_reason.is_none() && settings.redact_secrets {
        if let Some(f) = secrets::scan_text(&m.preview) {
            secret_reason = Some(f.reason.to_owned());
        } else if let Some(f) = secrets::scan_paths(&m.file_paths).or_else(|| secrets::scan_paths(&m.file_names)) {
            secret_reason = Some(f.reason.to_owned());
        }
    }
    let ocr_secret = m.ocr_status == HandoffOcrStatus::WithheldSecret
        || (settings.redact_secrets && m.ocr_text.as_deref().and_then(secrets::scan_text).is_some());

    let mut matched_excerpt = None;
    if !terms.is_empty() {
        // Never match withheld secret items!
        if secret_reason.is_some() && m.kind != Kind::Image {
            return None;
        }
        match m.kind {
            Kind::Text => {
                // For text in handoff, caller matches against full frozen text when searching (handled in caller)
                // or preview if only metadata was passed.
                if !matches_all_terms(&[&m.preview], terms) {
                    return None;
                }
                matched_excerpt = build_excerpt(&m.preview, terms, 160);
            }
            Kind::Files => {
                let mut hay: Vec<&str> = m.file_names.iter().map(String::as_str).collect();
                if header.permissions.include_paths {
                    hay.extend(m.file_paths.iter().map(String::as_str));
                }
                if !matches_all_terms(&hay, terms) {
                    return None;
                }
                matched_excerpt = build_excerpt(&hay.join("\n"), terms, 160);
            }
            Kind::Image => {
                if !header.permissions.include_ocr || ocr_secret {
                    return None;
                }
                let Some(ocr) = m.ocr_text.as_deref() else {
                    return None;
                };
                if !matches_all_terms(&[ocr], terms) {
                    return None;
                }
                matched_excerpt = build_excerpt(ocr, terms, 160);
            }
        }
    }

    let source_app = (header.permissions.include_source_app && !m.source_app.is_empty())
        .then(|| m.source_app.clone());
    let preview = if include_preview && secret_reason.is_none() && !(m.kind == Kind::Image && ocr_secret) {
        let p = match m.kind {
            Kind::Text => (!m.preview.is_empty()).then(|| m.preview.clone()),
            Kind::Files => {
                let s = if header.permissions.include_paths && !m.file_paths.is_empty() {
                    m.file_paths.join(", ")
                } else {
                    m.file_names.join(", ")
                };
                (!s.is_empty()).then(|| s.chars().take(160).collect())
            }
            Kind::Image => {
                if header.permissions.include_ocr {
                    m.ocr_text.as_deref().map(|o| o.chars().take(160).collect())
                } else {
                    None
                }
            }
        };
        p
    } else {
        None
    };

    let origin = match &m.part_origin {
        Some(p) => format!("Handoff ({p})"),
        None => "Handoff".to_owned(),
    };

    Some(ListEntry {
        handle: m.handle.clone(),
        handoff_id: Some(header.handoff_id.clone()),
        origin,
        kind: m.kind,
        is_batch: m.part_origin.is_some(),
        copied_at: m.copied_at,
        source_app,
        favorite: m.favorite,
        representations: handoff_item_representations(m, header.permissions, settings),
        char_count: m.char_count,
        file_count: m.file_names.len(),
        image_bytes: m.image_bytes,
        width: m.width,
        height: m.height,
        truncated: m.char_count > settings.max_clip_chars,
        is_preview_only: m.is_preview_only,
        ocr_status: if ocr_secret { HandoffOcrStatus::WithheldSecret } else { m.ocr_status },
        withheld_reason: secret_reason,
        preview,
        matched_excerpt,
    })
}

fn handoff_full_to_clip(
    header: &HandoffHeader,
    full: crate::store::handoff::HandoffItemFull,
    settings: &BrainSettings,
    want_image: bool,
) -> Clip {
    let m = &full.meta;
    let mut withheld_reason = m.secret_reason.clone();
    let mut text = None;
    let mut truncated = false;
    let mut file_names = Vec::new();
    let mut files = Vec::new();
    let mut ocr_text = None;
    let mut ocr_status = m.ocr_status;
    let mut image_png = None;
    let mut image_oversized = false;

    match m.kind {
        Kind::Text => {
            if let Some(raw) = &full.text {
                if withheld_reason.is_none() && settings.redact_secrets {
                    if let Some(f) = secrets::scan_text(raw) {
                        withheld_reason = Some(f.reason.to_owned());
                    }
                }
                if withheld_reason.is_none() {
                    if raw.chars().count() > settings.max_clip_chars {
                        text = Some(raw.chars().take(settings.max_clip_chars).collect());
                        truncated = true;
                    } else {
                        text = Some(raw.clone());
                    }
                }
            }
        }
        Kind::Files => {
            if withheld_reason.is_none() && settings.redact_secrets {
                if let Some(f) = secrets::scan_paths(&m.file_paths).or_else(|| secrets::scan_paths(&m.file_names)) {
                    withheld_reason = Some(f.reason.to_owned());
                }
            }
            if withheld_reason.is_none() {
                file_names = m.file_names.iter().take(200).cloned().collect();
                if header.permissions.include_paths {
                    if m.file_paths.len() > 200 {
                        files = m.file_paths.iter().take(200).cloned().collect();
                        truncated = true;
                    } else {
                        files = m.file_paths.clone();
                    }
                } else if m.file_names.len() > 200 {
                    truncated = true;
                }
            }
        }
        Kind::Image => {
            if header.permissions.include_ocr {
                if let Some(ocr) = &m.ocr_text {
                    if settings.redact_secrets && secrets::scan_text(ocr).is_some() {
                        ocr_status = HandoffOcrStatus::WithheldSecret;
                        withheld_reason = secrets::scan_text(ocr).map(|f| f.reason.to_owned());
                    } else if ocr.chars().count() > settings.max_clip_chars {
                        ocr_text = Some(ocr.chars().take(settings.max_clip_chars).collect());
                        truncated = true;
                    } else {
                        ocr_text = Some(ocr.clone());
                    }
                }
            }
            if header.permissions.include_images && want_image {
                if m.image_bytes > settings.max_image_kb * 1024 {
                    image_oversized = true;
                    truncated = true;
                } else if let Some(png) = &full.image_png {
                    image_png = Some(png.clone());
                }
            }
        }
    }

    let origin = match &m.part_origin {
        Some(p) => format!("Handoff ({p})"),
        None => "Handoff".to_owned(),
    };

    Clip {
        id: m.source_clip.unwrap_or(0),
        handle: m.handle.clone(),
        handoff_id: Some(header.handoff_id.clone()),
        kind: m.kind,
        is_batch: m.part_origin.is_some(),
        text,
        file_names,
        files,
        paths_allowed: header.permissions.include_paths,
        ocr_text,
        ocr_status,
        image_png,
        image_allowed: header.permissions.include_images,
        image_oversized,
        image_bytes: m.image_bytes,
        width: m.width,
        height: m.height,
        copied_at: m.copied_at,
        source_app: (header.permissions.include_source_app && !m.source_app.is_empty())
            .then(|| m.source_app.clone()),
        favorite: m.favorite,
        roll: origin,
        truncated,
        is_preview_only: m.is_preview_only,
        withheld_reason,
    }
}

/// Reads one legacy roll clip under the unified policy (including safe Batch handling,
/// secret redaction BEFORE matching/truncation, opt-in OCR, opt-in paths, opt-in images).
fn read_legacy_clip(
    store: &Store,
    settings: &BrainSettings,
    id: i64,
    roll: &str,
    load_image: bool,
    terms: &[String],
) -> Result<Option<(Clip, Option<String>)>, String> {
    let Some(info) = store.info(id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    if info.trashed.is_some() {
        return Ok(None);
    }

    let source_app = (settings.include_source_app && !info.source.is_empty()).then(|| info.source.clone());

    // Saved Batch: decode safely into structured parts — NEVER expose raw binary bytes or bypass policy!
    if info.is_batch() {
        let batch = match store.batch_contents(id) {
            Ok(Some(b)) => b,
            _ => return Ok(None),
        };
        let mut combined_parts = Vec::new();
        let mut withheld_reason = None;
        let mut image_count = 0usize;
        let mut file_names = Vec::new();
        let mut file_paths = Vec::new();
        for part in &batch.parts {
            match part {
                BatchPart::Text(t) => {
                    if settings.redact_secrets {
                        if let Some(f) = secrets::scan_text(t) {
                            withheld_reason = Some(f.reason.to_owned());
                            break;
                        }
                    }
                    combined_parts.push(t.clone());
                }
                BatchPart::Files(paths) => {
                    if settings.redact_secrets {
                        if let Some(f) = secrets::scan_paths(paths) {
                            withheld_reason = Some(f.reason.to_owned());
                            break;
                        }
                    }
                    for p in paths {
                        let name = file_name_of(p);
                        if settings.include_paths {
                            combined_parts.push(format!("[file] {p}"));
                            file_paths.push(p.clone());
                        } else {
                            combined_parts.push(format!("[file] {name}"));
                        }
                        file_names.push(name);
                    }
                }
                BatchPart::Image(_) => {
                    image_count += 1;
                    let note = if batch.version == BatchVersion::V1PreviewOnly {
                        "[embedded Batch preview image; use Share with agent... to inspect individually]"
                    } else {
                        "[embedded Batch image; individual OCR unavailable — use Share with agent... to share images]"
                    };
                    combined_parts.push(note.to_owned());
                }
            }
        }
        let full_text = combined_parts.join("\n");
        let matched_excerpt = if !terms.is_empty() {
            if withheld_reason.is_some() || !matches_all_terms(&[&full_text], terms) {
                return Ok(None);
            }
            build_excerpt(&full_text, terms, 160)
        } else {
            None
        };
        let mut truncated = false;
        let text = if withheld_reason.is_some() {
            None
        } else if full_text.chars().count() > settings.max_clip_chars {
            truncated = true;
            Some(full_text.chars().take(settings.max_clip_chars).collect())
        } else {
            Some(full_text)
        };
        return Ok(Some((
            Clip {
                id,
                handle: format!("#{id}"),
                handoff_id: None,
                kind: Kind::Text,
                is_batch: true,
                text,
                file_names,
                files: file_paths,
                paths_allowed: settings.include_paths,
                ocr_text: None,
                ocr_status: if image_count > 0 {
                    HandoffOcrStatus::BatchPartUnavailable
                } else {
                    HandoffOcrStatus::NotApplicable
                },
                image_png: None,
                image_allowed: false,
                image_oversized: false,
                image_bytes: 0,
                width: 0,
                height: 0,
                copied_at: info.copied_at,
                source_app,
                favorite: info.pinned,
                roll: roll.to_owned(),
                truncated,
                is_preview_only: batch.version == BatchVersion::V1PreviewOnly,
                withheld_reason,
            },
            matched_excerpt,
        )));
    }

    let mut truncated = false;
    let mut text = None;
    let mut file_names = Vec::new();
    let mut files = Vec::new();
    let mut ocr_text = None;
    let mut ocr_status = HandoffOcrStatus::NotApplicable;
    let mut image_png = None;
    let mut image_oversized = false;
    let mut image_bytes = 0usize;
    let mut withheld_reason = None;
    let mut matched_excerpt = None;

    match info.kind {
        Kind::Text => {
            let Some(full) = store.text(id).map_err(|e| e.to_string())? else {
                return Ok(None);
            };
            if settings.redact_secrets {
                if let Some(f) = secrets::scan_text(&full) {
                    withheld_reason = Some(f.reason.to_owned());
                }
            }
            if !terms.is_empty() {
                if withheld_reason.is_some() || !matches_all_terms(&[&full], terms) {
                    return Ok(None);
                }
                matched_excerpt = build_excerpt(&full, terms, 160);
            }
            if withheld_reason.is_none() {
                if full.chars().count() > settings.max_clip_chars {
                    text = Some(full.chars().take(settings.max_clip_chars).collect());
                    truncated = true;
                } else {
                    text = Some(full);
                }
            }
        }
        Kind::Files => {
            let all = store.files(id).map_err(|e| e.to_string())?.unwrap_or_default();
            if settings.redact_secrets {
                if let Some(f) = secrets::scan_paths(&all) {
                    withheld_reason = Some(f.reason.to_owned());
                }
            }
            let names: Vec<String> = all.iter().map(|p| file_name_of(p)).collect();
            if !terms.is_empty() {
                if withheld_reason.is_some() {
                    return Ok(None);
                }
                let mut hay: Vec<&str> = names.iter().map(String::as_str).collect();
                if settings.include_paths {
                    hay.extend(all.iter().map(String::as_str));
                }
                if !matches_all_terms(&hay, terms) {
                    return Ok(None);
                }
                matched_excerpt = build_excerpt(&hay.join("\n"), terms, 160);
            }
            if withheld_reason.is_none() {
                if names.len() > 200 {
                    file_names = names.into_iter().take(200).collect();
                    truncated = true;
                } else {
                    file_names = names;
                }
                if settings.include_paths {
                    if all.len() > 200 {
                        files = all.into_iter().take(200).collect();
                        truncated = true;
                    } else {
                        files = all;
                    }
                }
            }
        }
        Kind::Image => {
            let stored_ocr = if settings.include_ocr {
                store.recognized_text(id).map_err(|e| e.to_string())?.filter(|s| !s.trim().is_empty())
            } else {
                None
            };
            if !settings.include_ocr {
                ocr_status = HandoffOcrStatus::NotAllowed;
            } else if let Some(ref raw_ocr) = stored_ocr {
                if settings.redact_secrets {
                    if let Some(f) = secrets::scan_text(raw_ocr) {
                        ocr_status = HandoffOcrStatus::WithheldSecret;
                        withheld_reason = Some(f.reason.to_owned());
                    } else {
                        ocr_status = HandoffOcrStatus::Included;
                    }
                } else {
                    ocr_status = HandoffOcrStatus::Included;
                }
            } else if store.ocr_pending(id).unwrap_or(false) {
                ocr_status = HandoffOcrStatus::PendingAtShare;
            } else {
                ocr_status = HandoffOcrStatus::Unavailable;
            }

            if !terms.is_empty() {
                if ocr_status != HandoffOcrStatus::Included {
                    return Ok(None);
                }
                let raw_ocr = stored_ocr.as_deref().unwrap_or("");
                if !matches_all_terms(&[raw_ocr], terms) {
                    return Ok(None);
                }
                matched_excerpt = build_excerpt(raw_ocr, terms, 160);
            }

            if ocr_status == HandoffOcrStatus::Included {
                if let Some(raw_ocr) = stored_ocr {
                    if raw_ocr.chars().count() > settings.max_clip_chars {
                        ocr_text = Some(raw_ocr.chars().take(settings.max_clip_chars).collect());
                        truncated = true;
                    } else {
                        ocr_text = Some(raw_ocr);
                    }
                }
            }

            if load_image {
                if let Some(png) = store.image_png(id).map_err(|e| e.to_string())? {
                    image_bytes = png.len();
                    if settings.include_images {
                        if png.len() <= settings.max_image_kb * 1024 {
                            image_png = Some(png);
                        } else {
                            image_oversized = true;
                            truncated = true;
                        }
                    }
                }
            }
        }
    }

    Ok(Some((
        Clip {
            id,
            handle: format!("#{id}"),
            handoff_id: None,
            kind: info.kind,
            is_batch: false,
            text,
            file_names,
            files,
            paths_allowed: settings.include_paths,
            ocr_text,
            ocr_status,
            image_png,
            image_allowed: settings.include_images,
            image_oversized,
            image_bytes,
            width: info.width,
            height: info.height,
            copied_at: info.copied_at,
            source_app,
            favorite: info.pinned,
            roll: roll.to_owned(),
            truncated,
            is_preview_only: false,
            withheld_reason,
        },
        matched_excerpt,
    )))
}

fn clip_to_list_entry(clip: &Clip, include_preview: bool, matched_excerpt: Option<String>, settings: &BrainSettings) -> ListEntry {
    let mut reps = Vec::new();
    if clip.withheld_reason.is_some() && clip.kind != Kind::Image {
        reps.push("withheld_secret");
    } else {
        match clip.kind {
            Kind::Text => reps.push(if clip.is_batch { "batch_text" } else { "text" }),
            Kind::Files => {
                reps.push("file_names");
                if clip.paths_allowed && !clip.files.is_empty() {
                    reps.push("file_paths");
                }
            }
            Kind::Image => {
                reps.push("image_metadata");
                if clip.ocr_status == HandoffOcrStatus::Included && clip.ocr_text.is_some() {
                    reps.push("ocr");
                }
                if clip.image_allowed {
                    if clip.image_oversized || (clip.image_bytes > 0 && clip.image_bytes > settings.max_image_kb * 1024) {
                        reps.push("image_oversized");
                    } else {
                        reps.push("image_png");
                    }
                }
            }
        }
    }
    let preview = if include_preview && clip.withheld_reason.is_none() {
        match clip.kind {
            Kind::Text => clip.text.as_deref().map(|t| {
                let flat: String = t.chars().take(160).map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c }).collect();
                flat.trim().to_owned()
            }).filter(|s| !s.is_empty()),
            Kind::Files => {
                let list = if clip.paths_allowed && !clip.files.is_empty() { &clip.files } else { &clip.file_names };
                let joined = list.join(", ");
                (!joined.is_empty()).then(|| joined.chars().take(160).collect())
            }
            Kind::Image => clip.ocr_text.as_deref().map(|o| {
                let flat: String = o.chars().take(160).map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c }).collect();
                flat.trim().to_owned()
            }).filter(|s| !s.is_empty()),
        }
    } else {
        None
    };

    ListEntry {
        handle: clip.handle.clone(),
        handoff_id: clip.handoff_id.clone(),
        origin: clip.roll.clone(),
        kind: clip.kind,
        is_batch: clip.is_batch,
        copied_at: clip.copied_at,
        source_app: clip.source_app.clone(),
        favorite: clip.favorite,
        representations: reps,
        char_count: clip.text.as_deref().map(|t| t.chars().count()).unwrap_or(0),
        file_count: clip.file_names.len(),
        image_bytes: clip.image_bytes,
        width: clip.width,
        height: clip.height,
        truncated: clip.truncated,
        is_preview_only: clip.is_preview_only,
        ocr_status: clip.ocr_status,
        withheld_reason: clip.withheld_reason.clone(),
        preview,
        matched_excerpt,
    }
}

// ------------------------------------------------------------------ public retrieval API

/// Metadata-first listing / searching (never returns PNG bytes).
pub fn list(store: &Store, settings: &BrainSettings, filter: &QueryFilter, now: i64) -> Result<ListResult, String> {
    ensure_active(settings)?;
    let max = cap(settings, filter.limit);
    let terms = query_terms(filter.query.as_deref());
    let active_handoff = store.handoff_items_meta(now).map_err(|e| e.to_string())?;
    let effective_scope = if filter.roll.is_some() {
        Scope::Rolls
    } else {
        match filter.scope {
            Scope::Auto => {
                if active_handoff.is_some() {
                    Scope::Handoff
                } else {
                    Scope::Rolls
                }
            }
            other => other,
        }
    };

    let mut entries = Vec::new();
    let mut sources = Vec::new();
    let mut budget_used = 0usize;
    let mut budget_truncated = false;
    let mut handoff_header = None;

    if matches!(effective_scope, Scope::Handoff | Scope::All) {
        if let Some((header, items)) = &active_handoff {
            handoff_header = Some(header.clone());
            sources.push(format!("Handoff {}", header.handoff_id));
            for m in items {
                if entries.len() >= max {
                    break;
                }
                let src_app = (header.permissions.include_source_app && !m.source_app.is_empty())
                    .then_some(m.source_app.as_str());
                if !passes_metadata_filters(m.kind, m.copied_at, src_app, m.favorite, filter, now) {
                    continue;
                }
                // For text queries on handoff text items, check the full frozen text (not just preview).
                let entry = if !terms.is_empty() && m.kind == Kind::Text {
                    if m.secret_reason.is_some() {
                        None
                    } else if let Ok(Some((_, full))) = store.handoff_item_full(now, header.generation, m.item_index, false) {
                        let raw = full.text.as_deref().unwrap_or("");
                        let is_secret = settings.redact_secrets && secrets::scan_text(raw).is_some();
                        if !is_secret && matches_all_terms(&[raw], &terms) {
                            handoff_meta_to_list_entry(header, m, settings, filter.include_preview, &[]).map(|mut e| {
                                e.matched_excerpt = build_excerpt(raw, &terms, 160);
                                e
                            })
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    handoff_meta_to_list_entry(header, m, settings, filter.include_preview, &terms)
                };
                if let Some(e) = entry {
                    let cost = 120
                        + e.preview.as_deref().map(str::len).unwrap_or(0)
                        + e.matched_excerpt.as_deref().map(str::len).unwrap_or(0);
                    if !entries.is_empty() && budget_used + cost > settings.max_response_chars {
                        budget_truncated = true;
                        break;
                    }
                    budget_used += cost;
                    entries.push(e);
                }
            }
        }
    }

    if matches!(effective_scope, Scope::Rolls | Scope::All) && !budget_truncated && entries.len() < max {
        let roll_sources = resolve_roll_sources(store, settings, filter.roll.as_deref())?;
        let fetch = if terms.is_empty() { max.saturating_mul(2).max(50) } else { (max * 4).clamp(200, 2_000) };
        let mut seen = HashSet::new();
        for src in &roll_sources {
            sources.push(src.name.clone());
            if entries.len() >= max || budget_truncated {
                break;
            }
            for item in source_items(store, src.source, fetch)? {
                if entries.len() >= max {
                    break;
                }
                if !seen.insert(item.id) {
                    continue;
                }
                let Some(info) = store.info(item.id).map_err(|e| e.to_string())? else { continue };
                if info.trashed.is_some() {
                    continue;
                }
                let src_app = (settings.include_source_app && !info.source.is_empty()).then_some(info.source.as_str());
                if !passes_metadata_filters(info.kind, info.copied_at, src_app, info.pinned, filter, now) {
                    continue;
                }
                // Never load full PNG bytes during list/search!
                let Some((clip, excerpt)) = read_legacy_clip(store, settings, item.id, &src.name, false, &terms)? else {
                    continue;
                };
                let e = clip_to_list_entry(&clip, filter.include_preview, excerpt, settings);
                let cost = 120
                    + e.preview.as_deref().map(str::len).unwrap_or(0)
                    + e.matched_excerpt.as_deref().map(str::len).unwrap_or(0);
                if !entries.is_empty() && budget_used + cost > settings.max_response_chars {
                    budget_truncated = true;
                    break;
                }
                budget_used += cost;
                entries.push(e);
            }
        }
    }

    Ok(ListResult {
        handoff: handoff_header,
        sources,
        entries,
        budget_truncated,
        now,
    })
}

/// Reads full authorized items (up to per-item limits and total response budget).
pub fn read_filtered(store: &Store, settings: &BrainSettings, filter: &QueryFilter, now: i64) -> Result<ReadResult, String> {
    ensure_active(settings)?;
    let max = cap(settings, filter.limit);
    let terms = query_terms(filter.query.as_deref());
    let active_handoff = store.handoff_items_meta(now).map_err(|e| e.to_string())?;
    let effective_scope = if filter.roll.is_some() {
        Scope::Rolls
    } else {
        match filter.scope {
            Scope::Auto => {
                if active_handoff.is_some() {
                    Scope::Handoff
                } else {
                    Scope::Rolls
                }
            }
            other => other,
        }
    };

    let want_images = filter.include_images.unwrap_or(true);
    let mut clips = Vec::new();
    let mut sources = Vec::new();
    let mut budget_used = 0usize;
    let mut budget_truncated = false;
    let mut handoff_header = None;

    if matches!(effective_scope, Scope::Handoff | Scope::All) {
        if let Some((header, items)) = &active_handoff {
            handoff_header = Some(header.clone());
            sources.push(format!("Handoff {}", header.handoff_id));
            for m in items {
                if clips.len() >= max {
                    break;
                }
                let src_app = (header.permissions.include_source_app && !m.source_app.is_empty())
                    .then_some(m.source_app.as_str());
                if !passes_metadata_filters(m.kind, m.copied_at, src_app, m.favorite, filter, now) {
                    continue;
                }
                let load_img = want_images && header.permissions.include_images && m.image_bytes <= settings.max_image_kb * 1024;
                let Ok(Some((_, full))) = store.handoff_item_full(now, header.generation, m.item_index, load_img) else {
                    continue;
                };
                let clip = handoff_full_to_clip(header, full, settings, want_images);
                if !terms.is_empty() && !clip_matches_terms(&clip, &terms) {
                    continue;
                }
                let cost = clip_text_cost(&clip);
                if !clips.is_empty() && budget_used + cost > settings.max_response_chars {
                    budget_truncated = true;
                    break;
                }
                budget_used += cost;
                clips.push(clip);
            }
        }
    }

    if matches!(effective_scope, Scope::Rolls | Scope::All) && !budget_truncated && clips.len() < max {
        let roll_sources = resolve_roll_sources(store, settings, filter.roll.as_deref())?;
        let fetch = if terms.is_empty() { max.saturating_mul(2).max(50) } else { (max * 4).clamp(200, 2_000) };
        let mut seen = HashSet::new();
        for src in &roll_sources {
            sources.push(src.name.clone());
            if clips.len() >= max || budget_truncated {
                break;
            }
            for item in source_items(store, src.source, fetch)? {
                if clips.len() >= max {
                    break;
                }
                if !seen.insert(item.id) {
                    continue;
                }
                let Some(info) = store.info(item.id).map_err(|e| e.to_string())? else { continue };
                if info.trashed.is_some() {
                    continue;
                }
                let src_app = (settings.include_source_app && !info.source.is_empty()).then_some(info.source.as_str());
                if !passes_metadata_filters(info.kind, info.copied_at, src_app, info.pinned, filter, now) {
                    continue;
                }
                let load_img = want_images && settings.include_images;
                let Some((clip, _)) = read_legacy_clip(store, settings, item.id, &src.name, load_img, &terms)? else {
                    continue;
                };
                let cost = clip_text_cost(&clip);
                if !clips.is_empty() && budget_used + cost > settings.max_response_chars {
                    budget_truncated = true;
                    break;
                }
                budget_used += cost;
                clips.push(clip);
            }
        }
    }

    Ok(ReadResult {
        handoff: handoff_header,
        sources,
        clips,
        budget_truncated,
        now,
    })
}

/// Fetches one or more authorized items by handle (`h<gen>:<index>`) or confirmed legacy roll ID.
/// Denies stale handoff generations, expired handoffs, deleted/trashed items, and unshared rolls.
pub fn get_many(
    store: &Store,
    settings: &BrainSettings,
    refs: &[ItemRef],
    want_image: bool,
    now: i64,
) -> Result<GetResult, String> {
    ensure_active(settings)?;
    let max = settings.max_clips;
    let active_handoff = store.active_handoff(now).map_err(|e| e.to_string())?;
    let (rolls, _) = selected_rolls(store, settings)?;

    let mut clips = Vec::new();
    let mut denied = Vec::new();
    let mut seen = HashSet::new();
    let mut budget_used = 0usize;
    let mut budget_truncated = false;

    for r in refs {
        if !seen.insert(r.clone()) {
            continue;
        }
        if clips.len() >= max {
            budget_truncated = true;
            break;
        }
        let found: Option<Clip> = match r {
            ItemRef::Handoff(gen, idx) => {
                if let Some(ref hdr) = active_handoff {
                    if hdr.generation == *gen {
                        let load_img = want_image && hdr.permissions.include_images;
                        store
                            .handoff_item_full(now, *gen, *idx, load_img)
                            .map_err(|e| e.to_string())?
                            .map(|(h, full)| handoff_full_to_clip(&h, full, settings, want_image))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            ItemRef::Clip(id) => {
                let mut matched = None;
                if !rolls.is_empty() {
                    if let Some(info) = store.info(*id).map_err(|e| e.to_string())? {
                        if info.trashed.is_none() {
                            let roll_of = store.roll_of(*id).map_err(|e| e.to_string())?;
                            for src in &rolls {
                                let belongs = match src.source {
                                    Source::Main => roll_of.is_none(),
                                    Source::Left => roll_of == Some(LEFT_ROLL),
                                    Source::Right => roll_of == Some(RIGHT_ROLL),
                                    Source::Custom(rid) => roll_of == Some(rid),
                                    Source::Images => info.kind == Kind::Image,
                                    Source::MostUsed => store
                                        .most_used_items()
                                        .map_err(|e| e.to_string())?
                                        .iter()
                                        .any(|i| i.id == *id),
                                };
                                if belongs {
                                    let load_img = want_image && settings.include_images;
                                    matched = read_legacy_clip(store, settings, *id, &src.name, load_img, &[])?
                                        .map(|(c, _)| c);
                                    break;
                                }
                            }
                        }
                    }
                }
                matched
            }
        };

        match found {
            Some(clip) => {
                let cost = clip_text_cost(&clip);
                if !clips.is_empty() && budget_used + cost > settings.max_response_chars {
                    budget_truncated = true;
                    break;
                }
                budget_used += cost;
                clips.push(clip);
            }
            None => denied.push(r.display_id()),
        }
    }

    Ok(GetResult {
        handoff: active_handoff,
        clips,
        denied,
        budget_truncated,
        now,
    })
}

fn clip_matches_terms(clip: &Clip, terms: &[String]) -> bool {
    if clip.withheld_reason.is_some() && clip.kind != Kind::Image {
        return false;
    }
    match clip.kind {
        Kind::Text => clip.text.as_deref().is_some_and(|t| matches_all_terms(&[t], terms)),
        Kind::Files => {
            let mut hay: Vec<&str> = clip.file_names.iter().map(String::as_str).collect();
            if clip.paths_allowed {
                hay.extend(clip.files.iter().map(String::as_str));
            }
            matches_all_terms(&hay, terms)
        }
        Kind::Image => {
            if clip.ocr_status != HandoffOcrStatus::Included {
                return false;
            }
            clip.ocr_text.as_deref().is_some_and(|t| matches_all_terms(&[t], terms))
        }
    }
}

fn clip_text_cost(clip: &Clip) -> usize {
    160
        + clip.text.as_deref().map(str::len).unwrap_or(0)
        + clip.ocr_text.as_deref().map(str::len).unwrap_or(0)
        + clip.files.iter().map(String::len).sum::<usize>()
        + clip.file_names.iter().map(String::len).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::RollSide;
    use crate::vault::{Vault, MASTER_LEN};

    const NOW: i64 = 1_800_000_000;

    fn mem() -> Store {
        Store::open_in_memory(Vault::new(&[7; MASTER_LEN])).unwrap()
    }

    fn confirmed_settings(rolls: Vec<&str>) -> BrainSettings {
        BrainSettings {
            enabled: true,
            consent_version: BRAIN_CONSENT_VERSION,
            rolls: rolls.into_iter().map(str::to_owned).collect(),
            ..BrainSettings::default()
        }
    }

    #[test]
    fn fresh_enabled_profile_and_unconfirmed_legacy_main_return_zero_private_clips() {
        let mut s = mem();
        let private_id = s.add_text("my private banking note", NOW).unwrap();

        // 1. Fresh profile with `brain on` (empty allowlist, no handoff)
        let fresh_on = BrainSettings { enabled: true, ..BrainSettings::default() };
        assert_eq!(access_state(&fresh_on), AccessState::Active);
        let listed = list(&s, &fresh_on, &QueryFilter::default(), NOW).unwrap();
        assert!(listed.entries.is_empty());
        let read_out = read_filtered(&s, &fresh_on, &QueryFilter::default(), NOW).unwrap();
        assert!(read_out.clips.is_empty());
        let got = get_many(&s, &fresh_on, &[ItemRef::Clip(private_id)], false, NOW).unwrap();
        assert!(got.clips.is_empty() && got.denied.len() == 1);

        // 2. Upgraded legacy config with `enabled = true` and `rolls = ["main"]` (unversioned!)
        let legacy = crate::config::parse("[brain]\nenabled = true\nrolls = [\"main\"]\n").unwrap().brain;
        assert_eq!(access_state(&legacy), AccessState::ConsentRequired);
        assert!(list(&s, &legacy, &QueryFilter::default(), NOW).is_err());
        assert!(read_filtered(&s, &legacy, &QueryFilter::default(), NOW).is_err());
        assert!(get_many(&s, &legacy, &[ItemRef::Clip(private_id)], false, NOW).is_err());
        let st = status_summary(Some(&s), &legacy, NOW).unwrap();
        assert_eq!(st.state, AccessState::ConsentRequired);
        assert!(st.rolls.is_empty() && st.handoff.is_none(), "must reveal zero private counts or roll names");
    }

    #[test]
    fn temporary_handoff_freezes_content_invalidates_old_handles_and_revokes_on_delete_and_expiry() {
        let mut s = mem();
        let err_id = s.add_text_from("error[E0382]: borrow of moved value", NOW, Some("wt.exe")).unwrap();
        let priv_id = s.add_text("private password manager fallback", NOW).unwrap();
        let png = crate::image::encode_png(&crate::image::Rgba { width: 4, height: 4, pixels: vec![20; 64] }).unwrap();
        let img_id = s.add_image_png_from(&png, NOW, Some("snippingtool.exe")).unwrap();
        // Store local OCR on the screenshot before sharing.
        s.queue_image_history_ocr().unwrap();
        let (_, uid) = s.next_image_ocr(true).unwrap().unwrap();
        s.finish_image_ocr(img_id, &uid, Some("Worker pool panic at line 42")).unwrap();

        let draft = prepare_handoff_draft(&s, &[err_id, img_id], true);
        assert_eq!(draft.items.len(), 2);

        // Share with OCR enabled, images OFF, paths OFF, metadata OFF.
        let perms = HandoffPermissions { include_ocr: true, ..HandoffPermissions::default() };
        let h1 = commit_handoff(&mut s, &draft.items, perms, NOW, 30).unwrap();
        assert_eq!(h1.item_count, 2);

        let cfg = BrainSettings { enabled: true, ..BrainSettings::default() };

        // List returns items in selection order; private clip is invisible.
        let listed = list(&s, &cfg, &QueryFilter { include_preview: true, ..Default::default() }, NOW + 10).unwrap();
        assert_eq!(listed.entries.len(), 2);
        assert_eq!(listed.entries[0].handle, format!("h{}:1", h1.generation));
        assert_eq!(listed.entries[1].handle, format!("h{}:2", h1.generation));
        assert!(listed.entries[0].source_app.is_none(), "metadata was off");

        // Multi-word OCR search finds the screenshot even though pictures are OFF.
        let found = list(
            &s,
            &cfg,
            &QueryFilter { query: Some("panic worker".into()), ..Default::default() },
            NOW + 10,
        )
        .unwrap();
        assert_eq!(found.entries.len(), 1);
        assert_eq!(found.entries[0].handle, format!("h{}:2", h1.generation));
        assert!(found.entries[0].matched_excerpt.as_deref().unwrap().contains("Worker pool panic"));

        // Fetching the screenshot via brain_get returns OCR, no PNG bytes.
        let got = get_many(&s, &cfg, &[ItemRef::Handoff(h1.generation, 2), ItemRef::Clip(priv_id)], true, NOW + 10).unwrap();
        assert_eq!(got.clips.len(), 1);
        assert!(got.clips[0].image_png.is_none());
        assert!(got.clips[0].ocr_text.as_deref().unwrap().contains("Worker pool panic"));
        assert_eq!(got.denied, vec![format!("#{priv_id}")]);

        // Clearing local OCR later does NOT alter the frozen handoff snapshot!
        s.clear_image_ocr().unwrap();
        let got_after = get_many(&s, &cfg, &[ItemRef::Handoff(h1.generation, 2)], false, NOW + 20).unwrap();
        assert!(got_after.clips[0].ocr_text.as_deref().unwrap().contains("Worker pool panic"));

        // Replacing the handoff invalidates old handle h1:1.
        let draft2 = prepare_handoff_draft(&s, &[err_id], true);
        let h2 = commit_handoff(&mut s, &draft2.items, HandoffPermissions::default(), NOW + 30, 30).unwrap();
        assert!(h2.generation > h1.generation);
        let stale = get_many(&s, &cfg, &[ItemRef::Handoff(h1.generation, 1)], false, NOW + 31).unwrap();
        assert!(stale.clips.is_empty() && stale.denied.len() == 1);

        // Deleting/trashing source clip revokes access to that handoff item.
        s.trash(err_id, NOW + 40).unwrap();
        let after_trash = list(&s, &cfg, &QueryFilter::default(), NOW + 41).unwrap();
        assert!(after_trash.entries.is_empty());

        // Expiry revokes access automatically after 30 minutes.
        s.restore(err_id).unwrap();
        let draft3 = prepare_handoff_draft(&s, &[err_id], true);
        let _h3 = commit_handoff(&mut s, &draft3.items, HandoffPermissions::default(), NOW + 50, 30).unwrap();
        let expired = list(&s, &cfg, &QueryFilter::default(), NOW + 50 + 30 * 60).unwrap();
        assert!(expired.entries.is_empty());
    }

    #[test]
    fn secrets_are_withheld_before_search_matching_and_original_clip_stays_untouched() {
        let mut s = mem();
        let secret_text = "OPENAI_API_KEY=sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456";
        let secret_id = s.add_text(secret_text, NOW).unwrap();
        let ok_id = s.add_text("normal error log line", NOW).unwrap();

        let draft = prepare_handoff_draft(&s, &[secret_id, ok_id], true);
        assert!(draft.items[0].secret_reason.is_some());
        assert!(draft.items[1].secret_reason.is_none());

        let h = commit_handoff(&mut s, &draft.items, HandoffPermissions::default(), NOW, 30).unwrap();
        let cfg = BrainSettings { enabled: true, ..BrainSettings::default() };

        // Searching for part of the secret must return zero matches!
        let search_hit = list(
            &s,
            &cfg,
            &QueryFilter { query: Some("OPENAI_API_KEY".into()), ..Default::default() },
            NOW + 5,
        )
        .unwrap();
        assert!(search_hit.entries.is_empty(), "withheld secret must not be searchable");

        // Reading via brain_get withholds the content and never leaks the raw secret.
        let got = get_many(&s, &cfg, &[ItemRef::Handoff(h.generation, 1)], false, NOW + 5).unwrap();
        assert_eq!(got.clips.len(), 1);
        assert!(got.clips[0].text.is_none());
        assert!(got.clips[0].withheld_reason.is_some());
        assert!(!got.clips[0].withheld_reason.as_deref().unwrap().contains("sk-proj"));

        // Original clip in history is untouched.
        assert_eq!(s.text(secret_id).unwrap().as_deref(), Some(secret_text));
    }

    #[test]
    fn recreated_custom_roll_with_same_name_is_denied_until_reconfirmed() {
        let mut s = mem();
        let r1 = s.add_roll_on("Work", RollSide::Right).unwrap();
        s.bind_roll_grant("Work", r1).unwrap();
        let c1 = s.add_text("old work note", NOW).unwrap();
        s.set_clip_roll(c1, Some(r1)).unwrap();

        let cfg = confirmed_settings(vec!["Work"]);
        assert_eq!(read_filtered(&s, &cfg, &QueryFilter::default(), NOW).unwrap().clips.len(), 1);

        // Delete "Work" and recreate a brand new roll named "Work"
        s.delete_roll(r1).unwrap();
        let r2 = s.add_roll_on("Work", RollSide::Right).unwrap();
        assert_ne!(r1, r2);
        let c2 = s.add_text("new unconfirmed work note", NOW).unwrap();
        s.set_clip_roll(c2, Some(r2)).unwrap();

        let out = read_filtered(&s, &cfg, &QueryFilter::default(), NOW).unwrap();
        assert!(out.clips.is_empty(), "recreated roll must not inherit old grant");
    }

    #[test]
    fn saved_batch_never_leaks_embedded_paths_when_paths_are_off() {
        let mut s = mem();
        let t = s.add_text("compare screenshot with log", NOW).unwrap();
        let f = s.add_files(&[r"C:\Users\alice\secret-project\logs\server.log".to_owned()], NOW).unwrap();
        let png = crate::image::encode_png(&crate::image::Rgba { width: 4, height: 4, pixels: vec![9; 64] }).unwrap();
        let img = s.add_image_png(&png, NOW).unwrap();
        let batch_id = s.add_batch(&[t, f, img], "compare screenshot with log\nC:\\Users\\alice\\secret-project\\logs\\server.log", NOW).unwrap();

        // 1. Legacy roll read with include_paths = false must NOT leak "C:\Users\alice\secret-project"!
        let cfg = confirmed_settings(vec!["Main"]);
        let out = get_many(&s, &cfg, &[ItemRef::Clip(batch_id)], true, NOW).unwrap();
        assert_eq!(out.clips.len(), 1);
        let body = out.clips[0].text.as_deref().unwrap_or("");
        assert!(body.contains("server.log"), "{body}");
        assert!(!body.contains("secret-project"), "full path leaked through Batch header: {body}");
        assert!(out.clips[0].image_png.is_none());

        // 2. Handoff expands the Batch into 3 parts, defaulting to file names only and no images.
        let draft = prepare_handoff_draft(&s, &[batch_id], true);
        assert_eq!(draft.items.len(), 3);
        let h = commit_handoff(&mut s, &draft.items, HandoffPermissions::default(), NOW, 30).unwrap();
        let out = read_filtered(&s, &BrainSettings { enabled: true, ..Default::default() }, &QueryFilter::default(), NOW).unwrap();
        assert_eq!(out.clips.len(), 3);
        assert_eq!(out.clips[1].file_names, vec!["server.log".to_owned()]);
        assert!(out.clips[1].files.is_empty(), "full paths must stay hidden when off");
        assert!(out.clips[2].image_png.is_none());
        assert_eq!(out.clips[2].ocr_status, HandoffOcrStatus::BatchPartUnavailable);
        assert_eq!(out.handoff.unwrap().handoff_id, h.handoff_id);
    }
}
