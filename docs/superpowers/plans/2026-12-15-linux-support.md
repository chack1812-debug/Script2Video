# Linux(Ubuntu)対応 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Script2Video を Ubuntu でビルド・テスト・実行できるようにし、VOICEVOX / XTTS の合成を Linux で動かし、Linux で AivisSpeech の話者を使う台本はエラー終了させる。

**Architecture:** `s2v-engines` の Windows 専用部分(`job.rs`・`lock.rs`・`process.rs` の起動)を `cfg(windows)` / `cfg(unix)` で並べる。Windows の既存コードは動かさない。Unix 版は `flock` と別プロセスグループ(`process_group(0)`)と `killpg` で「最後の利用者がエンジンを止める」挙動を再現する。AivisSpeech の拒否は `s2v-cli` の `build` で行う。

**Tech Stack:** Rust(1.100)、`libc 0.2`(`cfg(unix)` のみ)、tokio、既存の `tempfile`。

**Spec:** `docs/superpowers/specs/2026-12-15-script2video-linux-design.md`(Beads `s2vid-z5t`)

## Global Constraints

- Windows のコードとテストの結果を変えない。Windows 専用の既存テストは `#[cfg(windows)]` を付けて残す。
- Linux の確認環境: WSL Ubuntu。コマンドは `wsl -d Ubuntu -- bash <スクリプト>` で実行する(`$` や `(` を含むコマンドを `bash -lc '…'` に直接渡すと、呼び出し側のシェルに展開されて壊れる。スクリプトファイルにして相対パスで渡す)。
- Linux のビルドには `CARGO_HOME=/home/takanobu/.cargo`(`/opt/cargo` は root 所有)と `CARGO_TARGET_DIR=/home/takanobu/s2v-target`(`/mnt/d` 上に置かない)を指定する。
- ロックファイルは `std::env::temp_dir()` に置き、他のユーザーも開けるよう権限を `0o666` にする。
- エンジンが強制終了で残るのは許容する(次回の実行が「起動済み」として再利用する)。
- 終了コードは `README.md` の定義に従う(出力できない失敗は `2`)。
- コミットとプッシュは、ユーザーの指示があるまでしない(`CLAUDE.md` の保守的プロファイル)。各タスク末尾の「Commit」は、変更ファイルの一覧を報告して指示を待つ、に読み替える。
- メッセージ・ログ・コメントは日本語。

## Review Focus

1. 共有しているエンジンを、先に終了した利用者が止めてしまわないこと(Unix の `LOCK_SH` の保持が、起動していない利用者にも効くこと)。
2. 孫プロセス(`run` が起動する本体)まで、最後の利用者が抜けたときに終了すること。
3. 別のユーザーが作ったロックファイルが開けなくても、続行すること(排他をあきらめて警告)。
4. 台本に `aivis` と `voicevox` が混在していても、Linux では合成を一切始める前に止まり、前回の出力に触れないこと。
5. 実行権限のない `run` や、ディレクトリである `run` を、探索が候補として返さないこと。

---

### Task 1: 起動ロックの Unix 実装

**Files:**
- Modify: `crates/s2v-engines/Cargo.toml`(`[target.'cfg(unix)'.dependencies] libc = "0.2"` を追加)
- Modify: `crates/s2v-engines/src/lock.rs`

**Interfaces:**
- Produces(Unix でも Windows と同じ): `pub(crate) struct EngineStartupLock`、`pub(crate) fn lock_path(key: &str) -> PathBuf`、`pub(crate) fn try_acquire(key: &str) -> io::Result<Option<EngineStartupLock>>`、`pub(crate) async fn acquire(key: &str, timeout: Duration) -> Option<EngineStartupLock>`
- Consumes: なし

- [ ] **Step 1:** `lock.rs` の Windows 専用の `use` と定数(`OpenOptionsExt`、`FILE_SHARE_NONE`、`ERROR_SHARING_VIOLATION`)と `try_acquire` を `#[cfg(windows)]` にする。`lock_path`・`acquire`・既存のテストはそのまま共通(テストは Unix でも通るはず)。
- [ ] **Step 2:** `#[cfg(unix)] pub(crate) fn try_acquire` を実装する。ファイルを `create(true).write(true)` で開き(`0o666`、umask に削られた場合は `set_permissions` で補う)、`libc::flock(fd, LOCK_EX | LOCK_NB)` を呼ぶ。`EWOULDBLOCK` なら `Ok(None)`、それ以外のエラーは `Err`。`EngineStartupLock` は `File` を保持し、drop で閉じて解放する(Windows 版と同じ形)。
- [ ] **Step 3: 確認する。** Windows と Unix の両方で次を実行し、既存の4件(`second_acquire_fails_while_first_is_held`、`lock_is_released_when_guard_is_dropped`、`acquire_gives_up_after_timeout`、`acquire_succeeds_once_the_holder_releases`)が通ることを確認する。まだ Linux ではクレート全体が通らないため、Linux ではこのタスクの検証を Task 3 の後にまとめて行ってよい。
  - Windows: `cargo test -p s2v-engines lock::`
