use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn truncate(value: &str, max: usize) -> &str {
    let mut end = value.len().min(max);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub on: bool,
}

pub struct Store {
    db: Connection,
    history_rows: usize,
    event_rows: usize,
}

impl Store {
    pub fn open(path: &str, history_rows: usize, event_rows: usize) -> Result<Self, String> {
        if path != ":memory:"
            && let Some(parent) = Path::new(path)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let db = if path == ":memory:" {
            Connection::open_in_memory()
        } else {
            Connection::open(path)
        }
        .map_err(|e| e.to_string())?;
        db.busy_timeout(std::time::Duration::from_millis(500))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-512; PRAGMA mmap_size=0; PRAGMA temp_store=MEMORY; PRAGMA wal_autocheckpoint=32; PRAGMA max_page_count=4096;
            CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, name TEXT NOT NULL, state INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS history(id INTEGER PRIMARY KEY, role TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL, ts INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS timers(id INTEGER PRIMARY KEY, label TEXT NOT NULL, deadline INTEGER NOT NULL, done INTEGER NOT NULL DEFAULT 0);")
            .map_err(|e| e.to_string())?;
        db.execute(
            "INSERT OR IGNORE INTO devices VALUES ('demo-light','Тестовый свет',0)",
            [],
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            db,
            history_rows,
            event_rows,
        })
    }

    pub fn devices(&self) -> Result<Vec<Device>, String> {
        let mut q = self
            .db
            .prepare("SELECT id,name,state FROM devices ORDER BY id LIMIT 128")
            .map_err(|e| e.to_string())?;
        q.query_map([], |r| {
            Ok(Device {
                id: r.get(0)?,
                name: r.get(1)?,
                on: r.get::<_, i64>(2)? != 0,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
    }

    pub fn set_device(&self, id: &str, on: bool) -> Result<(), String> {
        let count = self
            .db
            .execute("UPDATE devices SET state=?1 WHERE id=?2", params![on, id])
            .map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("Unknown device".into());
        }
        Ok(())
    }

    pub fn message(&self, role: &str, text: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT INTO history(role,text,ts) VALUES(?1,?2,?3)",
                params![role, truncate(text, 4096), now_ms()],
            )
            .map_err(|e| e.to_string())?;
        self.db.execute("DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY id DESC LIMIT ?1)", [self.history_rows as i64]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn history(&self, limit: usize) -> Result<Vec<Value>, String> {
        let mut q = self
            .db
            .prepare("SELECT role,text FROM history ORDER BY id DESC LIMIT ?1")
            .map_err(|e| e.to_string())?;
        let mut out = q
            .query_map([limit.min(128) as i64], |r| {
                Ok(json!({"role":r.get::<_,String>(0)?,"content":r.get::<_,String>(1)?}))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        out.reverse();
        Ok(out)
    }

    pub fn event(&self, kind: &str, text: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT INTO events(kind,text,ts) VALUES(?1,?2,?3)",
                params![kind, truncate(text, 1024), now_ms()],
            )
            .map_err(|e| e.to_string())?;
        self.db.execute("DELETE FROM events WHERE id NOT IN (SELECT id FROM events ORDER BY id DESC LIMIT ?1)",[self.event_rows as i64]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn timer(&self, seconds: u64, label: &str) -> Result<i64, String> {
        if !(1..=86_400).contains(&seconds) {
            return Err("Timer must be 1..86400 seconds".into());
        }
        self.db
            .execute("DELETE FROM timers WHERE done=1", [])
            .map_err(|e| e.to_string())?;
        let count: i64 = self
            .db
            .query_row("SELECT count(*) FROM timers", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if count >= 32 {
            return Err("Timer limit reached".into());
        }
        self.db
            .execute(
                "INSERT INTO timers(label,deadline) VALUES(?1,?2)",
                params![truncate(label, 128), now_ms() + seconds as i64 * 1000],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn expire_timers(&self) -> Result<Vec<Value>, String> {
        let now = now_ms();
        let mut q = self
            .db
            .prepare("SELECT id,label FROM timers WHERE done=0 AND deadline<=?1 LIMIT 32")
            .map_err(|e| e.to_string())?;
        let expired = q
            .query_map([now], |r| {
                Ok(json!({"id":r.get::<_,i64>(0)?,"label":r.get::<_,String>(1)?}))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        self.db
            .execute("UPDATE timers SET done=1 WHERE deadline<=?1", [now])
            .map_err(|e| e.to_string())?;
        Ok(expired)
    }

    pub fn counts(&self) -> Result<Value, String> {
        let count = |table: &str| {
            self.db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(|e| e.to_string())
        };
        Ok(
            json!({"history":count("history")?,"events":count("events")?,"devices":count("devices")?,"timers":count("timers")?}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_unicode_and_device_persistence() {
        let s = Store::open(":memory:", 8, 8).unwrap();
        for _ in 0..40 {
            s.message("user", &"я".repeat(5000)).unwrap();
            s.event("test", "x").unwrap();
        }
        assert_eq!(s.counts().unwrap()["history"], 8);
        assert_eq!(s.counts().unwrap()["events"], 8);
        assert!(s.history(8).unwrap()[0]["content"].as_str().unwrap().len() <= 4096);
        s.set_device("demo-light", true).unwrap();
        assert!(s.devices().unwrap()[0].on);
        assert!(s.set_device("unknown", true).is_err());
        assert!(s.timer(u64::MAX, "overflow").is_err());
    }
}
