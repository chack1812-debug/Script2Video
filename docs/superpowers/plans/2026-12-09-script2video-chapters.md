# チャプター(#chapter)実装計画

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 台本の `#chapter 題名`(と `chapter_auto` による各 `#paragraph` の自動チャプター)から、`render` が `output.mp4` へのチャプター埋め込みと `output.chapters.txt`(YouTube 概要欄用)を作る。

**Architecture:** `#chapter` は `#note` と同じ流れ(parser → placement → visual_timeline)で時刻を決め、`timeline.json` の任意の最上位 `chapters` に書く(`render` は `timeline.json` から動くため)。`render` は `s2v-timeline` の新モジュール `chapters` で一覧を解決し(`#chapter` があればそれ、無く `chapter_auto` なら各シーン)、ffmetadata と YouTube テキストへ変換する。

**Tech Stack:** Rust(workspace `crates/`)、ffmpeg / ffprobe(`-map_chapters`、`-show_chapters`)。

**Spec:** `docs/superpowers/specs/2026-12-09-script2video-chapters-design.md`

> **設計メモからの訂正(承認済みの方針は変えない):** 設計メモ §2 の非目標「`timeline.json` へのチャプター出力」は誤り。`render` は `timeline.json` だけを読むので、`#chapter` の位置は `timeline.json` に載せる必要がある。ただし `#chapter` が無い台本では `chapters` キーを出さない(従来と同じ出力)。`schema_version` は 3 のまま(`transition` と同じ、省略できる項目の追加)。

## Global Constraints

- `#chapter` が無く `chapter_auto = false`(既定)の台本は、`timeline.json`・`output.mp4` が従来と同じ(チャプター無し、`output.chapters.txt` も作らない)。
- `[render] chapter_auto = false` が既定。`#chapter` が 1 つでもあれば常にそれだけを使い、混在させない。
- `#chapter` に ID は付けない(`number` は書き換えない)。題名が空ならエラー。
- テキスト書式: `m:ss 題名`、1 時間以上は `h:mm:ss`。1 行 1 チャプター。秒は切り捨て。
- YouTube の条件の警告(エラーにしない): 先頭が 0:00 でない / 3 つ未満 / 10 秒未満のチャプターがある。0:00 の自動補完はしない。
- `output.mp4` と `output.chapters.txt` は、`render` が失敗したとき変えない。映像・音声は再エンコードしない(`-c copy` のまま)。
- 台本・設定の不正はエラー、黙って無視しない。ユーザー向けメッセージは日本語。
- コミット・push は、ユーザーの許可があるときだけ行う(`CLAUDE.md` の Conservative 方針)。各タスクの最後は「変更ファイルと検証結果の報告」で止める。作業の起票・クローズは `bd` で行う。
- バージョンは 0.2.23(`git show --stat 9004a88` と同じ箇所を更新する)。

## Review Focus

- `#chapter` が最初の `#paragraph` より前にある → 暗黙のシーン `S00` に属し、時刻は 0(または現在位置)。落ちない。
- 題名に `=` `;` `#` `\` を含む → ffmetadata でエスケープされ、埋め込み後の題名が元と一致する。
- チャプターの開始が動画の長さ以上 → ffmetadata が壊れる(START ≥ END)ので、警告して落とす。
- 同じ時刻(ミリ秒)に 2 つ → 先のものを残し、後のものを警告して落とす。
- 1 時間以上の動画 → `1:02:03` 形式。
- `#chapter` の無い既存の台本 → `timeline.json` に `chapters` キーが出ない(golden テストが従来どおり通る)。`chapters` の無い古い `timeline.json` も読める。
- `chapter_auto = true` で名称の無いシーン → 題名がシーン番号(`S02`)。

---

## ファイル構成

