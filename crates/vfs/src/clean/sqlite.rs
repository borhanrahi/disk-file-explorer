//! Thin wrapper over the bundled SQLite C library, enough for the Deep Clean
//! actions (vacuum, row deletes and their previews).

use std::ffi::{CStr, CString};
use std::path::Path;

use libsqlite3_sys as ffi;

pub struct Db {
    handle: *mut ffi::sqlite3,
}

impl Db {
    /// Open an existing database read-write. Never creates a file.
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "path contains a nul byte".to_string())?;
        let mut handle: *mut ffi::sqlite3 = std::ptr::null_mut();
        let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_NOMUTEX;
        let code =
            unsafe { ffi::sqlite3_open_v2(text.as_ptr(), &mut handle, flags, std::ptr::null()) };
        if code != ffi::SQLITE_OK {
            let message = if handle.is_null() {
                "could not open database".to_string()
            } else {
                unsafe { error_text(handle) }
            };
            if !handle.is_null() {
                let _ = unsafe { ffi::sqlite3_close(handle) };
            }
            return Err(message);
        }
        unsafe { ffi::sqlite3_busy_timeout(handle, 2_000) };
        Ok(Self { handle })
    }

    pub fn exec(&self, sql: &str) -> Result<(), String> {
        let text = CString::new(sql).map_err(|_| "bad sql".to_string())?;
        let code = unsafe {
            ffi::sqlite3_exec(
                self.handle,
                text.as_ptr(),
                None,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if code == ffi::SQLITE_OK {
            Ok(())
        } else {
            Err(unsafe { error_text(self.handle) })
        }
    }

    /// One integer from the first row of `sql`.
    pub fn query_i64(&self, sql: &str) -> Option<i64> {
        let text = CString::new(sql).ok()?;
        let mut statement: *mut ffi::sqlite3_stmt = std::ptr::null_mut();
        let code = unsafe {
            ffi::sqlite3_prepare_v2(
                self.handle,
                text.as_ptr(),
                -1,
                &mut statement,
                std::ptr::null_mut(),
            )
        };
        if code != ffi::SQLITE_OK || statement.is_null() {
            return None;
        }
        let value = unsafe {
            let step = ffi::sqlite3_step(statement);
            let value = if step == ffi::SQLITE_ROW {
                Some(ffi::sqlite3_column_int64(statement, 0))
            } else {
                None
            };
            let _ = ffi::sqlite3_finalize(statement);
            value
        };
        value
    }

    /// Whether a table exists. `table` is always one of our own constants.
    pub fn has_table(&self, table: &str) -> bool {
        self.query_i64(&format!(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='{table}'"
        ))
        .unwrap_or(0)
            > 0
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        let _ = unsafe { ffi::sqlite3_close(self.handle) };
    }
}

unsafe fn error_text(handle: *mut ffi::sqlite3) -> String {
    let pointer = unsafe { ffi::sqlite3_errmsg(handle) };
    if pointer.is_null() {
        return "sqlite error".to_string();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .to_string()
}

/// File size, zero when the file is gone.
pub fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

/// Bytes SQLite can hand back on `VACUUM`: free pages times page size.
pub fn reclaimable(path: &Path) -> Option<u64> {
    let db = Db::open(path).ok()?;
    let free = db.query_i64("PRAGMA freelist_count")?;
    let page = db.query_i64("PRAGMA page_size")?;
    Some((free.max(0) * page.max(0)) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("dfe-sqlite-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn rows_are_counted_deleted_and_vacuumed() {
        let root = scratch("basic");
        let path = root.join("test.sqlite");
        let db = {
            // Create through the raw API: open a database that will be written.
            let text = CString::new(path.to_string_lossy().as_bytes()).unwrap();
            let mut handle: *mut ffi::sqlite3 = std::ptr::null_mut();
            let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
            let code = unsafe {
                ffi::sqlite3_open_v2(text.as_ptr(), &mut handle, flags, std::ptr::null())
            };
            assert_eq!(code, ffi::SQLITE_OK);
            let _ = unsafe { ffi::sqlite3_close(handle) };
            Db::open(&path).unwrap()
        };
        db.exec("CREATE TABLE urls (url TEXT, title TEXT)").unwrap();
        for index in 0..200 {
            db.exec(&format!(
                "INSERT INTO urls VALUES ('https://example.com/{index}', 'A long enough page title {index}')"
            ))
            .unwrap();
        }
        assert_eq!(db.query_i64("SELECT COUNT(*) FROM urls"), Some(200));
        assert!(db.has_table("urls"));
        assert!(!db.has_table("missing"));
        db.exec("DELETE FROM urls").unwrap();
        assert_eq!(db.query_i64("SELECT COUNT(*) FROM urls"), Some(0));
        drop(db);
        let before = file_len(&path);
        let reclaimable_bytes = reclaimable(&path).unwrap_or(0);
        assert!(before > 0);
        assert!(reclaimable_bytes > 0);
        Db::open(&path).unwrap().exec("VACUUM").unwrap();
        let after = file_len(&path);
        assert!(after < before, "vacuum should shrink the file");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
