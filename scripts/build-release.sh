#!/usr/bin/env bash
set -euo pipefail

# Reproducible macOS release packager for Dolphin Download Manager (DDM).
# Produces dist-release/ containing:
#   - Dolphin Download Manager.dmg
#   - Dolphin Download Manager.app
#   - browser-extension/chrome/ & browser-extension/firefox/
#   - ddm & ddm-native-host release binaries
#   - Tarayici-Eklentisini-Kur.command & KURULUM.txt

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
export PATH="${HOME}/.cargo/bin:/opt/homebrew/bin:${PATH}"

DIST_DIR="${REPO_ROOT}/dist-release"
APP_NAME="Dolphin Download Manager.app"
APP_BUNDLE="${REPO_ROOT}/target/release/bundle/macos/${APP_NAME}"
DMG_DIR="${REPO_ROOT}/target/release/bundle/dmg"

echo "==> [1/5] Testing & building browser extension..."
(
  cd "${REPO_ROOT}/extensions/browser-extension"
  bun install
  bun test
  bun run build
)

echo "==> [2/5] Testing & building desktop frontend..."
(
  cd "${REPO_ROOT}/apps/desktop"
  bun install
  bun test
  bun run build
)

echo "==> [3/5] Building release Rust binaries (ddm, ddm-native-host)..."
cargo build --release -p ddm-cli -p ddm-native-host --manifest-path "${REPO_ROOT}/Cargo.toml"

echo "==> [4/5] Building Tauri macOS application bundle..."
(
  cd "${REPO_ROOT}/apps/desktop"
  if ! bunx tauri build; then
    echo "WARN: 'tauri build' full DMG script failed; falling back to '--bundles app' + hdiutil..."
    bunx tauri build --bundles app
  fi
)

if [[ ! -d "${APP_BUNDLE}" ]]; then
  echo "ERROR: Missing app bundle at ${APP_BUNDLE}" >&2
  exit 1
fi

DMG_SOURCE="$(find "${DMG_DIR}" -maxdepth 1 -name '*.dmg' -print -quit 2>/dev/null || true)"
if [[ -z "${DMG_SOURCE}" || ! -f "${DMG_SOURCE}" ]]; then
  echo "==> Creating compressed DMG with hdiutil fallback..."
  STAGE_DMG="$(mktemp -d)"
  trap 'rm -rf "${STAGE_DMG}"' EXIT
  cp -R "${APP_BUNDLE}" "${STAGE_DMG}/"
  ln -s /Applications "${STAGE_DMG}/Applications"
  mkdir -p "${DMG_DIR}"
  DMG_SOURCE="${DMG_DIR}/Dolphin Download Manager.dmg"
  hdiutil create -volname "Dolphin Download Manager" -srcfolder "${STAGE_DMG}" -ov -format UDZO "${DMG_SOURCE}"
fi

echo "==> Verifying .app bundle & .dmg image..."
if [[ ! -f "${APP_BUNDLE}/Contents/Resources/icon.icns" ]]; then
  echo "ERROR: icon.icns missing from ${APP_BUNDLE}/Contents/Resources/" >&2
  exit 1
fi
if ! grep -q "<string>icon.icns</string>" "${APP_BUNDLE}/Contents/Info.plist"; then
  echo "ERROR: Info.plist does not reference icon.icns" >&2
  exit 1
fi
hdiutil verify "${DMG_SOURCE}"

echo "==> [5/5] Assembling dist-release/..."
rm -rf "${DIST_DIR}"
mkdir -p "${DIST_DIR}/browser-extension"

cp -R "${APP_BUNDLE}" "${DIST_DIR}/${APP_NAME}"
cp "${DMG_SOURCE}" "${DIST_DIR}/Dolphin Download Manager.dmg"
cp -R "${REPO_ROOT}/extensions/browser-extension/dist/chrome" "${DIST_DIR}/browser-extension/chrome"
cp -R "${REPO_ROOT}/extensions/browser-extension/dist/firefox" "${DIST_DIR}/browser-extension/firefox"
cp "${REPO_ROOT}/target/release/ddm-native-host" "${DIST_DIR}/ddm-native-host"
cp "${REPO_ROOT}/target/release/ddm" "${DIST_DIR}/ddm"
chmod +x "${DIST_DIR}/ddm-native-host" "${DIST_DIR}/ddm"

