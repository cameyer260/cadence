//! One serialized SQLite connection. All dynamic values use bound parameters.
//! Each result row is a single UTF-8 JSON expression.
use anyhow::{Result, bail, ensure};
use cadence_core::*;
use serde_json::{Value, json};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
};
type Handle = *mut c_void;
#[link(name = "sqlite3")]
unsafe extern "C" {
    fn sqlite3_open(filename: *const c_char, db: *mut Handle) -> c_int;
    fn sqlite3_close(db: Handle) -> c_int;
    fn sqlite3_errmsg(db: Handle) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        len: c_int,
        stmt: *mut Handle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: Handle,
        i: c_int,
        v: *const c_char,
        len: c_int,
        destructor: Option<unsafe extern "C" fn(Handle)>,
    ) -> c_int;
    fn sqlite3_step(stmt: Handle) -> c_int;
    fn sqlite3_column_text(stmt: Handle, i: c_int) -> *const u8;
    fn sqlite3_finalize(stmt: Handle) -> c_int;
}
pub struct Db(Handle);
// Ownership moves between threads only via a Mutex. No statements escape run().
unsafe impl Send for Db {}
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
struct Statement(Handle);
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}
impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let mut raw = ptr::null_mut();
        let name = CString::new(path.as_os_str().as_encoded_bytes())?;
        let rc = unsafe { sqlite3_open(name.as_ptr(), &mut raw) };
        let db = Self(raw);
        ensure!(rc == 0, "cannot open database");
        for sql in include_str!("../schema.sql")
            .split(';')
            .filter(|s| !s.trim().is_empty())
        {
            db.run(sql, &[])?;
        }
        Ok(db)
    }
    pub fn run(&self, sql: &str, args: &[&str]) -> Result<Vec<Value>> {
        let sql = CString::new(sql)?;
        let mut rows = vec![];
        // SQLITE_STATIC is safe here because args live until after Statement drops.
        unsafe {
            let err = || {
                anyhow::anyhow!(
                    "SQLite: {}",
                    CStr::from_ptr(sqlite3_errmsg(self.0)).to_string_lossy()
                )
            };
            let mut raw = ptr::null_mut();
            if sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut raw, ptr::null_mut()) != 0 {
                return Err(err());
            }
            let stmt = Statement(raw);
            for (i, v) in args.iter().enumerate() {
                if sqlite3_bind_text(
                    stmt.0,
                    i as i32 + 1,
                    v.as_ptr().cast(),
                    v.len().try_into()?,
                    None,
                ) != 0
                {
                    return Err(err());
                }
            }
            loop {
                match sqlite3_step(stmt.0) {
                    101 => break,
                    100 if sql.as_bytes().starts_with(b"PRAGMA") => continue,
                    100 => {
                        let p = sqlite3_column_text(stmt.0, 0);
                        rows.push(if p.is_null() {
                            Value::Null
                        } else {
                            serde_json::from_slice(CStr::from_ptr(p.cast()).to_bytes())?
                        });
                    }
                    _ => return Err(err()),
                }
            }
        }
        Ok(rows)
    }
    pub fn one(&self, sql: &str, args: &[&str]) -> Result<Value> {
        self.run(sql, args)?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("not found"))
    }
    pub fn tx<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.run("BEGIN IMMEDIATE", &[])?;
        let result = f().and_then(|v| {
            self.run("COMMIT", &[])?;
            Ok(v)
        });
        if result.is_err() {
            let _ = self.run("ROLLBACK", &[]);
        }
        result
    }
    pub fn books(&self, id: &str) -> Result<Vec<Value>> {
        self.run(
            "SELECT json_patch(
                      json_patch(b.data,json_object(
                          'status',j.status,'stage',j.stage_label,'progress_pct',j.progress_pct,
                          'error',j.last_error,'attempts',j.attempts)),
                      json_object('progress',json(p.data)))
                  FROM books b JOIN jobs j ON j.book_id=b.id
                  LEFT JOIN reading_progress p ON p.book_id=b.id
                  WHERE b.deleted_at IS NULL AND (?1='' OR b.id=?1)
                  ORDER BY b.rowid DESC",
            &[id],
        )
    }
    pub fn book(&self, id: &str) -> Result<Value> {
        self.books(id)?
            .pop()
            .ok_or_else(|| anyhow::anyhow!("not found"))
    }
    pub fn published_book(&self, client_job_id: &str) -> Result<Option<String>> {
        let rows = self.run(
            "SELECT json_quote(CASE WHEN b.deleted_at IS NULL THEN p.book_id END)
             FROM published_imports p JOIN books b ON b.id=p.book_id
             WHERE p.client_job_id=?",
            &[client_job_id],
        )?;
        match rows.into_iter().next() {
            Some(Value::String(id)) => Ok(Some(id)),
            Some(_) => bail!("previously published book was deleted"),
            None => Ok(None),
        }
    }
    pub fn log_book(&self, id: &str) -> Result<()> {
        self.run(
            "INSERT INTO sync_log(kind,entity_id,data)
                  SELECT 'book',id,json_object('id',id,'deleted_at',deleted_at)
                  FROM books WHERE id=?",
            &[id],
        )?;
        Ok(())
    }

    fn merge(&self, mut e: Event) -> Result<()> {
        ensure!(
            !e.event_id.is_empty() && !e.book_id.is_empty(),
            "missing id"
        );
        if !self
            .run("SELECT 1 FROM sync_log WHERE event_id=?", &[&e.event_id])?
            .is_empty()
        {
            return Ok(());
        }
        let book = self.one(
            "SELECT json_object('deleted',deleted_at IS NOT NULL,
                        'count',json_extract(data,'$.sentence_count'),
                        'duration',json_extract(data,'$.duration_ms'))
                        FROM books WHERE id=?",
            &[&e.book_id],
        )?;
        if book["deleted"] == 1 {
            return Ok(());
        }
        if let Some(count) = book["count"].as_u64() {
            ensure!((e.sentence_id as u64) < count, "invalid sentence");
        }
        if let Some(duration) = book["duration"].as_u64().filter(|n| *n > 0) {
            ensure!(e.audio_offset_ms <= duration, "invalid audio offset");
        }
        e.updated_at = canonical(&e.updated_at)?;
        let (key, old) = match e.kind.as_str() {
            "progress" => (
                &e.book_id,
                self.run(
                    "SELECT data FROM reading_progress WHERE book_id=?",
                    &[&e.book_id],
                )?,
            ),
            "bookmark" => {
                let k =
                    e.id.as_ref()
                        .filter(|i| !i.is_empty())
                        .ok_or_else(|| anyhow::anyhow!("missing bookmark id"))?;
                (k, self.run("SELECT data FROM bookmarks WHERE id=?", &[k])?)
            }
            _ => bail!("unknown event kind"),
        };
        let mut winner = json!(e);
        if let Some(prev) = old.first() {
            let p: Event = serde_json::from_value(prev.clone())?;
            ensure!(p.book_id == e.book_id, "bookmark belongs to another book");
            if (&p.updated_at, p.client_seq, &p.event_id)
                >= (&e.updated_at, e.client_seq, &e.event_id)
            {
                winner = prev.clone();
            }
        }
        let data = winner.to_string();
        if e.kind == "progress" {
            self.run(
                "INSERT OR REPLACE INTO reading_progress VALUES(?,?)",
                &[key, &data],
            )?;
        } else {
            self.run(
                "INSERT OR REPLACE INTO bookmarks VALUES(?,?,?)",
                &[key, &e.book_id, &data],
            )?;
        }
        // Return the winning position even when this device submits a stale edit.
        self.run(
            "INSERT INTO sync_log(event_id,kind,entity_id,data) VALUES(?,?,?,?)",
            &[&e.event_id, &e.kind, key, &data],
        )?;
        Ok(())
    }

    pub fn sync(&self, batch: Sync) -> Result<Value> {
        ensure!(
            batch.events.len() <= 1000 && batch.since_seq >= 0,
            "invalid batch"
        );
        self.tx(|| {
            let mut ack = Vec::new();
            for e in batch.events {
                ack.push(e.event_id.clone());
                self.merge(e)?;
            }
            let seq = self.one("SELECT coalesce(max(seq),0) FROM sync_log", &[])?;
            let since = if batch.since_seq > seq.as_i64().unwrap() {
                0
            } else {
                batch.since_seq
            };
            let changes = self.run(
                "SELECT data FROM sync_log WHERE seq IN (
                    SELECT max(seq) FROM sync_log WHERE seq>cast(? as integer)
                    GROUP BY kind,entity_id) ORDER BY seq",
                &[&since.to_string()],
            )?;
            Ok(json!({"new_seq":seq,"acked":ack,"changes":changes}))
        })
    }
}
