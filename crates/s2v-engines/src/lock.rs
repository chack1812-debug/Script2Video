//! エンジン起動処理のプロセス間排他ロック。
//!
//! Windows の named mutex はスレッドアフィニティ（`ReleaseMutex` は取得したスレッドから
//! 呼ぶ必要がある）を持つ。一方この臨界区間は `.await` をまたぎ、tokio のマルチスレッド
//! ランタイムでは `.await` の前後でワーカースレッドが移動しうるため named mutex は使えない。
//!
//! 代わりにロックファイルを `FILE_SHARE_NONE` で排他オープンする。スレッドアフィニティがなく、
//! プロセスが落ちれば OS がハンドルを閉じるためロックは自動的に解放される。

use std::fs::{File, OpenOptions};
use std::io;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::warn;

/// ロック取得のリトライ間隔。
const RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// `FILE_SHARE_NONE`。他プロセスが開いている間は共有違反で失敗する。
#[cfg(windows)]
const FILE_SHARE_NONE: u32 = 0;

/// `ERROR_SHARING_VIOLATION`。他プロセスがロックを保持している状態。
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// 保持している間だけロックを持つ RAII ガード。drop するとハンドルが閉じてロックが解放される。
pub(crate) struct EngineStartupLock {
    _file: File,
}

/// ロックファイルのパス。Job Object 名と同じ `key` で揃える。
#[cfg(windows)]
pub(crate) fn lock_path(key: &str) -> PathBuf {
    std::env::temp_dir().join(format!("script2voice_engine_{key}.lock"))
}

/// ロックファイルのパス。ユーザーごとの専用フォルダに置く(`private_dir`)。
/// 専用フォルダを用意できないときは、存在しないフォルダを返し、開く側が失敗するようにする。
#[cfg(unix)]
pub(crate) fn lock_path(key: &str) -> PathBuf {
    private_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("script2voice-unavailable"))
        .join(format!("script2voice_engine_{key}.lock"))
}

/// ロックと利用者の記録を置く、このユーザーだけが使えるフォルダ。
///
/// 共有の `/tmp` に推測できる名前のファイルを置くと、他のユーザーが symlink を先に作って
/// こちらのファイルを書き換えさせたり、記録を書き換えて別のプロセスを止めさせたりできる。
/// そのため `$XDG_RUNTIME_DIR` の下か、`/tmp` の中の uid 付きのフォルダを 0700 で作り、
/// 自分が所有する本物のフォルダであることを確かめてから使う。エンジンの共有は、同じユーザーの
/// プロセスの間だけになる。
#[cfg(unix)]
pub(crate) fn private_dir() -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};

    let uid = unsafe { libc::geteuid() };
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        Some(base) if base.is_absolute() && base.is_dir() => base.join("script2voice"),
        _ => std::env::temp_dir().join(format!("script2voice-{uid}")),
    };
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    // symlink を辿らずに調べる。他人が先に作ったフォルダや、権限が緩いフォルダは使わない。
    let meta = std::fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} は自分だけが使えるフォルダではありません", dir.display()),
        ));
    }
    Ok(dir)
}

/// ロックの取得を1回だけ試みる。他プロセスが保持していれば `Ok(None)`。
#[cfg(windows)]
pub(crate) fn try_acquire(key: &str) -> io::Result<Option<EngineStartupLock>> {
    match OpenOptions::new()
        .create(true)
        .write(true)
        .share_mode(FILE_SHARE_NONE)
        .open(lock_path(key))
    {
        Ok(file) => Ok(Some(EngineStartupLock { _file: file })),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(None),
        Err(e) => Err(e),
    }
}

/// ロックの取得を1回だけ試みる。他プロセスが保持していれば `Ok(None)`。
///
/// Unix では `flock(LOCK_EX | LOCK_NB)` を使う。プロセスが落ちれば OS がファイルを閉じてロックも解放される。
#[cfg(unix)]
pub(crate) fn try_acquire(key: &str) -> io::Result<Option<EngineStartupLock>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let path = lock_path(key);
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(EngineStartupLock { _file: file }));
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(err)
    }
}

/// `timeout` まで待ってロックを取得する。取れなければ `None`。
///
/// ブロッキングせず `tokio::time::sleep` でリトライするため、`.await` をまたいで保持してよい。
pub(crate) async fn acquire(key: &str, timeout: Duration) -> Option<EngineStartupLock> {
    let deadline = Instant::now() + timeout;
    loop {
        match try_acquire(key) {
            Ok(Some(lock)) => return Some(lock),
            Ok(None) => {}
            Err(e) => {
                // ロックファイルを開けない環境（権限等）では排他をあきらめて続行する。
                warn!(
                    "起動ロック {} を開けませんでした: {e}",
                    lock_path(key).display()
                );
                return None;
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(RETRY_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_key(tag: &str) -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        format!(
            "locktest_{}_{}_{}",
            tag,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    #[test]
    fn second_acquire_fails_while_first_is_held() {
        let key = unique_key("held");
        let first = try_acquire(&key).unwrap();
        assert!(first.is_some(), "1回目は取得できること");
        assert!(
            try_acquire(&key).unwrap().is_none(),
            "保持中は取得できないこと"
        );
    }

    #[test]
    fn lock_is_released_when_guard_is_dropped() {
        // プロセスがクラッシュした場合も OS が同じようにハンドルを閉じるため、
        // このテストは「クラッシュ時にロックが残らない」ことの代理検証になる。
        let key = unique_key("release");
        let first = try_acquire(&key).unwrap().unwrap();
        drop(first);
        assert!(
            try_acquire(&key).unwrap().is_some(),
            "drop で解放されること"
        );
    }

    #[cfg(unix)]
    #[test]
    fn lock_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let key = unique_key("perm");
        let _held = try_acquire(&key).unwrap().unwrap();
        let path = lock_path(&key);
        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(file_mode & 0o077, 0, "ほかのユーザーが開けないこと");
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(
            dir_mode & 0o077,
            0,
            "フォルダもほかのユーザーが開けないこと"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_lock_file_is_refused_and_target_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let key = unique_key("symlink");
        let target = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(target.path(), b"keep").unwrap();
        std::fs::set_permissions(target.path(), std::fs::Permissions::from_mode(0o640)).unwrap();
        let path = lock_path(&key);
        std::os::unix::fs::symlink(target.path(), &path).unwrap();

        assert!(try_acquire(&key).is_err(), "symlink は辿らず失敗すること");
        assert_eq!(std::fs::read(target.path()).unwrap(), b"keep");
        let mode = std::fs::metadata(target.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o640, "対象の権限が変わらないこと");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn acquire_gives_up_after_timeout() {
        let key = unique_key("timeout");
        let _held = try_acquire(&key).unwrap().unwrap();

        let start = Instant::now();
        assert!(acquire(&key, Duration::from_millis(300)).await.is_none());
        assert!(
            start.elapsed() >= Duration::from_millis(300),
            "タイムアウトまで待つこと"
        );
    }

    #[tokio::test]
    async fn acquire_succeeds_once_the_holder_releases() {
        let key = unique_key("handoff");
        let held = try_acquire(&key).unwrap().unwrap();

        let key_for_task = key.clone();
        let waiter = tokio::spawn(async move {
            acquire(&key_for_task, Duration::from_secs(5))
                .await
                .is_some()
        });

        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(held);

        assert!(waiter.await.unwrap(), "保持者が解放したら取得できること");
    }
}
