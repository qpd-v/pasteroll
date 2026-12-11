//! Ordered batches and the two-step text/attachment delivery used by chat composers.
use super::*;
use crate::batchpaste::BatchMode;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

pub(super) struct Pending {
    rx: Receiver<Result<Prepared, String>>,
    copy: bool,
    ids: Vec<i64>,
    mode: BatchMode,
    recipe: Option<super::joinpanel::BatchRecipe>,
    target: Option<Target>,
}

struct Prepared {
    payload: Payload,
    chat_text: String,
    native_images: Vec<WipeOnDrop>,
    other_files: Vec<String>,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.payload.wipe();
        self.chat_text.zeroize();
        self.other_files.iter_mut().for_each(|path| path.zeroize());
    }
}

pub(super) struct Staged {
    attachments: VecDeque<WipeOnDrop>,
    target: Target,
    ids: Vec<i64>,
    recipe: Option<super::joinpanel::BatchRecipe>,
    checkpoint: (u64, u64, u64),
    due: u64,
    expires: u64,
    individual_images: bool,
}

pub(super) struct Retry {
    attachments: VecDeque<WipeOnDrop>,
    target: Target,
    ids: Vec<i64>,
    until: u64,
    recipe: Option<super::joinpanel::BatchRecipe>,
}

use pasteroll_core::store::BatchPart as Clip;

impl Controller {
    pub(super) fn attachments_chosen(&self, ids: &[i64]) -> bool {
        let store = self.store.borrow();
        ids.iter().any(|&id| store.info(id).ok().flatten().is_some_and(|info| {
            matches!(info.kind, Kind::Image | Kind::Files) || info.is_attachment_batch()
        }))
    }

    fn batch_mode(&self, p: &mut dyn Platform, has_text: bool) -> BatchMode {
        let target = self.batch_target(p);
        let fallback = if has_text {
            BatchMode::Chat
        } else {
            BatchMode::Files
        };
        let saved = BatchMode::for_app(
            p.batch_modes_path().as_deref(),
            target.as_ref().map_or("", |t| t.exe.as_str()),
            fallback,
        );
        match (saved, fallback) {
            (BatchMode::Auto, _) | (BatchMode::Paths, _) | (BatchMode::Files, BatchMode::Chat) => fallback,
            (mode, _) => mode,
        }
    }

    pub(super) fn batch_target(&self, p: &mut dyn Platform) -> Option<Target> {
        let o = self.open.as_ref()?;
        if o.browse_only {
            None
        } else if o.kept {
            p.foreground()
        } else {
            Some(o.target.clone())
        }
    }

    /// `inline` applies to image-only batches. Mixed batches always offer text, HTML and files.
    pub(super) fn start_image_batch(
        &mut self,
        p: &mut dyn Platform,
        ids: Vec<i64>,
        copy: bool,
        inline: bool,
    ) {
        let mode = if inline {
            BatchMode::Inline
        } else {
            BatchMode::Auto
        };
        self.start_batch_with_mode(p, ids, copy, mode);
    }

