#!/usr/bin/env bash
# Script2Video の Linux(Ubuntu 26.04 x86_64)向け導入スクリプト。
#
# 使い方(展開したフォルダの中で):
#   ./install.sh            自分のユーザー用に ~/.local/bin へ入れる
#   ./install.sh --system   全ユーザー用に /usr/local/bin へ入れる(sudo が要る)
#   ./install.sh --no-apt   apt での依存パッケージの導入を省く
#   ./install.sh --force    Ubuntu 26.04 以外でも続ける(動く保証はない)
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
system=0; use_apt=1; force=0
for a in "$@"; do
    case "$a" in
        --system) system=1 ;;
        --no-apt) use_apt=0 ;;
        --force)  force=1 ;;
        -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "不明な引数: $a" >&2; exit 2 ;;
    esac
done

[ -x "$here/script2video" ] || { echo "script2video が見つかりません(展開したフォルダの中で実行してください)" >&2; exit 1; }

# 1. 環境の確認。このバイナリは Ubuntu 26.04(glibc 2.43)でビルドしている。
. /etc/os-release 2>/dev/null || true
if [ "${ID:-}" != "ubuntu" ] || [ "${VERSION_ID:-}" != "26.04" ] || [ "$(uname -m)" != "x86_64" ]; then
    echo "このパッケージは Ubuntu 26.04(x86_64)専用です。検出: ${PRETTY_NAME:-不明} / $(uname -m)" >&2
    if [ "$force" -ne 1 ]; then echo "続けるには --force を付けてください。" >&2; exit 1; fi
    echo "--force が指定されたので続けます。" >&2
fi

sudo_cmd=""
if [ "$(id -u)" -ne 0 ]; then sudo_cmd="sudo"; fi

# 2. 依存パッケージ。ffmpeg・ffprobe は動画の出力に、フォントは吹き出し・字幕の描画に使う。
if [ "$use_apt" -eq 1 ]; then
    echo "依存パッケージを入れます(ffmpeg、libssl3t64、zlib1g、libzstd1、libgcc-s1、fonts-noto-cjk)"
    $sudo_cmd apt-get update
    $sudo_cmd apt-get install -y ffmpeg libssl3t64 zlib1g libzstd1 libgcc-s1 fonts-noto-cjk
fi

# 3. 本体と文書を置く。
if [ "$system" -eq 1 ]; then
    bin_dir=/usr/local/bin; doc_dir=/usr/local/share/doc/script2video; as="$sudo_cmd"
else
    bin_dir="$HOME/.local/bin"; doc_dir="$HOME/.local/share/doc/script2video"; as=""
fi
$as install -d "$bin_dir" "$doc_dir"
$as install -m 755 "$here/script2video" "$bin_dir/script2video"
for f in "Operating Manual.html" README.md LICENSE THIRD-PARTY-NOTICES.txt INSTALL-linux.md; do
    [ -f "$here/$f" ] && $as install -m 644 "$here/$f" "$doc_dir/$f"
done
echo "導入先: $bin_dir/script2video(文書: $doc_dir)"

# 4. 確認。
status=0
"$bin_dir/script2video" --version || status=1
for c in ffmpeg ffprobe; do
    command -v "$c" >/dev/null 2>&1 && echo "$c: $(command -v "$c")" || { echo "[警告] $c が見つかりません" >&2; status=1; }
done
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "[注意] $bin_dir が PATH にありません。~/.profile などに export PATH=\"$bin_dir:\$PATH\" を足してください。" ;;
esac
font_info="$(fc-match -f '%{family}|%{file}' 'Noto Sans CJK JP' 2>/dev/null || true)"
case "${font_info%%|*}" in
    *CJK*) echo "縦書きのフォント: config.toml の [bubbles] font_path = \"${font_info#*|}\" を指定してください。" ;;
    *) echo "[警告] 日本語フォント(Noto Sans CJK JP)が見つかりません。fonts-noto-cjk を入れてください。" >&2; status=1 ;;
esac
exit "$status"
