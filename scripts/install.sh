#!/usr/bin/env bash
# Installation d'Ori sous Linux (Arch / EndeavourOS, Debian / Ubuntu / Kali).
# Usage : bash scripts/install.sh
set -euo pipefail

cd "$(dirname "$0")/.."

log()  { printf '\n\033[1;32m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[1;33m%s\033[0m\n' "$*"; }
have() { command -v "$1" >/dev/null 2>&1; }

warn "Espace requis : environ 30 Go (modèles Ollama, compilation Rust)."

# ───── Distribution ─────
. /etc/os-release
DISTRO_IDS="${ID:-} ${ID_LIKE:-}"
case "$DISTRO_IDS" in
  *arch*)            PM=pacman ;;
  *debian*|*ubuntu*) PM=apt ;;
  *) echo "Distribution non prise en charge ($ID). Voir README.md pour les dépendances."; exit 1 ;;
esac

# ───── Dépendances système Tauri ─────
if [ "$PM" = pacman ]; then
  log "Dépendances système (pacman)"
  sudo pacman -S --needed --noconfirm base-devel pkgconf openssl curl wget file \
    webkit2gtk-4.1 gtk3 libayatana-appindicator librsvg xdotool
else
  log "Dépendances système (apt)"
  sudo apt update
  sudo apt install -y build-essential pkg-config libssl-dev curl wget file \
    libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
    libxdo-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev
fi

# ───── Rust ─────
if ! have cargo; then
  log "Installation de Rust (rustup)"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
fi
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

# ───── Node.js (>= 22.18 requis par open-bot-avatar) ─────
node_ok() {
  node -e 'const [a, b] = process.versions.node.split(".").map(Number); process.exit(a > 22 || (a === 22 && b >= 18) ? 0 : 1)' 2>/dev/null
}
if ! have node || ! node_ok; then
  log "Installation de Node.js 22"
  if [ "$PM" = pacman ]; then
    sudo pacman -S --needed --noconfirm nodejs npm
  else
    curl -fsSL https://deb.nodesource.com/setup_22.x | sudo -E bash -
    sudo apt install -y nodejs
  fi
fi

# ───── Ollama ─────
if ! have ollama; then
  log "Installation d'Ollama"
  curl -fsSL https://ollama.com/install.sh | sh
fi
if ! curl -fsS http://localhost:11434/api/tags >/dev/null 2>&1; then
  log "Démarrage d'Ollama"
  sudo systemctl start ollama 2>/dev/null || {
    mkdir -p "$HOME/.cache"
    nohup ollama serve >"$HOME/.cache/ori-ollama.log" 2>&1 &
  }
  sleep 3
fi

# ───── Modèles Ollama (config/models.json : texte par niveau + vision) ─────
log "Modèles Ollama"
MODELS=$(node -e 'console.log(Object.values(require("./config/models.json")).join(" "))')
INSTALLED=$(ollama list | awk 'NR>1 {print $1}')
for m in $MODELS; do
  if grep -qx "$m" <<<"$INSTALLED"; then
    echo "✓ $m déjà présent"
  else
    ollama pull "$m"
  fi
done

# ───── Projet : npm, icônes, build release ─────
log "Dépendances npm"
npm install

log "Vérification TypeScript"
npm run build

log "Génération des icônes"
npm run icon

log "Compilation release (binaire seul)"
npm run tauri build -- --no-bundle

BIN="src-tauri/target/release/ori"
if [ ! -x "$BIN" ]; then
  warn "Binaire introuvable : $BIN. La compilation a échoué ?"
  exit 1
fi

# ───── Démarrage automatique (optionnel) ─────
read -r -p "Lancer Ori au démarrage de la session ? [o/N] " ans
if [[ "$ans" =~ ^[oOyY]$ ]]; then
  mkdir -p "$HOME/.config/autostart"
  cat > "$HOME/.config/autostart/ori.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Ori
Exec=$PWD/$BIN
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
  echo "Entrée créée : ~/.config/autostart/ori.desktop"
fi

log "Ori est prêt"
echo "Lancer : $PWD/$BIN"
