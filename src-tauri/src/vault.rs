//! SQLite storage and the master-password vault.
//!
//! Passwords are AES-256-GCM encrypted with an Argon2 key derived from a per-install random salt.
//! Data written by 2.x (one salt shared by every install) is re-encrypted on first unlock.

use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

const LEGACY_SALT: &str = "U29tZVN0YXRpY1NhbHQxMg";
const V2: &str = "v2:";

pub struct Key(Aes256Gcm);

impl Key {
    pub fn derive(password: &str, salt: &[u8]) -> Result<Self> {
        let mut key = [0; 32];
        argon2::Argon2::default()
            .hash_password_into(password.as_bytes(), salt, &mut key)
            .map_err(|e| anyhow::anyhow!("key derivation: {e}"))?;
        Ok(Self(Aes256Gcm::new(&key.into())))
    }

    fn legacy(password: &str) -> Result<Self> {
        Self::derive(password, &base64::engine::general_purpose::STANDARD_NO_PAD.decode(LEGACY_SALT)?)
    }

    fn encrypt(&self, text: &str) -> Result<String> {
        let nonce: [u8; 12] = rand::random();
        let sealed = self.0.encrypt(&nonce.into(), text.as_bytes()).map_err(|_| anyhow::anyhow!("encryption failed"))?;
        Ok(format!("{V2}{}", B64.encode([&nonce[..], &sealed].concat())))
    }

    fn decrypt(&self, text: &str) -> Option<String> {
        let raw = B64.decode(text.strip_prefix(V2).unwrap_or(text)).ok()?;
        let (nonce, sealed) = raw.split_at_checked(12)?;
        String::from_utf8(self.0.decrypt(nonce.into(), sealed).ok()?).ok()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub id: String,
    pub label: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    /// Plain text on the way in; never sent back to the UI.
    #[serde(skip_serializing)]
    pub password: Option<String>,
    pub key_path: Option<String>,
    pub proxy_id: Option<String>,
    pub pre_connect_script: Option<String>,
    pub auto_tunnel: bool,
}

impl Server {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        let text = |name| r.get::<_, Option<String>>(name).map(|v| v.filter(|s| !s.is_empty()));
        Ok(Self {
            id: r.get("id")?,
            label: r.get("label")?,
            host: r.get("host")?,
            user: r.get("user")?,
            port: r.get("port")?,
            password: text("password_enc")?,
            key_path: text("key_path")?,
            proxy_id: text("proxy_id")?,
            pre_connect_script: text("pre_connect_script")?,
            auto_tunnel: r.get::<_, Option<bool>>("auto_tunnel")?.unwrap_or(false),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: String,
    pub host_id: String,
    pub title: String,
    pub url: String,
    pub icon: Option<String>,
}

pub struct Vault {
    db: Connection,
    key: Option<Key>,
}

impl Vault {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path).with_context(|| format!("open {}", path.display()))?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS server_configs (
                 id TEXT PRIMARY KEY, label TEXT NOT NULL, host TEXT NOT NULL, user TEXT NOT NULL,
                 port INTEGER NOT NULL, password_enc TEXT, key_path TEXT, proxy_id TEXT, proxy_type TEXT,
                 pre_connect_script TEXT, auto_tunnel INTEGER);
             CREATE TABLE IF NOT EXISTS bookmarks (
                 id TEXT PRIMARY KEY, host_id TEXT NOT NULL, title TEXT NOT NULL, url TEXT NOT NULL, icon TEXT);
             CREATE TABLE IF NOT EXISTS ui_preferences (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS vault (id INTEGER PRIMARY KEY CHECK (id = 1), salt BLOB NOT NULL, probe TEXT NOT NULL);",
        )?;
        // Columns that databases created before 2.12 lack; "duplicate column" is the normal outcome.
        for column in ["proxy_id TEXT", "proxy_type TEXT", "pre_connect_script TEXT", "auto_tunnel INTEGER"] {
            let _ = db.execute(&format!("ALTER TABLE server_configs ADD COLUMN {column}"), []);
        }
        Ok(Self { db, key: None })
    }

