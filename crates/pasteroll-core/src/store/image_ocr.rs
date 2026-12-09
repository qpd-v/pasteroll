use super::*;

fn aad(uid: &[u8]) -> Vec<u8> {
    let mut out = b"pasteroll/image-ocr/v1/".to_vec();
    out.extend_from_slice(uid);
    out
}

impl Store {
    pub(super) fn reseal_ocr(
        tx: &Connection,
        id: i64,
        old: &Vault,
        old_uid: &[u8],
        new: &Vault,
        uid: &[u8],
    ) -> Result<(), StoreError> {
        let body: Option<Vec<u8>> = tx
            .query_row(
                "SELECT body FROM image_ocr WHERE id=?1 AND body IS NOT NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(body) = body {
            if let Some(mut plain) = old.open(&aad(old_uid), &body) {
                let sealed = new.seal(&aad(uid), &plain);
                plain.zeroize();
                tx.execute(
                    "UPDATE image_ocr SET body=?1 WHERE id=?2",
                    params![sealed, id],
                )?;
            } else {
                tx.execute("DELETE FROM image_ocr WHERE id=?1", [id])?;
            }
        }
        Ok(())
    }

    pub fn recognized_text(&self, id: i64) -> Result<Option<String>, StoreError> {
        let row: Option<(Vec<u8>, Vec<u8>)> = self.conn.query_row(
            "SELECT c.uid,o.body FROM image_ocr o JOIN clips c USING(id) WHERE o.id=?1 AND o.body IS NOT NULL",
            [id], |r| Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
        Ok(row.and_then(|(uid, body)| self.decode_ocr(&uid, &body)))
    }

    pub(super) fn decode_ocr(&self, uid: &[u8], body: &[u8]) -> Option<String> {
        let mut plain = self.vault.open(&aad(uid), body)?;
        let text = unpad(&plain)
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_owned);
        plain.zeroize();
        text
    }

    /// Status 0 is a new capture, 1 a completed scan, 2 a failed scan, 3 an explicit history scan.
    pub fn queue_image_history_ocr(&mut self) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO image_ocr(id,status) SELECT id,3 FROM clips WHERE kind=?1 AND trashed IS NULL
             ON CONFLICT(id) DO UPDATE SET status=3 WHERE image_ocr.status=2",
            [Kind::Image as i64],
        )?;
        Ok(())
    }

    pub fn cancel_image_ocr(&mut self, all: bool) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM image_ocr WHERE status=3 OR (status=0 AND ?1)",
            [all],
        )?;
        Ok(())
    }

    pub fn clear_image_ocr(&mut self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM image_ocr", [])?;
        Ok(())
    }

    pub fn pending_image_history_ocr(&self) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM image_ocr JOIN clips USING(id) WHERE status=3 AND trashed IS NULL", [], |r| r.get(0),
        )?)
    }

    pub fn next_image_ocr(&self, history: bool) -> Result<Option<(i64, Vec<u8>)>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT c.id,c.uid FROM image_ocr o JOIN clips c USING(id)
             WHERE c.trashed IS NULL AND (o.status=0 OR (o.status=3 AND ?1))
             ORDER BY o.status,c.id DESC LIMIT 1",
                [history],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn finish_image_ocr(
        &mut self,
        id: i64,
        uid: &[u8],
        result: Option<&str>,
    ) -> Result<bool, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !Self::key_current(&tx, &self.vault)? {
            return Err(StoreError::StaleKey);
        }
        let sealed = result.filter(|s| !s.is_empty()).map(|s| {
            let mut end = s.len().min(8192);
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            let mut plain = pad(&s.as_bytes()[..end]);
            let body = self.vault.seal(&aad(uid), &plain);
            plain.zeroize();
            body
        });
        let changed = tx.execute(
            "UPDATE image_ocr SET status=?1,body=?2 WHERE id=?3 AND status IN (0,3)
             AND EXISTS(SELECT 1 FROM clips WHERE id=?3 AND uid=?4 AND trashed IS NULL)",
            params![if result.is_some() { 1 } else { 2 }, sealed, id, uid],
        )?;
        tx.commit()?;
        Ok(changed != 0)
    }
}
