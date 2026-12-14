<div align="center">

<img src="assets/brand/app-icon-1024.png" alt="Dolphin Download Manager logosu" width="128" height="128">

# Dolphin Download Manager

**Rust ile yazılmış, hızlı, açık kaynaklı ve çok platformlu indirme yöneticisi ve indirme hızlandırıcı.**

Çok bağlantılı parçalı indirme · HLS / DASH video yakalama · Altyazı · Zamanlayıcı · Tarayıcı eklentisi · Komut satırı

[![Son sürüm](https://img.shields.io/github/v/release/ynsmrtpc/dolphindownloadmanager?style=flat-square&color=0e7490&label=s%C3%BCr%C3%BCm)](https://github.com/ynsmrtpc/dolphindownloadmanager/releases/latest)
[![İndirme](https://img.shields.io/github/downloads/ynsmrtpc/dolphindownloadmanager/total?style=flat-square&color=0e7490&label=indirme)](https://github.com/ynsmrtpc/dolphindownloadmanager/releases)
[![Derleme](https://img.shields.io/github/actions/workflow/status/ynsmrtpc/dolphindownloadmanager/release.yml?style=flat-square&label=derleme)](https://github.com/ynsmrtpc/dolphindownloadmanager/actions/workflows/release.yml)
[![Lisans: MIT](https://img.shields.io/badge/lisans-MIT-blue?style=flat-square)](#lisans)
<br>
![Windows](https://img.shields.io/badge/Windows-0078D6?style=flat-square&logo=windows&logoColor=white)
![macOS](https://img.shields.io/badge/macOS-000000?style=flat-square&logo=apple&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-FCC624?style=flat-square&logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-000000?style=flat-square&logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri_v2-24C8DB?style=flat-square&logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React_19-20232A?style=flat-square&logo=react&logoColor=61DAFB)

[English](README.md) · **Türkçe**

[İndir](#indir) · [Özellikler](#özellikler) · [Tarayıcı eklentisi](#tarayıcı-eklentisi) · [Komut satırı](#komut-satırı-ddm) · [Kaynaktan derleme](#kaynaktan-derleme)

</div>

---

## Dolphin nedir?

Dolphin Download Manager (DDM), Internet Download Manager (IDM) gibi kapalı kaynaklı indirme yöneticilerine ücretsiz ve açık kaynaklı bir alternatiftir. **Windows, macOS ve Linux** üzerinde yerel uygulama olarak çalışır.

Her dosyayı **32 paralel bağlantıya** kadar böler, her parçayı doğrudan diskteki son yerine yazar; çökme ya da bağlantı kopması sonrasında kaldığı yerden devam eder. Tarayıcı eklentisi indirmeleri ve **akış videolarını (HLS `.m3u8`, DASH `.mpd`, YouTube)** altyazılarıyla birlikte yakalar, FFmpeg bunları tek bir `.mp4` dosyasında birleştirir.

İndirme motoru bir Rust kütüphanesidir (`ddm-core`). Masaüstü uygulaması, `ddm` komut satırı aracı ve tarayıcı köprüsü bu motoru kullanır ve aynı indirme veritabanını paylaşır.

<a id="indir"></a>

## İndir

Sisteminize uygun kurulum dosyasını **[son sürüm](https://github.com/ynsmrtpc/dolphindownloadmanager/releases/latest)** sayfasından alın:

| Platform | Dosya |
|---|---|
| **Windows** 10 / 11 (x64) | `Dolphin.Download.Manager_x.y.z_x64-setup.exe` veya `_x64_en-US.msi` |
| **macOS** (Apple Silicon) | `Dolphin.Download.Manager_x.y.z_aarch64.dmg` |
| **Linux** (x64) | `.AppImage` (tüm dağıtımlar) veya `.deb` (Debian / Ubuntu) |
| **Tarayıcı eklentisi** | `dolphin-browser-extension-chrome.zip` / `-firefox.zip` |
| **Komut satırı + native host** | `ddm-cli-host-<hedef>.tar.gz` / `.zip` |

> **İpucu:** HLS / DASH videolarını birleştirmek ve altyazıyı `.mp4` içine gömmek için [FFmpeg](https://ffmpeg.org/download.html) kurun. FFmpeg yoksa Dolphin ham akışı yine de kaydeder.
> Windows: `winget install Gyan.FFmpeg` · macOS: `brew install ffmpeg` · Linux: `sudo apt install ffmpeg`

Kurulumdan sonra **Ayarlar → Tarayıcı Entegrasyonu** bölümünü açıp **Native Host Kur** düğmesine basın. Tarayıcı eklentisi tek tıkla uygulamaya bağlanır ([ayrıntılar](#tarayıcı-eklentisi)).

## Özellikler

### Hız
- **Çok bağlantılı, parçalı indirme.** Dosya başına 32 bağlantıya kadar. Hızlı bağlantılar yavaş olanların kalan işini devralır (work-stealing); indirme en yavaş parçayı beklemez.
- **Sonda birleştirme adımı yok.** Her bağlantı, önceden ayrılmış dosyada kendi konumuna doğrudan yazar (`pwrite` / `seek_write`). Büyük bir dosya son bayt geldiği anda hazırdır.
- **Duraklat ve devam et.** İndirmeler yeniden başlatma, çökme ya da bağlantı kopması sonrasında devam eder. Bağlantının süresi dolarsa **İndirme Adresini Yenile** ile yeni adresi verin; indirme kaldığı yerden sürer.
- **Hız sınırı.** Genel, kuyruk başına veya indirme başına sınır koyun; indirmeler sürerken değiştirin.

### Video ve akış
- Kalite seçimi, ayrı ses izleri ve çok dilli ses desteğiyle **HLS (`.m3u8`) ve DASH (`.mpd`)** akışları.
- Kuruluysa **[yt-dlp](https://github.com/yt-dlp/yt-dlp) üzerinden YouTube ve diğer siteler**.
- **Otomatik altyazı yakalama** (VTT, SRT, HLS altyazı izleri ve sayfadaki altyazılar). Altyazılar videonun yanına kaydedilir ve FFmpeg ile `.mp4` içine gömülür.
- Korumalı oynatıcılar ve gömülü iframe'ler için sayfanın `Referer` / `Origin` bilgisini korur.

### İndirmeleri düzenleme
- **Kuyruklar ve zamanlayıcı.** Her biri kendi eş zamanlı indirme sayısına, hız sınırına, haftanın günlerine ve başlangıç/bitiş saatlerine sahip adlı kuyruklar oluşturun.
- **İndirme bitince:** dosyayı aç, klasörü aç, komut çalıştır, bilgisayarı uyku moduna al, kapat ya da uygulamadan çık.
- `https://example.com/part_[001-050].zip` veya `[a-z]` gibi kalıplardan **toplu indirme**. Listeleri `.txt`, `.json` ya da IDM `.ef2` olarak içe ve dışa aktarın.
- **Site Grabber.** Bir web sitesini 5 seviye derinliğe kadar tarar ve dosyaları uzantıya göre toplar (örneğin tüm PDF'ler ya da ZIP'ler). Alan adına ve regex'e göre süzer, klasör yapısını korur.
- **Bütünlük ve çakışmalar.** MD5, SHA-1 veya SHA-256 doğrulaması. Aynı adlı dosyalar için otomatik yeniden adlandır, üzerine yaz, atla ya da sor.

### Bağlantılar ve protokoller
- **HTTP / HTTPS** (rustls), **FTP / FTPS** (devam desteğiyle)
- HTTP, HTTPS ve **SOCKS5 vekil sunucu**; Basic ve Digest kimlik doğrulama
- Özel başlıklar, çerezler, user agent ve referer; yedek sunucuya (mirror) geçiş

### Masaüstü uygulaması
- Tauri v2 ile yerel uygulama: küçük kurulum boyutu, düşük bellek kullanımı
- Açık ve koyu tema; ayrı ilerleme ve dosya bilgisi pencereleri
- **Türkçe ve İngilizce** arayüz
- Sistem tepsisi simgesi ve panodaki bağlantıları algılama

## Tarayıcı eklentisi

Manifest V3 eklentisi **Chrome, Edge, Brave, Chromium ve Firefox** ile çalışır.

- Tarayıcıdaki indirmeleri otomatik olarak Dolphin'e gönderir. Bir dosyayı tarayıcının indirmesini isterseniz `Alt`, `Ctrl` veya `Shift` tuşunu basılı tutun.
- Video sayfalarında açılan yüzen panel, bulunan akışları, kaliteleri ve altyazıları listeler.
- Sağ tık menüsü: *Download with Dolphin* ve *Download all links with Dolphin*. Site bazında hariç tutma listesi.

**Kurulum**

1. Sürüm sayfasından `dolphin-browser-extension-chrome.zip` (veya `-firefox.zip`) dosyasını indirip açın.
2. **Chrome / Edge / Brave:** `chrome://extensions` adresini açın, **Geliştirici modu**nu etkinleştirin, **Paketlenmemiş öğe yükle** ile klasörü seçin.
   **Firefox:** `about:debugging#/runtime/this-firefox` adresini açıp **Geçici Eklenti Yükle**'ye tıklayın.
3. Dolphin'de **Ayarlar → Tarayıcı Entegrasyonu** bölümünü açıp **Native Host Kur** düğmesine basın. Aynı yerdeki **Eklenti Klasörünü Göster** düğmesi, uygulamayla birlikte gelen eklenti dosyalarını açar.

Eklenti uygulamayla native messaging (`com.dolphin.downloadmanager`) üzerinden konuşur. Bu kullanılamazsa yalnızca sizin bilgisayarınızda dinleyen `http://127.0.0.1:17420` yerel köprüsüne geçer.

<details>
<summary>Native host'u elle kurmak</summary>

```bash
# macOS / Linux
./ddm-native-host --install
./ddm-native-host --install --browser chrome,firefox --chrome-id <EKLENTI_ID>
./ddm-native-host --uninstall
```

```powershell
# Windows (manifest dosyasını ve HKCU kayıt defteri anahtarlarını yazar)
.\ddm-native-host.exe --install
.\ddm-native-host.exe --install --browser chrome,edge,firefox --chrome-id <EKLENTI_ID>
.\ddm-native-host.exe --uninstall
```

Yardımcı betikler: `scripts/install-native-host.sh` ve `scripts/install-native-host.ps1`.
</details>

## Komut satırı (`ddm`)

Komut satırı aracı, masaüstü uygulamasıyla aynı motoru ve aynı indirme listesini kullanır. Sunucular, betikler ve otomasyon için uygundur.

```bash
# Dosya adı, boyut, devam desteği ve protokolü göster
ddm probe https://example.com/buyuk-dosya.iso

# 16 bağlantı, 5 MB/sn sınır, SHA-256 doğrulaması
ddm download -n 16 --limit 5120 --checksum sha256:<hex> -o ~/Downloads https://example.com/arsiv.tar.gz

# HLS akışının kalitelerini listele, sonra 1080p indir
ddm hls --list https://example.com/master.m3u8
ddm hls -q 1080p -o ~/Videos/yayin.mp4 https://example.com/master.m3u8

# Kalıptan ya da .txt / .ef2 listesinden toplu indirme
ddm batch "https://example.com/files/part_[001-010].zip" -o ~/Downloads

# Bir sitedeki tüm PDF ve ZIP dosyalarını 2 seviye derinliğe kadar topla
ddm grab https://example.com/docs/ --depth 2 --ext pdf,zip --download

# Kayıtlı indirmeler ve anlık durum
ddm list
ddm status
```

Tüm seçenekler için `ddm help` komutunu çalıştırın.

## Kaynaktan derleme

**Gereksinimler:** [Rust](https://rustup.rs) 1.80+, [Bun](https://bun.sh) 1.1+, FFmpeg (önerilir) ve işletim sisteminize göre Tauri v2 sistem paketleri:

- **Windows:** Visual Studio Build Tools (*Desktop development with C++*) ve WebView2 (Windows 10/11'de hazır gelir)
- **macOS:** `xcode-select --install`
- **Debian / Ubuntu:**
  ```bash
  sudo apt install -y build-essential pkg-config libssl-dev libgtk-3-dev \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev ffmpeg
  ```

```bash
git clone https://github.com/ynsmrtpc/dolphindownloadmanager.git
cd dolphindownloadmanager

# Geliştirme modu (anlık yenileme)
cd apps/desktop && bun install && bunx tauri dev
```

<details>
<summary>Sürüm dosyaları ve kurulum paketleri</summary>

```bash
# 1. Tarayıcı eklentisi ve masaüstü arayüzü (ikisi de uygulamanın içine paketlenir)
(cd extensions/browser-extension && bun install && bun run build)
(cd apps/desktop && bun install && bun run build)

# 2. Komut satırı, native host ve masaüstü dosyaları -> target/release/
cargo build --release -p ddm-cli -p ddm-native-host -p ddm-desktop

# 3. Mevcut işletim sistemi için kurulum paketi (.msi/.exe, .dmg/.app, .AppImage/.deb)
cd apps/desktop && bunx tauri build
```

macOS'ta `./scripts/build-release.sh`, tam paketi (`.app`, `.dmg`, eklenti, komut satırı aracı ve kurulum yardımcısı) `dist-release/` klasörüne üretir.

`v*` etiketi gönderildiğinde [`.github/workflows/release.yml`](.github/workflows/release.yml) üç platformun kurulum paketlerini derler ve GitHub Release'e ekler.
</details>

<details>
<summary>Testler</summary>

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/desktop && bun run build
cd extensions/browser-extension && bun test && bun run build
```
</details>

## Proje yapısı

```text
dolphindownloadmanager/
├── crates/
│   ├── ddm-core/          # İndirme motoru: bölme, HTTP/FTP/HLS/DASH, kuyruklar, zamanlayıcı, grabber, SQLite
│   ├── ddm-ipc/           # Uygulama, komut satırı ve tarayıcı arası mesajlaşma (Unix socket / Named Pipe / HTTP köprüsü)
│   ├── ddm-native-host/   # Native messaging host ve kurulumu
│   └── ddm-cli/           # `ddm` komut satırı aracı
├── apps/desktop/          # Tauri v2 masaüstü uygulaması (React 19, Tailwind CSS v4, Zustand)
├── extensions/            # Chrome ve Firefox MV3 eklentisi
├── scripts/               # Sürüm paketleme ve native host betikleri
└── .github/workflows/     # Çok platformlu sürüm derlemeleri
```

**Teknolojiler:** Rust · Tokio · reqwest + rustls · SQLite (WAL) · Tauri v2 · React 19 · TypeScript · Tailwind CSS v4 · Zustand · Bun · FFmpeg · yt-dlp

## Katkıda bulunma

Hata bildirimleri, özellik istekleri ve pull request'ler memnuniyetle karşılanır. Hata bildirirken işletim sisteminizi, Dolphin sürümünü ve mümkünse bağlantı türünü (doğrudan dosya, HLS, DASH vb.) yazın. Pull request açmadan önce `cargo test --workspace` ve `cargo clippy` komutlarının uyarısız geçtiğinden emin olun.

Dolphin işinize yaradıysa depoya ⭐ vermeniz başkalarının da bulmasına yardımcı olur.

## Yasal uyarı

Yalnızca indirme hakkınız olan içerikleri indirin. Dolphin DRM korumasını aşmaz ve bu sayfada adı geçen web siteleri ya da ürünlerle bir bağlantısı yoktur.

## Lisans

[MIT](LICENSE) © Dolphin Download Manager katkıcıları

<sub>Anahtar kelimeler: indirme yöneticisi, indirme hızlandırıcı, açık kaynak IDM alternatifi, ücretsiz indirme yöneticisi, Rust indirme yöneticisi, çok bağlantılı indirme, parçalı indirme, kaldığı yerden devam, HLS indirici, m3u8 indirme, DASH indirici, video indirici, altyazı indirme, yt-dlp arayüzü, FFmpeg, toplu indirme, indirme zamanlayıcı, site indirici, FTP istemcisi, tarayıcı eklentisi, Chrome eklentisi, Firefox eklentisi, Tauri uygulaması, Windows, macOS, Linux, Türkçe indirme yöneticisi</sub>
