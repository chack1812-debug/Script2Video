//! Unix 向けの、エンジンの共有利用と終了。
//!
//! エンジンを使う全プロセスが、同じ名前のロックファイルに `flock(LOCK_SH)` を保持する。
//! 利用者が抜けるとき(`Drop`)に `LOCK_EX | LOCK_NB` が取れれば、自分が最後の利用者なので、
//! ファイルに記録したエンジンのプロセスグループを終了させる。
//!
//! Windows の Job Object と違い、利用者が強制終了されると OS はエンジンを止めない。
//! 残ったエンジンは、次回の実行が「すでに起動している」ものとして再利用する。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::Child;
use std::time::Duration;

/// SIGTERM を送ってから SIGKILL に切り替えるまでの猶予。
const TERM_GRACE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(50);
/// 共有ロックを取るために、終了判定中の利用者を待つ上限。
const SHARE_WAIT: Duration = Duration::from_secs(10);

pub(crate) struct EngineJob {
    file: File,
}

fn job_path(name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    // ユーザーごとの専用フォルダに置く。用意できないときは、存在しないフォルダにして開くのを失敗させる。
    crate::lock::private_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("script2voice-unavailable"))
        .join(format!("script2voice_job_{safe}.lock"))
}

/// `/proc/<pid>/stat` の starttime(22番目)。PID の再利用で別のプロセスを止めないための目印。
fn start_time(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm は括弧で囲まれ空白や括弧を含みうるので、最後の ')' より後ろを数える。
    let rest = &stat[stat.rfind(')')? + 1..];
    // 先頭は state(3番目)。starttime は 22 番目なので、state から数えて 20 個後ろ。
    rest.split_whitespace().nth(19)?.parse().ok()
}

impl EngineJob {
    /// 名前のロックファイルを開き(無ければ作る)、共有ロックを取る。
    pub(crate) fn open_or_create(name: &str) -> io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(job_path(name))?;
        // 共有ロックは他の共有ロックと衝突しない。終了判定中の利用者が排他を持っている間だけ待つ。
        // 非同期の実行中に呼ばれるので、ブロックせずに短い間隔で再試行する。
        let mut waited = Duration::ZERO;
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
                break;
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::WouldBlock || waited >= SHARE_WAIT {
                return Err(err);
            }
            std::thread::sleep(POLL);
            waited += POLL;
        }
        Ok(Self { file })
    }

    /// 起動したエンジンのプロセスグループを記録する。`child` は `process_group(0)` で起動していること。
    pub(crate) fn assign(&self, child: &Child) -> io::Result<()> {
        let pid = child.id() as i32;
        let start = start_time(pid).unwrap_or(0);
        self.file.set_len(0)?;
        self.file
            .write_all_at(format!("{pid} {start}").as_bytes(), 0)
    }

    /// 記録されたプロセスグループ(自分が起動したものとは限らない)を返す。
    fn recorded_group(&self) -> Option<i32> {
        let mut buf = [0u8; 64];
        let n = self.file.read_at(&mut buf, 0).ok()?;
        let text = std::str::from_utf8(&buf[..n]).ok()?;
        let mut it = text.split_whitespace();
        let pid: i32 = it.next()?.parse().ok()?;
        let start: u64 = it.next()?.parse().ok()?;
        // 起動時刻が一致しなければ、PID が別のプロセスに再利用されている。
        if pid <= 1 || start == 0 || start_time(pid) != Some(start) {
            return None;
        }
        // 自分のプロセスでなければ止めない(記録が書き換えられていても、他人のプロセスは止めない)。
        let owner = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid();
        (owner == unsafe { libc::geteuid() }).then_some(pid)
    }
}

/// 自分の子の終了を回収する(ゾンビを残さない)。子でなければ何もしない。
fn reap_group(pgid: i32) {
    let mut status = 0;
    while unsafe { libc::waitpid(-pgid, &mut status, libc::WNOHANG) } > 0 {}
}

