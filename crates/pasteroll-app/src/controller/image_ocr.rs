use super::*;
use std::sync::{mpsc, Mutex};
use zeroize::Zeroizing;

pub(super) struct SavedOcr {
    pub enabled: bool,
    history: bool,
    next_poll: u64,
    job: Option<mpsc::Receiver<Result<bool, String>>>,
    generation: Arc<Mutex<u64>>,
    factory: StoreFactory,
    error: Option<String>,
}

impl SavedOcr {
    pub fn new(factory: StoreFactory) -> Self {
        Self {
            enabled: false,
            history: false,
            next_poll: 0,
            job: None,
            generation: Arc::new(Mutex::new(0)),
            factory,
            error: None,
        }
    }
}

impl Controller {
    pub fn set_image_ocr(&mut self, p: &mut dyn Platform, enabled: bool) {
        if enabled == self.saved_ocr.enabled {
            return;
        }
        self.saved_ocr.enabled = enabled;
        self.workers.ocr_enabled.store(enabled, Ordering::SeqCst);
        self.saved_ocr.error = None;
        if !enabled {
            self.invalidate_saved_ocr();
            if let Err(e) = self.store.borrow_mut().cancel_image_ocr(true) {
                p.log(&format!("Could not clear cancelled OCR jobs: {e}"));
            }
            self.hide_saved_ocr();
        }
        self.refresh_ocr_search(p);
    }

    pub fn image_ocr_status(&self) -> String {
        if !self.saved_ocr.enabled {
            return "Image OCR is off.".into();
        }
        if let Some(error) = self.saved_ocr.error.as_ref() {
            return error.clone();
        }
        if self.saved_ocr.history {
            let left = self.store.borrow().pending_image_history_ocr().unwrap_or(0);
            return format!("Scanning history. {left} images remaining.");
        }
        "New images are scanned locally.".into()
    }

    pub fn image_ocr_action(&mut self, p: &mut dyn Platform, action: &str) -> Result<(), String> {
        match action {
            "ocr_scan" if self.saved_ocr.enabled => {
                self.store
                    .borrow_mut()
                    .queue_image_history_ocr()
                    .map_err(|e| e.to_string())?;
                self.saved_ocr.history = true;
                self.saved_ocr.error = None;
            }
            "ocr_scan" => return Err("Turn on Image OCR first.".into()),
            "ocr_cancel" => {
                self.invalidate_saved_ocr();
                self.store
                    .borrow_mut()
                    .cancel_image_ocr(false)
                    .map_err(|e| e.to_string())?;
            }
            "ocr_clear" => {
                self.invalidate_saved_ocr();
                self.store
                    .borrow_mut()
                    .clear_image_ocr()
                    .map_err(|e| e.to_string())?;
                self.hide_saved_ocr();
                self.refresh_ocr_search(p);
            }
            _ => return Err("Unknown OCR action.".into()),
        }
        Ok(())
    }

    fn invalidate_saved_ocr(&mut self) {
        self.saved_ocr.history = false;
        let mut generation = self
            .saved_ocr
            .generation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *generation = generation.wrapping_add(1);
    }

    fn refresh_ocr_search(&mut self, p: &mut dyn Platform) {
        let mut anchor = None;
        if let Some(open) = self.open.as_mut() {
            if open.index.take().is_some() {
                anchor = Some(open.session.as_ref().map(|s| s.current().clone()));
            }
        }
        if let Some(anchor) = anchor {
            self.refresh_at(p, anchor);
        }
        self.dirty = true;
    }

    pub(super) fn poll_saved_ocr(&mut self, p: &mut dyn Platform, now: u64) {
        if let Some(rx) = self.saved_ocr.job.as_ref() {
            match rx.try_recv() {
                Ok(Ok(true)) if self.saved_ocr.enabled => {
                    self.saved_ocr.error = None;
                    self.refresh_ocr_search(p);
                }
                Ok(Err(e)) if self.saved_ocr.enabled => {
                    self.saved_ocr.error = Some(e);
                    self.saved_ocr.next_poll = now + 5_000;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => {}
            }
            self.saved_ocr.job = None;
        }
        if !self.saved_ocr.enabled || self.saved_ocr.next_poll > now {
            return;
        }
        self.saved_ocr.next_poll = now + 250;
        let Some(engine) = self.ocr.clone() else {
            return;
        };
        let (id, uid) = match self.store.borrow().next_image_ocr(self.saved_ocr.history) {
            Ok(Some(job)) => job,
            Ok(None) => {
                self.saved_ocr.history = false;
                return;
            }
            Err(_) => return,
        };
        let (tx, rx) = mpsc::channel();
        self.saved_ocr.job = Some(rx);
        let factory = self.saved_ocr.factory.clone();
        let generation = self.saved_ocr.generation.clone();
        let epoch = *generation.lock().unwrap_or_else(|e| e.into_inner());
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let mut store = factory()?;
                let Some(png) = store.image_png(id).map_err(|e| e.to_string())? else {
                    return Ok(false);
                };
                let png = Zeroizing::new(png);
                let mut image =
                    core_image::decode_png(&png).ok_or("Image could not be decoded for OCR.");
                let recognized = match image.as_mut() {
                    Ok(image) => {
                        let result = engine.recognize(image).map(Zeroizing::new);
                        use zeroize::Zeroize;
                        image.pixels.zeroize();
                        result
                    }
                    Err(e) => Err(e.to_string()),
                };
                let guard = generation.lock().unwrap_or_else(|e| e.into_inner());
                if *guard != epoch {
                    return Ok(false);
                }
                let changed = store
                    .finish_image_ocr(id, &uid, recognized.as_ref().ok().map(|s| s.as_str()))
                    .map_err(|e| e.to_string())?;
                recognized.map(|_| changed)
            })();
            let _ = tx.send(result);
            waker.wake();
        });
    }
}
