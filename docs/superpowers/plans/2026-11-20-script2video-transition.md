# カット・シーン切替の特殊効果(transition=) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `#cut` / `#paragraph` に `transition=効果 [引数] 時間(ms)` を書いて、`render` が境界の中央を切替の中央にした `xfade` の切替を作る。`config.toml` の `[render] transition` に既定値を置ける。

**Architecture:** 台本 → `s2v-core`(解析・配置) → `timeline.json`(`CutEntry.transition`、台本に書いたときだけ) → `render`(`config.toml` の既定を解決)。`render` は、切替のないカットは今までどおりカットファイルを再エンコードなしで連結し、切替のある境界だけ、`n` コマの切替クリップを別に作って、前後のカット本体をその分だけ短くして並べる(案 A)。`#paragraph` の切替は、そのシーンの先頭カット C01 の `CutEntry` に載せる。

**Tech Stack:** Rust(workspace `crates/*`)、ffmpeg 6 以上(`xfade`、`xfade=custom`)、`cargo test`。

**Spec:** `docs/superpowers/specs/2026-11-20-script2video-transition-design.md`

## Global Constraints

- 台本の書式: `#cut[C02] transition=効果 [引数…] 時間` / `#paragraph[S02] 名称 transition=効果 [引数…] 時間 style=…`。順は「名称、切替、`style=`」。`transition=cut` は時間を書かない。
- 時間はミリ秒の整数、0 以下はエラー。コマ数は `s2v_video::frames::frame(duration_ms, fps)`(0.5 切り上げ)で `n` にする。
- 引数: `#rrggbb`(色。どの効果にも可)、整数(サイズ px。`pixelize` だけ)。同じ種類の引数は 1 つまで。
- 切替区間は `[T − pre, T + post)`、`pre = ⌊n/2⌋`、`post = n − pre`。総尺・音声との同期は変えない。
- 収まらないとき: `h = min(⌊L_prev/2⌋, ⌊L_next/2⌋)`、`pre' = min(pre, h)`、`post' = min(post, h)`、警告。`pre'+post' < 2` ならハードカット + 警告。
- 動画全体の最初のカットの切替指定は、警告して無視する(エラーにしない)。
- `transition=` を書かず config にも既定が無い台本の `output.mp4`・`timeline.json` は今までと同じ。`SCHEMA_VERSION` は 3 のまま。
- 既存のテストは変更せずに通す(構造体リテラルへの `transition: None` の追加は除く)。切替のないカットは再エンコードしない。
- ffmpeg の `xfade` に無い効果は、`output.mp4` を作る前にエラーで止める。
- 回答・コメント・メッセージは日本語。コミットは Human の指示があるまで行わない(Conservative プロファイル)。各タスクの Commit ステップは「`git status` を確認して報告」で止める。
- 完了時にバージョンを `0.2.22` へ上げる(直近のコミット 65e1b9a と同じ箇所)。

## Review Focus

仕様が示すが、どのタスクのテストにも自然には出てこず、使う人が踏みやすい入力・条件。それぞれの対応するテストは、持ち主のタスクに入れてある。

1. 切替の時間より短いカット(特に 1〜3 コマ)が続く。縮めて警告、または 2 コマ未満はハードカット(Task 4)。
2. 最初の `#paragraph` に `transition=` を書く / 最初のカットに config の既定が効きそうに見える。無視して警告、既定は最初の境界に効かない(Task 3・6)。
3. コマ数 0 で `plan_cuts` に落とされたカットに `transition=` がある。落ちたカットの切替は無視して、残った隣同士の境界として扱い、panic しない(Task 6)。
4. 動画素材が短い・ループ指定の有無で、前のカットの延長部分と次のカットの前倒し部分が正しく止まる/ループする(Task 5)。
5. 名称に `transition=` で始まる語を書いた・時間が全角・`transition=fade 500 style=subtitle` の順の入れ替え。エラーか今までどおり名称として読み、黙って落とさない(Task 2)。

