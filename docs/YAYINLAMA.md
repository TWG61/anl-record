# Yeni sürüm yayınlama

Uygulama açılınca (ve açık kaldıkça 3 saatte bir) GitHub deponuzdaki en son sürüme bakar. Yenisi varsa sağ üstte **Yeni sürüme güncelle** düğmesi çıkar. Düğmeye basan kişide dosya indirilir, imzası doğrulanır, kurulur ve uygulama yeniden açılır. Kayıt sürerken güncelleme yapılmaz.

## Bir kez yapılacaklar

1. GitHub'da herkese açık (Public) bir depo açın. Uygulama yeni sürümü buradan indirdiği için depo herkese açık kalmalı.
2. İlk sürümü hazırlarken depo adresini verin:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.1 -Depo TWG61/anl-record -Notlar "İlk yayın"
   ```

3. `%USERPROFILE%\.anl-record\guncelleme.key` dosyasını güvenli bir yere (USB bellek gibi) yedekleyin.

   **Bu dosya kaybolursa** kurulu uygulamalara bir daha güncelleme gönderemezsiniz, herkesin elle yeniden kurması gerekir. **Başkasının eline geçerse** sizin adınıza güncelleme imzalayabilir. GitHub'a yüklemeyin, kimseye göndermeyin.

## Her yeni sürümde

1. Notları önce İngilizce, sonra Türkçe olarak `dist\yayin\v0.5.2\notlar.md` dosyasına yazın. Sonra hazırlayın (sürüm numarası öncekinden büyük olmalı, dosyalardaki numarayı betik kendisi değiştirir):

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.2 -Notlar (Get-Content dist\yayin\v0.5.2\notlar.md -Raw -Encoding UTF8)
   ```

2. Değişen kaynak kodu GitHub'a gönderin (`git commit`, `git push`).
3. Sürümü iki dosyasıyla birlikte yayınlayın ([GitHub CLI](https://cli.github.com) gerekir):

   ```powershell
   gh release create v0.5.2 "dist\yayin\v0.5.2\AnL-Record-Setup.exe" "dist\yayin\v0.5.2\latest.json" --repo TWG61/anl-record --title "AnL Record 0.5.2" --notes-file "dist\yayin\v0.5.2\notlar.md"
   ```

### Tarayıcıdan yayınlamak isterseniz

1. `https://github.com/TWG61/anl-record/releases/new` sayfasını açın, etiket (tag) olarak `v0.5.2` yazın.
2. `dist\yayin\v0.5.2` klasöründeki **iki** dosyayı "Attach binaries" kutusuna sürükleyin. Adlarını değiştirmeyin.
3. İki dosya da listede boyutuyla görünmeden **Publish release** düğmesine basmayın.

## Bilinmesi gerekenler

- 0.5.0 ve öncesinde bu düğme yok. O sürümleri kullananlar yeni sürümü bir kez elle kurmalı.
- İlk kurulumda Windows "bilinmeyen yayıncı" uyarısı gösterebilir. Bunu kaldırmak ücretli bir kod imzalama sertifikası ister; uygulama içindeki güncellemeler bundan ayrıdır.
