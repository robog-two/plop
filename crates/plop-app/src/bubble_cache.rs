//! Local, disposable cache. A set references immutable images so identical
//! card backgrounds (and other shared layers) only occupy disk space once.
use crate::{
    card::{self, CardPictures},
    glass,
};
use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
use gpui::RenderImage;
use plop_app::{lens::GlassKey, popover::Layout};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    sync::{Arc, Mutex},
};

pub type Pictures = (Arc<RenderImage>, CardPictures);
type Key = [u8; 32];
static RECENT: Mutex<VecDeque<(Key, Pictures)>> = Mutex::new(VecDeque::new());

pub fn key(text: &str, layout: &Layout, glass: GlassKey) -> Key {
    // Bump when changing the renderer. Include wrapping, geometry and labels.
    let mut hash = Sha256::new();
    hash.update(b"plop-pictures-v1");
    hash.update(Sha256::digest(text.as_bytes()));
    hash.update(format!("{layout:?}{glass:?}{:?}", card::button_labels()));
    hash.finalize().into()
}

fn open() -> anyhow::Result<Connection> {
    let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("missing HOME"))?;
    let dir = std::path::PathBuf::from(home).join("Library/Caches/Plop");
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let db = Connection::open(dir.join("bubbles.sqlite3"))?;
    init(&db)?;
    Ok(db)
}

fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS image (
            digest BLOB PRIMARY KEY,
            width INTEGER NOT NULL CHECK(width > 0),
            height INTEGER NOT NULL CHECK(height > 0),
            pixels BLOB NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS bubble (
            render_key BLOB PRIMARY KEY,
            droplet BLOB NOT NULL REFERENCES image(digest),
            face BLOB NOT NULL REFERENCES image(digest),
            content BLOB NOT NULL REFERENCES image(digest)
        ) WITHOUT ROWID;",
    )
}

fn digest(w: usize, h: usize, pixels: &[u8]) -> Key {
    let mut hash = Sha256::new();
    hash.update(w.to_le_bytes());
    hash.update(h.to_le_bytes());
    hash.update(pixels);
    hash.finalize().into()
}

fn save(db: &mut Connection, key: Key, pictures: Pictures) -> anyhow::Result<()> {
    // Compress before acquiring the write lock.
    let mut layers = Vec::new();
    for image in [&pictures.0, &pictures.1.face, &pictures.1.content] {
        let size = image.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        let bytes = image
            .as_bytes(0)
            .ok_or_else(|| anyhow::anyhow!("missing frame"))?;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(bytes)?;
        layers.push((digest(w, h, bytes), w, h, encoder.finish()?));
    }
    let tx = db.transaction()?;
    for (id, w, h, data) in &layers {
        tx.execute(
            "INSERT INTO image (digest, width, height, pixels) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(digest) DO UPDATE SET
                pixels = excluded.pixels, width = excluded.width, height = excluded.height
             WHERE pixels <> excluded.pixels OR width <> excluded.width OR height <> excluded.height",
            params![id, *w as i64, *h as i64, data],
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO bubble VALUES (?1,?2,?3,?4)",
        params![key, layers[0].0, layers[1].0, layers[2].0],
    )?;
    tx.commit()?;
    Ok(())
}

fn load(db: &Connection, key: Key) -> Option<Pictures> {
    let ids: [Key; 3] = db
        .query_row(
            "SELECT droplet,face,content FROM bubble WHERE render_key=?1",
            [key],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]),
        )
        .ok()?;
    let read = |id: Key| {
        let (w, h, data): (u32, u32, Vec<u8>) = db
            .query_row(
                "SELECT width,height,pixels FROM image WHERE digest=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok()?;
        let (w, h) = (w as usize, h as usize);
        let len = w.checked_mul(h)?.checked_mul(4)?;
        if len == 0 || len > 64 * 1024 * 1024 {
            return None;
        }
        let mut bytes = Vec::with_capacity(len);
        ZlibDecoder::new(data.as_slice())
            .take(len as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() != len || digest(w, h, &bytes) != id {
            return None;
        }
        glass::to_image(bytes, w, h)
    };
    Some((
        read(ids[0])?,
        CardPictures {
            face: read(ids[1])?,
            content: read(ids[2])?,
        },
    ))
}

pub fn lookup(key: Key) -> Option<Pictures> {
    if let Some((_, value)) = RECENT.lock().ok()?.iter().find(|(k, _)| *k == key) {
        return Some(value.clone());
    }
    let value = load(&open().ok()?, key)?;
    remember(key, &value);
    Some(value)
}

fn remember(key: Key, value: &Pictures) {
    if let Ok(mut recent) = RECENT.lock() {
        recent.retain(|(k, _)| *k != key);
        recent.push_front((key, value.clone()));
        recent.truncate(16);
    }
}

pub fn store(key: Key, value: Pictures, executor: &gpui::BackgroundExecutor) {
    remember(key, &value);
    executor
        .spawn(async move {
            if let Ok(mut db) = open() {
                let _ = save(&mut db, key, value);
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sets_survive_reopening_and_share_identical_layers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        let mut db = Connection::open(&path).unwrap();
        init(&db).unwrap();
        let image = |byte| glass::to_image(vec![byte; 8], 2, 1).unwrap();
        for n in [3, 4] {
            save(
                &mut db,
                [n; 32],
                (
                    image(1),
                    CardPictures {
                        face: image(2),
                        content: image(n),
                    },
                ),
            )
            .unwrap();
        }
        drop(db);
        let db = Connection::open(path).unwrap();
        let count: i64 = db
            .query_row("SELECT COUNT(*) FROM image", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 4);
        assert!(load(&db, [5; 32]).is_none());
        let restored = load(&db, [4; 32]).unwrap();
        assert_eq!(restored.1.content.as_bytes(0).unwrap(), &[4; 8]);
        db.execute("UPDATE image SET pixels=x'00'", []).unwrap();
        assert!(load(&db, [4; 32]).is_none());
    }
}
