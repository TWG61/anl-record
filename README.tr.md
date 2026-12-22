# AnL Record

[English](README.md) | **Türkçe**

Windows 10/11 ve Linux için hafif ekran ve oyun kaydedici. Rust, Tauri 2, Svelte 5 ve FFmpeg ile yazıldı.

**[Son sürümü indir](https://github.com/anl61/anl-record/releases/latest)**

- Windows: `AnL-Record-Setup.exe`
- Linux: `AnL-Record-x86_64.AppImage` (her dağıtımda: çalıştırılabilir yapıp açın), `anl-record_amd64.deb` (Ubuntu, Mint, Debian) ya da `anl-record.x86_64.rpm` (Fedora, openSUSE)

Güncel sürüm numarası `Cargo.toml` ve `app\src-tauri\tauri.conf.json` dosyalarındadır (ikisi aynı olmalı).

## Neler yapar

- **Kayıt:** Tam ekran, tek pencere ya da seçilen bölge. Tam ekranda görüntü ekran kartında kalır ve orada sıkıştırılır (NVENC, AMF, QuickSync; hiçbiri yoksa işlemci). Pencere kaydı `PrintWindow` kullanır ve daha pahalıdır; oyunlar için tam ekran önerilir.
- **Ses:** Bilgisayar sesi ve mikrofon birlikte kaydedilir. "Sesleri ayrı kanallara da kaydet" açıksa ilk kanal karışık, sonraki kanallar ayrı ayrıdır. Seçili ses aygıtı takılı değilse Windows varsayılanı kullanılır ve arayüzde uyarı görünür.
- **Zayıf bilgisayarlar:** "Hafif" ayarı görüntüyü 720p'ye küçültür. 30 FPS ile birlikte ekran kartını en az yoran seçenektir.
- **Ekran kartı ya da işlemci:** Ayarlar'dan videoyu neyin sıkıştıracağı seçilir: Otomatik (hangisi daha boştaysa), Ekran kartı ya da İşlemci. Ekran kartı olmayan bilgisayarlar işlemciyi kullanır.
- **Linux:** Özelliklerin hepsi var. Wayland'de masaüstü hangi ekranın ya da pencerenin paylaşılacağını bir kez sorar; X11'de kayıt hemen başlar. Ekran kartı VA-API (AMD, Intel) ya da NVENC (NVIDIA) ile sıkıştırır. Kısayollar X11'de doğrudan, Wayland'de masaüstünün kendi kısayol ayarlarından çalışır.
- **Destek:** E-posta adresimiz Ayarlar'ın en altında yazar. Uygulama internete yalnızca güncellemeleri denetlemek için bağlanır.
- **Anında Tekrar:** Son 30 saniye, 1 dakika ya da 5 dakika bellekte hazır tutulur, kısayolla kaydedilir. Normal kayıtla aynı kodlayıcıyı paylaşır.
- **İşaretler:** Kayıt sürerken klip tuşuna basınca o an işaretlenir. Oynatıcı işaretleri zaman çizgisinde ve dakika:saniye düğmeleri olarak gösterir, tıklayınca o ana atlar. Videonun içine bölüm (chapter) olarak yazıldıkları için başka oynatıcılar da gösterebilir.
- **Düzenleyici:** Videolar kısaltılır, bölünür, sırası değiştirilir, birleştirilir, hızı ayarlanır; görüntü kırpılır (örneğin telefon için 9:16), yazı eklenir, başı ve sonu yavaşça açılıp kararır, bilgisayar sesi ile mikrofon ayrı ayrı ayarlanır. Sonuç yeni bir videodur, asıl kayıt değişmez. "Hızlı kesim" yeniden sıkıştırmadığı için saniyeler sürer.
- **Oynatıcı:** Saatlerce süren videolarda istenen ana hemen atlar, zaman çubuğunun üstünde o anın resmini gösterir.
- **Çökmeye dayanıklı dosya:** Önce MKV yazılır, kayıt bitince yeniden sıkıştırmadan MP4'e çevrilir. Elektrik kesintisi ya da çökme yüzünden yarıda kalan kayıt bir sonraki açılışta onarılır.
- **Güncelleme:** Yeni sürüm çıkınca uygulama açılışta haber verir, yenilikleri listeler ve tek tıkla güncellenir. Sonraya bırakılabilir ya da o sürüm atlanabilir.
- **Kısayollar:** F9 kayıt, F10 duraklat, F8 klip kaydet / anı işaretle, Ctrl+Shift+M mikrofon. Ayarlar'dan değişir.
- **Bilgisayarla birlikte açılma:** İsteğe bağlı, Ayarlar'dan açılır. Uygulama pencere açmadan saatin yanındaki simgede bekler.
- **Diller:** İngilizce, Türkçe, İspanyolca ve Fransızca. Uygulama, kurulumda seçilen dille açılır; Ayarlar'ın en üstünden değiştirilebilir.

## Derleme

Rust (MSVC), Node.js ve şu dosyalar gerekir. Boyutları büyük olduğu için depoda yoklar:

- `third_party\ffmpeg`: FFmpeg 8.1'in Windows x64, **shared** ve **LGPL** geliştirme paketi (`bin`, `include`, `lib`)
- `tools\libclang\libclang.dll`
- `tools\nsis`: NSIS 3.08 (yalnızca kurulum dosyası için)

```powershell
# Arayüz + uygulama + kurulum dosyası -> dist\AnL-Record-Setup.exe
powershell -ExecutionPolicy Bypass -File .\scripts\build-setup.ps1
```

```powershell
# Arayüzü tarayıcıda örnek verilerle açar (http://localhost:1420, "?dil=es&uyari" İspanyolca arayüzü ses uyarısıyla gösterir)
npm --prefix app run dev
```

### Linux

Linux paketleri Ubuntu 22.04'te (örneğin WSL'de) derlenir; gerekenleri `scripts/linux/setup.sh` bir kez kurar.