    pub(super) fn start_batch_with_mode(
        &mut self,
        p: &mut dyn Platform,
        ids: Vec<i64>,
        copy: bool,
        mode: BatchMode,
    ) {
        let recipe = (!copy && ids.len() > 1).then(|| super::joinpanel::BatchRecipe {
            ids: ids.clone(),
            mode: Some(mode),
            opts: super::joinpanel::JoinOptions::default(),
        });
        if self.image_batch.is_some() {
            return;
        }
        if ids.len() > 32 {
            self.flash("Choose at most 32 clips per paste", p.now_ms());
            return;
        }
        let mut clips = Vec::with_capacity(ids.len());
        let mut image_bytes = 0usize;
        let mut text_bytes = 0usize;
        let mut file_count = 0usize;
        let mut any_image = false;
        for id in &ids {
            let parts = {
                let st = self.store.borrow();
                if self.open.as_ref().is_some_and(|o| o.ui.replay.is_some()) && st.is_trashed(*id).ok() != Some(false) {
                    Err("A saved clip is no longer in history")
                } else {
                    st.paste_parts(*id).map_err(|_| "A clip could not be read")
                }
            };
            let parts = match parts {
                Ok(parts) => parts,
                Err(why) => {
                    self.flash(why, p.now_ms());
                    return;
                }
            };
            if clips.len() + parts.len() > 32 {
                self.flash("Choose at most 32 clips per paste, including saved batch contents", p.now_ms());
                return;
            }
            for clip in parts {
                match &clip {
                    Clip::Text(text) => text_bytes = text_bytes.saturating_add(text.len()),
                    Clip::Files(files) => {
                        file_count += files.len();
                        text_bytes =
                            text_bytes.saturating_add(files.iter().map(String::len).sum::<usize>());
                    }
                    _ => {}
                }
                if text_bytes > super::joinpanel::JOINED_MAX_BYTES || file_count > 4096 {
                    self.flash(
                        "Choose fewer clips: the batch exceeds the text or file limit",
                        p.now_ms(),
                    );
                    return;
                }
                if let Clip::Image(png) = &clip {
                    any_image = true;
                    image_bytes = image_bytes.saturating_add(png.len());
                    if image_bytes > 24 * 1024 * 1024 {
                        self.flash(
                            "Choose fewer or smaller images: the batch exceeds 24 MB",
                            p.now_ms(),
                        );
                        return;
                    }
                }
                clips.push(clip);
            }
        }
        let mode = if mode == BatchMode::Auto {
            self.batch_mode(p, clips.iter().any(|part| matches!(part, Clip::Text(_))))
        } else {
            mode
        };
        let image_only = clips.iter().all(|c| matches!(c, Clip::Image(_)));
        let folder = if any_image && mode == BatchMode::Paths {
            let folder = if self.image_folder.trim().is_empty() {
                p.desktop_folder()
            } else {
                Some(PathBuf::from(self.image_folder.trim()))
            };
            let Some(folder) = folder.filter(|f| f.is_absolute()) else {
                self.flash("Choose an image save folder in Settings first.", p.now_ms());
                return;
            };
            Some(folder)
        } else if any_image {
            match p.image_batch_folder() {
                Ok(f) => Some(f),
                Err(e) => {
                    self.flash(&e, p.now_ms());
                    return;
                }
            }
        } else {
            None
        };
        let target = self.batch_target(p);
        if !copy && target.is_none() {
            self.flash("Click a destination window to paste.", p.now_ms());
            return;
        }
        let individual_images = !copy && matches!(mode, BatchMode::Chat | BatchMode::Files)
            && target.as_ref().is_some_and(|t| t.exe.eq_ignore_ascii_case("antigravity.exe"));
        let line_break = p.line_break().to_owned();
        let (tx, rx) = mpsc::channel();
        let wake = self.waker.clone();
        std::thread::spawn(move || {
            let result = prepare(
                folder,
                clips,
                mode == BatchMode::Inline,
                image_only,
                &line_break,
                mode == BatchMode::Paths,
                individual_images,
            );
            let _ = tx.send(result);
            wake.wake();
        });
        self.image_batch = Some(Pending {
            rx,
            copy,
            ids,
            mode,
            recipe,
            target,
        });
        self.flash(
            if image_only {
                "Preparing imagesâ€¦"
            } else {
                "Preparing clipsâ€¦"
            },
            p.now_ms(),
        );
    }

