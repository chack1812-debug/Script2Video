# Script2Video Linux 版の導入

## 動作環境

- **Ubuntu 26.04 LTS(x86_64)専用**。このバイナリは Ubuntu 26.04(glibc 2.43)でビルドしており、それより古い Ubuntu やほかのディストリビューションでは動かない。WSL2 の Ubuntu 26.04 でも使える。
- 必要なパッケージ(`install.sh` が apt で入れる):

| パッケージ | 用途 |
| --- | --- |
| `ffmpeg`(`ffprobe` を含む) | 動画・音声の出力と解析 |
| `libssl3t64` | エンジンへの HTTP 接続(動的リンク) |
| `zlib1g`・`libzstd1`・`libgcc-s1` | 本体の実行時依存 |
| `fonts-noto-cjk` | 吹き出し・ト書き・字幕の描画(縦書きに使う日本語フォント) |

## 導入

```bash
tar -xzf Script2Video_v<版>_linux-x86_64.tar.gz
cd Script2Video_v<版>
./install.sh             # 自分のユーザー用(~/.local/bin)
./install.sh --system    # 全ユーザー用(/usr/local/bin、sudo が要る)
```

オプション: `--no-apt`(apt の導入を省く)、`--force`(Ubuntu 26.04 以外でも続ける。動く保証はない)。

`~/.local/bin` が PATH に無いときは、`~/.profile` に `export PATH="$HOME/.local/bin:$PATH"` を足す。

## 手で入れる場合

```bash
sudo apt-get update
sudo apt-get install -y ffmpeg libssl3t64 zlib1g libzstd1 libgcc-s1 fonts-noto-cjk
install -m 755 script2video ~/.local/bin/script2video
script2video --version
```

## 設定

縦書きのフォントは `config.toml` の `[bubbles]` の `font_path` に指定する(他の OS では必須)。`install.sh` が最後に、見つかったフォントのパスを表示する。

## 音声合成エンジン(任意)

- **VOICEVOX**: [VOICEVOX ENGINE](https://github.com/VOICEVOX/voicevox_engine/releases) の Linux 版を、`~/.local/share/voicevox-engine/`・`/opt/voicevox_engine/`・`/opt/voicevox-engine/` のどれかに置く(`run` に実行権限が要る)。自動で探して起動する。
- **XTTS**: 自動では探さない。`config.toml` の `[xtts]` に `exe_path` と `args` を指定する。ライセンス上、ボイスクローンの用途でだけ使える。
- **AivisSpeech**: Linux 版は対応していない。`aivis` の話者の台詞をこれから合成する必要があるとき、`build` は終了コード 2 で止まる。

詳しい使い方は `Operating Manual.html` と `README.md` を参照。
