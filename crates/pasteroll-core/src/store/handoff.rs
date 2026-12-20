//! Encrypted temporary agent handoff storage and custom-roll grant bindings.
//!
//! One active handoff per local profile, frozen at confirmation time inside the existing
//! encrypted SQLite store. Payloads never live in plaintext TOML, temp files or logs.
//! Metadata and full bodies are sealed separately so listing and searching never decode
//! full-resolution PNGs.

use super::*;
use zeroize::Zeroize;

pub const HANDOFF_MAX_ITEMS: usize = 32;
pub const HANDOFF_MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
pub const HANDOFF_MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;

const PERM_PATHS: i64 = 1 << 0;
const PERM_OCR: i64 = 1 << 1;
const PERM_IMAGES: i64 = 1 << 2;
const PERM_SOURCE_APP: i64 = 1 << 3;

const ITEM_FLAG_FAVORITE: i64 = 1 << 0;
const ITEM_FLAG_PREVIEW_ONLY: i64 = 1 << 1;
const ITEM_FLAG_HAS_IMAGE: i64 = 1 << 2;

const ROLL_GRANTS_AAD: &[u8] = b"pasteroll/agent-roll-grants/v1";

fn aad_handoff_header(generation: u64, uid: &[u8]) -> Vec<u8> {
    let mut out = b"pasteroll/handoff-header/v1/".to_vec();
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(uid);
    out
}

fn aad_handoff_meta(generation: u64, item_index: u32, uid: &[u8]) -> Vec<u8> {
    let mut out = b"pasteroll/handoff-meta/v1/".to_vec();
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&item_index.to_le_bytes());
    out.extend_from_slice(uid);
    out
}

fn aad_handoff_body(generation: u64, item_index: u32, kind: Kind, uid: &[u8]) -> Vec<u8> {
    let mut out = b"pasteroll/handoff-body/v1/".to_vec();
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&item_index.to_le_bytes());
    out.push(kind as u8);
    out.extend_from_slice(uid);
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HandoffPermissions {
    pub include_paths: bool,
    pub include_ocr: bool,
    pub include_images: bool,
    pub include_source_app: bool,
}

impl HandoffPermissions {
    fn to_bits(self) -> i64 {
        (if self.include_paths { PERM_PATHS } else { 0 })
            | (if self.include_ocr { PERM_OCR } else { 0 })
            | (if self.include_images { PERM_IMAGES } else { 0 })
            | (if self.include_source_app { PERM_SOURCE_APP } else { 0 })
    }