fn group_gone(pgid: i32) -> bool {
    reap_group(pgid);
    let rc = unsafe { libc::killpg(pgid, 0) };
    rc != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

impl Drop for EngineJob {
    fn drop(&mut self) {
        let fd = self.file.as_raw_fd();
        unsafe { libc::flock(fd, libc::LOCK_UN) };
        // 排他ロックが取れたら、他に利用者はいない。
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return;
        }
        if let Some(pgid) = self.recorded_group() {
            unsafe { libc::killpg(pgid, libc::SIGTERM) };
            let mut waited = Duration::ZERO;
            while waited < TERM_GRACE && !group_gone(pgid) {
                std::thread::sleep(POLL);
                waited += POLL;
            }
            if !group_gone(pgid) {
                unsafe { libc::killpg(pgid, libc::SIGKILL) };
                std::thread::sleep(POLL);
                reap_group(pgid);
            }
        }
        let _ = self.file.set_len(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    fn unique_job_name(tag: &str) -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        format!(
            "Local\\s2v_test_{}_{}_{}",
            tag,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// `sh -c script` を新しいプロセスグループで起動する。
    fn spawn_group(script: &str) -> Child {
        Command::new("sh")
            .args(["-c", script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap()
    }

    /// ゾンビ(終了済みで回収待ち)も「いない」とみなす。
    fn process_gone(pid: i32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => true,
            Ok(s) => s[s.rfind(')').unwrap() + 1..].trim_start().starts_with('Z'),
        }
    }

    fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        for _ in 0..60 {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        cond()
    }

    #[test]
    fn assigned_process_survives_until_last_handle_is_dropped() {
        let name = unique_job_name("shared");
        let child = spawn_group("sleep 60");

        let first = EngineJob::open_or_create(&name).unwrap();
        first.assign(&child).unwrap();
        let second = EngineJob::open_or_create(&name).unwrap();

        // 起動した側が先に抜けても、他の利用者がいる間はエンジンが生きている。
        drop(first);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !process_gone(child.id() as i32),
            "他の利用者が残っている間はエンジンが生き続けること"
        );

        // 起動していない利用者でも、最後なら記録されたグループを終了させる。
        drop(second);
        assert!(
            wait_until(|| process_gone(child.id() as i32)),
            "最後の利用者が抜けた時点でエンジンが終了すること"
        );
    }

    #[test]
    fn dropping_last_handle_terminates_grandchildren_too() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pidfile.display());
        let child = spawn_group(&script);
        assert!(wait_until(|| pidfile.exists()
            && !std::fs::read_to_string(&pidfile)
                .unwrap()
                .trim()
                .is_empty()));
        let grandchild: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!process_gone(grandchild));

        {
            let job = EngineJob::open_or_create(&unique_job_name("grandchild")).unwrap();
            job.assign(&child).unwrap();
        }

        assert!(
            wait_until(|| process_gone(grandchild)),
            "孫プロセスまで終了すること"
        );
    }

    #[test]
    fn stale_record_does_not_kill_unrelated_process() {
        // 記録した PID が別のプロセスに再利用された状況を、起動時刻の食い違いで再現する。
        let name = unique_job_name("stale");
        let mut bystander = spawn_group("sleep 60");
        {
            let job = EngineJob::open_or_create(&name).unwrap();
            let bogus = format!("{} {}", bystander.id(), 1);
            job.file.set_len(0).unwrap();
            job.file.write_all_at(bogus.as_bytes(), 0).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !process_gone(bystander.id() as i32),
            "起動時刻が違う記録では、そのプロセスを止めないこと"
        );
        unsafe { libc::killpg(bystander.id() as i32, libc::SIGKILL) };
        let _ = bystander.wait();
    }

    #[test]
    fn name_with_separators_is_usable() {
        let job = EngineJob::open_or_create("Local\\Script2Voice_Engine_voicevox:50021/x").unwrap();
        assert!(job_path("Local\\Script2Voice_Engine_voicevox:50021/x").exists());
        drop(job);
    }
}