| ファイル | 役割 |
|---|---|
| `crates/s2v-core/src/types.rs`, `parser.rs` | `ScriptCommand::Chapter`、`#chapter` の読み取り |
| `crates/s2v-core/src/placement.rs`, `visual_timeline.rs` | `PlacedChapter`、`ChapterSpan`(ミリ秒の時刻) |
| `crates/s2v-timeline/src/lib.rs`, `validate.rs` | `Timeline.chapters`、`ChapterEntry`、検証 |
| `crates/s2v-export/src/timeline_json.rs` | `timeline.json` への書き出し |
| `crates/s2v-timeline/src/chapters.rs`(新規) | 一覧の解決・テキスト・ffmetadata・警告 |
| `crates/s2v-core/src/config.rs`, `config.toml` | `chapter_auto` |
| `crates/s2v-video/src/ffmpeg.rs`, `probe.rs` | `mux_args` の拡張、埋め込みの検証 |
| `crates/s2v-cli/src/render.rs` | 組み立てと置き換え |
| `台本仕様.md`, `README.md`, `docs/Operating Manual.html`, `sample/` | 文書とサンプル |

---

### Task 1: `#chapter` の読み取りと時刻の決定(s2v-core)

**Files:**
- Modify: `crates/s2v-core/src/types.rs`(`ScriptCommand`)、`parser.rs`(`#note` の分岐の近く、`parse_note` を手本に)、`placement.rs`(`OpenScene`・`PlacedScene`・`ScriptCommand::Note` の処理の近く)、`visual_timeline.rs`
- Modify(コンパイラが示す網羅漏れ): `validate.rs`、`script_html.rs`、`numbering.rs` ほか `ScriptCommand` の `match`

**Interfaces:**
- Produces:
  - `ScriptCommand::Chapter { title: String, line_no: usize }`
  - `pub struct PlacedChapter { pub at: i64 /*サンプル*/, pub title: String }`、`PlacedScene.chapters: Vec<PlacedChapter>`
  - `pub struct ChapterSpan { pub title: String, pub start_ms: i64 }`、`SceneSpans.chapters: Vec<ChapterSpan>`(開始はそのシーンの範囲に `clamp`、`floor_ms` で変換。`notes` と同じ)

- [ ] **Step 1: 失敗するテストを書く**(各ファイルの既存 `tests` モジュールに追加)
  - parser: `parse_script("#chapter 港の朝\n")` が `Chapter { title == "港の朝", .. }` を 1 つ返す。`"#chapter\n"`・`"#chapter   \n"` はエラー(メッセージに「題名」を含む)。`"#chapter[C01] x\n"` は未知のコマンドとして扱われる(既存の `#note[回想]` のテストに倣う)。
  - placement: 台詞 2 つの間に `#chapter` を置いた台本で、`PlacedScene.chapters[0].at` が 2 つ目の台詞の開始サンプルに等しい。最初の `#paragraph` より前の `#chapter` は S00 の `chapters` に入る(`#note` の同種テストに倣う)。
  - visual_timeline: `scene(...)` ヘルパで `chapters` を渡し、`layout_visuals` の `SceneSpans.chapters[0].start_ms` が期待のミリ秒になり、シーンの範囲の外はクランプされる。

- [ ] **Step 2: 失敗を確かめる**
  Run: `cargo test -p s2v-core chapter`
  Expected: FAIL(コンパイルエラーまたは未定義)

- [ ] **Step 3: 実装する**
  - `parser.rs`: `fn parse_chapter(&mut self, arg: &str, line_no: usize) -> Option<ScriptItem>`。`return match cmd` に `"chapter"` の腕を足す(ID の書式は無いので `strip_prefix` の分岐は不要)。空の題名は `self.error(line_no, "#chapter の題名がありません")`。
  - `placement.rs`: `ScriptCommand::Note` と同じく、シーンが開いていなければ暗黙の S00 を開き、`cursor` を `at` にして `OpenScene.chapters` へ積む。`PlacedScene` の組み立て(549 行付近)と、`PlacedScene {` を直接書いているテスト(`visual_timeline.rs`・`s2v-export/src/timeline_json.rs`)へ `chapters` を足す。
  - `visual_timeline.rs`: `notes` と同じ `clamp` で `ChapterSpan` を作る。長さの概念は無い(警告も出さない)。
  - 網羅漏れの `match` は、番号付けなど対象外の箇所では何もしない腕を足す。`script_html.rs` は `#chapter` を表示しなくてよい(出すなら題名の行 1 つ。実装者の判断)。

