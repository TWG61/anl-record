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

3. `%USERPROFILE%\.anl-record\guncelleme.key` dosyasını güvenli bir yere (USB bellek gibi) yedekleyin.

   **Bu dosya kaybolursa** kurulu uygulamalara bir daha güncelleme gönderemezsiniz, herkesin elle yeniden kurması gerekir. **Başkasının eline geçerse** sizin adınıza güncelleme imzalayabilir. GitHub'a yüklemeyin, kimseye göndermeyin.

## Her yeni sürümde

1. Önceki sürümün dosyasını `docs\surumler\0.5.4.json` adıyla kopyalayın ve yenilikleri dört dilde yazın (`en`, `tr`, `es`, `zh`). Güncelleme penceresi, güncelleme sonrası pencere ve GitHub sayfası bu metni kullanır. Dosya yoksa ya da bir dil boşsa sürüm hazırlanmaz.
2. Hazırlayın (sürüm numarası öncekinden büyük olmalı, dosyalardaki numarayı betik kendisi değiştirir):

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.4
   ```

3. Değişen kaynak kodu GitHub'a gönderin (`git commit`, `git push`).
4. Sürümü iki dosyasıyla birlikte yayınlayın ([GitHub CLI](https://cli.github.com) gerekir):

   ```powershell
   gh release create v0.5.4 "dist\yayin\v0.5.4\AnL-Record-Setup.exe" "dist\yayin\v0.5.4\latest.json" --repo TWG61/anl-record --title "AnL Record 0.5.4" --notes-file "dist\yayin\v0.5.4\notlar.md"
   ```

### Tarayıcıdan yayınlamak isterseniz

1. `https://github.com/TWG61/anl-record/releases/new` sayfasını açın, etiket (tag) olarak `v0.5.4` yazın, açıklamaya `notlar.md` dosyasının içeriğini yapıştırın.
2. `dist\yayin\v0.5.4` klasöründeki **iki** dosyayı "Attach binaries" kutusuna sürükleyin. Adlarını değiştirmeyin.
3. İki dosya da listede boyutuyla görünmeden **Publish release** düğmesine basmayın.

## Bilinmesi gerekenler

- 0.5.0 ve öncesinde güncelleme yok. O sürümleri kullananlar yeni sürümü bir kez elle kurmalı.
- 0.5.1 ve 0.5.2 yalnızca sağ üstteki düğmeyi gösterir. Güncelleme penceresi 0.5.3 ile geldi.
- İlk kurulumda Windows "bilinmeyen yayıncı" uyarısı gösterebilir. Bunu kaldırmak ücretli bir kod imzalama sertifikası ister; uygulama içindeki güncellemeler bundan ayrıdır.