---

## File Structure

| ファイル | 役割 |
|---|---|
| `crates/s2v-core/src/transition.rs`(新規) | `TransitionSpec`、`Transition`、行の切替部分の切り出しと解析、効果名の静的一覧 |
| `crates/s2v-core/src/{types,parser,placement,validate,config,lib,visual_timeline}.rs` | 台本コマンドへの載せ方、配置、設定 |
| `crates/s2v-timeline/src/{lib,validate}.rs` | `TransitionEntry`、`CutEntry.transition`、検証 |
| `crates/s2v-export/src/timeline_json.rs` | 配置 → `timeline.json` の変換 |
| `crates/s2v-video/src/transition.rs`(新規) | 切替区間の計画(純粋な計算): `plan_segments`、`window_intervals` |
| `crates/s2v-video/src/xfade.rs`(新規) | `xfade` の引数・式の組み立て、効果一覧の解析、切替クリップの ffmpeg 引数 |
| `crates/s2v-video/src/ffmpeg.rs` | `cut_args` を窓付きに一般化(窓 `[0, n)` なら今までと同じ引数) |
| `crates/s2v-cli/src/render.rs` | 既定の解決、セグメントの生成・検査・連結 |
| `README.md`・`台本仕様.md`・`docs/Operating Manual.html`・`config.toml` | 説明 |

---

### Task 1: 切替の型と、行からの切り出し・解析(`s2v-core`)

**Files:**
- Create: `crates/s2v-core/src/transition.rs`
- Modify: `crates/s2v-core/src/lib.rs`(`pub mod transition;`)

**Interfaces:**
- Produces:
  ```rust
  pub const XFADE_EFFECTS: &[&str];                    // 下記 58 個(実 ffmpeg の一覧。当初の 57 は誤り)。`cut` は含めない
  pub struct Transition { pub effect: String, pub size: Option<u32>, pub color: Option<[u8; 3]>, pub duration_ms: i64 }
  pub enum TransitionSpec { Cut, Effect(Transition) }
  /// 行の引数部分(`[Cxx]` や `[Sxx]` の後ろ)から、`transition=` で始まる最初の語を探し、
  /// (その手前, 切替部分の文字列(`transition=` の値以降。`style=` を除く)) を返す。無ければ (入力, None)。
  pub fn split_clause(arg: &str) -> (&str, Option<&str>);
  /// `fade 500` / `pixelize 24 600` / `wipeleft #ff0000 800` / `cut` を解析する。
  pub fn parse_clause(clause: &str) -> Result<TransitionSpec, String>;
  ```
  `XFADE_EFFECTS` は `ffmpeg -h filter=xfade` の `fade`〜`revealdown`(`custom` を除く 58 個)をそのまま並べる。

- [ ] **Step 1: 失敗するテストを書く(`transition.rs` の `#[cfg(test)]`)**
  - `parse_clause("fade 500")` == `Effect(Transition{ effect:"fade", size:None, color:None, duration_ms:500 })`
  - `parse_clause("pixelize 24 600")` の `size == Some(24)`、`parse_clause("wipeleft #ff0000 800")` の `color == Some([255,0,0])`、`parse_clause("wipeleft #ff0000 24 800")` はエラー(`pixelize` 以外にサイズ)、`parse_clause("pixelize 24 #000000 600")` は成功(引数は任意の順)
  - `parse_clause("cut")` == `Cut`、`parse_clause("cut 500")` はエラー
  - エラー: `"foo 500"`(未知の効果)、`"fade"`(時間なし)、`"fade 0"`、`"fade -5"`、`"fade 5x"`、`"fade ５００"`(全角)、`"pixelize 24 32 600"`(サイズ 2 つ)、`"fade #ff0000 #00ff00 500"`(色 2 つ)
  - `split_clause("港の朝 transition=fade 800")` == `("港の朝", Some("fade 800"))`
  - `split_clause("港の朝 transition=fade 800 style=subtitle")` == `("港の朝", Some("fade 800"))`(`style=` は切替に含めない)
  - `split_clause("transition=wipeleft 500")` == `("", Some("wipeleft 500"))`、`split_clause("港の朝")` == `("港の朝", None)`
  - `split_clause("a transition=x 1 transition=y 2")` の切替部分は最初の `transition=` から始まる(`"x 1 transition=y 2"`)→ `parse_clause` がエラーにする
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-core transition` → コンパイルエラー(未定義)
- [ ] **Step 3: 実装する** — 色は `#` + 16 進 6 桁(大文字小文字可)だけ。整数は ASCII 数字だけ。`split_clause` は空白区切りの語で、最初の `transition=` で始まる語から行末までを取り、末尾の語が `style=` で始まれば除く。
- [ ] **Step 4: テストが通ることを確かめる** — `cargo test -p s2v-core transition` → PASS
- [ ] **Step 5: `git status` を確認して報告する**(コミットはしない)

