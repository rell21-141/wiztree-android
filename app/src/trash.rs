// ============================================================
// Safety Net (Trash / Recycle Bin)
// Moves deleted items to /storage/emulated/0/.wiztree_trash/
// so they can be restored or permanently deleted later.
// ============================================================

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TRASH_DIR_NAME: &str = ".wiztree_trash";
pub const STORAGE_ROOT: &str = "/storage/emulated/0";
pub const TRASH_DIR: &str = "/storage/emulated/0/.wiztree_trash";

static TRASH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct TrashItem {
    pub entry_dir: String,
    pub payload_path: String,
    pub orig_path: String,
    pub name: String,
    pub rel_parent: String,
    pub size: u64,
    pub is_dir: bool,
    pub deleted_ms: u128,
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn rel_parent_of(orig_path: &str) -> String {
    let p = Path::new(orig_path);
    let parent = match p.parent() {
        Some(par) => par.to_string_lossy().into_owned(),
        None => return "INTERNAL".to_string(),
    };
    let stripped = parent
        .strip_prefix(STORAGE_ROOT)
        .unwrap_or(&parent)
        .trim_start_matches('/');
    if stripped.is_empty() {
        "INTERNAL".to_string()
    } else {
        stripped.to_string()
    }
}

/// Move a file or folder into the auto-generated `.wiztree_trash` directory.
pub fn move_to_trash(orig_path: &str, size: u64, is_dir: bool) -> bool {
    let src = Path::new(orig_path);
    if !src.exists() {
        return false;
    }
    let name = match src.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => return false,
    };

    let ts = now_ms();
    let seq = TRASH_SEQ.fetch_add(1, Ordering::Relaxed);
    let entry_dir = PathBuf::from(TRASH_DIR).join(format!("{}_{}", ts, seq));
    let data_dir = entry_dir.join("data");

    if std::fs::create_dir_all(&data_dir).is_err() {
        return false;
    }

    let payload = data_dir.join(&name);
    if std::fs::rename(src, &payload).is_err() {
        let _ = std::fs::remove_dir_all(&entry_dir);
        return false;
    }

    let meta = format!("{}\n{}\n{}\n", orig_path, size, if is_dir { 1 } else { 0 });
    if std::fs::write(entry_dir.join("meta.txt"), meta.as_bytes()).is_err() {
        // Roll back if metadata could not be written
        let _ = std::fs::rename(&payload, src);
        let _ = std::fs::remove_dir_all(&entry_dir);
        return false;
    }
    true
}

/// List all items currently stored in `.wiztree_trash`, newest first.
pub fn list_trash() -> Vec<TrashItem> {
    let mut items = Vec::new();
    let rd = match std::fs::read_dir(TRASH_DIR) {
        Ok(r) => r,
        Err(_) => return items,
    };

    for e in rd.flatten() {
        let entry_path = e.path();
        if !entry_path.is_dir() {
            continue;
        }
        let meta_str = match std::fs::read_to_string(entry_path.join("meta.txt")) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let mut lines = meta_str.lines();
        let orig_path = match lines.next() {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => continue,
        };
        let size = lines.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let is_dir = lines.next().map(|s| s.trim() == "1").unwrap_or(false);

        let name = Path::new(&orig_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "ITEM".to_string());
        let payload = entry_path.join("data").join(&name);
        if !payload.exists() {
            continue;
        }

        let deleted_ms = entry_path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|s| s.split('_').next())
            .and_then(|t| t.parse::<u128>().ok())
            .unwrap_or(0);

        items.push(TrashItem {
            entry_dir: entry_path.to_string_lossy().into_owned(),
            payload_path: payload.to_string_lossy().into_owned(),
            rel_parent: rel_parent_of(&orig_path),
            orig_path,
            name,
            size,
            is_dir,
            deleted_ms,
        });
    }

    items.sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms));
    items
}

fn unique_restore_path(orig_path: &str, is_dir: bool) -> PathBuf {
    let orig = PathBuf::from(orig_path);
    if !orig.exists() {
        return orig;
    }
    let parent = orig.parent().unwrap_or_else(|| Path::new(STORAGE_ROOT));
    let (stem, ext) = if is_dir {
        (
            orig.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".to_string()),
            String::new(),
        )
    } else {
        let st = orig
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        let ex = orig
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        (st, ex)
    };

    for idx in 1..1000u32 {
        let cand_name = if idx == 1 {
            format!("{}_restored{}", stem, ext)
        } else {
            format!("{}_restored_{}{}", stem, idx, ext)
        };
        let cand = parent.join(cand_name);
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{}_{}{}", stem, now_ms(), ext))
}

/// Restore a trashed item back to its original location (or a safe non-colliding sibling).
pub fn restore_item(item: &TrashItem) -> bool {
    let dest = unique_restore_path(&item.orig_path, item.is_dir);
    if let Some(parent) = dest.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    if std::fs::rename(&item.payload_path, &dest).is_err() {
        return false;
    }
    let _ = std::fs::remove_dir_all(&item.entry_dir);
    true
}

/// Permanently delete a single trashed item.
pub fn permanent_delete(item: &TrashItem) -> bool {
    std::fs::remove_dir_all(&item.entry_dir).is_ok()
}

/// Permanently delete all items in `.wiztree_trash`, reporting `(done, total)`.
pub fn empty_trash_progress<F: FnMut(usize, usize)>(mut on_progress: F) -> bool {
    let rd = match std::fs::read_dir(TRASH_DIR) {
        Ok(r) => r,
        Err(_) => return true,
    };
    let paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    let total = paths.len();
    on_progress(0, total);
    let mut all_ok = true;
    for (idx, p) in paths.into_iter().enumerate() {
        let ok = if p.is_dir() {
            std::fs::remove_dir_all(&p).is_ok()
        } else {
            std::fs::remove_file(&p).is_ok()
        };
        if !ok {
            all_ok = false;
        }
        on_progress(idx + 1, total);
    }
    all_ok
}
