//! Encrypted batch bodies. V1 saved joined text and preview PNGs. V2 stores
//! the display text followed by ordered text, path-list, and full PNG parts.
//! Each PNG also has a small preview so drawing never decodes full images.
use super::*;
use zeroize::Zeroizing;

const V1: &[u8] = b"\xffPasteroll batch\x01";
const V2: &[u8] = b"\xffPasteroll batch\x02";

pub struct BatchPreview {
    pub text: String,
    pub images: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchVersion {
    /// Legacy V1 batch: joined text and preview-only thumbnail PNGs.
    V1PreviewOnly,
    /// Current V2 batch: ordered text, path-list and full PNG parts.
    V2Full,
}

/// Decoded contents of a saved Batch. Deliberately has no `Debug` impl so raw batch
/// content never leaks into logs or error formatting.
pub struct BatchContents {
    pub version: BatchVersion,
    pub display_text: String,
    pub parts: Vec<BatchPart>,
}

impl Drop for BatchContents {
    fn drop(&mut self) {
        self.display_text.zeroize();
    }
}

pub enum BatchPart {
    Text(String),
    Files(Vec<String>),
    Image(Vec<u8>),
}

impl Drop for BatchPart {
    fn drop(&mut self) {
        match self {
            Self::Text(text) => text.zeroize(),
            Self::Files(paths) => paths.iter_mut().for_each(Zeroize::zeroize),
            Self::Image(bytes) => bytes.zeroize(),
        }
    }
}

impl ClipInfo {
    pub fn is_batch(&self) -> bool {
        self.kind == Kind::Text && matches!(self.width, 1 | 2)
    }

    pub fn is_attachment_batch(&self) -> bool {
        self.is_batch() && (self.height > 0 || self.width == 2)
    }
}

fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let body = rest.get(4..)?;
    let data = body.get(..len)?;
    *rest = &body[len..];
    Some(data)
}

fn append(bytes: &mut Vec<u8>, data: &[u8]) -> Result<(), StoreError> {
    let len = u32::try_from(data.len()).map_err(|_| StoreError::TooLarge)?;
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(data);
    Ok(())
}

pub(super) fn is_batch_body(bytes: &[u8]) -> bool {
    bytes.starts_with(V1) || bytes.starts_with(V2)
}