    pub(super) fn poll_image_batch(&mut self, p: &mut dyn Platform) {
        let Some(result) = self.image_batch.as_ref().and_then(|b| b.rx.try_recv().ok()) else {
            return;
        };
        let Some(batch) = self.image_batch.take() else {
            return;
        };
        if self.open.is_none() {
            return;
        }
        let replaying = self.open.as_ref().is_some_and(|o| o.ui.replay.is_some());
        if replaying {
            self.sync_replay_history();
            if self.open.as_ref().is_none_or(|o| o.ui.replay.is_none()) { return; }
        }
        let mut prepared = match result {
            Ok(pl) => pl,
            Err(e) => {
                self.flash(&e, p.now_ms());
                return;
            }
        };
        let paths = match &prepared.payload {
            Payload::Images { paths, .. }
            | Payload::Mixed { paths, .. }
            | Payload::Files(paths) => paths.clone(),
            _ => Vec::new(),
        };
        let mut payload = WipeOnDrop(match batch.mode {
            BatchMode::Paths => Payload::Text(paths.join(p.line_break())),
            BatchMode::Files => Payload::Files(paths.clone()),
            BatchMode::Auto | BatchMode::Inline | BatchMode::Chat => {
                std::mem::replace(&mut prepared.payload, Payload::Text(String::new()))
            }
        });
        if batch.copy {
            // Copy cannot perform two pastes in another app. Preserve the complete rich payload.
            let now = p.now_ms();
            let copied = std::mem::replace(&mut payload.0, Payload::Text(String::new()));
            self.finish_copy(p, copied, batch.ids.len(), 0, now);
            return;
        }
        let kept = self.open.as_ref().is_some_and(|o| o.kept);
        let Some(target) = batch.target else { return };
        if target.desktop || p.target_privileged(&target) || !p.target_is_current(&target) {
            self.flash("The paste destination is unavailable", p.now_ms());
            return;
        }
        if batch.mode == BatchMode::Chat
            && self.paste_policy.is_terminal(&target.exe, &target.class)
        {
            self.flash(
                "Chat paste is for message composers. Choose a text clip for a terminal.",
                p.now_ms(),
            );
            return;
        }
        let warned = self.open.as_ref().is_some_and(|o| o.ui.warned);
        let warning_text = match &payload.0 {
            Payload::Text(text) | Payload::Mixed { text, .. } => Some(text.as_str()),
            _ => None,
        };
        if !warned
            && warning_text.is_some_and(|text| {
                self.paste_policy
                    .needs_warning(&target.exe, &target.class, text)
            })
        {
            if let Some(o) = self.open.as_mut() {
                o.ui.warned = true;
            }
            self.flash(
                "Multiple lines into a terminal may run commands. Paste again to continue.",
                p.now_ms(),
            );
            return;
        }
        let individual_images = !prepared.native_images.is_empty();
        let has_text = batch.mode == BatchMode::Chat && !prepared.chat_text.is_empty();
        if individual_images || (has_text && !paths.is_empty()) {
            let mut attachments: VecDeque<_> = if individual_images {
                std::mem::take(&mut prepared.native_images).into()
            } else {
                VecDeque::from([WipeOnDrop(Payload::Files(paths))])
            };
            if individual_images && !prepared.other_files.is_empty() {
                attachments.push_back(WipeOnDrop(Payload::Files(std::mem::take(&mut prepared.other_files))));
            }
            let first = if has_text {
                WipeOnDrop(Payload::Text(std::mem::take(&mut prepared.chat_text)))
            } else {
                attachments.pop_front().expect("at least one native image")
            };
            if p.paste_checkpoint(&target).is_none() || !p.begin_paste_sequence(&target) {
                self.flash("This backend cannot paste in steps. Choose inline content or attachments only.", p.now_ms());
                return;
            }
            if !kept { self.end_session(p); }
            if self.deliver(p, &target, &first.0).is_none() {
                p.end_paste_sequence();
                let now = p.now_ms();
                self.notify(p, "Could not send the first paste.", now);
                return;
            }
            if kept {
                self.finish_kept_picks();
                self.close_replay();
            }
            if attachments.is_empty() {
                p.end_paste_sequence();
                if let Some(recipe) = batch.recipe { self.remember_batch(p, recipe, None); }
                return;
            }
            let now = p.now_ms();
            let checkpoint = p.paste_checkpoint(&target);
            self.staged_paste = Some(Staged {
                attachments, target, ids: batch.ids, recipe: batch.recipe,
                checkpoint: checkpoint.unwrap_or_default(),
                due: now + 450, expires: now + 2_000, individual_images,
            });
            if checkpoint.is_none() {
                self.stop_staged_paste(p, "Paste paused because the destination changed. Right-click a clip to retry remaining attachments.");
            }
            return;
        }
        if !kept {
            self.end_session(p);
        }
        if batch.mode == BatchMode::Chat {
            payload.0.wipe();
            payload.0 = Payload::Files(paths);
        }
        if self.deliver(p, &target, &payload.0).is_some() {

            for id in batch.ids {
                let _ = self.store.borrow_mut().mark_pasted(id, p.now_secs(), true);
            }
            if let Some(recipe) = batch.recipe { self.remember_batch(p, recipe, None); }
            if kept {
                self.finish_kept_picks();
                self.close_replay();
            }
        }
    }

    pub(super) fn stop_staged_paste(&mut self, p: &mut dyn Platform, message: &str) {
        if let Some(staged) = self.staged_paste.take() {
            self.attachment_retry = Some(Retry {
                attachments: staged.attachments,
                target: staged.target,
                ids: staged.ids,
                until: p.now_ms() + 60_000,
                recipe: staged.recipe.filter(|_| staged.individual_images),
            });
            p.end_paste_sequence();
            let now = p.now_ms();
            self.notify(p, message, now);
        }
    }

