# Yeni sürüm yayınlama

Uygulama açılınca (ve açık kaldıkça 3 saatte bir) GitHub deponuzdaki en son sürüme bakar. Yenisi varsa bir pencere açılır: yenilikler kullanıcının dilinde listelenir, altında **Güncelle**, **Sonra** ve **Bu sürümü atla** düğmeleri durur. Sağ üstte de **Yeni sürüme güncelle** düğmesi görünür.

- **Güncelle:** dosya indirilir, imzası doğrulanır, kurulur ve uygulama yeniden açılır. Açılınca yenilikler ve GitHub bağlantısı gösterilir.
- **Sonra:** uygulama yeniden başlatılana kadar sorulmaz, sağ üstteki düğme kalır.
- **Bu sürümü atla:** o sürüm bir daha sorulmaz. Ayarlar'daki **Güncellemeleri denetle** yine gösterir.

Kayıt sürerken güncelleme yapılmaz.

## Bir kez yapılacaklar

1. GitHub'da herkese açık (Public) bir depo açın. Uygulama yeni sürümü buradan indirdiği için depo herkese açık kalmalı.
2. İlk sürümü hazırlarken depo adresini verin:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.1 -Depo TWG61/anl-record
   ```

3. Linux paketleri için WSL'de Ubuntu 22.04 kurun ve içinde bir kez `sudo bash scripts/linux/setup.sh <kullanıcı>` çalıştırın; `~/proj` proje klasörünü göstermeli. Yalnızca Windows sürümü için betiğe `-LinuxYok` verin.
4. `%USERPROFILE%\.anl-record\guncelleme.key` dosyasını güvenli bir yere (USB bellek gibi) yedekleyin.

   **Bu dosya kaybolursa** kurulu uygulamalara bir daha güncelleme gönderemezsiniz, herkesin elle yeniden kurması gerekir. **Başkasının eline geçerse** sizin adınıza güncelleme imzalayabilir. GitHub'a yüklemeyin, kimseye göndermeyin.

## Her yeni sürümde

1. Önceki sürümün dosyasını `docs\surumler\0.6.0.json` gibi yeni sürümün adıyla kopyalayın ve yenilikleri dört dilde yazın (`en`, `tr`, `es`, `fr`). Güncelleme penceresi, güncelleme sonrası pencere ve GitHub sayfası bu metni kullanır. Dosya yoksa ya da bir dil boşsa sürüm hazırlanmaz.
2. Hazırlayın (sürüm numarası öncekinden büyük olmalı, dosyalardaki numarayı betik kendisi değiştirir):

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.6.0
   ```

   Windows kurulumu burada, Linux paketleri (AppImage, .deb, .rpm) WSL'deki Ubuntu'da derlenir; hepsi Windows'taki anahtarla imzalanır.

3. Değişen kaynak kodu GitHub'a gönderin (`git commit`, `git push`).
4. Sürümü dosyalarıyla birlikte yayınlayın ([GitHub CLI](https://cli.github.com) gerekir):

   ```powershell
   gh release create v0.6.0 dist\yayin\v0.6.0\AnL-Record-Setup.exe dist\yayin\v0.6.0\AnL-Record-x86_64.AppImage dist\yayin\v0.6.0\anl-record_amd64.deb dist\yayin\v0.6.0\anl-record.x86_64.rpm dist\yayin\v0.6.0\latest.json --repo TWG61/anl-record --title "AnL Record 0.6.0" --notes-file dist\yayin\v0.6.0\notlar.md
   ```

### Tarayıcıdan yayınlamak isterseniz

1. `https://github.com/TWG61/anl-record/releases/new` sayfasını açın, etiket (tag) olarak `v0.6.0` yazın, açıklamaya `notlar.md` dosyasının içeriğini yapıştırın.
2. `dist\yayin\v0.6.0` klasöründeki `notlar.md` dışındaki **beş** dosyayı "Attach binaries" kutusuna sürükleyin. Adlarını değiştirmeyin.
3. Beş dosya da listede boyutuyla görünmeden **Publish release** düğmesine basmayın.

## Bilinmesi gerekenler

- 0.5.0 ve öncesinde güncelleme yok. O sürümleri kullananlar yeni sürümü bir kez elle kurmalı.
- 0.5.1 ve 0.5.2 yalnızca sağ üstteki düğmeyi gösterir. Güncelleme penceresi 0.5.3 ile geldi.
- Linux'ta AppImage kendini günceller; .deb ve .rpm kurulumlarında güncelleme yönetici şifresini sorar.
- İlk kurulumda Windows "bilinmeyen yayıncı" uyarısı gösterebilir. Bunu kaldırmak ücretli bir kod imzalama sertifikası ister; uygulama içindeki güncellemeler bundan ayrıdır.

## Hata raporları

Uygulamadaki "Hata bildir" sayfası raporları Discord kanalınıza gönderir. Kanalın webhook adresi `docs\rapor.txt` dosyasındadır (tersten yazılıp base64 yapılmış hâliyle); uygulama onu GitHub'daki depodan okur. Adres değişirse yalnızca bu dosyayı değiştirip GitHub'a gönderin, yeni sürüm gerekmez.

- **Çözüldü:** Discord'da rapor mesajına ✅ tepkisi ekleyin; gönderen kişi "Çözüldü" görür.
- **Cevap yazmak:** Mesaja sağ tıklayın > "Mesaj Bağlantısını Kopyala", sonra:

  ```powershell
  powershell -ExecutionPolicy Bypass -File .\scripts\cevapla.ps1 -Mesaj "<bağlantı>" -Cevap "Düzeltildi, güncelleyin."
  ```

- **Silmek:** Mesajı Discord'da silerseniz rapor gönderenin uygulamasında "Çözüldü" görünür.
- Webhook adresi herkese açıktır. Bulan biri kanala mesaj atabilir, mesaj numarasını bildiği raporu okuyup değiştirebilir ya da webhook'u silebilir; diğer kanallara ve hesabınıza erişemez. Bu yüzden yalnızca raporlar için ayrı bir sunucu kullanın. Sorun olursa Discord'da webhook'u silip yenisini açın ve `docs\rapor.txt` dosyasını güncelleyin; önceki raporların durumu uygulamada artık izlenemez.
