//! Encrypted storage for clipboard data, kept outside `store.json`.
//!
//! Everything is sealed with DPAPI, so the files only open under the same Windows account.
//! Images live in one file each: copying a line of text must not rewrite megabytes of pictures.

use crate::backend::store::write_atomic;
use crate::backend::{crypto, logfile};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const IMAGE_REF: &str = "vault:";

/// Store keys that hold clipboard contents. `pins` repeats the start of every pinned text.
pub const VAULT_KEYS: &[&str] = &["clipboardHistory", "pins"];

pub struct Vault {
    dir: PathBuf,
}

fn image_id(data: &str) -> String {
    let part = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        data.hash(&mut h);
        h.finish()
    };
    format!("{:016x}{:016x}", part(1), part(2))
}

fn for_each_image(value: &mut Value, mut f: impl FnMut(&mut String)) {
    for entry in value.as_array_mut().into_iter().flatten() {
        if let Some(Value::String(s)) = entry.get_mut("image") {
            if !s.is_empty() {
                f(s);
            }
        }
    }
}

impl Vault {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("clipboard"),
        }
    }

    fn index_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.dat"))
    }

    fn image_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.img"))
    }

    /// Never falls back to writing plain text: on error the caller keeps the data in memory.
    pub fn save(&self, key: &str, value: &Value) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let mut index = value.clone();
        let mut used = HashSet::new();
        let mut failed = None;
        for_each_image(&mut index, |img| {
            let id = image_id(img);
            let path = self.image_path(&id);
            if !path.exists() {
                let written = crypto::seal_key(img)
                    .and_then(|s| write_atomic(&path, s.as_bytes()).map_err(|e| e.to_string()));
                if let Err(e) = written {
                    failed = Some(e);
                    return;
                }
            }
            *img = format!("{IMAGE_REF}{id}");
            used.insert(id);
        });
        if let Some(e) = failed {
            return Err(e);
        }

        let sealed = crypto::seal_key(&index.to_string())?;
        let path = self.index_path(key);
        if path.exists() {
            let _ = fs::copy(&path, path.with_extension("bak"));
        }
        write_atomic(&path, sealed.as_bytes()).map_err(|e| e.to_string())?;
        if key == "clipboardHistory" {
            self.remove_unused_images(&used);
        }
        Ok(())
    }

    fn remove_unused_images(&self, used: &HashSet<String>) {
        for f in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = f.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if path.extension().is_some_and(|e| e == "img") && !used.contains(stem) {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// `None` when nothing was ever stored. A damaged index falls back to the previous one.
    pub fn load(&self, key: &str) -> Option<Value> {
        let main = self.index_path(key);
        for path in [main.clone(), main.with_extension("bak")] {
            let Ok(sealed) = fs::read_to_string(&path) else {
                continue;
            };
            let opened = crypto::open_key(&sealed)
                .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()));
            match opened {
                Ok(mut value) => {
                    self.restore_images(&mut value);
                    return Some(value);
                }
                Err(e) => logfile::append(&format!(
                    "[vault] {} tidak bisa dibuka: {}",
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    e
                )),
            }
        }
        None
    }

    fn restore_images(&self, value: &mut Value) {
        for_each_image(value, |img| {
            if let Some(id) = img.strip_prefix(IMAGE_REF) {
                *img = fs::read_to_string(self.image_path(id))
                    .ok()
                    .and_then(|s| crypto::open_key(&s).ok())
                    .unwrap_or_default();
            }
        });
        // Drop entries whose picture is gone; an empty card would be useless.
        if let Some(list) = value.as_array_mut() {
            list.retain(|e| {
                let empty = |k: &str| e.get(k).and_then(|v| v.as_str()).is_some_and(str::is_empty);
                !(empty("image") && empty("text"))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("selabar-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn raw_bytes(dir: &Path) -> String {
        let mut all = String::new();
        for f in fs::read_dir(dir.join("clipboard")).unwrap().flatten() {
            all.push_str(&String::from_utf8_lossy(&fs::read(f.path()).unwrap()));
        }
        all
    }

    fn images(dir: &Path) -> usize {
        fs::read_dir(dir.join("clipboard"))
            .unwrap()
            .flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "img"))
            .count()
    }

    #[test]
    fn round_trips_encrypted_and_removes_unused_images() {
        let dir = temp("roundtrip");
        let v = Vault::new(&dir);
        let clips = json!([
            { "text": "rahasia-banget", "image": "", "at": 1 },
            { "text": "", "image": "data:image/png;base64,AAAA", "at": 2 },
            { "text": "", "image": "data:image/png;base64,BBBB", "at": 3 }
        ]);
        v.save("clipboardHistory", &clips).unwrap();
        assert_eq!(v.load("clipboardHistory"), Some(clips.clone()));
        assert_eq!(images(&dir), 2);
        let raw = raw_bytes(&dir);
        assert!(!raw.contains("rahasia") && !raw.contains("image/png"));

        v.save("clipboardHistory", &json!([clips[2]])).unwrap();
        assert_eq!(images(&dir), 1);
        v.save("pins", &json!(["text:rahasia"])).unwrap();
        assert_eq!(images(&dir), 1, "saving pins must not touch pictures");
        assert_eq!(v.load("pins"), Some(json!(["text:rahasia"])));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_index_falls_back_to_the_previous_one() {
        let dir = temp("damaged");
        let v = Vault::new(&dir);
        assert_eq!(v.load("clipboardHistory"), None);
        v.save("clipboardHistory", &json!([{ "text": "a", "image": "" }])).unwrap();
        v.save("clipboardHistory", &json!([{ "text": "b", "image": "" }])).unwrap();
        fs::write(dir.join("clipboard").join("clipboardHistory.dat"), "rusak").unwrap();
        assert_eq!(v.load("clipboardHistory").unwrap()[0]["text"], "a");
        let _ = fs::remove_dir_all(&dir);
    }
}