    pub(super) fn poll_staged_paste(&mut self, p: &mut dyn Platform, now: u64) {
        let Some(s) = &self.staged_paste else { return };
        if now > s.expires
            || p.target_privileged(&s.target)
            || p.paste_checkpoint(&s.target) != Some(s.checkpoint)
        {
            self.stop_staged_paste(p, "Text paste sent; remaining attachments stopped. Right-click a clip to retry attachments.");
            return;
        }
        if now < s.due {
            return;
        }
        let Some(mut stage) = self.staged_paste.take() else { return };
        let Some(next) = stage.attachments.pop_front() else {
            p.end_paste_sequence();
            return;
        };
        if self.deliver(p, &stage.target, &next.0).is_none() {
            stage.attachments.push_front(next);
            self.staged_paste = Some(stage);
            self.stop_staged_paste(p, "Attachment paste stopped. Check the composer before retrying the remaining attachments.");
            return;
        }
        if !stage.attachments.is_empty() {
            let checkpoint = p.paste_checkpoint(&stage.target);
            stage.checkpoint = checkpoint.unwrap_or_default();
            stage.due = now + 450;
            stage.expires = now + 2_000;
            self.staged_paste = Some(stage);
            if checkpoint.is_none() {
                self.stop_staged_paste(p, "Destination changed. Right-click a clip to retry remaining attachments.");
            }
            return;
        }
        if !stage.individual_images {
            // A paste shortcut proves dispatch, so offer a manual retry of the grouped attachment list.
            self.attachment_retry = Some(Retry {
                attachments: VecDeque::from([next]),
                target: stage.target,
                ids: stage.ids,
                until: now + 60_000,
                recipe: None,
            });
        }
        if let Some(recipe) = stage.recipe { self.remember_batch(p, recipe, None); }
        p.log("Multi-paste dispatched. Destination acceptance is unverified.");
        p.end_paste_sequence();
    }

    pub(super) fn retry_attachments(&mut self, p: &mut dyn Platform) {
        let Some(mut retry) = self.attachment_retry.take() else { return };
        let now = p.now_ms();
        if now > retry.until {
            self.flash("The attachment retry expired; select the clips again.", now);
            return;
        }
        if !p.target_is_current(&retry.target) || p.target_privileged(&retry.target) {
            self.attachment_retry = Some(retry);
            self.flash("Return to the original destination to retry attachments.", now);
            return;
        }
        let Some(next) = retry.attachments.pop_front() else { return };
        let staged = !retry.attachments.is_empty();
        if staged && (p.paste_checkpoint(&retry.target).is_none() || !p.begin_paste_sequence(&retry.target)) {
            retry.attachments.push_front(next);
            self.attachment_retry = Some(retry);
            self.flash("Could not resume the attachment paste.", now);
            return;
        }
        if !self.open.as_ref().is_some_and(|o| o.kept) { self.end_session(p); }
        if self.deliver(p, &retry.target, &next.0).is_none() {
            if staged { p.end_paste_sequence(); }
            retry.attachments.push_front(next);
            self.attachment_retry = Some(retry);
            self.notify(p, "Attachment paste could not be sent. Check the composer before retrying.", now);
            return;
        }
        if staged {
            let checkpoint = p.paste_checkpoint(&retry.target);
            self.staged_paste = Some(Staged {
                attachments: retry.attachments, target: retry.target, ids: retry.ids,
                recipe: retry.recipe, checkpoint: checkpoint.unwrap_or_default(),
                due: now + 450, expires: now + 2_000, individual_images: true,
            });
            if checkpoint.is_none() {
                self.stop_staged_paste(p, "Destination changed. Right-click a clip to retry remaining attachments.");
            }
        } else {
            for id in retry.ids {
                let _ = self.store.borrow_mut().mark_pasted(id, p.now_secs(), true);
            }
            if let Some(recipe) = retry.recipe { self.remember_batch(p, recipe, None); }
        }
        if self.open.as_ref().is_some_and(|o| o.kept) { self.finish_kept_picks(); }
    }