cat > "${DIST_DIR}/Tarayici-Eklentisini-Kur.command" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

find_native_host() {
  for candidate in \
    "${SCRIPT_DIR}/ddm-native-host" \
    "/Applications/Dolphin Download Manager.app/Contents/Resources/ddm-native-host" \
    "${SCRIPT_DIR}/Dolphin Download Manager.app/Contents/Resources/ddm-native-host"; do
    if [[ -x "${candidate}" ]]; then
      echo "${candidate}"
      return 0
    fi
  done
  return 1
}

find_extension_dir() {
  local browser="$1"
  for candidate in \
    "${SCRIPT_DIR}/browser-extension/${browser}" \
    "/Applications/Dolphin Download Manager.app/Contents/Resources/browser-extension/${browser}" \
    "${SCRIPT_DIR}/Dolphin Download Manager.app/Contents/Resources/browser-extension/${browser}"; do
    if [[ -d "${candidate}" ]]; then
      echo "${candidate}"
      return 0
    fi
  done
  return 1
}

clear || true
echo "=============================================================="
echo "  Dolphin Download Manager (DDM) - Tarayici Eklentisi Kurulumu"
echo "=============================================================="
echo ""

if ! HOST_BIN="$(find_native_host)"; then
  echo "HATA: ddm-native-host ikili dosyasi bulunamadi."
  echo "Lutfen Dolphin Download Manager paketini eksiksiz cikardiginizdan emin olun."
  read -r -p "Kapatmak icin Enter'a basin..."
  exit 1
fi

echo "[1/3] Native Messaging Host (Chrome / Brave / Edge / Firefox) kaydediliyor..."
"${HOST_BIN}" --install
echo ""

CHROME_EXT_DIR="$(find_extension_dir chrome || true)"
FIREFOX_EXT_DIR="$(find_extension_dir firefox || true)"

if [[ -n "${CHROME_EXT_DIR}" ]]; then
  echo "[2/3] Finder Chrome/Brave/Edge eklenti klasorune aciliyor:"
  echo "      ${CHROME_EXT_DIR}"
  open "${CHROME_EXT_DIR}" || true
else
  echo "[2/3] UYARI: browser-extension/chrome klasoru bulunamadi."
fi

echo "[3/3] Yuklu Chromium tarayicilari kontrol ediliyor..."
if [[ -d "/Applications/Google Chrome.app" ]]; then
  open -a "Google Chrome" || true
fi
if [[ -d "/Applications/Brave Browser.app" ]]; then
  open -a "Brave Browser" || true
fi
if [[ -d "/Applications/Microsoft Edge.app" ]]; then
  open -a "Microsoft Edge" || true
fi

echo ""
echo "--------------------------------------------------------------"
echo "Chrome / Brave / Edge icin Adimlar:"
echo "  1. Adres cubuguna sunu yazin: chrome://extensions"
echo "     (Brave: brave://extensions  |  Edge: edge://extensions)"
echo "  2. Sag ustten 'Gelistirici modu' (Developer mode) anahtarini acin."
echo "  3. 'Paketten cikarilmis oge yukle' (Load unpacked) dugmesine tiklayin."
echo "  4. Acilan Finder penceresindeki 'chrome' klasorunu secin:"
echo "     ${CHROME_EXT_DIR:-browser-extension/chrome}"
echo ""
echo "Firefox icin Adimlar:"
echo "  1. Adres cubuguna sunu yazin: about:debugging#/runtime/this-firefox"
echo "  2. 'Gecici Eklenti Yukle...' dugmesine tiklayin."
echo "  3. Su dosyayi secin:"
echo "     ${FIREFOX_EXT_DIR:-browser-extension/firefox}/manifest.json"
echo "--------------------------------------------------------------"
echo ""
echo "Istege bagli: Chrome/Brave uzanti sayfasinda gorunen 'Kimlik' (ID) kodunu"
echo "yapıştırıp Enter'a basarsaniz Native Messaging izni o kimlige ozel sabitlenir."
read -r -p "Uzanti Kimligi (bos birakip Enter'a basabilirsiniz): " EXT_ID
if [[ -n "${EXT_ID// }" ]]; then
  "${HOST_BIN}" --install --chrome-id "${EXT_ID// }"
  echo "Ozel uzanti kimligi kaydedildi: ${EXT_ID// }"