---

### Task 2: 台本の解析(`#cut`・`#paragraph`)・`number`・`validate`

**Files:**
- Modify: `crates/s2v-core/src/types.rs:102,257`(`ScriptCommand::Cut` に `transition: Option<TransitionSpec>`、`Paragraph` に同じ項目)
- Modify: `crates/s2v-core/src/parser.rs`(`parse_cut` 482 行、`parse_paragraph` 725 行付近、既存テストの構造体パターン)
- Test: `crates/s2v-core/src/parser.rs`・`numbering.rs` の既存テストモジュール

**Interfaces:**
- Consumes: Task 1 の `split_clause`・`parse_clause`・`TransitionSpec`
- Produces: `ScriptCommand::Cut { id, transition, line_no }`、`ScriptCommand::Paragraph { id, name, style, transition, line_no }`

- [ ] **Step 1: 失敗するテストを書く**
  - `parse_script("#cut transition=fade 500\n")` の Cut が `transition == Some(Effect{fade,500})`
  - `#cut[C03] transition=cut` が `Some(Cut)`、`#cut` が `None`
  - `#cut transition=foo 500` と `#cut 名前`(`transition=` で始まらない)と `#cut transition=fade`(時間なし)がエラー(`parse_script` の errors に入り、`build` が止まる既存の仕組み)
  - `#paragraph[S02] 港の朝 transition=fade 800 style=subtitle` が name「港の朝」・`style=Subtitle`・`transition=Some(Effect{fade,800})`
  - `#paragraph style=bubble` は今までどおり(`transition=None`)
  - 名称に `transition=` を含むが解析に失敗する `#paragraph 朝 transition=zzz 5` はエラー(黙って名称にしない)
  - `numbering` の既存の仕組みで、`#cut transition=fade 500` → `#cut[C02] transition=fade 500`、`#paragraph transition=fade 800` → `#paragraph[S01] transition=fade 800`、番号が既にある行は変えない(`number` のテストを追加。`numbering.rs` のコード変更は、通らなければ最小限で)
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-core parser numbering`
- [ ] **Step 3: 実装する** — `parse_cut`: `arg` が空でなければ `split_clause(arg)` が `("", Some(c))` のときだけ `parse_clause(c)` を `transition` に入れる。それ以外は今までのエラー文面を使う。`parse_paragraph`: 既存の `style=` 取り除きの後で `split_clause` を使い、名称を切替の手前までにする。エラーは `self.error(line_no, …)`(日本語で、問題の語を含める)。他のクレートの `ScriptCommand` パターン(`Cut { id, .. }` は影響なし、`Paragraph { id, name, style, .. }` のようなパターンは `..` を足す)をコンパイルが通るように直す。
- [ ] **Step 4: テストが通ることを確かめる** — `cargo test -p s2v-core`(全体が通る)
- [ ] **Step 5: `git status` を確認して報告する**

---

### Task 3: 配置・`timeline.json`・検証

**Files:**
- Modify: `crates/s2v-core/src/placement.rs`(`PlacedCut` 91 行、`OpenScene::new` 187 行、`Paragraph`/`Cut` の分岐 244・293 行)、`crates/s2v-core/src/visual_timeline.rs:104,110`
- Modify: `crates/s2v-timeline/src/lib.rs:54`(`CutEntry`)、`crates/s2v-timeline/src/validate.rs`
- Modify: `crates/s2v-export/src/timeline_json.rs`(カット変換部)
- Test: 各ファイルのテストモジュール

**Interfaces:**
- Consumes: Task 2 の `ScriptCommand::{Cut,Paragraph}.transition`
- Produces:
  ```rust
  // s2v-core
  pub struct PlacedCut { …, pub transition: Option<TransitionSpec> }     // C01 は #paragraph の指定
  // s2v-timeline
  pub struct TransitionEntry { pub effect: String,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub size: Option<u32>,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub color: Option<String>,        // "#rrggbb"
      #[serde(default, skip_serializing_if = "Option::is_none")] pub duration_ms: Option<i64> }   // cut のときは無し
  pub struct CutEntry { …, #[serde(default, skip_serializing_if = "Option::is_none")] pub transition: Option<TransitionEntry> }
  ```

- [ ] **Step 1: 失敗するテストを書く**
  - 配置: `#paragraph[S01]\n…\n#paragraph[S02] transition=fade 800\n…\n#cut[C02] transition=wipeleft 500` で、S02 の C01 の `transition == Some(Effect fade 800)`、C02 が wipeleft。S01 の C01(動画全体の最初のカット)に `transition=` を書くと `None` になり、`placement` の警告に「無視」を含む文が入る
  - `timeline.json`: 切替を 1 つも書かない台本の JSON に `"transition"` キーが出ない(既存の golden が無変更で通ること)。書いたカットだけ `{"effect":"pixelize","size":24,"color":"#ff0000","duration_ms":600}` の形(使わない項目はキーなし)、`cut` は `{"effect":"cut"}`
  - `timeline` の読み込み: `transition` の無い古い JSON を読める(`transition == None`)。`effect:"foo"` や `duration_ms <= 0`(`cut` 以外)は `validate` がエラー
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-core placement` / `-p s2v-timeline` / `-p s2v-export`
- [ ] **Step 3: 実装する** — `#paragraph` の切替は新しいシーンの C01 に載せる(`OpenScene::new` に引数を足す)。暗黙のシーン(`#paragraph` より前に開く)は `None`。最初のシーンの C01 の指定は `p.warnings` に入れて捨てる。`TransitionEntry.effect` の検証は `s2v_core::transition::XFADE_EFFECTS` に `s2v-timeline` が依存したくないので、検証は「`cut` または空でない英小文字」までとし、効果の存在検査は `render` に任せる。構造体リテラルで `CutEntry`・`PlacedCut` を作っている既存テスト・コードは `transition: None` を足す。
- [ ] **Step 4: テストが通ることを確かめる** — `cargo test --workspace --exclude s2v-cli` と `cargo test -p s2v-cli --test build_golden`
- [ ] **Step 5: `git status` を確認して報告する**

---

### Task 4: `config.toml` の既定と、切替区間の計画(純粋な計算)

**Files:**
- Modify: `crates/s2v-core/src/config.rs`(`RenderConfig` 380 行付近、生の設定 647 行付近、検証)
- Create: `crates/s2v-video/src/transition.rs`、Modify: `crates/s2v-video/src/lib.rs`
- Test: 両ファイルのテストモジュール

**Interfaces:**
- Consumes: Task 1 の `parse_clause`、`s2v_video::frames::{CutPlan, frame}`
- Produces:
  ```rust
  // s2v-core: [render] transition = "fade 500"(未指定・"" は None、"cut" は Some(Cut))
  pub struct RenderConfig { …, pub transition: Option<TransitionSpec> }
  // s2v-video::transition
  #[derive(Debug, Clone, PartialEq)]
  pub struct TransitionParams { pub effect: String, pub size: Option<u32>, pub color: Option<[u8; 3]>, pub duration_ms: i64 }
  #[derive(Debug, Clone, PartialEq)]
  pub struct Boundary { pub pre: i64, pub post: i64, pub params: TransitionParams }
  #[derive(Debug, Clone, PartialEq)]
  pub enum Segment {
      /// カット `cut`(plans の添字)の、カット内のコマ範囲 [from, to)。from < to のものだけ作る
      Body { cut: usize, from: i64, to: i64 },
      /// plans[prev] と plans[next] の境界の切替クリップ(コマ数は pre + post)
      Transition { prev: usize, next: usize, boundary: Boundary },
  }
  /// specs[i] は plans[i] へ入る境界の切替(None = ハードカット)。specs[0] は無視する。
  /// 戻り値: 時系列のセグメントと警告。セグメントのコマ数の合計は plans のコマ数の合計に等しい。
  pub fn plan_segments(plans: &[CutPlan], specs: &[Option<TransitionParams>], fps: u32) -> (Vec<Segment>, Vec<String>);
  /// 重ね画像の区間 (rel_start, ファイル名) を窓 [from, to) に切り出す。窓の先頭は rel 0。
  /// from < 0(前倒し)のときは、カット先頭の区間を先頭に置く(from の分だけ後ろへずらす)。
  pub fn window_intervals(intervals: &[(i64, String)], from: i64, to: i64) -> Vec<(i64, String)>;
  ```

- [ ] **Step 1: 失敗するテストを書く**
  - config: `[render] transition = "fade 500"` が `Some(Effect fade 500)`、`"cut"` が `Some(Cut)`、`"foo 5"` がエラー、キー無しが `None`
  - `plan_segments`(fps 30、カット A=60 コマ・B=60・C=60、B・C に `fade 500` → n=15、pre=7、post=8):
    A の Body `[0, 53)`(= 60 − pre)、Transition(A→B, pre 7, post 8)、B の Body `[8, 53)`、Transition(B→C)、C の Body `[8, 60)`。コマ数の合計 == 180。specs 無しなら Body `[0,60)` が 3 つ(今までと同じ)
  - 短いカット: B=6 コマ、`fade 500`(n=15)→ `h = min(30, 3) = 3`、`pre' = 3`、`post' = 3`、警告 1 件、合計は不変。B=1 コマなら `h = 0` で `pre'+post' < 2` → ハードカット + 警告
  - 色挟み・`size` は `params` にそのまま入る。`specs[0]` に値があっても無視する
  - `window_intervals`(窓の座標 = カット内のコマ − from。窓の先頭には、その時点で有効な区間を `rel 0` として置く。窓の終わり以降に始まる区間は捨てる): 区間 `[(0,"a"),(10,"b"),(20,"c")]` の窓 `[5, 25)` → `[(0,"a"),(5,"b"),(15,"c")]`。窓 `[-4, 16)`(前倒し)→ `[(0,"a"),(14,"b")]`(`a` が 4 コマ伸び、24 に始まる `c` は窓の外)。窓 `[12, 18)` → `[(0,"b")]`
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-core config` / `cargo test -p s2v-video transition`
- [ ] **Step 3: 実装する** — 設定の文字列は `parse_clause` を使い、エラーは `Config` の既存の検証エラーの形で返す。`plan_segments` は境界ごとに独立に縮める(連鎖しない)。Body の範囲は、前の境界から取る `post'`(先頭側)と次の境界へ渡す `pre'`(末尾側)を引く。
- [ ] **Step 4: テストが通ることを確かめる** — `cargo test -p s2v-core -p s2v-video`
- [ ] **Step 5: `git status` を確認して報告する**

---

### Task 5: ffmpeg の引数(窓付きカット・切替クリップ・効果一覧・モザイク式)

**Files:**
- Modify: `crates/s2v-video/src/ffmpeg.rs:153,219`(`cut_args`・`cut_filter` を窓対応に)
- Create: `crates/s2v-video/src/xfade.rs`、Modify: `crates/s2v-video/src/lib.rs`
- Test: 各テストモジュール、`crates/s2v-cli/tests/render_ffmpeg.rs`(実 ffmpeg を使う既存の流儀。ffmpeg が無い環境でスキップする既存の書き方に合わせる)

**Interfaces:**
- Consumes: Task 4 の `TransitionParams`・`Boundary`、既存の `Background`・`EncodeSettings`・`overlay_list`
- Produces:
  ```rust
  // ffmpeg.rs: 窓 [from, to)(カット内のコマ。from < 0 は先頭コマで止めて前倒し)。cut_args(bg,list,n,out,s) は window_args(bg,list,0,n,out,s) と同じ引数を返す
  pub fn window_args(bg: &Background, overlay_list: &str, from: i64, to: i64, out: &str, s: &EncodeSettings) -> Vec<String>;
  // xfade.rs
  pub fn parse_xfade_effects(help_text: &str) -> std::collections::BTreeSet<String>;   // `ffmpeg -hide_banner -h filter=xfade` の出力から名前だけ(custom を除く)
  pub fn pixelize_expr(size: u32) -> String;                                           // 下記のとおり
  pub struct TransitionInput<'a> { pub bg: &'a Background, pub overlay_list: &'a str, pub from: i64, pub to: i64 }
  pub fn transition_args(prev: &TransitionInput, next: &TransitionInput, b: &Boundary, out: &str, s: &EncodeSettings) -> Vec<String>;
  ```
  `transition_args`: 前の窓は `[L_prev − pre, L_prev + post)`、次の窓は `[−pre, post)`、どちらも `n = pre + post` コマ。`xfade` は `offset=0:duration=n/fps`。色の引数があれば、前の窓の先頭 `pre` コマ → 単色(`pre` コマ)、単色(`post` コマ)→ 次の窓の後ろ `post` コマ、の 2 回の `xfade` を `concat` する(効果は同じ・向きも同じ)。出力のエンコード設定は `cut_args` と同じ(`video_track_timescale`・色空間・`-frames:v n` を含む)。

- [ ] **Step 1: 失敗するテストを書く**
  - `window_args(bg, list, 0, n, out, s) == cut_args(bg, list, n, out, s)`(画像・動画・ループ動画の 3 通り)。**これで切替のないカットが今までと同じになる**
  - `parse_xfade_effects` は、この ffmpeg の実出力(テスト内に `fade`〜`revealdown` の数行を貼る)から `fade`・`pixelize`・`revealdown` を返し、`custom` と `duration` を含まない
  - `pixelize_expr(48)` は、`st/ld` を使わず(スライス並列で壊れる)、`P` を 1→0 の進行として扱い(`gt(P,0.5)` で前の入力)、ブロックの大きさ `max(1, floor(48*(1-abs(2*P-1))/if(eq(PLANE,0),1,2)))` を使い、平面ごとに `a0/a1/a2`・`b0/b1/b2` を選ぶ式であること(文字列に `st(`・`ld(` を含まない、`a2(`・`b2(` を含む)
  - 実 ffmpeg: 640×360 の 2 色の入力で、`pixelize_expr(32)` の切替クリップの中央付近のコマが、32 px 以下のブロックごとに均一(各ブロックの内側の画素が一致)であること。`fade` の切替クリップが `n` コマ・`check_cut` の条件を満たすこと
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-video` と `cargo test -p s2v-cli --test render_ffmpeg transition`
- [ ] **Step 3: 実装する** — `window_args`: 背景のチェーンの `trim=end_frame={n}` を `trim=start_frame={from+P}:end_frame={to+P}`(`P = max(0, −from)`、`P > 0` なら `tpad=start_mode=clone:start=P` を前に置く)にする。重ね画像は `window_intervals` で作った一覧を呼び出し側が渡す(窓付きの `overlay_list`)。**`from = 0` のときは今までの文字列と完全に同じにする**。`transition_args`: 入力は `bg×2 + overlay×2`(色があれば単色の `color` 入力を足す)、`xfade` の入力は同じ大きさ・`yuv420p`・`setsar=1`・同じ fps に揃える。サイズ指定ありの `pixelize` は `xfade=transition=custom:expr=…`、それ以外は `transition=<効果名>`。単色は BT.709・tv レンジの色として、`color` ソースを `scale` の `out_color_matrix=bt709:out_range=tv` で変換して作る。
- [ ] **Step 4: テストが通ることを確かめる** — 同じコマンド → PASS
- [ ] **Step 5: `git status` を確認して報告する**

---

### Task 6: `render` への組み込み

**Files:**
- Modify: `crates/s2v-cli/src/render.rs`(268〜330 行のカット生成・検査・連結)、`crates/s2v-cli/src/prepare.rs`(既定の解決に必要なら)
- Test: `crates/s2v-cli/tests/render_ffmpeg.rs`

**Interfaces:**
- Consumes: Task 4 の `plan_segments`・`window_intervals`、Task 5 の `window_args`・`transition_args`・`parse_xfade_effects`、Task 3 の `CutEntry.transition`、Task 4 の `RenderConfig.transition`
- Produces: `fn resolve_specs(plans: &[CutPlan], tl: &Timeline, default: &Option<TransitionSpec>) -> Vec<Option<TransitionParams>>`(カット ID で `CutEntry` を引く。台本の指定が優先、`Cut` は `None`、台本に無ければ既定。`plans` の添字 0 は常に `None`。`plan_cuts` が落としたカットは `plans` に無いので自然に無視される)

- [ ] **Step 1: 失敗するテストを書く**(実 ffmpeg の既存テストの流儀で、`#[test]` 内で `ffmpeg` が無ければ既存と同じ方法でスキップ)
  - `resolve_specs`: 台本の指定 > 既定、`Cut` で既定を打ち消す、`plans[0]` は `None`
  - 切替なしの台本: 今までと同じ。`work/render/seg` に `cut_NNNN.mp4` だけで `tr_*.mp4` が無い、`concat.txt` が今までと同じ内容(既存のテストが通り続ける)
  - `#cut[C02] transition=fade 500`(fps 30、カット 2 秒ずつ): `output.mp4` の総コマ数が切替なしと同じ。`tr_0001.mp4` が 15 コマ。境界 T のコマが、前のカットの色と次のカットの色のほぼ中間(`fade` の中央)であること
  - `config.toml` の既定 `fade 500` + 台本の `#cut[C03] transition=cut`: C02 だけに切替が付き、C03 の境界はハードカット
  - 色挟み(`wipeleft #ff0000 800`): 中央 T のコマが指定色
  - 短いカット(警告が `Process.log` に出て、総コマ数が不変)・最初の `#paragraph` の指定(無視)
  - 効果の存在検査: `check_effects(available: &BTreeSet<String>, specs: &[Option<TransitionParams>]) -> Result<(), String>` を単体テストする(一覧に無い効果名を含む `specs` で `Err`、効果名を日本語で報告)
- [ ] **Step 2: 実行して失敗を確かめる** — `cargo test -p s2v-cli --test render_ffmpeg`
- [ ] **Step 3: 実装する** — 手順: ① `prepare` の後、作業フォルダに触る前に `ffmpeg -hide_banner -h filter=xfade` を実行して効果の一覧を取り、使う効果が無ければ `Err` で止める(使う切替が 1 つも無いときは実行しない)。② `resolve_specs` → `plan_segments` の警告を `log.warn`。③ セグメントごとに ffmpeg の引数を作る: 切替のないカットの Body(窓が `[0, L)` 全体)は今までの `cut_args` と同じ名前 `cut_NNNN.mp4`、窓が短い Body は `window_args` で同じ命名、Transition は `tr_NNNN.mp4`。重ね画像の一覧は `window_intervals` を通した `overlay_list` を `ovl_*.txt` に書く。④ 既存の `run_parallel` で並列に作る。⑤ `check_cut` に各セグメントの期待コマ数を渡し、`check_cuts_consistent` を通す。⑥ `concat_list` にセグメントの時系列順で渡す。
- [ ] **Step 4: テストが通ることを確かめる** — `cargo test -p s2v-cli --test render_ffmpeg`、続けて `cargo test --workspace`(全体が通る)
- [ ] **Step 5: `git status` を確認して報告する**

---

### Task 7: 説明の追加とバージョン

**Files:**
- Modify: `README.md`、`台本仕様.md`、`docs/Operating Manual.html`、`config.toml`(`[render]` のコメント)、バージョンの記載箇所(65e1b9a と同じ。`git show 65e1b9a --stat` で確認)

- [ ] **Step 1: 書き方の説明を足す** — `style=` の説明がある箇所(`grep -n "style=" README.md 台本仕様.md "docs/Operating Manual.html"`)の隣に、書式・効果名の一覧(`XFADE_EFFECTS`)・引数(色・サイズ)・既定(`[render] transition`、`transition=cut`)・切替の中央の規則・吹き出しが最大 `pre` コマ早く出ること・動画全体の最初のカットの指定が無視されることを書く。`config.toml` の `[render]` に `# transition = "fade 500"` の例を、コメントアウトのまま足す(既定の挙動を変えない)。
- [ ] **Step 2: 実例の台本で、実際に動かして確かめる** — `sample/` の台本に切替を足して `build` → `render` を実行し、`output.mp4` ができ、`ffprobe` の総コマ数が切替なしと同じであること、`bd` の Issue に結果を書く。**見た目の確認は Human に依頼する**(動画のパスを報告)。
- [ ] **Step 3: バージョンを `0.2.22` にする**
- [ ] **Step 4: `cargo test --workspace` と `cargo clippy --workspace` が通ることを確かめる**
- [ ] **Step 5: `bd close` はしない**。`git status` と、変更ファイル・検証結果・次のコマンド案を報告して、Human の確認を待つ

---

## Self-Review

- **Spec coverage**: 書式(Task 1・2)、効果・色・サイズ(1・5)、中央配置と収まらない場合(4)、案 1(吹き出しも一緒・`window_intervals` の先頭区間、4・5)、既定と `cut`(4・6)、`#paragraph` の C01 載せ(3)、`timeline.json`・版 3(3)、効果の起動時検査(6)、最初のカットの無視(3・6)、`number`・`validate`(2)、説明(7)。受け入れ条件 7 章の各項は Task 5・6 のテストに対応。
- **型の一貫性**: `Transition`/`TransitionSpec`(core)→ `TransitionEntry`(timeline、文字列)→ `TransitionParams`(video、Task 6 の `resolve_specs` で変換)。`Boundary`・`Segment`・`window_intervals`・`window_args`・`transition_args` の名前は Task 4〜6 で一致。
- **スパイクの結果(計画前に実機で確認済み)**: サイズ指定ありの `pixelize` は `xfade=transition=custom:expr=…` で実現できる。ただし式では `st/ld` が壊れる(出力がノイズになる)ので使わず、平面ごとに `a0/a1/a2`・`b0/b1/b2` を使い、`P` は 1→0 で進む。色差の平面のブロックは半分。Task 5 の `pixelize_expr` のテストに織り込んだ。
- **Task 5 の実 ffmpeg の検証が、本計画の最大のリスク**: 窓付きの `trim`/`tpad` と、重ね画像の窓(前倒し)の組み合わせが、コマ数・`start_pts`・time base の検査(`check_cut`)を満たすかは実装で確かめる。満たせなければ、Task 5 で止めて設計を見直す(Human に返す)。
