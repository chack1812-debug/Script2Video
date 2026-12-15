# Script2Video

台本と収録音声(または音声合成)から、動画用の音声・字幕・タイムラインを作るコマンドラインツール。
開発・運営: [宇摩コードワークス（UmaCodeWorks）](https://umacodeworks.jp)

関連ツール: [ScriptChecker](https://github.com/chack1812-debug/ScriptChecker) — Script2Videoが作った台本・音声を再生しながら、音声レベルや誤読・ルビを確認するWindows向けデスクトップツール

## 紹介動画

Script2Videoの概要と使い方を紹介した動画です。

[![Script2Video 紹介動画](https://img.youtube.com/vi/NBrsLwSNa7U/maxresdefault.jpg)](https://youtu.be/NBrsLwSNa7U)

```
script2video number <台本.txt>
script2video build <台本.txt> [--voice-dir <収録フォルダ>] [--config <設定.toml>] [--no-cache]
script2video prompts <台本.txt> [--config <設定.toml>]
script2video bubbles <台本.txt> [--config <設定.toml>] [--port <N>] [--no-open]
script2video render <台本.txt> [--config <設定.toml>]
```

## 終了コード

- `0`: すべて正常
- `1`: 警告または不足した台詞あり(出力は完成している)
- `2`: 出力できない(設定値の範囲外、台本の構文エラー、配置エラー、`work/` に書けない、入出力の失敗など)

出力を始める前に判明する失敗(設定値の範囲外・台本の構文エラー)では、前回の出力には触れません。
出力を始めた後に失敗した場合は、古い成果物が残らないよう、前回の `full_dialogue.wav`、`tracks/*.wav`、`timeline/` の `timeline.json`・`subtitles.srt`・`timeline.fcpxml` だけを消します(`voices/`・`work/`・台本とその `.bak` `.ids` `.html` には触れません)。台本の最後に書いた `#pause` は、その長さだけ `full_dialogue.wav` の末尾の無音になります。`build` は `output.mp4` を作りません。前回の `output.mp4` があれば、出力を始める時点で `output.stale.mp4` に改名します(前の `output.stale.mp4` は上書き)。改名は `Process.log` に追記する前に行い、改名できなければ何も出力せず(前回の `Process.log` も変えず)、標準エラーにだけ理由を出して終了コード 2 で止まります。改名できたときは、今回の実行の記録の先頭に書きます。台本がシンボリックリンクのときは、`number`・`build` ともに何も書かずに終了コード 2 で止まります(実体のファイルを指定してください)。

同じ台本フォルダで `number`・`build` を同時に実行すると、後から始めた方が終了コード 2 で止まります(`.script2video.lock` で排他)。失敗の理由は `Process.log` に記録します。

## インストール

### 配布パッケージを使う(Rust 不要)

[宇摩コードワークスのサイト](https://umacodeworks.jp/script2video.html)から、OS に合う配布パッケージをダウンロードする(GitHub には置いていない)。

| OS | ファイル |
| --- | --- |
| Windows | `Script2Video_v0.2.24.zip` |
| Linux(Ubuntu 26.04 x86_64 専用) | `Script2Video_v0.2.24_linux-x86_64.tar.gz` |

#### Windows

中身は `script2video.exe`・`install-ffmpeg.ps1`・`Operating Manual.html`・`README.md`。

1. PATH の通ったフォルダ(なければ作って PATH に追加)に展開する。
2. ffmpeg は同梱していない。PowerShell で `install-ffmpeg.ps1` を実行して入れる。
3. `script2video --help` で動作を確認する。

#### Linux(Ubuntu 26.04)

中身は `script2video`・`install.sh`・`INSTALL-linux.md`・`Operating Manual.html`・`README.md`。Ubuntu 26.04 LTS(x86_64、WSL2 を含む)専用で、それより古い Ubuntu やほかのディストリビューションでは動かない。

```bash
tar -xzf Script2Video_v0.2.24_linux-x86_64.tar.gz
cd Script2Video_v0.2.24
./install.sh             # 自分のユーザー用(~/.local/bin)
./install.sh --system    # 全ユーザー用(/usr/local/bin、sudo が要る)
script2video --version
```

`install.sh` は依存パッケージ(`ffmpeg`・`libssl3t64`・`zlib1g`・`libzstd1`・`libgcc-s1`・`fonts-noto-cjk`)を apt で入れてから本体を置く。`--no-apt` で apt を省ける。`~/.local/bin` が PATH に無いときは `~/.profile` に追加する。縦書きのフォントは `config.toml` の `[bubbles]` の `font_path` に指定する(Linux では必須。`install.sh` が見つかったパスを表示する)。詳細は同梱の `INSTALL-linux.md`、音声合成エンジンの置き場所は下の「Linux(Ubuntu)で使う」を参照。

### ソースからビルドする

```bash
# リポジトリ直下で実行。~/.cargo/bin/script2video(.exe) に入る(PATH に ~/.cargo/bin が必要)
cargo install --path crates/s2v-cli --locked
script2video --help
```

コードを更新したら、同じコマンドをもう一度実行して入れ直す(`--force` を付けると同じバージョンでも入れ直す)。

### Linux(Ubuntu)で使う

Ubuntu(WSL2 を含む)でも、上の「ソースからビルドする」で入れて使える。Linux 版の配布パッケージの使い方は上の「配布パッケージを使う」を参照。配布パッケージの作成は `scripts/package-linux.sh`。

- 必要なもの: Rust、ffmpeg・ffprobe(`sudo apt install ffmpeg`)、ビルド時に `pkg-config` と `libssl-dev`(`sudo apt install pkg-config libssl-dev`)。
- VOICEVOX: [VOICEVOX ENGINE](https://github.com/VOICEVOX/voicevox_engine/releases) の Linux 版(`run` という実行ファイル)を `~/.local/share/voicevox-engine/`、`/opt/voicevox_engine/`、`/opt/voicevox-engine/` のどれかに置くと、`exe_path` を省略しても自動で探して使う。ほかの場所に置いたときは `exe_path` に `run` のパスを書く。実行権限が要る。
- XTTS: 自動では探さない。`[xtts]` の `exe_path` と `args` を指定する(全ユーザー共用で `/opt/xtts` に入れた場合の例は `config.toml` にある。CPU 動作で、起動に時間がかかる)。XTTS のライセンス上、ボイスクローンの用途でだけ使える。
- AivisSpeech: Linux 版は対応していない。`aivis` の話者の台詞を、これから合成する必要があるとき(合成済みで記録と一致する音声が揃っているときは除く)、`build` は何も出力せず終了コード 2 で止まる。
- エンジンの共有: 起動ロックと利用者の記録は、ユーザーごとの専用フォルダ(`$XDG_RUNTIME_DIR/script2voice`、無ければ `/tmp/script2voice-<uid>`、権限 0700)に置く。同じユーザーの複数の `build` はエンジンを共有し、最後の `build` が終わるときにエンジンも止まる。別のユーザー同士では共有しない。同じポートで別のユーザーが起動したエンジンが応答していれば、それに接続するだけで、止めない。
- 未起動のエンジンは `build` が起動し、そのエンジンを使う最後の `build` が終わると止める。`build` を強制終了(`kill -9` など)すると、エンジンが残ることがある。残ったエンジンは次の実行がそのまま使う(不要なら手で止める)。
- `bubbles` のブラウザの自動起動は Windows だけ。表示された URL を自分で開く。

## 使い方

```bash
# 1. 台本に台詞IDとシーン番号を書き込む(台本名.bak・台本名.ids・台本名.html も出力)
script2video number 第1話.txt

# 2. 台詞ごとに収録する(ファイル名は台詞IDの - を _ にしたもの: S01_L003.wav。モノラル。合成役の台詞は収録不要)
#    台詞番号の桁数は問いません(S01_L1.wav も S01_L001.wav も同じ台詞)

# 3. 音声・字幕・タイムラインを作る(出力は台本と同じフォルダ。収録は 台本フォルダ/voices/ に置く)
script2video build 第1話.txt
# 収録を別の場所に置いたときだけ指定する
script2video build 第1話.txt --voice-dir 収録/
```

`build` のオプション: `--voice-dir 収録フォルダ`(省略時は台本と同じフォルダの `voices/`。無い・フォルダでないときはエラー。相対パスは台本フォルダではなく現在のフォルダからの相対、既定の `voices` だけが台本フォルダからの相対)、`--config 設定.toml`(省略時は同梱の `config.toml`)、`--no-cache`(中間ファイルを使わない)。

映像の区切りは台本に書きます。`#cut` でカットを切り替え、`#note` でト書きを出し、`#visual (video loop)` でループ動画を指定できます。`number` はこれらにもシーンごとの番号を付けます(`#cut[C02]`・`#note[N01]`)。

```
#visual (image) 港
#note[N01] 翌朝、港。
[S01-L001] A:おはよう。
#cut[C02]
#visual (video loop) 波
#note[N02] 二人は黙る。
```

詳しくは [台本仕様.md](台本仕様.md) の §2.8(`#cut`・`#visual`)・§2.9(`#note`)・§2.10(`#chapter`)を参照。

## 合成役(音声合成で台詞を作る)

`@cast` にエンジン名を書いた役(合成役)の台詞は、収録しなくても `build` が音声合成して `voices/S01_L003.wav` に書きます。書かない役(肉声役)は従来どおり収録ファイルを使います。

```
@cast
A:ずんだもん:ノーマル,voicevox,speedScale=1.1,pan=-20
B:田中,pan=20

@script
[S01-L001] A:'東京|とうきょう'へ行こう。
[S01-L002] B:いいね。
[S01-L003] A(voice=rec):ここだけは肉声で。
```

- 書式は `役名:話者名:style,エンジン名,language=…,k=v…`。エンジン名は `voicevox` / `aivis` / `xtts`。`pan`・`distance`・`height`・`volume` と外見描写は合成役にも使えます。
- 台詞行の `(voice=rec)` で、その台詞だけ合成せず肉声にできます。`(style=あまあま)` で、その台詞だけスタイルを変えられます(その話者に含まれるスタイルのみ。ないスタイルはエラー)。`'単語|読み'` は合成役だけで使え、表示は単語、エンジンへは読みを渡します(区切りは半角 `|` で、最後の `|` を区切りとするため単語側に `|` を含められます。例 `'|||オアオア'` は単語 `||`、読み `オアオア`)。
- 合成は `build` だけが行い(`number` は触りません)、合成する台詞が無ければエンジンを起動しません。文面や設定が変わっていない台詞は再合成しません。変わったときや、別のファイル(肉声など)があるときは、既存の `voices/S01_L003.wav` を `voices/backup/S01_L003.<UTC日時>.wav` に退避してから合成し直します。同じ台詞とみなされる別の名前のファイル(`S01_L3.wav`、`allow_flac` のときの `.flac`)も、元の名前のまま日時を入れて退避します。退避すると警告になるので、その回の終了コードは 1 です。合成の記録は `voices/synth.json` です。
- `--no-cache` では再合成しません。合成し直させたいときは `voices/S01_L003.wav` を削除します(削除したファイルは退避されません)。
- 同じ役を `@cast` で定義し直すと、合成の設定(合成するか・エンジン・声・style・エンジン固有パラメータ)はそれ以降の台詞にだけ効きます。音響パラメータ(`pan` など)は `@scene` ごとで、同じ `@scene` の中で最後の定義がその `@scene` の全台詞に使われます(台本仕様 §2.4)。
- エンジンが使えない・合成に失敗した台詞は不足として仮の無音で配置し、終了コード 1 になります。`--voice-dir` を指定したときは、そのフォルダが無いと合成せず従来どおりエラーになります(省略時の `voices/` は自動で作ります)。
- 範囲ファイル(テイク。`S01_L003-L007.wav`)と合成役の組み合わせは未対応です。

エンジンの接続先は `config.toml` に書きます(合成役を使うときだけ必要。すべて省略可)。
VOICEVOX / AivisSpeech の実行ファイルは、`exe_path` を省略すると、インストール先(VOICEVOX 0.26 以降の `%APPDATA%\voicevox\vvpp-engines\…` と、0.25 以前の `Program Files\VOICEVOX\vv-engine` など)から自動で探します。使ったエンジンの接続先と実行ファイルのパスは、`build` のたびに `Process.log` に記録されます(自動検出したときもそのパスが残ります)。

```toml
[voicevox]
url = "http://127.0.0.1:50021"
# exe_path = "C:/VOICEVOX/vv-engine/run.exe"  # 未起動時に自動起動する実行ファイル(省略時はインストール先から探す)
# args = []                                    # exe_path に渡す引数
# startup_timeout_s = 60                       # 自動起動の待機秒数

[aivis]
url = "http://127.0.0.1:10101"   # exe_path / args / startup_timeout_s は [voicevox] と同じ

[xtts]
url = "http://localhost:8020"
# exe_path = "python"
# args = ["-m", "xtts_api_server", "--port", "8020"]

[http]
connect_timeout_s = 10    # エンジンへの接続のタイムアウト
request_timeout_s = 180   # エンジンへの要求のタイムアウト
```

詳しくは [台本仕様.md](台本仕様.md) の §2.4・§2.5・§3.7 を参照。

台本の書式は [台本仕様.md](台本仕様.md)、設計は [docs/superpowers/specs/2026-10-12-script2video-design.md](docs/superpowers/specs/2026-10-12-script2video-design.md) と、映像工程の設計 [docs/superpowers/specs/2026-10-14-script2video-video-design.md](docs/superpowers/specs/2026-10-14-script2video-video-design.md) を参照。

## prompts(素材のプロンプトを作る)

`build` の後に実行する。`timeline.json` から、画像・動画の生成に使うプロンプトをカットごとに作り、台本フォルダの `prompts/` に書く。

```bash
script2video prompts 第1話.txt
script2video prompts 第1話.txt --config config.toml
```

出力は、シーンごとの `prompts/S01.md` … と、全カットの一覧 `prompts/index.md`。`S01.md` にはカットごとの節があり、各節に次を書く(長さ 0 のカットは節を作らない。全カットが長さ 0 のシーンはファイルを作らない)。

- 作る素材のファイル名(`tracks/S01.png` など。`#visual` に種類が無ければ「`tracks/S01.png` か `tracks/S01.mp4`」)
- 種類(画像・動画。動画はループの有無)
- 長さ(動画と種類が未指定のカットだけ。秒、小数1桁)
- プロンプト本文(コピーしやすいようコードブロックに入れる)

プロンプト本文は次の順で、空の要素は行ごと省く: `[prompts]` の `style`、シーン名、カットの `#visual`、登場人物とその外見(`@cast` の外見。無い役は名前だけ)、`[prompts]` の `suffix`。登場人物は、そのカットの間に話す人を台本の並びの初出順に並べる。`#visual` の無いカットは、節に「`#visual: なし`」と書いて警告する。

`index.md` の表には、カット ID・素材のファイル名・種類・長さ・「素材」の列(`tracks/` に見つかれば「あり(`S01.jpg`)」、無ければ「なし」、長さ 0 は「不要(長さ 0)」)を出す。`tracks/` の素材に誤り(同じカットに複数ある・種類違い・リンク)があれば、`index.md` の末尾の「tracks/ の確認事項」と `Process.log` に書く。ただし終了コードは変えない(誤りは `render` が終了コード 2 にする)。

`config.toml` の `[prompts]`:

| キー | 既定 | 意味 |
|---|---|---|
| `style` | 空 | プロンプトの先頭に付ける画風の指定 |
| `suffix` | 縦横比 16:9。画像の中に文字・吹き出しを入れない。 | プロンプトの末尾に付ける注意書き |

`prompts/` の中で上書き・削除するのは `index.md` と `S<数字>.md` だけ。新しいファイルをすべて書いた後で、今回は作らないシーンの前回のファイルを消す(書き込みに失敗したときは消さない)。自分のメモは別の名前(`memo.md` など)で置ける。

終了コード:

- `0`: 成功
- `1`: `#visual` の無いカットがある、または台本が `build` の後に変わった(プロンプトは書く)
- `2`: `build` がまだ(または `timeline.json` が使えない)、`prompts` がリンクか台本フォルダの外を指している、台本フォルダに `prompts` というファイルがある、書き込みの失敗、他の `number`・`build`・`render`・`prompts` が同じ台本フォルダで実行中(何も消さない)

## bubbles(吹き出し・ト書きの配置を画面で調整する)

```
script2video bubbles 第1話.txt
script2video bubbles 第1話.txt --config config.toml --port 8765 --no-open
```

画面(ブラウザ)の構成:

- 左の一覧: シーン → カット → 台詞・ト書きの順に並ぶ。手動で置いた項目には「手動」、枠に収まらず切り詰めた項目には「切詰」の印が付く。項目をクリックするとその項目の開始コマへ移って選択する(カットをクリックするとそのカットの先頭コマへ移る)。
- 中央のプレビュー: 動画と同じ縦横比の画面に、カットの背景素材を設定の `fit` で置き、吹き出しとト書きを `render` と同じ見た目で描く。下のコマのスライダーで位置を動かし、再生・停止ボタンで `full_dialogue.wav` を鳴らしながら再生する(動画素材は消音して音声に合わせる)。素材のコマ数がカットより短いとき、ループする素材は繰り返し、ループしない素材は最後のコマで止まる。
- 右の数値欄: 選んだ項目の x・y・幅・高さ・尻尾の dx/dy・開始のずれ(ms)・終了のずれ(ms)。

操作:

- 吹き出し・ト書きの本体をドラッグして動かし、四隅をドラッグして大きさを変え、尻尾の先をドラッグして尻尾の向きを変える。
- 項目を選んで、文字入力の欄にいないときは矢印キーで 1px、Shift を押すと 10px 動かす。
- 数値欄は Enter か欄から離れたときに確定する。確定すると手動の配置になる。「自動に戻す」でその項目を自動配置に戻す。
- 保存はボタンか Ctrl+S。収まらない文字になる値は受け付けず、直前に確定した値に戻して理由を表示する。元に戻す・やり直しはこの版にはない。
- 保存されるのは手動で置いた項目だけ。「終了」は未保存の変更があると確認を出し、タブを閉じるときも警告する。ターミナルの Ctrl+C はすぐ終わり、未保存の変更は失われる。
- `bubbles` が動いている間は素材ファイルを上書き・削除・改名できない。`bubbles` を起動し直すなどでセッションが切れると、画面にその旨が出る。`bubbles` を起動し直して新しい URL を開くこと。
- ブラウザが再生できない素材は、サーバー(ffmpeg)がコマ単位の画像にして見せる。

前提: ffmpeg・ffprobe が使えること(`render` と同じ検査)。先に `build` を実行しておく。台本・収録が `build` の後に変わっていると、`render` と同じく起動しません(終了コード 2)。

- 起動すると標準出力に `http://127.0.0.1:<ポート>/?token=<64 桁の16進>` の 1 行を出し、既定のブラウザで開く(Windows のみ。開けなかったときは警告を出すので、表示した URL を自分で開く)。`--no-open` ならブラウザを開かず URL を表示するだけ。`--port` を省くと空いているポートを自動で選ぶ。指定したポートが使えなければ終了コード 2。
- URL の `token` は起動のたびに変わる使い捨ての合言葉で、`Process.log` には書かない。ブラウザは最初の要求でクッキー(`s2v_<ポート>`)を受け取る。別の台本の `bubbles` を同時に起動しても、ポートごとにクッキー名が違うので混ざらない。
- 起動中は `tracks/` の素材と `full_dialogue.wav` を、他のプログラムから上書き・削除・改名できないように開いたままにする。素材の差し替えは `bubbles` を終えてから行う。他のプログラムが書き込みのために開いている素材は「素材なし」として警告し、その素材なしで続ける。素材が無いカットも警告して続ける。
- 保存先は台本フォルダの `bubbles.json`。保存のたびに直前の内容を `bubbles.json.bak` に残す(既存の `.bak` は置き換える)。`bubbles.json` や `.bak` がリンクやフォルダのときは何も変えずに保存を断る。
- 終了は画面の「終了」(`POST /api/quit`)。受け付けを止め、ffmpeg とメディアの応答を止めて(最大 5 秒待つ)、`Process.log` に終了を書いてから終わる。Ctrl+C ではプロセスがそのまま終わるので、未保存の変更は失われ、`Process.log` に終了の行は書かれない(ロックと素材のハンドルは OS が外す)。
- 終了コード: `0` 正常に終了、`1` 警告ありで起動して終了、`2` 起動前の失敗(検査・ポート・ロック・`full_dialogue.wav` を開けない)。同じ台本フォルダで `number`・`build`・`prompts`・`render` や別の `bubbles` が動いていると、後から始めた方が終了コード 2 で止まる。
- 守る相手: 127.0.0.1 だけで待ち受け、トークン・クッキー・Host/Origin の検査・`Content-Security-Policy` で、ブラウザで開いた他のウェブページや同じ PC の他のローカルのサービスからの操作を防ぐ。同じ PC で動く他のプログラム(トークンやクッキーを読める相手)からは守れない。

## render(動画を作る)

`build` の出力と `tracks/` の素材から、吹き出し・ト書き・音声を合成して `output.mp4` を作る。

```bash
script2video render 第1話.txt
script2video render 第1話.txt --config config.toml
```

前提: ffmpeg・ffprobe(どちらも 6.0 以上)が PATH にある(または `[render] ffmpeg` / `ffprobe` で場所を指定)。ffmpeg と ffprobe の両方の版を検査し、git の日付版(2023 年以降)も受け付ける。古ければ失敗し、版を読み取れないときは警告を出して続ける。`build` を先に実行し、収録や台本を変えたら `build` をやり直す。台本だけが `build` の後に変わったときは、警告(終了コード 1)を出して続ける。`full_dialogue.wav` が `timeline.json` と別の `build` のもの、`timeline.json` の版が違う、台本の長さが 0 または 24 時間超のときは失敗する。

素材は台本フォルダの `tracks/` に置く。カットごとに 1 つで、名前はカット ID から決まる。シーンの最初のカット(`S01-C01`)は `S01`、それ以降は `S01_C02` のように `_C番号` を付ける。

```
tracks/S01.png         S01-C01 の画像
tracks/S01_C02.mp4     S01-C02 の動画
```

拡張子は画像が `png`・`jpg`・`jpeg`、動画が `mp4`・`mov`・`webm`(大文字小文字は区別しない。WebP は不可)。動画は最後のコマで止まり、台本で `#visual (video loop)` と書いたカットだけループする。素材が無いカットは、`[render] default_image` があれば警告つきでそれに置き換え、無ければ失敗する。

吹き出しとト書きは縦書きで、画面に自動配置する。台本フォルダに `bubbles.json` があれば、そこに書かれた項目の位置・大きさを使う。自動配置の吹き出しが長すぎて収まらないときは、画面に収まる大きさに切り詰めて警告を出す(終了コード 1)。`bubbles.json` で手動に置いた項目の文字が保存された枠に収まらないときも、枠を必要な大きさまで広げて警告を出す(終了コード 1)。広げても画面に入らないときは、画面の大きさに切り詰めて枠の中で切って描き、警告を出す。フォントに無い文字は、項目ごとに警告を出して代わりの字形で描く。

出力は台本フォルダの `output.mp4`(H.264 + AAC、`-movflags +faststart`)。中間ファイルは `work/render/` に作る(削除してよい)。失敗したときは `output.mp4` を変えない。チャプターがあるときは、`output.mp4` への埋め込みと `output.chapters.txt` も出す(下の「チャプター」)。

終了コードは `build` と同じ: `0` 成功、`1` 警告あり(出力はできている)、`2` 失敗。

字幕で描かれるシーン(字幕モード)で台詞が四行以上になるときの停止は、失敗(`2`)ではなく終了コード `1` です。詳しくは次の「字幕モード」を参照。

主な失敗の理由:

- 素材が足りない・同じカットに複数ある(拡張子違いを含む)・画像のカットに動画が置かれているなど種類が台本と違う
- 動画の素材が HDR や BT.2020 など、BT.709 以外の色で明示されている
- `font_path` のフォントが読めない・縦書きに必要な機能が無い
- `full_dialogue.wav` が `timeline.json` と別の `build` のもの、`timeline.json` の版が違う、台本の長さが 0 または 24 時間超(`build` をやり直す)
- 設定値の範囲外、`bubbles.json` の誤り、ffmpeg が使えない・出力の検査に通らない

`config.toml` の `[render]` の主な設定(全項目は同梱の `config.toml` を参照):

| キー | 既定 | 意味 |
|---|---|---|
| `width` / `height` | 1920 / 1080 | 解像度(偶数) |
| `fps` | 30 | フレームレート |
| `fit` | `contain` | 素材の収め方(`contain` は余白あり、`cover` は切り取り) |
| `default_image` | なし | 素材が無いときの代わりの画像(絶対パス、または台本フォルダからの相対) |
| `font_path` | `C:\Windows\Fonts\YuGothM.ttc` | 縦書きに使うフォント(他の OS では指定が必要) |
| `jobs` | 1 | カットを同時に作る ffmpeg の数 |

### 字幕モード

台詞の見せ方の既定は `config.toml` の `[render] style` で決める(コマンドラインのオプションは無い)。これは台本で最初の `style=` が現れるまでの既定で、`style=` を書いたシーンではそちらが優先し、以後の `style=` のないシーンは直前のシーンの方式を引き継ぐ(下記)。

- `style = "bubble"`(既定・省略時): 台本の最初の `style=` より前のシーン(と最初の `#paragraph` より前の台詞)で、台詞を縦書きの吹き出しで出す(従来どおり)。
- `style = "subtitle"`: 台本の最初の `style=` より前のシーン(と最初の `#paragraph` より前の台詞)で、台詞を画面の最下段に横書きの字幕で出す。台詞の音声が鳴っている間だけ表示し、字幕の幅は画面の幅から左右の `margin` を除いたもの。本文は最大 3 行で、折り返しは字幕の幅と `font_size` による。発言者名(`@cast` の役名)は、帯の上辺の左上に接する囲みのラベルで出す(行数には数えない。役名が空ならラベルなし)。同じ時刻に複数の字幕が出るときは、下から上へ積み上げる。
- ト書きは字幕モードでも変わらない(縦書き・同じ枠・同じ自動配置)。字幕とト書きが時間も位置も重なると警告する(出力は作る。終了コード 1)。帯が見える(塗りが透明でない、または枠線がある)ときは帯とラベルの範囲で、帯が見えないときは画面に出るラベルと文字の範囲で判定する。
- 文字の大きさは `font_size` で、吹き出し・ト書き・字幕で共通。字幕だけの文字サイズの項目は無い。

台本の `#paragraph` の行の最後に `style=bubble` / `style=subtitle` を書くと、シーンごとに切り替えられる(例: `#paragraph[S02] 港の朝 style=subtitle`)。
- `style=` は行の最後の語だけが読まれる(名称の途中にあるものは名称の一部。複数あれば最後の 1 つ)。値は小文字の `bubble` / `subtitle` だけで、それ以外(空・`Bubble` など)はエラー(`build` は終了コード `2`)。
- 省略したシーンは直前のシーンの方式を引き継ぐ。台本の最初の `style=` より前のシーン(と最初の `#paragraph` より前の台詞)は `config.toml` の `[render] style` に従う。元に戻すときは `style=bubble` と書く。
- 字幕のシーンは上の字幕モードの規則(最大 3 行など)に従い、字幕の見た目の設定は全シーンで共通。ト書きはどちらのシーンでも出る。`number` は `style=` をそのまま残す。
- `bubbles` 画面には字幕のシーンの台詞は出ない。保存しても、そのシーンの台詞の手動配置は消さずに残す。

### カットの切替効果

台本の `#cut` と `#paragraph` の行に `transition=効果 [引数] 時間(ms)` を書くと、カットの切り替わりに効果を付けられる(`#paragraph` では名称の後ろ、`style=` の前。例: `#cut[C02] transition=fade 500` / `#cut[C03] transition=wipeleft #ff0000 800` / `#paragraph[S03] 港の昼 transition=pixelize 24 600`)。
- 効果は ffmpeg の `xfade` の効果名(58 種。`custom` を除く): `fade` / `wipeleft` / `wiperight` / `wipeup` / `wipedown` / `slideleft` / `slideright` / `slideup` / `slidedown` / `circlecrop` / `rectcrop` / `distance` / `fadeblack` / `fadewhite` / `radial` / `smoothleft` / `smoothright` / `smoothup` / `smoothdown` / `circleopen` / `circleclose` / `vertopen` / `vertclose` / `horzopen` / `horzclose` / `dissolve` / `pixelize` / `diagtl` / `diagtr` / `diagbl` / `diagbr` / `hlslice` / `hrslice` / `vuslice` / `vdslice` / `hblur` / `fadegrays` / `wipetl` / `wipetr` / `wipebl` / `wipebr` / `squeezeh` / `squeezev` / `zoomin` / `fadefast` / `fadeslow` / `hlwind` / `hrwind` / `vuwind` / `vdwind` / `coverleft` / `coverright` / `coverup` / `coverdown` / `revealleft` / `revealright` / `revealup` / `revealdown`。ほかの名前は `output.mp4` を作る前にエラーになる。
- 引数は省略でき、`#rrggbb` は色(どの効果にも書け、その色を挟んで切り替わる)、整数はブロックの大きさ(px。`pixelize` だけ)。同じ種類は 1 つまで。最後の整数が時間(ミリ秒、1 以上)。
- 切替の中央が `#cut` の位置になる(`n` コマなら `⌊n/2⌋` コマ前から `n − ⌊n/2⌋` コマ後まで)。総尺と音声との同期は変わらない。隣のカットより長いときは縮めて警告し、2 コマ未満になるときは効果なしの切り替えにする。
- 吹き出し・ト書き・字幕はカットと一緒に切り替わるので、次のカットの吹き出し・字幕は最大 `⌊n/2⌋` コマ早く出る。
- 動画全体の最初のカットの指定は、警告して無視する。
- 効果によっては、使っている ffmpeg の版で使えないことがある(`render` の開始時に確かめ、使えない効果は `output.mp4` を作る前にエラーになる)。大きさを指定した `pixelize` は遅く、1080p で切替 1 つにつき約 4 秒かかる。
- 既定は `config.toml` の `[render] transition = "fade 500"`(台本と同じ書式)。最初のカット以外のすべての境界に効き、台本の指定が優先する。その行だけ普通の切り替えに戻すときは `transition=cut` と書く(時間は書かない)。書かなければ従来と同じ。

### チャプター

台本に `#chapter 題名` を書くと、その位置(次の台詞の開始など、`#note` と同じ「その行の現在位置」)がチャプターの開始になる。題名は必須で、番号は付かない(`number` は何も書き込まない)。

```
#chapter はじめに
#paragraph[S01] 港の朝
[S01-L001] A:おはよう。
#chapter 港の朝
[S01-L002] B:今日も晴れだね。
```

`render` は、チャプターを `output.mp4` に埋め込み(再エンコードしない)、YouTube の説明欄に貼る `output.chapters.txt` を台本フォルダに書く。

```
0:00 はじめに
0:42 港の朝
```

- 1 時間以上は `h:mm:ss`、それ未満は `m:ss`。秒未満は切り捨て。説明欄にそのまま貼れば、YouTube がチャプターとして認識する。UTF-8(BOM なし)・改行 LF で、題名の中の改行は空白にする(1 チャプター 1 行)。
- チャプターの時刻は音声のミリ秒(切り捨て)で決め、コマ単位には揃えない(動画上のずれは 1 コマ未満)。
- mp4 のチャプターは必ず 0 から始まる。最初の `#chapter` が 0:00 より後のとき、`output.mp4` に埋め込んだ 1 つ目のチャプターは 0:00 から始まり、`output.chapters.txt` には台本どおりの時刻を書く(YouTube はどのみち先頭が 0:00 である必要があり、警告が出る)。
- チャプターが一つも無いときは `output.chapters.txt` を書かない。前回の `output.chapters.txt` があれば、古いタイムスタンプを貼り間違えないよう `output.chapters.stale.txt` に改名する(同名の古いファイルは上書き)。
- `config.toml` の `[render] chapter_auto = true` にすると、台本に `#chapter` が一つも無いとき、各 `#paragraph` をチャプターにする(開始はシーンの最初のカットの開始。題名はシーンの名称、無ければ `S02` のようなシーン番号)。`#chapter` が一つでもあれば、`#chapter` だけを使う(混ぜない)。
- 最初の `#paragraph` より前の `#chapter` は、先に台詞が無ければ最初のシーンに付く。
- YouTube の条件(先頭が `0:00`・3 つ以上・各 10 秒以上)を満たさないときは警告する(エラーではないが、終了コードは 1)。先頭が 0:00 でなくても、自動では直さない。動画の長さ以降の `#chapter` と、同じ開始時刻の 2 つ目以降も警告して無視する(`chapter_auto` では、同じ開始時刻のシーンは後のシーンを残し、長さ 0 の前のシーンを無視する)。
- `output.mp4` と `output.chapters.txt` は同じ段で置き換え、`render` が失敗したときはどちらも変えない(置き換えの 2 つの名前変更の間にプロセスの強制終了や停電が起きるごくまれな場合は、`output.chapters.txt` だけが新しくなることがある)。

字幕の見た目の設定(`[render]`。字幕として描かれるシーンで使う):

| キー | 既定 | 意味 |
|---|---|---|
| `subtitle_text_color` | `#FFFFFF` | 字幕の文字色 |
| `subtitle_outline_color` | `#000000` | 文字の縁取りの色 |
| `subtitle_outline_width` | 3.0 | 文字の縁取りの太さ(0 で縁取りなし) |
| `subtitle_band_fill` | `#000000` | 帯の塗り |
| `subtitle_band_opacity` | 0.0 | 帯の塗りの不透明度(0〜1) |
| `subtitle_band_stroke` | `#FFFFFF` | 帯の枠線の色 |
| `subtitle_band_stroke_width` | 0.0 | 帯の枠線の太さ(0 で枠なし) |
| `subtitle_padding` | 20 | 帯の内側の余白(本文を 1 文字以上確保できる大きさ) |
| `subtitle_margin_bottom` | 40 | 画面の下端から帯までの余白 |
| `subtitle_show_speaker` | `true` | 発言者名のラベルを出すか(`false` で出さない。ラベルの分の高さも取らない) |
| `speaker_text_color` | `#FFFFFF` | 発言者名の文字色 |
| `speaker_fill` | `#333333` | 発言者名の囲いの塗り |
| `speaker_stroke` | `#FFFFFF` | 発言者名の囲いの枠線の色 |
| `speaker_stroke_width` | 2.0 | 発言者名の囲いの枠線の太さ |
| `speaker_padding` | 10 | 発言者名の囲いの内側の余白 |

台詞が四行以上になるとき、または同時に出る字幕の積み上げが画面に収まらないときは、`render` は `output.mp4` を作らず(前回の `output.mp4` も変えず)、該当する台詞をすべて `Process.log` に警告として書き、終了コード `1` で終わる。「台詞が四行以上」の警告には、台詞の ID・役名・行数・本文が入る。直し方は、台本の台詞を短く分け、`number`(新しい台詞に番号を付ける)と `build` をやり直してから `render` をやり直す。台本を直しても `build` をやり直さないと、`render` は台本が `build` の後に変わったという警告を出し、古いタイムラインのまま進む。

`bubbles` は、字幕として描かれるシーンの台詞を出さず、ト書きだけを出す。保存しても、`bubbles.json` にある台詞の手動配置は消さずに残す(吹き出しに戻せば使われる)。`bubbles` 画面での文字サイズの設定は未対応。

性能試験(手動、30 分以上かかることがある): `cargo test -p s2v-cli --release --test render_perf -- --ignored --nocapture`

## 出力(台本フォルダ)

```
台本フォルダ
|-台本.txt
|-full_dialogue.wav
|-output.mp4            完成動画。④最終合成が出力する(①は作らない。あれば build が output.stale.mp4 に改名する)
|-output.stale.mp4      改名された古い完成動画(次の build で上書きされる)
|-output.chapters.txt   render が書く YouTube 説明欄用のチャプター(#chapter か chapter_auto があるとき)
|-Process.log           ログ(台本フォルダ直下)
|-voices/               収録音声(--voice-dir 省略時の既定)
|   |-S01_L0001.wav
|-timeline/
|   |-subtitles.srt
|   |-timeline.fcpxml
|   |-timeline.json
|-tracks/               音声トラック dialogue.wav / bgm.wav / se.wav(将来の映像素材他もここ)
|-work/                 中間ファイル(resampled/ lines/ lines_prefade/ cache.json)
```

`build` は台本のあるフォルダに直接出力する(台本名のサブフォルダは作らない)。`output.mp4` は ④最終合成が出力するもので、①は作らない。前回の `output.mp4` があれば、出力を始める時点で `output.stale.mp4` に改名する(前の `output.stale.mp4` は上書き)。`voices/` は収録の置き場で、①は読むだけ。

| ファイル | 内容 |
|---|---|
| `full_dialogue.wav` | 台詞・BGM・SE の合成(24bit、マスターのソフトリミッタ後) |
| `tracks/dialogue.wav` `tracks/bgm.wav` `tracks/se.wav` | 動画編集ソフト用の別トラック(32bit 浮動小数、マスター前) |
| `timeline/timeline.json` | 後続工程が読む正本(schema_version 3。`scenes[].cuts[]`・`scenes[].notes[]` を持ち、`scenes[].visual` は廃止。台本と音声の SHA-256 を記録) |
| `timeline/subtitles.srt` | 字幕 |
| `timeline/timeline.fcpxml` | Filmora 向け(3つのトラックを3レーンに配置) |
| `Process.log` | 処理の記録・警告・エラー |
| `work/` | 中間ファイル(削除してよい) |

次の場合は、何も書かず・消さずに終了コード 2 で止まります: 収録フォルダ(`--voice-dir`、省略時は `voices/`)が `work/`・`tracks/`・`timeline/` のどれかと同じ場所(相対パス・存在しないパス・大文字小文字違いも同じ場所とみなします)、台本のファイル名が予約名(`full_dialogue.wav`・`Process.log`・`output.mp4`・`output.stale.mp4`・`output.chapters.txt`・`output.chapters.txt.tmp`・`output.chapters.stale.txt`・`bubbles.json`・`bubbles.json.bak`・`.script2video.lock`・`prompts`)のどれか(大文字小文字は区別しません。`voices.txt` などは問題ありません)、`work/`・`tracks/`・`timeline/`(と既定の `voices/`)がリンク(シンボリックリンク・ジャンクション)または台本フォルダの外を指している場合。

## ①a の完了条件の確認

実収録の素材(複数の収録セッション・音量の異なる台詞を含む)で、次を行う。

1. 設定ファイルの `[normalize] dump_prefade = true` にして `build` する。
2. `cargo run -p s2v-cli --example verify_loudness -- <台本フォルダ>` を実行し、すべて `OK` になることを確かめる。

確認の内容: 測定範囲が 400ms 以上の台詞は、フェード前の音量が目標の ±1 LU に入ること。400ms 未満の台詞は、適用ゲインが「目標 − 測定値」と一致すること。ゲインが制限に掛かった台詞は対象外。出力は何も書き換えない。

終了コード: 0=すべて OK、1=不合格あり、2=確認できない(`timeline/timeline.json`・`work/cache.json`・`work/lines_prefade/` がない、確認できる台詞が 0 件など)。

## ライセンス

Copyright (C) 2026 村上孝伸(宇摩コードワークス / UmaCodeWorks)

本ソフトウェアは [GNU General Public License v3.0 以降(GPL-3.0-or-later)](LICENSE) で公開しています。無保証です。
組み込んでいるオープンソースのクレートのライセンスは [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) にまとめています。
動画の書き出しに使う ffmpeg は同梱せず、別のプログラムとして呼び出します。