    fn from_bits(bits: i64) -> Self {
        HandoffPermissions {
            include_paths: bits & PERM_PATHS != 0,
            include_ocr: bits & PERM_OCR != 0,
            include_images: bits & PERM_IMAGES != 0,
            include_source_app: bits & PERM_SOURCE_APP != 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffOcrStatus {
    NotApplicable = 0,
    Included = 1,
    NotAllowed = 2,
    Unavailable = 3,
    PendingAtShare = 4,
    BatchPartUnavailable = 5,
    WithheldSecret = 6,
}

impl HandoffOcrStatus {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Included,
            2 => Self::NotAllowed,
            3 => Self::Unavailable,
            4 => Self::PendingAtShare,
            5 => Self::BatchPartUnavailable,
            6 => Self::WithheldSecret,
            _ => Self::NotApplicable,
        }
    }
}

/// Frozen item prepared for transactional handoff storage. No `Debug` impl so raw clip text
/// cannot accidentally enter logs.
pub struct HandoffDraftItem {
    pub source_clip: Option<i64>,
    pub kind: Kind,
    pub text: Option<String>,
    pub char_count: usize,
    pub file_names: Vec<String>,
    pub file_paths: Vec<String>,
    pub ocr_text: Option<String>,
    pub ocr_status: HandoffOcrStatus,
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

impl Drop for HandoffDraftItem {
    fn drop(&mut self) {
        if let Some(t) = &mut self.text { t.zeroize(); }
        self.file_names.iter_mut().for_each(Zeroize::zeroize);
        self.file_paths.iter_mut().for_each(Zeroize::zeroize);
        if let Some(o) = &mut self.ocr_text { o.zeroize(); }
        if let Some(b) = &mut self.image_png { b.zeroize(); }
        self.source_app.zeroize();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffHeader {
    pub generation: u64,
    pub handoff_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub permissions: HandoffPermissions,
    pub item_count: usize,
}

impl HandoffHeader {
    pub fn remaining_secs(&self, now: i64) -> i64 {
        (self.expires_at - now).max(0)
    }

    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.expires_at
    }
}

/// Decrypted metadata for one frozen handoff item (never includes full PNG bytes).
/// No `Debug` impl to avoid leaking text/OCR/paths into logs.
#[derive(Clone)]
pub struct HandoffItemMeta {
    pub generation: u64,
    pub item_index: u32,
    pub handle: String,
    pub source_clip: Option<i64>,
    pub kind: Kind,
    pub byte_len: usize,
    pub char_count: usize,
    pub width: u32,
    pub height: u32,
    pub copied_at: i64,
    pub source_app: String,
    pub favorite: bool,
    pub file_names: Vec<String>,
    pub file_paths: Vec<String>,
    pub ocr_text: Option<String>,
    pub ocr_status: HandoffOcrStatus,
    pub has_image_bytes: bool,
    pub image_bytes: usize,
    pub is_preview_only: bool,
    pub part_origin: Option<String>,
    pub secret_reason: Option<String>,
    pub preview: String,
}

impl Drop for HandoffItemMeta {
    fn drop(&mut self) {
        self.source_app.zeroize();
        self.file_names.iter_mut().for_each(Zeroize::zeroize);
        self.file_paths.iter_mut().for_each(Zeroize::zeroize);
        if let Some(o) = &mut self.ocr_text { o.zeroize(); }
        self.preview.zeroize();
    }
}

/// Full frozen item including decrypted text or PNG body.
pub struct HandoffItemFull {
    pub meta: HandoffItemMeta,
    pub text: Option<String>,
    pub image_png: Option<Vec<u8>>,
}

impl Drop for HandoffItemFull {
    fn drop(&mut self) {
        if let Some(t) = &mut self.text { t.zeroize(); }
        if let Some(b) = &mut self.image_png { b.zeroize(); }
    }
}

/// Parses a generation-specific handle like `"h4:2"` into `(generation, item_index)`.
pub fn parse_handoff_handle(raw: &str) -> Option<(u64, u32)> {
    let rest = raw.trim().strip_prefix('h')?;
    let (gen_s, idx_s) = rest.split_once(':')?;
    let gen: u64 = gen_s.parse().ok()?;
    let idx: u32 = idx_s.parse().ok()?;
    if gen == 0 || idx == 0 {
        return None;
    }
    Some((gen, idx))
}

pub fn format_handoff_handle(generation: u64, item_index: u32) -> String {
    format!("h{generation}:{item_index}")
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn read_str<'a>(rest: &mut &'a [u8]) -> Option<String> {
    let len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let body = rest.get(4..)?;
    let bytes = body.get(..len)?;
    *rest = &body[len..];
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn push_vec_str(buf: &mut Vec<u8>, items: &[String]) {
    buf.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for s in items {
        push_str(buf, s);
    }
}

fn read_vec_str(rest: &mut &[u8]) -> Option<Vec<String>> {
    let n = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    if n > 4096 {
        return None;
    }
    *rest = &rest[4..];
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(read_str(rest)?);
    }
    Some(out)
}

fn make_preview(text: &str) -> String {
    let flat: String = text
        .chars()
        .take(200)
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .collect();
    flat.trim().to_owned()
}

struct EncodedMeta {
    char_count: usize,
    image_bytes: usize,
    source_app: String,
    file_names: Vec<String>,
    file_paths: Vec<String>,
    ocr_text: Option<String>,
    ocr_status: HandoffOcrStatus,
    part_origin: Option<String>,
    secret_reason: Option<String>,
    preview: String,
}

fn encode_meta(m: &EncodedMeta) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(1u8); // format version
    out.extend_from_slice(&(m.char_count as u64).to_le_bytes());
    out.extend_from_slice(&(m.image_bytes as u64).to_le_bytes());
    out.push(m.ocr_status as u8);
    push_str(&mut out, &m.source_app);
    push_vec_str(&mut out, &m.file_names);
    push_vec_str(&mut out, &m.file_paths);
    match &m.ocr_text {
        Some(t) => {
            out.push(1);
            push_str(&mut out, t);
        }
        None => out.push(0),
    }
    match &m.part_origin {
        Some(o) => {
            out.push(1);
            push_str(&mut out, o);
        }
        None => out.push(0),
    }
    match &m.secret_reason {
        Some(r) => {
            out.push(1);
            push_str(&mut out, r);
        }
        None => out.push(0),
    }
    push_str(&mut out, &m.preview);
    out
}

fn decode_meta(mut bytes: &[u8]) -> Option<EncodedMeta> {
    let &ver = bytes.first()?;
    if ver != 1 {
        return None;
    }
    bytes = &bytes[1..];
    let char_count = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?) as usize;
    bytes = &bytes[8..];
    let image_bytes = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?) as usize;
    bytes = &bytes[8..];
    let ocr_status = HandoffOcrStatus::from_u8(*bytes.first()?);
    bytes = &bytes[1..];
    let source_app = read_str(&mut bytes)?;
    let file_names = read_vec_str(&mut bytes)?;
    let file_paths = read_vec_str(&mut bytes)?;
    let has_ocr = *bytes.first()?;
    bytes = &bytes[1..];
    let ocr_text = if has_ocr != 0 { Some(read_str(&mut bytes)?) } else { None };
    let has_origin = *bytes.first()?;
    bytes = &bytes[1..];
    let part_origin = if has_origin != 0 { Some(read_str(&mut bytes)?) } else { None };
    let has_secret = *bytes.first()?;
    bytes = &bytes[1..];
    let secret_reason = if has_secret != 0 { Some(read_str(&mut bytes)?) } else { None };
    let preview = read_str(&mut bytes)?;
    Some(EncodedMeta {
        char_count,
        image_bytes,
        source_app,
        file_names,
        file_paths,
        ocr_text,
        ocr_status,
        part_origin,
        secret_reason,
        preview,
    })
}