- [ ] **Step 4: テストを足す。** `lock_file_is_world_writable`(Unix のみ): `try_acquire` した後、`lock_path(key)` の権限が `0o666` であること。
- [ ] **Step 5: Commit**(上記の注記どおり、指示があるまで保留)。

### Task 2: 利用者の追跡と終了の Unix 実装(`job.rs`)

**Files:**
- Modify: `crates/s2v-engines/src/job.rs`

**Interfaces:**
- Produces(Unix でも Windows と同じ): `pub(crate) struct EngineJob`、`EngineJob::open_or_create(name: &str) -> io::Result<Self>`、`EngineJob::assign(&self, child: &Child) -> io::Result<()>`、`Drop`。`resume_suspended_process` は Windows のみ(Unix には無い)。
- Consumes: なし

- [ ] **Step 1:** 既存の `job.rs` 全体(`use` からテストまで)を `#[cfg(windows)] mod imp { … }` に入れて `pub(crate) use imp::*;`、にするか、ファイルを `job/windows.rs`・`job/unix.rs` に分ける(後者を推奨。`job.rs` は `mod` と `pub(crate) use` だけにする)。Windows の中身は変えない。
- [ ] **Step 2: 失敗するテストを書く**(`job/unix.rs` の `#[cfg(test)]`、ダミーは `sh -c 'sleep 60'` を `process_group(0)` で起動):
  - `assigned_process_survives_until_last_handle_is_dropped`: 同名で2つ開き、1つ目に `assign`、1つ目を drop しても `try_wait()` が `None` のまま。2つ目を drop すると約 0.5 秒以内に終了する。
  - `dropping_job_terminates_assigned_process_group`: `sh -c 'sleep 60 & wait'` のように孫を持つプロセスを `assign` し、drop すると孫の PID も存在しなくなる(`kill(pid, 0)` が `ESRCH`)。
  - `non_spawning_user_does_not_kill_engine_on_drop`: 起動側が `assign` した後、`assign` していない2つ目のハンドルを開いて drop しても、エンジンが生きている。2つ目が最後の利用者になった場合(起動側を先に drop)は、ファイルに記録された PGID を読んで終了させる。
  - 名前の `\` や `:` を含む `name`(例: `Local\Script2Voice_Engine_voicevox_50021`)でも開ける。
- [ ] **Step 3: 失敗を確認する。** Run: `cargo test -p s2v-engines job::`(Linux)。Expected: コンパイルエラーまたは FAIL。
- [ ] **Step 4: 実装する。** `open_or_create`: 名前の英数字以外を `_` に潰した `script2voice_job_{名前}.lock` を `temp_dir()` に `0o666` で作り、`flock(LOCK_SH)` を取る(ブロックしない。`LOCK_SH` は共有なので常に取れる。起動時に別の利用者が `LOCK_EX` で終了判定中なら `LOCK_SH` はそれが終わるまで待たされうるため、`LOCK_NB` を付けずに取る)。`assign`: ファイルを切り詰めて `child.id()`(= `process_group(0)` で起動したので PGID と同じ)を10進で書く。`Drop`: 自分の `LOCK_SH` を外し、`LOCK_EX | LOCK_NB` を試す。取れたら自分が最後の利用者なので、ファイルの PID を読み、あれば `killpg(pgid, SIGTERM)`、約1秒後も残っていれば `SIGKILL`。読めない・0・自分自身のグループなら何もしない。
- [ ] **Step 5: 通ることを確認する。** Run: `cargo test -p s2v-engines job::`。Expected: PASS(Windows では既存の2件が引き続き PASS)。
- [ ] **Step 6: Commit**(保留)。

### Task 3: 起動処理(`process.rs`)の Unix 対応とテストの振り分け

**Files:**
- Modify: `crates/s2v-engines/src/process.rs`
- Modify: `crates/s2v-engines/src/lib.rs`(`mod job;` の扱いが変わる場合のみ)

**Interfaces:**
- Consumes: Task 1 の `lock::acquire`、Task 2 の `EngineJob`
- Produces: Unix でも `ensure_running`・`terminate_process`・`engine_resource_key` が同じシグネチャで使える。

- [ ] **Step 1:** `process.rs` の `use std::os::windows::process::CommandExt;` と `use crate::job::{resume_suspended_process, EngineJob};` を `cfg` で分ける。`spawn_into_job` を `#[cfg(windows)]`(現状のまま)と `#[cfg(unix)]` に分ける。Unix 版は `Command::new(path).args(args)`、標準出力・エラーは `Stdio::null()`、`std::os::unix::process::CommandExt::process_group(0)` で起動し、`job.assign(&child)` を呼ぶ(失敗したら警告して `assigned = false`)。エラーメッセージ(実行ファイルが見つからない、起動に失敗)は Windows 版と同じ文言にする。`before_assign` の引数も同じ形で残す。
- [ ] **Step 2:** 既存テストの Windows 専用のもの(`.cmd`・`cmd`・`ping` を使う、約 197〜670 行のうち `engine_resource_key` 系の3件を除く全て)に `#[cfg(windows)]` を付ける。付けた後、Windows でテスト数が変わらないこと(`cargo test -p s2v-engines` の件数が前と同じ)を確認する。
- [ ] **Step 3: Unix 版のテストを書く**(`#[cfg(all(test, unix))] mod unix_tests`)。ダミーのエンジンは `tempfile` のフォルダに書いた `#!/bin/sh` のスクリプト(`0o755`)にする。
  - `releasing_last_reference_kills_grandchild_processes`: ランチャーが起動直後に `launcher_marker.txt` を作り、孫のシェルを `&` で起動して `grandchild_log.txt` に追記し続ける。`ensure_running` が成功した後に `terminate_process` を呼び、少し待って、ログがそれ以上増えない。
  - `second_user_reuses_running_engine_and_survives_first_user_exit`: 1つ目が起動、2つ目は `is_alive` が真なので起動しない。1つ目を終了させても孫は生き続け、2つ目を終了させると止まる。
  - `spawn_failure_reports_missing_executable`: 存在しないパスで `ensure_running` が「実行ファイルが見つかりません」を含むエラーを返す。
  - `startup_lock_is_released_after_ensure_running_returns`: 返った後、同じキーで `lock::try_acquire` が取れる。
  - `concurrent_ensure_running_spawns_only_once`: 同じキーで2つ同時に呼んでも、起動マーカーに書かれた起動回数が1回。
