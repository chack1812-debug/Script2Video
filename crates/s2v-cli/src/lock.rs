//! 台本フォルダの排他ロック(映像工程設計書 §2.3)。プロセスが終われば OS が外す。

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

pub const LOCK_FILE: &str = ".script2video.lock";

pub struct ScriptLock {
    _file: File,
}

impl ScriptLock {
    pub fn acquire(script_dir: &Path) -> anyhow::Result<ScriptLock> {
        let path = script_dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| anyhow::anyhow!("ロックファイルを開けません: {}: {e}", path.display()))?;
        match try_lock_with_grace(&file) {
            Ok(()) => Ok(ScriptLock { _file: file }),
            Err(TryLockError::WouldBlock) => anyhow::bail!(
                "別の script2video が実行中です(同じ台本フォルダで同時に実行できません): {}",
                script_dir.display()
            ),
            Err(TryLockError::Error(e)) => {
                anyhow::bail!("ロックを取れません: {}: {e}", path.display())
            }
        }
    }
}

/// Unix では、`flock` のロックは `fork` した子プロセスにも引き継がれる。
/// 同じプロセスの別スレッドが子プロセス(ffmpeg など)を起動している最中は、`exec` するまでの
/// ごく短い間、閉じたはずのロックが残る。実行中の別の script2video と見分けるため、短く待って取り直す。
#[cfg(unix)]
fn try_lock_with_grace(file: &File) -> Result<(), TryLockError> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        match file.try_lock() {
            Err(TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

#[cfg(not(unix))]
fn try_lock_with_grace(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_fails_while_first_is_held() {
        let d = tempfile::tempdir().unwrap();
        let first = ScriptLock::acquire(d.path()).unwrap();
        let e = ScriptLock::acquire(d.path()).err().unwrap().to_string();
        assert!(e.contains("別の script2video が実行中"), "{e}");
        drop(first);
        assert!(ScriptLock::acquire(d.path()).is_ok());
    }

    #[test]
    fn leftover_lock_file_does_not_block() {
        // Review Focus 4: 異常終了で残ったロックファイル
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(LOCK_FILE), "").unwrap();
        assert!(ScriptLock::acquire(d.path()).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn lock_released_within_grace_period_is_acquired() {
        let d = tempfile::tempdir().unwrap();
        let held = ScriptLock::acquire(d.path()).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        assert!(
            ScriptLock::acquire(d.path()).is_ok(),
            "短い間だけ残っているロックは、待って取り直せること"
        );
        releaser.join().unwrap();
    }
}
