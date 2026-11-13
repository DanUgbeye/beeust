//! One agent at a time: a session holds an exclusive lock on
//! `$XDG_RUNTIME_DIR/beeust/session.lock`. The OS drops the lock when the
//! holder exits or crashes, so the screen can't stay locked by a dead agent.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

/// Written into the lock file so a refused agent (and the user) can see who
/// holds the screen.
pub use beeust_config::SessionHolder as Holder;

pub struct SessionLock {
    file: File,
}

fn lock_path() -> PathBuf {
    beeust_config::session_lock_path()
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl SessionLock {
    /// Take the screen, or fail with who holds it.
    pub fn acquire(task: &str) -> Result<Self> {
        let path = lock_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        if file.try_lock().is_err() {
            let mut s = String::new();
            let _ = file.read_to_string(&mut s);
            match serde_json::from_str::<Holder>(&s) {
                Ok(h) => {
                    let mins = now_secs().saturating_sub(h.started) / 60;
                    bail!(
                        "Screen in use by another agent (pid {}) for {mins} min: \"{}\". \
                         Wait for it to call end_session, or for its session to expire.",
                        h.pid,
                        h.task
                    )
                }
                Err(_) => bail!("Screen in use by another agent."),
            }
        }
        let holder = Holder { pid: std::process::id(), task: task.to_owned(), started: now_secs() };
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(serde_json::to_string(&holder)?.as_bytes())?;
        file.flush()?;
        Ok(Self { file })
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = self.file.set_len(0);
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_holder_is_refused_until_release() {
        let dir = std::env::temp_dir().join(format!("beeust-lock-test-{}", std::process::id()));
        // SAFETY: test-only; no other threads read this variable concurrently.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        let a = SessionLock::acquire("first task").unwrap();
        let err = SessionLock::acquire("second task").err().unwrap().to_string();
        assert!(err.contains("first task"), "{err}");
        drop(a);
        SessionLock::acquire("second task").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