- [ ] **Step 4: 失敗を確認し、実装し、通す。** Run(Linux): `cargo test -p s2v-engines`。Expected: すべて PASS。Run(Windows): `cargo test -p s2v-engines`。Expected: 変更前と同じ件数が PASS(`s2vid-n6i` の既知の失敗は `s2v-core` のもので、ここには出ない)。
- [ ] **Step 5: Commit**(保留)。

### Task 4: VOICEVOX の探索(`discover.rs`)の Linux 対応

**Files:**
- Modify: `crates/s2v-engines/src/discover.rs`

**Interfaces:**
- Consumes: なし
- Produces: `candidate_paths(engine: KnownEngine, env: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf>` のシグネチャは変えない。Linux では、`HOME` を `env("HOME")` から読んで次の順で返す。

- [ ] **Step 1: 失敗するテストを書く**(Unix のみ。`env` を差し替え、`is_file` は `resolve_exe_path` の注入を使う):
  - `linux_voicevox_candidates_in_priority_order`: `HOME=/home/u` のとき、`/home/u/.local/share/voicevox-engine/run`、`/opt/voicevox_engine/run`、`/opt/voicevox-engine/run` の順。
  - `linux_aivis_has_no_candidates`: `KnownEngine::Aivis` は空。
  - `linux_candidate_must_be_executable_file`: 実行権限がないファイル、ディレクトリは、実在の `resolve_installed_exe_path` では選ばれない(`tempfile` で作った実ファイルで確認する)。
  - `linux_bare_command_run_is_not_searched_in_path`: `configured = None` のとき、PATH 上の `run` は候補にしない。
- [ ] **Step 2:** Windows の候補・テストを `#[cfg(windows)]` にして残す。`command_in_path` の PATHEXT 処理は、Unix では PATHEXT を見ない(拡張子なしのみ)。`is_file` の既定を、Unix では「ファイルかつ実行権限あり」を返す関数にする(`std::os::unix::fs::PermissionsExt`)。
- [ ] **Step 3: 実装して通す。** Run: `cargo test -p s2v-engines discover::`。Expected: Linux・Windows ともに PASS。
- [ ] **Step 4: Commit**(保留)。

### Task 5: Linux では AivisSpeech の話者を使う台本を拒否する

**Files:**
- Modify: `crates/s2v-cli/src/build.rs`(合成の前、`synthesize_lines` またはその呼び出し側。出力を始める前に判明する失敗の扱いに合わせる)
- Test: `crates/s2v-cli/tests/build_golden.rs`(既存の統合テストの様式に合わせる)