pub(super) fn decode_batch_text(bytes: &[u8]) -> Option<&str> {
    let mut rest = bytes.strip_prefix(V1).or_else(|| bytes.strip_prefix(V2))?;
    std::str::from_utf8(field(&mut rest)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_batch_v1_retains_every_available_image_in_order() {
        let mut bytes = V1.to_vec();
        for value in [b"old caption".as_slice(), b"first preview", b"second preview"] {
            append(&mut bytes, value).unwrap();
        }
        let (text, parts) = parse(&bytes).unwrap();
        assert_eq!(text, "old caption");
        assert!(matches!(parts.as_slice(), [
            PartRef::Text("old caption"),
            PartRef::Image { full: b"first preview", .. },
            PartRef::Image { full: b"second preview", .. },
        ]));
        bytes.pop();
        assert!(parse(&bytes).is_none(), "never dispatch a partially decoded batch");
    }
}

enum PartRef<'a> {
    Text(&'a str),
    Files(&'a str),
    Image { preview: &'a [u8], full: &'a [u8] },
}

fn parse(bytes: &[u8]) -> Option<(&str, Vec<PartRef<'_>>)> {
    let legacy = bytes.starts_with(V1);
    let mut rest = bytes.strip_prefix(if legacy { V1 } else { V2 })?;
    let text = std::str::from_utf8(field(&mut rest)?).ok()?;
    let mut parts = Vec::new();
    if legacy && !text.is_empty() {
        parts.push(PartRef::Text(text));
    }
    while !rest.is_empty() {
        if parts.len() >= 32 { return None; }
        if legacy {
            let preview = field(&mut rest)?;
            parts.push(PartRef::Image { preview, full: preview });
            continue;
        }
        let (&tag, tail) = rest.split_first()?;
        rest = tail;
        let data = field(&mut rest)?;
        parts.push(match tag {
            0 => PartRef::Text(std::str::from_utf8(data).ok()?),
            1 => PartRef::Image { preview: data, full: field(&mut rest)? },
            2 => PartRef::Files(std::str::from_utf8(data).ok()?),
            _ => return None,
        });
    }
    Some((text, parts))
}

impl Store {
    /// Expand saved batches by value. Pasting never depends on the original
    /// history rows still existing or on generated files surviving in a cache.
    pub fn paste_parts(&self, id: i64) -> Result<Vec<BatchPart>, StoreError> {
        let (kind, plain) = self.body(id)?.ok_or(StoreError::Unreadable(1))?;
        if kind == Kind::Image {
            return Ok(vec![BatchPart::Image(plain)]);
        }
        let plain = Zeroizing::new(plain);
        if kind == Kind::Files {
            let files = String::from_utf8_lossy(&plain).split('\n').map(str::to_owned).collect();
            return Ok(vec![BatchPart::Files(files)]);
        }
        if !plain.starts_with(V1) && !plain.starts_with(V2) {
            return Ok(vec![BatchPart::Text(String::from_utf8_lossy(&plain).into_owned())]);
        }
        let (_, parts) = parse(&plain).ok_or(StoreError::Unreadable(1))?;
        Ok(parts.into_iter().map(|part| match part {
            PartRef::Text(text) => BatchPart::Text(text.to_owned()),
            PartRef::Files(files) => BatchPart::Files(files.split('\n').map(str::to_owned).collect()),
            PartRef::Image { full, .. } => BatchPart::Image(full.to_vec()),
        }).collect())
    }

    pub fn batch_preview(&self, id: i64) -> Result<Option<BatchPreview>, StoreError> {
        let Some((Kind::Text, plain)) = self.body(id)? else { return Ok(None) };
        let plain = Zeroizing::new(plain);
        let Some((text, parts)) = parse(&plain) else { return Ok(None) };
        let images = parts.iter().filter_map(|part| match part {
            PartRef::Image { preview, .. } => Some(preview.to_vec()),
            _ => None,
        }).collect();
        Ok(Some(BatchPreview { text: text.to_owned(), images }))
    }

    /// Safely decodes a saved Batch into its structured parts without ever exposing raw
    /// serialized binary payloads. Returns `Ok(None)` if the clip is not a Batch, or
    /// `Err(StoreError::Unreadable(1))` if a Batch header is damaged.
    pub fn batch_contents(&self, id: i64) -> Result<Option<BatchContents>, StoreError> {
        let Some((Kind::Text, plain)) = self.body(id)? else { return Ok(None) };
        let plain = Zeroizing::new(plain);
        if !is_batch_body(&plain) {
            return Ok(None);
        }
        let version = if plain.starts_with(V1) {
            BatchVersion::V1PreviewOnly
        } else {
            BatchVersion::V2Full
        };
        let (text, parts) = parse(&plain).ok_or(StoreError::Unreadable(1))?;
        let owned = parts
            .into_iter()
            .map(|part| match part {
                PartRef::Text(t) => BatchPart::Text(t.to_owned()),
                PartRef::Files(files) => {
                    BatchPart::Files(files.split('\n').filter(|s| !s.is_empty()).map(str::to_owned).collect())
                }
                PartRef::Image { full, .. } => BatchPart::Image(full.to_vec()),
            })
            .collect();
        Ok(Some(BatchContents { version, display_text: text.to_owned(), parts: owned }))
    }

    pub fn add_batch(&mut self, ids: &[i64], text: &str, now: i64) -> Result<i64, StoreError> {
        let mut record = Record::for_joined_text(text, ids.len()).with_origin(now, None);
        let has_attachments = ids.iter().try_fold(false, |found, &id| {
            let info = self.info(id)?.ok_or(StoreError::Unreadable(1))?;
            Ok::<_, StoreError>(found || info.kind != Kind::Text || info.is_attachment_batch())
        })?;
        // Joined text preserves its chosen separators and list formatting.
        if !has_attachments {
            record.width = 1;
            let mut bytes = Zeroizing::new(V1.to_vec());
            append(&mut bytes, text.as_bytes())?;
            return self.add(Kind::Text, &bytes, record, now, false);
        }
        let mut bytes = Zeroizing::new(V2.to_vec());
        append(&mut bytes, text.as_bytes())?;
        let mut count = 0;
        record.width = 2;
        for &id in ids {
            for part in self.paste_parts(id)? {
                count += 1;
                if count > 32 { return Err(StoreError::TooLarge); }
                match &part {
                    BatchPart::Text(t) => {
                        bytes.push(0);
                        append(&mut bytes, t.as_bytes())?;
                    }
                    BatchPart::Image(png) => {
                        bytes.push(1);
                        let preview = Zeroizing::new(make_thumb(png).ok_or(StoreError::Unreadable(1))?);
                        append(&mut bytes, &preview)?;
                        append(&mut bytes, png)?;
                        record.height += 1;
                    }
                    BatchPart::Files(paths) => {
                        bytes.push(2);
                        append(&mut bytes, Zeroizing::new(paths.join("\n")).as_bytes())?;
                    }
                }
                if bytes.len() as u64 > self.limits.max_clip_bytes { return Err(StoreError::TooLarge); }
            }
        }
        self.add(Kind::Text, &bytes, record, now, false)
    }
}
