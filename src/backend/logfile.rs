use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

fn path() -> Option<PathBuf> {
    let dir = std::env::var("APPDATA").ok()?;
    let d = PathBuf::from(dir).join("SelaBar");
    std::fs::create_dir_all(&d).ok()?;
    Some(d.join("selabar.log"))
}

/// Keeps one previous log (`selabar.old.log`) once the current one is full.
fn rotate_if_full(p: &std::path::Path, max: u64) {
    if std::fs::metadata(p).is_ok_and(|m| m.len() > max) {
        let _ = std::fs::rename(p, p.with_extension("old.log"));
    }
}

pub fn append(line: &str) {
    // Tests must not write into the log of the installed app.
    if cfg!(test) {
        return;
    }
    let Some(p) = path() else { return };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    rotate_if_full(&p, MAX_LOG_BYTES);
    let ts = chrono_now();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {}", ts, line);
    }
}

fn chrono_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn full_log_is_moved_aside_once() {
        let dir = std::env::temp_dir().join(format!("selabar-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("selabar.log");
        std::fs::write(&p, "0123456789").unwrap();
        super::rotate_if_full(&p, 10);
        assert!(p.exists());
        super::rotate_if_full(&p, 9);
        assert!(!p.exists() && dir.join("selabar.old.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