```bash
bash scripts/linux/build.sh          # AppImage, .deb ve .rpm -> dist/linux/
bash scripts/linux/build.sh --check  # yalnızca denetim ve testler
```

## Yayınlama

Yeni sürüm `scripts\yayinla.ps1` ile hazırlanır ve GitHub'da yayınlanır; kurulu uygulamalar oradan güncellenir. Adımlar: [docs/YAYINLAMA.md](docs/YAYINLAMA.md). Depo adresi ayarlanmadan derlenen sürüm kendini güncelleyemez. Güncelleme penceresini görmek için tarayıcı önizlemesini `?guncelle`, güncelleme sonrası pencereyi görmek için `?yeni` ile açın.

Penceredeki yazılar `app\ui\src\lib\i18n.svelte.ts`, bildirim ve hata yazıları `crates\anl-core\src\i18n.rs` dosyasındadır. Her yazı dört dilde yan yana durur.

## Ölçüm

```powershell
# Ekranı 10 saniye kaydeder; kare, işlemci, bellek ve ekran kartı değerlerini yazar
.\target\release\anl-bench.exe record --seconds 10 --fps 60 --no-mic
```

Windows'un işlemci sayacı bu kadar küçük yükleri 0 gösterebilir. Sürümleri karşılaştırırken işlemci döngüsü (`QueryProcessCycleTime`) ölçülmelidir.

## Lisans

AnL Record [GPL-3.0](LICENSE) ile lisanslıdır: kodu inceleyebilir, kullanabilir ve değiştirebilirsiniz. Değiştirilmiş bir sürümü dağıtırsanız onun kaynak kodunu da aynı lisansla açmanız gerekir.

Kurulum dosyası [FFmpeg](https://ffmpeg.org) kitaplıklarını (LGPL-3.0, sürüm `n8.1.4-3-gdda796fddf`) ayrı DLL dosyaları olarak, Linux paketleri ayrı `.so` dosyaları olarak (sürüm `n8.1.4-43-gfc652537fd`) içerir. FFmpeg'in kaynak kodu: <https://github.com/FFmpeg/FFmpeg>.