- [ ] **Step 4: 通ることを確かめる**
  Run: `cargo test -p s2v-core`
  Expected: PASS(既存のテストも含む)

- [ ] **Step 5: 報告**: 変更ファイルとテスト結果を報告して止める。

---

### Task 2: `timeline.json` への `chapters`

**Files:**
- Modify: `crates/s2v-timeline/src/lib.rs`(`Timeline`、`ChapterEntry`)、`validate.rs`、`crates/s2v-export/src/timeline_json.rs`(`build_timeline`、29 行付近の `notes` 変換の近く)
- Modify(コンパイラが示す): `Timeline { .. }` を直接書いているテスト・コード

**Interfaces:**
- Consumes: Task 1 の `SceneSpans.chapters`
- Produces: `pub struct ChapterEntry { pub title: String, pub start_ms: i64 }`、`Timeline.chapters: Vec<ChapterEntry>`(`#[serde(default, skip_serializing_if = "Vec::is_empty")]`。シーン順・開始時刻の昇順に並べる)

- [ ] **Step 1: 失敗するテストを書く**
  - export: `#chapter` を 2 つ含む台本の `timeline_value(..)["chapters"]` が `[{"title":"…","start_ms":0},{"title":"…","start_ms":1500}]`。`#chapter` の無い台本の出力に `"chapters"` キーが**無い**。
  - timeline の読み込み: `chapters` の無い JSON が読める(`chapters` が空)。
  - validate: `start_ms` が負・動画の長さ超過・昇順でない・題名が空、のそれぞれでエラー(メッセージに「chapters」を含む)。`start_ms == duration_ms` は許す(落とすのは Task 3 の警告の仕事)。

- [ ] **Step 2: 失敗を確かめる**
  Run: `cargo test -p s2v-timeline -p s2v-export chapter`
  Expected: FAIL

- [ ] **Step 3: 実装する**
  `build_timeline` で、`layout_visuals` の結果から各シーンの `chapters` を順に集めて `ChapterEntry` にし、開始時刻で安定ソートする。検証は `validate.rs` の既存の書き方に合わせる。`schema_version` は変えない。

- [ ] **Step 4: 通ることを確かめる**
  Run: `cargo test -p s2v-timeline -p s2v-export -p s2v-cli --test build_golden`
  Expected: PASS(golden が従来と同じ=アンチゴールの回帰)

- [ ] **Step 5: 報告**

---

### Task 3: 一覧の解決・テキスト・ffmetadata・警告、`chapter_auto`

**Files:**
- Create: `crates/s2v-timeline/src/chapters.rs`(`lib.rs` で `pub mod chapters;`)
- Modify: `crates/s2v-core/src/config.rs`(`RenderConfig` と `Default`)、`config.toml`