**Interfaces:**
- Consumes: 台詞の `ScriptItem::Speech { synth: Some(spec), .. }` の `spec.engine`(`"aivis"`)
- Produces: Linux で `aivis` の話者があれば、`anyhow` のエラーで終了コード 2。メッセージは「Linux 版は AivisSpeech に対応していません」を含み、話者名と台詞の行を示す。

- [ ] **Step 1: 失敗するテストを書く**(`#[cfg(not(windows))]`): `aivis` の話者を `@cast` に書いた台本で `build` を実行すると、終了コード 2、標準エラーに上のメッセージ、`full_dialogue.wav`・`timeline/` などが作られない、前回の出力があれば消えない。`voicevox` だけの台本では、このエラーが出ない(合成は接続できずに別の理由で失敗してよい。エラー文言が出ないことだけを確認する)。`aivis` と `voicevox` が混在する台本でも、合成の前に止まる。
- [ ] **Step 2: 失敗を確認する。** Run(Linux): `cargo test -p s2v-cli --test build_golden aivis`。Expected: FAIL。
- [ ] **Step 3: 実装する。** 構文エラー・設定値の検査と同じ段階(出力を始める前)で、`#[cfg(not(windows))]` の検査関数を呼ぶ。`s2v-engines` や `s2v-core` の検証(`validate.rs`)には入れない(`validate.rs` は台本の検査で、OS に依存させない)。
- [ ] **Step 4: 通ることを確認する。** Run: 上と同じ。Expected: PASS。Windows では、このテストが除外され、他のテストの結果が変わらない。
- [ ] **Step 5: Commit**(保留)。

### Task 6: ワークスペース全体の Linux 確認・実機確認・文書

**Files:**
- Modify: ここまでで通らなかった Linux のテスト(原因ごとに最小の修正。`#[cfg(windows)]` で除外するか、Unix 側の分岐を足す)
- Modify: `README.md`、`docs/Operating Manual.html`(Linux のインストールと対応状況)、`config.toml`(`[voicevox]` と `[xtts]` の例)

**Interfaces:** なし。

- [ ] **Step 1:** Run(Linux): `cargo build --release` と `cargo test --workspace`。通らないテストを一覧にし、Windows 専用(シンボリックリンクの作成方法の違い、`.cmd` など)なのか、Unix の本物の不具合なのかを分ける。本物の不具合は、このタスクの範囲を超える場合は Beads に別途起票する。
- [ ] **Step 2:** 通らない原因がテスト側の前提(Windows のシンボリックリンク権限など)だけなら、`cfg` で分ける。`s2vid-n6i`(既知)は触らない。
- [ ] **Step 3: 実機確認。** `~/.local/share/voicevox-engine/run` が入っている WSL で、`sample/` の台本に合成役を足した最小の台本を `build` する。確認する点: エンジンが自動で見つかる(`Process.log` の「自動検出」)、`/version` に応答して合成が進む、`build` の終了でエンジンのプロセスが残らない(`pgrep -fa voicevox-engine`)、2つ目の `build` を同時に走らせてもエンジンは1つだけ起動する。
- [ ] **Step 4: 文書を書く。** Linux で使うために入れるもの(`ffmpeg`、`libssl-dev`・`pkg-config`(ビルド時)、Rust)、VOICEVOX の置き場所と探索順、XTTS は `exe_path`・`args` の指定が必要でボイスクローン専用であること、AivisSpeech は Linux では使えないこと、エンジンが強制終了で残りうること(次回の実行で再利用される)。
- [ ] **Step 5: Windows で `cargo test --workspace` を実行し**、変更前と結果が変わらないことを確認する。
- [ ] **Step 6: Beads を更新する**(`s2vid-z5t` を、完了条件を満たしたら閉じる。満たさない項目は別 issue にする)。コミットは指示を待つ。

---

## Self-Review

- **Spec coverage:** ゴール1(ビルド・テスト)=Task 3・6、2(VOICEVOX 探索・起動)=Task 4・3・6、3(XTTS)=Task 3 の共通起動と Task 6 の文書、4(aivis)=Task 5、5(Windows 不変)=各タスクの Windows 確認。ノンゴールの強制終了の保証は含めていない。
- **Type consistency:** `EngineJob::{open_or_create, assign}`、`lock::{try_acquire, acquire, lock_path}`、`spawn_into_job(name, path, args, job, before_assign) -> Result<(Child, bool)>` は両 OS で同じ。
- **既知の許容:** 最後の利用者が `killpg` する瞬間に、別のプロセスが「起動済み」と判断して使い始める競合は、`ensure_running` の起動ロックの外で起きうる。そのとき後者の合成は接続エラーになり、再実行で復旧する(強制終了時の残留と同じ扱い)。