    pub(super) fn expire_attachment_retry(&mut self, now: u64) {
        if self
            .attachment_retry
            .as_ref()
            .is_some_and(|r| now > r.until)
        {
            self.attachment_retry = None;
        }
    }
}

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (c.get(1).copied().unwrap_or(0) as u32) << 8
            | c.get(2).copied().unwrap_or(0) as u32;
        for i in 0..4 {
            out.push(if i > c.len() {
                '='
            } else {
                ALPH[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}

/// Shared by the batch editor when it builds inline HTML for edited images.
pub(super) fn base64_for_editor(bytes: &[u8]) -> String {
    base64(bytes)
}

fn batch_folder(root: &PathBuf) -> Result<PathBuf, String> {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with("batch-")
                && e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink())
                && e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d.as_secs() > 7 * 86400)
            {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let folder = root.join(format!(
        "batch-{stamp}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&folder).map_err(|_| "Could not create image attachment files")?;
    Ok(folder)
}

fn prepare(
    root: Option<PathBuf>,
    mut clips: Vec<Clip>,
    inline: bool,
    image_only: bool,
    line_break: &str,
    persistent: bool,
    individual_images: bool,
) -> Result<Prepared, String> {
    use zeroize::Zeroize;
    let folder = if persistent {
        if let Some(root) = &root {
            std::fs::create_dir_all(root).map_err(|_| "Could not create the image save folder")?;
        }
        root
    } else {
        root.as_ref().map(batch_folder).transpose()?
    };
    let mut text_parts: Vec<String> = Vec::new();
    let mut chat_parts: Vec<String> = Vec::new();
    let mut html = String::from("<div>");
    let mut paths = Vec::new();
    let mut created = Vec::new();
    let mut native_images = Vec::new();
    let mut other_files = Vec::new();
    let mut image_number = 0usize;
    let mut total = 0usize;
    let result = (|| {
        for clip in clips.iter_mut() {
            match clip {
                Clip::Text(text) => {
                    let text = text.trim_end_matches(['\r', '\n']).to_owned();
                    html.push_str(&format!(
                        "<p>{}</p>",
                        html_escape(&text).replace('\n', "<br>")
                    ));
                    chat_parts.push(text.clone());
                    text_parts.push(text);
                }
                Clip::Files(files) => {
                    let joined = files.join(line_break);
                    for file in files.iter() {
                        if !std::path::Path::new(file).is_file() {
                            return Err("A selected attachment is missing or is not a file".into());
                        }
                        html.push_str(&format!("<p>{}</p>", html_escape(file)));
                        paths.push(file.clone());
                        if individual_images { other_files.push(file.clone()); }
                    }
                    text_parts.push(joined);
                }
                Clip::Image(bytes) => {
                    image_number += 1;
                    let decoded = pasteroll_core::image::decode_png(bytes);
                    bytes.zeroize();
                    let Some(image) = decoded else {
                        return Err("An image could not be decoded".into());
                    };
                    let Some(mut png) = pasteroll_core::image::encode_png(&image) else {
                        return Err("An image could not be encoded".into());
                    };
                    total += png.len();
                    if total > 24 * 1024 * 1024 {
                        png.zeroize();
                        return Err("Image batch exceeds 24 MB".into());
                    }
                    let path = crate::files::save_unique_png(
                        folder.as_ref().ok_or("No image folder")?,
                        &format!("Image {:03}", image_number),
                        &png,
                    )
                    .map_err(|_| "Could not save image attachment")?;
                    let path_text = path.to_string_lossy().into_owned();
                    created.push(path);
                    html.push_str(&format!(
                        "<p><img alt=\"Image {}\" src=\"data:image/png;base64,{}\"></p>",
                        image_number,
                        base64(&png)
                    ));
                    text_parts.push(path_text.clone());
                    paths.push(path_text);
                    if individual_images {
                        native_images.push(WipeOnDrop(Payload::Image(std::mem::take(&mut png))));
                    }
                    png.zeroize();
                }
            }
        }
        html.push_str("</div>");
        if paths.len() > 4096 {
            return Err("Choose fewer attachment files".into());
        }
        if text_parts.iter().map(String::len).sum::<usize>() > super::joinpanel::JOINED_MAX_BYTES {
            return Err("Too much text to paste at once".into());
        }
        let payload = if image_only {
            Payload::Images {
                paths,
                html,
                inline,
            }
        } else {
            Payload::Mixed {
                text: text_parts.join(line_break),
                html,
                paths,
            }
        };
        Ok(Prepared {
            payload,
            chat_text: chat_parts.join(line_break),
            native_images,
            other_files,
        })
    })();
    clips.clear();
    text_parts.iter_mut().for_each(|s| s.zeroize());
    chat_parts.iter_mut().for_each(|s| s.zeroize());
    if result.is_err() {
        if persistent {
            for file in created {
                let _ = std::fs::remove_file(file);
            }
        } else if let Some(folder) = folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
    result
}