**Interfaces:**
- Consumes: `Timeline`、`SceneEntry { id, name, start_ms }`、`Timeline.chapters`
- Produces(すべて `s2v_timeline::chapters`):
  - `pub struct Chapter { pub start_ms: i64, pub title: String }`
  - `pub fn resolve_chapters(tl: &Timeline, auto: bool) -> (Vec<Chapter>, Vec<String>)` — 返り値は(一覧, 警告)。`tl.chapters` が空でなければそれを使い、空で `auto` ならシーンごと(題名は `name`、無ければ `id`)、どちらでもなければ空。開始が `tl.duration_ms` 以上のものは警告して落とす。同じ開始時刻は先を残して警告し、後を落とす。
  - `pub fn youtube_text(chapters: &[Chapter]) -> String` — `m:ss 題名` を 1 行ずつ、各行は改行で終わる。
  - `pub fn ffmetadata(chapters: &[Chapter], duration_ms: i64) -> String` — `;FFMETADATA1` の後に `[CHAPTER]` / `TIMEBASE=1/1000` / `START` / `END`(次の開始、最後は `duration_ms`)/ `title=`。題名の `=` `;` `#` `\` と改行は `\` でエスケープする。
  - `pub fn youtube_warnings(chapters: &[Chapter], duration_ms: i64) -> Vec<String>` — 設計メモ 4.4 の 3 条件。空の一覧には何も出さない。
- `RenderConfig.chapter_auto: bool`(既定 false)

- [ ] **Step 1: 失敗するテストを書く**(`chapters.rs` の `tests`)
  - `youtube_text`: `[0,"始まり"],[65_000,"港"],[3_723_000,"終わり"]` → `"0:00 始まり\n1:05 港\n1:02:03 終わり\n"`(`h:mm:ss` にするかは行ごとの開始時刻が 1 時間以上かで決める)。999ms は秒を切り捨てて `0:00`。
  - `ffmetadata`: 題名 `a=b;c#d\e` が `title=a\=b\;c\#d\\e` になる。END が次の START、最後が `duration_ms`。
  - `resolve_chapters`: (a) `tl.chapters` あり・auto=true → `tl.chapters` だけ。(b) なし・auto=true・名称なしシーン `S02` → 題名 `S02`。(c) なし・auto=false → 空。(d) 開始 == `duration_ms` → 落として警告。(e) 同時刻 2 つ → 先を残して警告。
  - `youtube_warnings`: 先頭が 0 でない、2 つだけ、9 秒のチャプターを含む、のそれぞれで警告が出る。条件を満たす一覧では空。
  - config: `chapter_auto` を書かない `config.toml` で `false`。`chapter_auto = true` を読める。

- [ ] **Step 2: 失敗を確かめる**
  Run: `cargo test -p s2v-timeline chapters; cargo test -p s2v-core chapter_auto`
  Expected: FAIL

- [ ] **Step 3: 実装する**
  上記のシグネチャどおり。`config.toml` の `[render]` に `chapter_auto = false  # true で、#chapter が無い台本は各 #paragraph をチャプターにする` を足す。

- [ ] **Step 4: 通ることを確かめる**
  Run: `cargo test -p s2v-timeline -p s2v-core`
  Expected: PASS

- [ ] **Step 5: 報告**

---

### Task 4: `render` への組み込み

**Files:**
- Modify: `crates/s2v-video/src/ffmpeg.rs`(`mux_args`)、`crates/s2v-video/src/probe.rs`、`crates/s2v-cli/src/render.rs`(`render_main` の多重化〜置き換えの段、`commit_output`)
- Test: `crates/s2v-cli/tests/render_ffmpeg.rs`(既存の ffmpeg を使う統合テストの流儀・実行条件に合わせる)

**Interfaces:**
- Consumes: Task 3 の `resolve_chapters` / `youtube_text` / `ffmetadata` / `youtube_warnings`、`cfg.chapter_auto`
- Produces:
  - `pub fn mux_args(video: &str, wav: &str, out: &str, audio_bitrate: &str, chapters_meta: Option<&str>) -> Vec<String>` — `Some` のとき 3 つ目の入力として ffmetadata を足し、`-map_metadata 2 -map_chapters 2` を付ける。`None` のときは**従来と完全に同じ引数列**。
  - `pub fn chapters_probe_args(file: &str) -> Vec<String>`(`ffprobe -show_chapters -of json`)と `pub fn check_chapters(probe_json: &str, expected: &[(i64 /*start_ms*/, String)]) -> Vec<String>`(個数・開始時刻・題名が一致しなければエラー文を返す)。`probe.rs` の既存の検査関数の書き方に合わせる。

- [ ] **Step 1: 失敗するテストを書く**
  - `mux_args`: `None` の出力が、変更前のスナップショット(既存テストの期待値)と同じ。`Some("chapters.ffmeta")` で `-map_chapters` を含み、入力が 3 つ。
  - `check_chapters`: 一致する JSON で空、題名違い・個数違い・開始違いでエラー。
  - 統合(ffmpeg がある環境): `#chapter` 2 つの台本を `render` し、`output.chapters.txt` の内容が期待どおりで、`ffprobe` のチャプターが一致する。`#chapter` の無い台本では `output.chapters.txt` が作られず、`output.mp4` にチャプターが無い。
  - 統合: 出力の検証に失敗する状況(既存のテストの作り方に倣う)では、既存の `output.mp4`・`output.chapters.txt` が変わらない。