fn hex_random_8() -> Result<String, StoreError> {
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).map_err(|_| StoreError::Random)?;
    Ok(format!("{:02x}{:02x}{:02x}{:02x}", buf[0], buf[1], buf[2], buf[3]))
}

impl Store {
    /// Checks whether background OCR is currently queued/pending for image clip `id`.
    pub fn ocr_pending(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM image_ocr WHERE id = ?1 AND status IN (0, 3))",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Transactionally replaces the active temporary handoff with a frozen encrypted snapshot.
    /// If validation or storage fails, any previously active handoff stays untouched.
    pub fn replace_handoff(
        &mut self,
        items: &[HandoffDraftItem],
        permissions: HandoffPermissions,
        now: i64,
        ttl_secs: i64,
    ) -> Result<HandoffHeader, StoreError> {
        if items.is_empty() || items.len() > HANDOFF_MAX_ITEMS {
            return Err(StoreError::Limits(format!(
                "handoff must contain 1 to {HANDOFF_MAX_ITEMS} items (got {})",
                items.len()
            )));
        }
        let ttl_secs = ttl_secs.clamp(60, 86_400);
        let mut total_text = 0usize;
        let mut total_images = 0usize;
        for it in items {
            if let Some(t) = &it.text {
                total_text = total_text.saturating_add(t.len());
            }
            if let Some(o) = &it.ocr_text {
                total_text = total_text.saturating_add(o.len());
            }
            for p in &it.file_paths {
                total_text = total_text.saturating_add(p.len());
            }
            if let Some(png) = &it.image_png {
                total_images = total_images.saturating_add(png.len());
            }
        }
        if total_text > HANDOFF_MAX_TEXT_BYTES || total_images > HANDOFF_MAX_IMAGE_BYTES {
            return Err(StoreError::TooLarge);
        }

        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !Self::key_current(&tx, &self.vault)? {
            return Err(StoreError::StaleKey);
        }
        let prev_meta_gen: u64 = tx
            .query_row("SELECT v FROM meta WHERE k = 'handoff_generation'", [], |r| r.get::<_, Vec<u8>>(0))
            .optional()?
            .and_then(|b| b.try_into().ok().map(u64::from_le_bytes))
            .unwrap_or(0);
        let prev_row_gen: u64 = tx
            .query_row("SELECT generation FROM agent_handoff WHERE slot = 1", [], |r| r.get::<_, i64>(0))
            .optional()?
            .map(|g| g.max(0) as u64)
            .unwrap_or(0);
        let generation = prev_meta_gen.max(prev_row_gen).saturating_add(1).max(1);
        let handoff_id = format!("ho-{generation}-{}", hex_random_8()?);
        let expires_at = now.saturating_add(ttl_secs);

        tx.execute("DELETE FROM agent_handoff_items", [])?;
        tx.execute("DELETE FROM agent_handoff", [])?;

        let header_uid = random_uid()?;
        let mut header_plain = pad(handoff_id.as_bytes());
        let header_sealed = self.vault.seal(&aad_handoff_header(generation, &header_uid), &header_plain);
        header_plain.zeroize();

        tx.execute(
            "INSERT INTO agent_handoff(slot, generation, handoff_id, created_at, expires_at, perm_flags, uid, meta_body)
             VALUES(1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                generation as i64,
                &handoff_id,
                now,
                expires_at,
                permissions.to_bits(),
                &header_uid[..],
                header_sealed,
            ],
        )?;

        for (i, item) in items.iter().enumerate() {
            let item_index = (i + 1) as u32;
            let uid = random_uid()?;
            let preview = if item.secret_reason.is_some() {
                String::new()
            } else {
                match item.kind {
                    Kind::Text => item.text.as_deref().map(make_preview).unwrap_or_default(),
                    Kind::Files => {
                        let shown = if permissions.include_paths && !item.file_paths.is_empty() {
                            item.file_paths.join(", ")
                        } else {
                            item.file_names.join(", ")
                        };
                        make_preview(&shown)
                    }
                    Kind::Image => item
                        .ocr_text
                        .as_deref()
                        .filter(|_| permissions.include_ocr)
                        .map(make_preview)
                        .unwrap_or_default(),
                }
            };
            let encoded = EncodedMeta {
                char_count: item.char_count,
                image_bytes: item.image_bytes,
                source_app: if permissions.include_source_app { item.source_app.clone() } else { String::new() },
                file_names: item.file_names.clone(),
                file_paths: if permissions.include_paths { item.file_paths.clone() } else { Vec::new() },
                ocr_text: if permissions.include_ocr { item.ocr_text.clone() } else { None },
                ocr_status: item.ocr_status,
                part_origin: item.part_origin.clone(),
                secret_reason: item.secret_reason.clone(),
                preview,
            };
            let mut raw_meta = encode_meta(&encoded);
            let mut padded_meta = pad(&raw_meta);
            let sealed_meta = self.vault.seal(&aad_handoff_meta(generation, item_index, &uid), &padded_meta);
            raw_meta.zeroize();
            padded_meta.zeroize();

            let (sealed_body, byte_len, has_image) = match item.kind {
                Kind::Text => {
                    if let Some(text) = &item.text {
                        let mut padded = pad(text.as_bytes());
                        let sealed = self.vault.seal(&aad_handoff_body(generation, item_index, Kind::Text, &uid), &padded);
                        padded.zeroize();
                        (Some(sealed), text.len(), false)
                    } else {
                        (None, 0, false)
                    }
                }
                Kind::Files => (None, item.file_names.len(), false),
                Kind::Image => {
                    if permissions.include_images {
                        if let Some(png) = &item.image_png {
                            let mut padded = pad(png);
                            let sealed = self.vault.seal(&aad_handoff_body(generation, item_index, Kind::Image, &uid), &padded);
                            padded.zeroize();
                            (Some(sealed), png.len(), true)
                        } else {
                            (None, item.image_bytes, false)
                        }
                    } else {
                        (None, item.image_bytes, false)
                    }
                }
            };

            let flags = (if item.favorite { ITEM_FLAG_FAVORITE } else { 0 })
                | (if item.is_preview_only { ITEM_FLAG_PREVIEW_ONLY } else { 0 })
                | (if has_image { ITEM_FLAG_HAS_IMAGE } else { 0 });

            tx.execute(
                "INSERT INTO agent_handoff_items(
                    generation, item_index, source_clip, kind, byte_len, width, height, copied_at, flags, uid, meta, body
                 ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    generation as i64,
                    i64::from(item_index),
                    item.source_clip,
                    item.kind as i64,
                    byte_len as i64,
                    i64::from(item.width),
                    i64::from(item.height),
                    item.copied_at,
                    flags,
                    &uid[..],
                    sealed_meta,
                    sealed_body,
                ],
            )?;
        }