fi

echo ""
echo "Kurulum tamamlandi! Dolphin Download Manager uygulamasini acik tutarak"
echo "tarayicidan indirmeleri ve videolari yakalayabilirsiniz."
read -r -p "Pencereyi kapatmak icin Enter'a basin..."
EOF
chmod +x "${DIST_DIR}/Tarayici-Eklentisini-Kur.command"

cat > "${DIST_DIR}/KURULUM.txt" <<'EOF'
====================================================================
  Dolphin Download Manager (DDM) — Kurulum Rehberi (macOS)
====================================================================

1. MASAÜSTÜ UYGULAMASINI KURMA
--------------------------------------------------------------------
Yöntem A (.dmg Disk Kalıbı ile):
  1. "Dolphin Download Manager.dmg" dosyasına çift tıklayın.
  2. Açılan pencerede "Dolphin Download Manager.app" simgesini
     "Applications" (Uygulamalar) klasörüne sürükleyin.
  3. Uygulamalar klasöründen Dolphin Download Manager'ı açın.

Yöntem B (Doğrudan .app ile):
  - "Dolphin Download Manager.app" dosyasını doğrudan
    /Applications (Uygulamalar) klasörüne taşıyabilirsiniz.

Not (macOS Gatekeeper Uyarısı Çıkarsa):
  - Uygulama imzasız yerel derleme olduğu için ilk açılışta macOS
    uyarı verirse: Uygulamaya Sağ Tık -> "Aç" deyin veya Terminal'de
    şu komutu çalıştırın:
      xattr -cr "/Applications/Dolphin Download Manager.app"


2. TARAYICI EKLENTİSİ VE 1-TIK ENTEGRASYON
--------------------------------------------------------------------
En kolay kurulum için bu klasördeki "Tarayici-Eklentisini-Kur.command"
dosyasına çift tıklayın. Betik:
  - Chrome, Chromium, Brave, Edge ve Firefox için Native Messaging
    kaydını (ddm-native-host --install) otomatik yapar.
  - Finder'ı doğrudan "browser-extension/chrome" klasörüne açar.
  - Adım adım yönlendirmeyi gösterir.

Alternatif (Uygulama İçi 1-Tık Kurulum):
  1. Dolphin Download Manager uygulamasını açın.
  2. Sağ üstten Ayarlar -> "Tarayıcı Entegrasyonu" sekmesine girin.
  3. "Native Host Kur" düğmesine tıklayın.
  4. "Eklenti Klasörünü Göster" düğmesi ile eklenti klasörünü açın.

Tarayıcıda Eklentiyi Yükleme:
  - Google Chrome / Brave / Edge:
    1. chrome://extensions (Brave: brave://extensions, Edge: edge://extensions)
       adresini açın.
    2. Sağ üstten "Geliştirici modu"nu (Developer mode) açın.
    3. "Paketten çıkarılmış öğe yükle" (Load unpacked) düğmesine tıklayın
       ve "browser-extension/chrome" klasörünü seçin.

  - Mozilla Firefox:
    1. about:debugging#/runtime/this-firefox adresini açın.
    2. "Geçici Eklenti Yukle..." (Load Temporary Add-on...) düğmesine
       tıklayın ve "browser-extension/firefox/manifest.json" dosyasını seçin.


3. İSTEĞE BAĞLI: CLI VE FFMPEG
--------------------------------------------------------------------
- Terminal aracı: Bu klasördeki "ddm" ikili dosyasını /usr/local/bin
  veya PATH içindeki bir klasöre kopyalayarak "ddm --help" ile
  komut satırından indirme başlatabilirsiniz.
- HLS/DASH video birleştirme (.mp4) için Homebrew ile FFmpeg kurun:
    brew install ffmpeg
====================================================================
EOF

echo ""
echo "==> Build & packaging complete! Contents of dist-release/:"
ls -lh "${DIST_DIR}"
ls -lh "${DIST_DIR}/browser-extension"
