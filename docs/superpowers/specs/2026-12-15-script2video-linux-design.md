# Script2Video Linux(Ubuntu)対応 設計

Beads: `s2vid-z5t`

## 目的

Script2Video を Ubuntu(WSL2 を含む)でビルド・実行できるようにする。台本→音声・字幕・タイムライン・動画の経路に加え、合成音声(VOICEVOX / XTTS)の取り込みも Linux で動かす。

## 現状(調査結果)

- Linux でビルドが通らないのは `s2v-engines` だけ(11 エラー)。Windows 専用の API を `cfg` で分けていないため。
  - `job.rs`: Job Object(`KILL_ON_JOB_CLOSE`)とサスペンド起動したプロセスの再開
  - `lock.rs`: `share_mode(0)` によるプロセス間の起動ロック
  - `process.rs`: `CREATE_SUSPENDED` での起動
- `s2v-bubbles`・`s2v-cli`(`work.rs`)・`s2v-render` の Windows 専用コードは、すでに `cfg(windows)` / `cfg(not(windows))` で分かれている。
- `discover.rs` は `run.exe` と Windows の環境変数(`APPDATA` など)を前提にしている。
- `reqwest` の既定(native-tls)が Linux では OpenSSL を要る。`libssl-dev` と `pkg-config` を入れれば通る(環境側の対処。依存の変更は本件に含めない)。

## ゴール

1. Ubuntu で `cargo build --release` と `cargo test --workspace` が通る。
2. VOICEVOX ENGINE が Linux にインストールされていれば、自動で探して起動し、合成音声を `build` に載せられる。
3. XTTS を、`exe_path` と `args` の指定で Linux でも起動できる。
4. Linux で AivisSpeech の話者(`aivis`)を使う台本は、エラー終了する。
5. Windows の動作と既存テストの結果を変えない。

## ノンゴール

- AivisSpeech の Linux 対応。
- `reqwest` の rustls への切り替え(別タスク)。
- 強制終了(`kill -9` など)でもエンジンを必ず止める仕組み(監視用の常駐プロセスなど)。
- macOS 対応。

## アンチゴール

- Windows のコードを書き換えて、Windows のテストが変わること。
- 子プロセスの管理を、不要に新しい抽象(trait)へ作り直すこと。

## 方針(案1: `cfg` で OS ごとの実装に分ける)

検討した案:

1. `cfg` で Windows 版と Unix 版を並べる。Windows の既存コードは動かさない。**(採用)**
2. プロセス管理を trait に切り出して両 OS で実装する。きれいだが、動いている Windows のコードに手を入れる割に得が少ない。

### Unix 版の仕様

| 項目 | Windows(現状) | Unix(新規) |
|---|---|---|
| 起動ロック | `share_mode(0)` で開く | ロックファイルを `flock(LOCK_EX \| LOCK_NB)`。プロセスが落ちれば OS が解放 |
| 利用者の追跡 | 名前付き Job のハンドル | 利用者ごとに、別のロックファイルへ `flock(LOCK_SH)` を保持 |
| 起動 | `CREATE_SUSPENDED` → Job 割当 → 再開 | `setsid` で新しいセッション(= 新しいプロセスグループ)として起動 |
| 最後の利用者が抜ける | OS が `KILL_ON_JOB_CLOSE` で子孫ごと終了 | 自分の `LOCK_SH` を外し、`LOCK_EX \| LOCK_NB` が取れれば自分が最後なので、プロセスグループへ `SIGTERM`(猶予後 `SIGKILL`) |
| 強制終了された場合 | OS が止める | エンジンが残る。次回の実行が「すでに起動している」ものとして再利用する(承認済み) |

- ロックファイル名は Windows と同じく `script2voice_engine_{key}.lock` 系で、`std::env::temp_dir()` に置く(利用者の追跡用は別名)。
- 自分が起動していない(既に起動していた)エンジンを使う場合も、`LOCK_SH` を保持する。起動したプロセスが先に終了しても、他の利用者のエンジンを止めないため。
- `libc`(または `rustix`)への依存を `cfg(unix)` で足す。依存の選定はビルダーに任せる(`flock`・`setsid`・`killpg` が使えること)。
- `Child` を `setsid` で起動するには `CommandExt::pre_exec` か `process_group(0)` を使う。ビルダーが選ぶ。

### 探索(`discover.rs`)

- Linux の VOICEVOX は実行ファイル名が `run`(拡張子なし)。
- 探索する場所(優先順):
  1. `~/.local/share/voicevox-engine/run`
  2. `/opt/voicevox_engine/run`
  3. `/opt/voicevox-engine/run`
  4. PATH 上の `run` は対象外(名前が一般的すぎる。誤検出を避ける)
- 実行権限があるファイルだけを候補とする。
- Windows の候補一覧とテストは `cfg(windows)` のまま動かさない。
- `aivis` は Linux では探索しない。

### XTTS

探索はしない。`exe_path` と `args` のまま。起動の仕組みは VOICEVOX と共通。ライセンス上、ボイスクローンの用途でしか使えない点は、利用者向けの文書(README)に書く。

### AivisSpeech のエラー

- Linux では、台本に `aivis` の話者(`@cast` のエンジン指定)があれば、合成の前に終了コード 2 で止める。
- メッセージ: 「Linux 版は AivisSpeech に対応していません(話者: …)」。標準エラーと `Process.log` に出す。
- 「出力を始める前に判明する失敗」と同じ扱いにする。前回の出力には触れない。
- 判定は `s2v-cli` 側(`build.rs` の合成前、台詞の `synth.engine` を見る場所)に置く。`s2v-engines` には入れない。
- Windows では何も変えない。

### テスト

- `job.rs` / `process.rs` / `lock.rs` の既存テストは `cfg(windows)` のまま残す(`.cmd` を使っているため)。
- Unix 版にも同じ観点のテストを足す。ダミーエンジンはシェルスクリプトで書く。
  - 先に終了した利用者が、共有しているエンジンを止めないこと。
  - 最後の利用者が抜けると、子孫プロセスまで終了すること。
  - 2 つ目の起動ロックは、1 つ目が保持中は取れず、解放後に取れること。
  - 強制終了相当(ガードを `forget` するなど)でロックが残らないこと。
- 探索は、環境変数と `is_file` を差し替えて Linux の候補を検証する。
- AivisSpeech のエラーは、`s2v-cli` の統合テストで、終了コード 2 とメッセージを確認する(Linux のみ)。
- 実機確認: インストール済みの VOICEVOX ENGINE(`~/.local/share/voicevox-engine/run`)で `build` を通す。

## ビルダーに任せること

- Unix の依存クレートの選定(`libc` か `rustix` か)。
- `setsid` の実現方法。
- `SIGTERM` から `SIGKILL` までの猶予の長さ。
- `README`・`Operating Manual.html`・`config.toml` に書く Linux 向けの説明の文面。

## 完了の条件

- Ubuntu で `cargo build --release` と `cargo test --workspace` が通る(既存の失敗 `s2vid-n6i` を除く)。
- Windows で `cargo test --workspace` の結果が変わらない。
- VOICEVOX 実機で、合成した音声が `build` の出力に載る。
- 終了コードと `Process.log` の記録を確認する。