        tx.execute(
            "INSERT INTO meta(k, v) VALUES('handoff_generation', ?1) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
            [&generation.to_le_bytes()[..]],
        )?;
        tx.commit()?;

        Ok(HandoffHeader {
            generation,
            handoff_id,
            created_at: now,
            expires_at,
            permissions,
            item_count: items.len(),
        })
    }

    /// Clears the active handoff without touching ordinary clipboard history.
    pub fn clear_handoff(&mut self) -> Result<bool, StoreError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n1 = tx.execute("DELETE FROM agent_handoff_items", [])?;
        let n2 = tx.execute("DELETE FROM agent_handoff", [])?;
        tx.commit()?;
        if n1 + n2 > 0 {
            self.scrub()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Removes an expired or empty handoff from disk.
    pub fn purge_expired_handoff(&self, now: i64) -> Result<bool, StoreError> {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row("SELECT generation, expires_at FROM agent_handoff WHERE slot = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((gen, expires_at)) = row else {
            // Also sweep any orphaned items.
            let n = self.conn.execute("DELETE FROM agent_handoff_items", [])?;
            return Ok(n > 0);
        };
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM agent_handoff_items WHERE generation = ?1",
            [gen],
            |r| r.get(0),
        )?;
        if now >= expires_at || count == 0 {
            let _ = self.conn.execute("DELETE FROM agent_handoff_items", []);
            let _ = self.conn.execute("DELETE FROM agent_handoff", []);
            let _ = self.scrub();
            return Ok(true);
        }
        Ok(false)
    }

    /// Revokes any handoff items derived from `clip_id`. Removes the handoff header if empty.
    pub(super) fn revoke_handoff_clip(&self, clip_id: i64) -> Result<(), StoreError> {
        let removed = self.conn.execute("DELETE FROM agent_handoff_items WHERE source_clip = ?1", [clip_id])?;
        if removed > 0 {
            let remaining: i64 = self.conn.query_row("SELECT COUNT(*) FROM agent_handoff_items", [], |r| r.get(0))?;
            if remaining == 0 {
                self.conn.execute("DELETE FROM agent_handoff", [])?;
            }
        }
        Ok(())
    }

    /// Revokes handoff items inside an active transaction after `clear(keep_pinned)`.
    pub(super) fn revoke_handoff_on_clear(tx: &Connection, keep_pinned: bool) -> Result<(), StoreError> {
        if !keep_pinned {
            tx.execute("DELETE FROM agent_handoff_items", [])?;
            tx.execute("DELETE FROM agent_handoff", [])?;
            return Ok(());
        }
        tx.execute(
            "DELETE FROM agent_handoff_items WHERE source_clip IS NOT NULL
             AND source_clip NOT IN (SELECT id FROM clips WHERE trashed IS NULL)",
            [],
        )?;
        let remaining: i64 = tx.query_row("SELECT COUNT(*) FROM agent_handoff_items", [], |r| r.get(0))?;
        if remaining == 0 {
            tx.execute("DELETE FROM agent_handoff", [])?;
        }
        Ok(())
    }

    /// Returns the active non-expired handoff header, verifying its sealed integrity.
    /// Automatically cleans up expired or empty handoffs.
    pub fn active_handoff(&self, now: i64) -> Result<Option<HandoffHeader>, StoreError> {
        type Row = (i64, String, i64, i64, i64, Vec<u8>, Vec<u8>);
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT generation, handoff_id, created_at, expires_at, perm_flags, uid, meta_body
                 FROM agent_handoff WHERE slot = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .optional()?;
        let Some((gen, handoff_id, created_at, expires_at, perm_flags, uid, sealed)) = row else {
            return Ok(None);
        };
        if now >= expires_at || gen <= 0 {
            let _ = self.purge_expired_handoff(now);
            return Ok(None);
        }
        let generation = gen as u64;
        // Verify authenticated header binding.
        let Some(mut plain) = self.vault.open(&aad_handoff_header(generation, &uid), &sealed) else {
            return Ok(None);
        };
        let valid = unpad(&plain).is_some_and(|p| p == handoff_id.as_bytes());
        plain.zeroize();
        if !valid {
            return Ok(None);
        }
        // Check that no live source clip was trashed/deleted behind our back.
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM agent_handoff_items i
             WHERE i.generation = ?1
               AND (i.source_clip IS NULL OR EXISTS(SELECT 1 FROM clips c WHERE c.id = i.source_clip AND c.trashed IS NULL))",
            [gen],
            |r| r.get(0),
        )?;
        if count == 0 {
            let _ = self.purge_expired_handoff(now);
            return Ok(None);
        }
        Ok(Some(HandoffHeader {
            generation,
            handoff_id,
            created_at,
            expires_at,
            permissions: HandoffPermissions::from_bits(perm_flags),
            item_count: count as usize,
        }))
    }

    /// Lists all live items in the active non-expired handoff in original selection order.
    /// Does NOT decrypt full `body` blobs (so full PNGs are never read during list/search).
    pub fn handoff_items_meta(&self, now: i64) -> Result<Option<(HandoffHeader, Vec<HandoffItemMeta>)>, StoreError> {
        let Some(header) = self.active_handoff(now)? else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare(
            "SELECT i.item_index, i.source_clip, i.kind, i.byte_len, i.width, i.height, i.copied_at, i.flags, i.uid, i.meta
             FROM agent_handoff_items i
             WHERE i.generation = ?1
               AND (i.source_clip IS NULL OR EXISTS(SELECT 1 FROM clips c WHERE c.id = i.source_clip AND c.trashed IS NULL))
             ORDER BY i.item_index ASC",
        )?;
        let rows = stmt.query_map([header.generation as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Vec<u8>>(8)?,
                r.get::<_, Vec<u8>>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (idx, source_clip, k, byte_len, width, height, copied_at, flags, uid, sealed_meta) = row?;
            let item_index = idx.max(0) as u32;
            let Some(mut padded) = self.vault.open(&aad_handoff_meta(header.generation, item_index, &uid), &sealed_meta) else {
                continue;
            };
            let decoded = unpad(&padded).and_then(decode_meta);
            padded.zeroize();
            let Some(m) = decoded else { continue };
            out.push(HandoffItemMeta {
                generation: header.generation,
                item_index,
                handle: format_handoff_handle(header.generation, item_index),
                source_clip,
                kind: Kind::from_i64(k),
                byte_len: byte_len.max(0) as usize,
                char_count: m.char_count,
                width: width.max(0) as u32,
                height: height.max(0) as u32,
                copied_at,
                source_app: m.source_app,
                favorite: flags & ITEM_FLAG_FAVORITE != 0,
                file_names: m.file_names,
                file_paths: m.file_paths,
                ocr_text: m.ocr_text,
                ocr_status: m.ocr_status,
                has_image_bytes: flags & ITEM_FLAG_HAS_IMAGE != 0,
                image_bytes: m.image_bytes,
                is_preview_only: flags & ITEM_FLAG_PREVIEW_ONLY != 0,
                part_origin: m.part_origin,
                secret_reason: m.secret_reason,
                preview: m.preview,
            });
        }
        if out.is_empty() {
            return Ok(None);
        }
        Ok(Some((header, out)))
    }

    /// Reads one item (with its decrypted text or optional PNG body) by generation-specific handle.
    /// Denies stale generations, expired handoffs, and trashed/deleted source clips.
    pub fn handoff_item_full(
        &self,
        now: i64,
        generation: u64,
        item_index: u32,
        load_image: bool,
    ) -> Result<Option<(HandoffHeader, HandoffItemFull)>, StoreError> {
        let Some(header) = self.active_handoff(now)? else {
            return Ok(None);
        };
        if header.generation != generation {
            return Ok(None);
        }
        type Row = (Option<i64>, i64, i64, i64, i64, i64, i64, Vec<u8>, Vec<u8>, Option<Vec<u8>>);
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT i.source_clip, i.kind, i.byte_len, i.width, i.height, i.copied_at, i.flags, i.uid, i.meta, i.body
                 FROM agent_handoff_items i
                 WHERE i.generation = ?1 AND i.item_index = ?2
                   AND (i.source_clip IS NULL OR EXISTS(SELECT 1 FROM clips c WHERE c.id = i.source_clip AND c.trashed IS NULL))",
                params![generation as i64, i64::from(item_index)],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                    ))
                },
            )
            .optional()?;
        let Some((source_clip, k, byte_len, width, height, copied_at, flags, uid, sealed_meta, sealed_body)) = row else {
            return Ok(None);
        };
        let kind = Kind::from_i64(k);
        let Some(mut padded_meta) = self.vault.open(&aad_handoff_meta(generation, item_index, &uid), &sealed_meta) else {
            return Ok(None);
        };
        let decoded = unpad(&padded_meta).and_then(decode_meta);
        padded_meta.zeroize();
        let Some(m) = decoded else {
            return Ok(None);
        };
        let mut text = None;
        let mut image_png = None;
        if let Some(sealed) = sealed_body {
            match kind {
                Kind::Text => {
                    if let Some(mut padded) = self.vault.open(&aad_handoff_body(generation, item_index, Kind::Text, &uid), &sealed) {
                        text = unpad(&padded).and_then(|b| std::str::from_utf8(b).ok()).map(str::to_owned);
                        padded.zeroize();
                    }
                }
                Kind::Image if load_image && header.permissions.include_images => {
                    if let Some(mut padded) = self.vault.open(&aad_handoff_body(generation, item_index, Kind::Image, &uid), &sealed) {
                        image_png = unpad(&padded).map(<[u8]>::to_vec);
                        padded.zeroize();
                    }
                }
                _ => {}
            }
        }
        let meta = HandoffItemMeta {
            generation,
            item_index,
            handle: format_handoff_handle(generation, item_index),
            source_clip,
            kind,
            byte_len: byte_len.max(0) as usize,
            char_count: m.char_count,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            copied_at,
            source_app: m.source_app,
            favorite: flags & ITEM_FLAG_FAVORITE != 0,
            file_names: m.file_names,
            file_paths: m.file_paths,
            ocr_text: m.ocr_text,
            ocr_status: m.ocr_status,
            has_image_bytes: flags & ITEM_FLAG_HAS_IMAGE != 0,
            image_bytes: m.image_bytes,
            is_preview_only: flags & ITEM_FLAG_PREVIEW_ONLY != 0,
            part_origin: m.part_origin,
            secret_reason: m.secret_reason,
            preview: m.preview,
        };
        Ok(Some((header, HandoffItemFull { meta, text, image_png })))
    }

    /// Re-seals any live handoff rows and roll grants during master-key rotation.
    pub(super) fn reseal_agent_state(
        tx: &Connection,
        old: &Vault,
        new: &Vault,
        now: i64,
    ) -> Result<(), StoreError> {
        let header: Option<(i64, i64, Vec<u8>, Vec<u8>)> = tx
            .query_row(
                "SELECT generation, expires_at, uid, meta_body FROM agent_handoff WHERE slot = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((gen, expires_at, uid, body)) = header {
            if now >= expires_at || gen <= 0 {
                tx.execute("DELETE FROM agent_handoff_items", [])?;
                tx.execute("DELETE FROM agent_handoff", [])?;
            } else {
                let g = gen as u64;
                if let Some(mut plain) = old.open(&aad_handoff_header(g, &uid), &body) {
                    let new_uid = random_uid()?;
                    let sealed = new.seal(&aad_handoff_header(g, &new_uid), &plain);
                    plain.zeroize();
                    tx.execute(
                        "UPDATE agent_handoff SET uid = ?1, meta_body = ?2 WHERE slot = 1",
                        params![&new_uid[..], sealed],
                    )?;
                    let items: Vec<(i64, i64, Vec<u8>, Vec<u8>, Option<Vec<u8>>)> = {
                        let mut stmt = tx.prepare(
                            "SELECT item_index, kind, uid, meta, body FROM agent_handoff_items WHERE generation = ?1",
                        )?;
                        let rows = stmt.query_map([gen], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                        })?;
                        rows.collect::<Result<_, _>>()?
                    };
                    for (idx, k, iuid, meta, ibody) in items {
                        let item_index = idx.max(0) as u32;
                        let kind = Kind::from_i64(k);
                        let new_iuid = random_uid()?;
                        let Some(mut pm) = old.open(&aad_handoff_meta(g, item_index, &iuid), &meta) else {
                            tx.execute(
                                "DELETE FROM agent_handoff_items WHERE generation = ?1 AND item_index = ?2",
                                params![gen, idx],
                            )?;
                            continue;
                        };
                        let new_meta = new.seal(&aad_handoff_meta(g, item_index, &new_iuid), &pm);
                        pm.zeroize();
                        let new_body = match ibody {
                            Some(b) => {
                                if let Some(mut pb) = old.open(&aad_handoff_body(g, item_index, kind, &iuid), &b) {
                                    let sb = new.seal(&aad_handoff_body(g, item_index, kind, &new_iuid), &pb);
                                    pb.zeroize();
                                    Some(sb)
                                } else {
                                    None
                                }
                            }
                            None => None,
                        };
                        tx.execute(
                            "UPDATE agent_handoff_items SET uid = ?1, meta = ?2, body = ?3 WHERE generation = ?4 AND item_index = ?5",
                            params![&new_iuid[..], new_meta, new_body, gen, idx],
                        )?;
                    }
                } else {
                    tx.execute("DELETE FROM agent_handoff_items", [])?;
                    tx.execute("DELETE FROM agent_handoff", [])?;
                }
            }
        }
        // Re-seal roll grant bindings if present.
        let grants: Option<Vec<u8>> = tx
            .query_row("SELECT v FROM meta WHERE k = 'agent_roll_grants'", [], |r| r.get(0))
            .optional()?;
        if let Some(sealed) = grants {
            if let Some(mut plain) = old.open(ROLL_GRANTS_AAD, &sealed) {
                let resealed = new.seal(ROLL_GRANTS_AAD, &plain);
                plain.zeroize();
                tx.execute(
                    "UPDATE meta SET v = ?1 WHERE k = 'agent_roll_grants'",
                    [&resealed[..]],
                )?;
            } else {
                tx.execute("DELETE FROM meta WHERE k = 'agent_roll_grants'", [])?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ custom roll grant bindings
    // Bindings map lower-case custom roll name -> roll id at the moment the user confirmed sharing
    // that roll, preventing a deleted-and-recreated roll with the same name from silently inheriting
    // an old grant.

    fn load_roll_grants(&self) -> Result<Vec<(String, i64)>, StoreError> {
        let Some(sealed) = self.meta_get("agent_roll_grants")? else {
            return Ok(Vec::new());
        };
        let Some(mut plain) = self.vault.open(ROLL_GRANTS_AAD, &sealed) else {
            return Ok(Vec::new());
        };
        let out = unpad(&plain).and_then(|mut b| {
            let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
            if n > 256 {
                return None;
            }
            b = &b[4..];
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                let name = read_str(&mut b)?;
                let id = i64::from_le_bytes(b.get(..8)?.try_into().ok()?);
                b = &b[8..];
                list.push((name, id));
            }
            Some(list)
        });
        plain.zeroize();
        Ok(out.unwrap_or_default())
    }

    fn save_roll_grants(&self, grants: &[(String, i64)]) -> Result<(), StoreError> {
        let mut raw = Vec::new();
        raw.extend_from_slice(&(grants.len() as u32).to_le_bytes());
        for (name, id) in grants {
            push_str(&mut raw, name);
            raw.extend_from_slice(&id.to_le_bytes());
        }
        let mut padded = pad(&raw);
        let sealed = self.vault.seal(ROLL_GRANTS_AAD, &padded);
        raw.zeroize();
        padded.zeroize();
        self.meta_set("agent_roll_grants", &sealed)
    }

    pub fn bind_roll_grant(&self, name: &str, roll_id: i64) -> Result<(), StoreError> {
        let key = name.trim().to_lowercase();
        let mut grants = self.load_roll_grants()?;
        grants.retain(|(n, _)| n != &key);
        grants.push((key, roll_id));
        self.save_roll_grants(&grants)
    }

    pub fn roll_grant_id(&self, name: &str) -> Result<Option<i64>, StoreError> {
        let key = name.trim().to_lowercase();
        Ok(self.load_roll_grants()?.into_iter().find(|(n, _)| n == &key).map(|(_, id)| id))
    }

    pub fn remove_roll_grant(&self, name: &str) -> Result<(), StoreError> {
        let key = name.trim().to_lowercase();
        let mut grants = self.load_roll_grants()?;
        let before = grants.len();
        grants.retain(|(n, _)| n != &key);
        if grants.len() != before {
            self.save_roll_grants(&grants)?;
        }
        Ok(())
    }

    pub fn clear_roll_grants(&self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM meta WHERE k = 'agent_roll_grants'", [])?;
        Ok(())
    }
}
