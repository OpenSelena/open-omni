#!/usr/bin/env sh
set -eu

# Open Omni Installer (Rust binary)
# Usage: curl -fsSL https://mint.dev.cv | sh
#        or: sh install.sh

if [ -t 1 ]; then
  BOLD="\033[1m"; DIM="\033[2m"; RESET="\033[0m"; ORANGE="\033[38;2;217;119;87m"; GREEN="\033[32m"; RED="\033[31m"
else
  BOLD=""; DIM=""; RESET=""; ORANGE=""; GREEN=""; RED=""
fi

printf "\n"
printf "$ORANGE$BOLD  ___                   ___             _ $RESET\n"
printf "$ORANGE$BOLD / _ \\ _ __   ___ _ __ / _ \\ _ __ ___  ua (_)\n"
printf "$ORANGE$BOLD| | | | '_ \\ | | | '_ \\| | | | '_ \\ | '_ \\ | |$RESET\n"
printf "$ORANGE$BOLD| |_| | |_) |  __/ | | | |_| | | | | | | | | |$RESET\n"
printf "$ORANGE$BOLD \\___/| .__/ \\___|_| |_| |_|_| |_|_|_| |_|$RESET\n"
printf "$ORANGE$BOLD      |_|                                      $RESET\n"
printf "\n"
printf "$DIM  Open Omni installer — grab any video from your terminal.$RESET\n\n"

OS=$(uname -s)
ARCH=$(uname -m)
case "$OS" in
  Linux) OS_PART="linux" ;;
  Darwin) OS_PART="macos" ;;
  *) printf "$RED""Error: unsupported operating system: $OS$RESET\n"; exit 1 ;;
esac
case "$ARCH" in
  x86_64|amd64) ARCH_PART="x86_64" ;;
  arm64|aarch64) ARCH_PART="arm64"; if [ "$OS_PART" = "linux" ]; then ARCH_PART="aarch64"; fi ;;
  *) printf "$RED""Error: unsupported architecture: $ARCH$RESET\n"; exit 1 ;;
esac

ASSET="open-omni-$OS_PART-$ARCH_PART.tar.gz"
URL="https://github.com/OpenSelena/open-omni/releases/latest/download/$ASSET"
DEST_DIR="$HOME/.open-omni/bin"
mkdir -p "$DEST_DIR"

printf "  Downloading $ASSET... "
TMP_TARBALL=$(mktemp)
TMP_DIR=$(mktemp -d)
trap 'rm -f "$TMP_TARBALL"; rm -rf "$TMP_DIR"' EXIT
if ! curl -fsSL "$URL" -o "$TMP_TARBALL"; then
  printf "$RED""failed$RESET\n"
  printf "\n$RED""Error: could not download the Open Omni binary for $OS_PART-$ARCH_PART.$RESET\n"
  printf "A prebuilt release may not exist yet for this platform. Build from source instead:\n"
  printf "  git clone https://github.com/OpenSelena/open-omni.git && cd open-omni && cargo build --release\n\n"
  exit 1
fi
tar -xzf "$TMP_TARBALL" -C "$TMP_DIR"
BIN_SRC=$(find "$TMP_DIR" -name open-omni -type f | head -n 1)
if [ -z "$BIN_SRC" ]; then
  printf "$RED""failed$RESET\n"
  printf "\n$RED""Error: downloaded archive did not contain an open-omni binary.$RESET\n\n"
  exit 1
fi
printf "$GREEN""done$RESET\n"

printf "  Installing to $DEST_DIR... "
cp "$BIN_SRC" "$DEST_DIR/open-omni"
chmod +x "$DEST_DIR/open-omni"
for alias in openomni omni oo; do
  ln -sf "$DEST_DIR/open-omni" "$DEST_DIR/$alias"
done
printf "$GREEN""done$RESET\n"

printf "  Updating PATH... "
case ":$PATH:" in
  *":$DEST_DIR:"*) printf "$DIM""already on PATH$RESET\n" ;;
  *)
    for rc in "$HOME/.profile" "$HOME/.bashrc" "$HOME/.zshrc"; do
      if [ -f "$rc" ] && ! grep -q ".open-omni/bin" "$rc" 2>/dev/null; then
        printf '\nexport PATH="%s:$PATH"\n' "$DEST_DIR" >> "$rc"
      fi
    done
    printf "$GREEN""added$RESET $DIM(restart your shell or export PATH)$RESET\n" ;;
esac

printf "  Checking yt-dlp... "
if command -v yt-dlp >/dev/null 2>&1; then
  printf "$GREEN""found$RESET\n"
else
  printf "$DIM""will auto-fetch on first run$RESET\n"
fi

printf "  Checking ffmpeg... "
if command -v ffmpeg >/dev/null 2>&1; then
  printf "$GREEN""found$RESET\n"
else
  printf "$DIM""install ffmpeg for audio extraction/merging$RESET\n"
fi

printf "\n"
printf "$GREEN$BOLD  Open Omni installed successfully!$RESET\n\n"
printf "  Run it now:\n"
printf "    $BOLD""open-omni <url>$RESET    $DIM# straight to the format picker$RESET\n"
printf "    $BOLD""open-omni$RESET          $DIM# interactive home screen$RESET\n"
printf "\n"