- [ ] **Step 2: 失敗を確かめる**
  Run: `cargo test -p s2v-video -p s2v-cli chapter`
  Expected: FAIL

- [ ] **Step 3: 実装する**
  1. `render_main` で `tl` を得た直後に `resolve_chapters(&tl, cfg.chapter_auto)` を呼び、警告と `youtube_warnings` を `log.warn` で出す。
  2. 一覧が空でなければ `seg/chapters.ffmeta` を書き、多重化の `mux_args` に渡す(空なら `None`)。
  3. 出力の検証の段で、一覧が空でなければ `output.tmp.mp4` に `check_chapters` を掛け、`errs` に足す。
  4. `output.chapters.txt` は、検証が通った後、`output.chapters.txt.tmp`(出力フォルダ内)へ書き、`commit_output` の直前に名前を付け替える。`output.mp4` の置き換えが最後になる順序を保ち、「置き換えの後に失敗しうる処理を置かない」という既存の規則を守る。一覧が空のときは何もしない(古い `output.chapters.txt` が残っていても触らない)。
  5. 成功のログに、チャプターの数と `output.chapters.txt` を書き出した旨を足す。

- [ ] **Step 4: 通ることを確かめる**
  Run: `cargo test -p s2v-video -p s2v-cli`
  Expected: PASS(既存の `render_ffmpeg`・`build_golden` を含む)

- [ ] **Step 5: 実機確認**
  `sample/` に `#chapter` を 2〜3 つ入れた台本(Task 5 で整える)を `render` し、`ffprobe -show_chapters output.mp4` と `output.chapters.txt` を目で確かめる。結果を報告に書く。

---

### Task 5: 文書・サンプル・バージョン

**Files:**
- Modify: `台本仕様.md`(§2.8 の近くに `#chapter` と、コマンド一覧の表への 1 行、§2.14 付近の「`render` の出力」)、`README.md`、`docs/Operating Manual.html`、`sample/` の台本、`Cargo.toml` ほかバージョンの箇所

- [ ] **Step 1:** `台本仕様.md` に次を書く: `#chapter 題名` の書式と時刻の決まり方、題名は必須でエラーになること、`[render] chapter_auto`、出力 2 種、YouTube の条件と警告、`#chapter` と自動の併用規則(`#chapter` が優先)。
- [ ] **Step 2:** `README.md`・取扱説明書に、チャプターの使い方と `output.chapters.txt` の貼り方を足す。
- [ ] **Step 3:** `sample/` の台本に `#chapter` を足す(あるいは別サンプルを作る)。
- [ ] **Step 4:** バージョンを 0.2.23 にする(`git show --stat 9004a88` で更新箇所を確かめる)。
- [ ] **Step 5: 全体の検証**
  Run: `cargo test --workspace; cargo clippy --workspace -- -D warnings`
  Expected: すべて PASS(`s2vid-n6i` の既知の失敗テストがあれば、それ以外が通ることを確かめて報告する)
- [ ] **Step 6: 報告**: 変更ファイル、検証結果、`bd` のクローズ案を報告して止める(コミットは許可があるとき)。

---

## 自己点検(設計メモとの対応)

- 4.1 台本 → Task 1 / 4.2 設定 → Task 3 / 4.3 出力・検証・置き換え → Task 4 / 4.4 警告 → Task 3・4 / アンチゴール(従来の出力が変わらない)→ Task 2 の golden、Task 4 の統合テスト / 失敗時に片方だけ変わらない → Task 4。
- 設計メモとの差: `timeline.json` に `chapters` を載せる(冒頭の訂正)。
- 型の一致: `ChapterSpan`(core)→ `ChapterEntry`(timeline)→ `Chapter`(chapters.rs)。いずれも `title` と `start_ms`。