    pub fn is_unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// Verifies the master password, creating or migrating the vault on first use.
    pub fn unlock(&mut self, password: &str) -> Result<()> {
        ensure!(!password.is_empty(), "Password must not be empty");
        let meta = self.db.query_row("SELECT salt, probe FROM vault", [], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)));
        if let Some((salt, probe)) = meta.optional()? {
            let key = Key::derive(password, &salt)?;
            ensure!(key.decrypt(&probe).is_some(), "Wrong master password");
            self.key = Some(key);
            return Ok(());
        }

        let old = Key::legacy(password)?;
        let stored: Vec<_> = self.servers()?.into_iter().filter_map(|s| Some((s.id, s.password?))).collect();
        let readable: Vec<_> = stored.iter().filter_map(|(id, enc)| Some((id, old.decrypt(enc)?))).collect();
        if !stored.is_empty() && readable.is_empty() {
            bail!("Wrong master password: it does not open the saved servers");
        }
        let salt: [u8; 16] = rand::random();
        let key = Key::derive(password, &salt)?;
        let tx = self.db.transaction()?;
        for (id, plain) in readable {
            tx.execute("UPDATE server_configs SET password_enc = ? WHERE id = ?", params![key.encrypt(&plain)?, id])?;
        }
        tx.execute("INSERT INTO vault VALUES (1, ?, ?)", params![salt, key.encrypt("ter")?])?;
        tx.commit()?;
        self.key = Some(key);
        Ok(())
    }

    pub fn servers(&self) -> Result<Vec<Server>> {
        let mut q = self.db.prepare_cached("SELECT * FROM server_configs ORDER BY label")?;
        let rows = q.query_map([], Server::from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Inserts or updates a server. A missing password keeps the stored one.
    pub fn save_server(&self, s: &Server) -> Result<()> {
        ensure!(!s.host.is_empty() && !s.user.is_empty() && s.port > 0, "Host, user and port are required");
        let key = self.key.as_ref().context("Vault is locked")?;
        let password = s.password.as_deref().filter(|p| !p.is_empty()).map(|p| key.encrypt(p)).transpose()?;
        let proxy = s.proxy_id.as_deref().filter(|p| !p.is_empty());
        if let Some(proxy) = proxy {
            ensure!(!self.chain(proxy)?.iter().any(|hop| hop.id == s.id), "This jump host would create a loop");
        }
        self.db.execute(
            "INSERT INTO server_configs (id, label, host, user, port, password_enc, key_path, proxy_id, pre_connect_script, auto_tunnel)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET label = ?2, host = ?3, user = ?4, port = ?5,
                 password_enc = COALESCE(?6, password_enc), key_path = ?7, proxy_id = ?8, pre_connect_script = ?9, auto_tunnel = ?10",
            params![s.id, s.label, s.host, s.user, s.port, password, s.key_path, proxy, s.pre_connect_script, s.auto_tunnel],
        )?;
        Ok(())
    }

    pub fn delete_server(&self, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM server_configs WHERE id = ?", [id])?;
        Ok(())
    }

    /// The hops to reach a server, outermost jump host first.
    pub fn chain(&self, id: &str) -> Result<Vec<Server>> {
        let mut servers: HashMap<_, _> = self.servers()?.into_iter().map(|s| (s.id.clone(), s)).collect();
        let (mut chain, mut next) = (Vec::new(), Some(id.to_string()));
        while let Some(id) = next {
            // Taking each server out of the map also stops on loops.
            let hop = servers.remove(&id).context("Jump host chain is broken: a server is missing or loops back")?;
            next = hop.proxy_id.clone();
            chain.push(hop);
        }
        chain.reverse();
        Ok(chain)
    }

    /// Like [`Self::chain`], with passwords decrypted for connecting.
    pub fn credentials(&self, id: &str) -> Result<Vec<Server>> {
        let key = self.key.as_ref().context("Vault is locked")?;
        let mut chain = self.chain(id)?;
        for hop in &mut chain {
            if let Some(enc) = &hop.password {
                hop.password = Some(key.decrypt(enc).with_context(|| format!("Cannot decrypt the password of {}; save it again", hop.label))?);
            }
        }
        Ok(chain)
    }

    pub fn bookmarks(&self, host: &str) -> Result<Vec<Bookmark>> {
        let mut q = self.db.prepare_cached("SELECT * FROM bookmarks WHERE host_id IN (?, 'GLOBAL')")?;
        let rows = q.query_map([host], |r| {
            Ok(Bookmark { id: r.get("id")?, host_id: r.get("host_id")?, title: r.get("title")?, url: r.get("url")?, icon: r.get("icon")? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn save_bookmark(&self, b: &Bookmark) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO bookmarks VALUES (?, ?, ?, ?, ?)", params![b.id, b.host_id, b.title, b.url, b.icon])?;
        Ok(())
    }

    pub fn delete_bookmark(&self, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM bookmarks WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn preferences(&self) -> Result<HashMap<String, String>> {
        let mut q = self.db.prepare_cached("SELECT key, value FROM ui_preferences")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn save_preference(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO ui_preferences VALUES (?, ?)", [key, value])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> Vault {
        Vault::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn server(id: &str, proxy: Option<&str>) -> Server {
        Server { id: id.into(), label: id.into(), host: "h".into(), user: "u".into(), port: 22, password: Some("s3cret".into()), proxy_id: proxy.map(Into::into), ..Default::default() }
    }

    #[test]
    fn password_is_checked_and_survives_edits() {
        let mut v = vault();
        assert!(v.save_server(&server("a", None)).is_err(), "locked vault must refuse secrets");
        v.unlock("master").unwrap();
        v.save_server(&server("a", None)).unwrap();
        assert!(v.unlock("wrong").is_err());
        v.unlock("master").unwrap();
        v.save_server(&Server { password: None, label: "new".into(), ..server("a", None) }).unwrap();
        let hop = &v.credentials("a").unwrap()[0];
        assert_eq!((hop.label.as_str(), hop.password.as_deref()), ("new", Some("s3cret")));
        assert!(!serde_json::to_string(hop).unwrap().contains("s3cret"));
    }

    #[test]
    fn legacy_data_is_migrated_once() {
        let mut v = vault();
        let old = Key::legacy("master").unwrap().encrypt("s3cret").unwrap();
        let old = old.strip_prefix(V2).unwrap();
        v.db.execute("INSERT INTO server_configs (id, label, host, user, port, password_enc, proxy_id) VALUES ('a', 'a', 'h', 'u', 22, ?, '')", [old]).unwrap();
        assert!(v.unlock("wrong").is_err());
        v.unlock("master").unwrap();
        assert_eq!(v.credentials("a").unwrap()[0].password.as_deref(), Some("s3cret"));
        assert!(v.servers().unwrap()[0].password.as_ref().unwrap().starts_with(V2));
    }

    #[test]
    fn ciphertext_written_by_version_2_opens() {
        let key = Key::legacy("correct horse 密码").unwrap();
        let written = "fdV9PFoCLtmhviWc5CxPtdSyuIVuqzKARIQ/lVJMtBoR2NFb/OqAf407qkE=";
        assert_eq!(key.decrypt(written).as_deref(), Some("s3cret-旧密码"));
    }

    #[test]
    fn jump_host_loops_are_rejected() {
        let mut v = vault();
        v.unlock("m").unwrap();
        v.save_server(&server("a", None)).unwrap();
        v.save_server(&server("b", Some("a"))).unwrap();
        v.save_server(&server("c", Some("b"))).unwrap();
        let ids: Vec<_> = v.chain("c").unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(v.save_server(&server("a", Some("c"))).is_err());
        assert!(v.save_server(&server("a", Some("a"))).is_err());
        v.delete_server("a").unwrap();
        assert!(v.chain("c").is_err());
    }
}
