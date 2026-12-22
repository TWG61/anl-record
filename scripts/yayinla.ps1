# AnL Record: yeni sürüm hazırlar (Windows ve Linux için derler, imzalar, GitHub'a yüklenecek dosyaları üretir).
#
#   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.4
#
# Önce docs\surumler\0.5.4.json dosyasına yenilikleri dört dilde yazın. Aynı metin uygulamadaki
# pencerelerde ve GitHub'daki sürüm sayfasında görünür.
#
# İlk kullanımda depo adresi bir kez verilir:  -Depo kullanici/depo
# Linux paketleri WSL'deki Ubuntu'da derlenir (scripts\linux\setup.sh ile hazırlanmış olmalı);
# yalnızca Windows için:  -LinuxYok
# Hiçbir şeyi internete göndermez; dosyaları siz yüklersiniz (docs\YAYINLAMA.md).

param(
    [Parameter(Mandatory = $true)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Surum,
    [ValidatePattern('^$|^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$')][string]$Depo = "",
    [string]$Anahtar = "$env:USERPROFILE\.anl-record\guncelleme.key",
    [switch]$LinuxYok,
    [string]$Dagitim = "Ubuntu-22.04"
)
$ErrorActionPreference = "Stop"
# The key has no password unless TAURI_SIGNING_PRIVATE_KEY_PASSWORD says otherwise; never ask, so the
# script also runs unattended.
$root = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object Text.UTF8Encoding $false
$confPath = "$root\app\src-tauri\tauri.conf.json"
$cargoPath = "$root\Cargo.toml"

if (-not (Test-Path -LiteralPath $Anahtar)) {
    throw "İmza anahtarı bulunamadı: $Anahtar. Yedeğinizden geri koyun; yeni anahtar üretirseniz kurulu uygulamalar güncellenemez."
}

$notesPath = "$root\docs\surumler\$Surum.json"
if (-not (Test-Path -LiteralPath $notesPath)) {
    throw "Yenilikler yazılmamış: docs\surumler\$Surum.json. Önceki sürümün dosyasını kopyalayıp dört dilde doldurun."
}
$notes = [IO.File]::ReadAllText($notesPath) | ConvertFrom-Json
foreach ($dil in "en", "tr", "es", "fr") {
    if (-not @($notes.$dil | Where-Object { "$_".Trim() }).Count) { throw "docs\surumler\$Surum.json içinde '$dil' dili boş." }
}

$conf = [IO.File]::ReadAllText($confPath)
if ($Depo) {
    $conf = [regex]::Replace($conf, '"endpoints":\s*\[[^\]]*\]', "`"endpoints`": [`"https://github.com/$Depo/releases/latest/download/latest.json`"]")
}
if ($conf -notmatch 'https://github\.com/([^/"]+/[^/"]+)/releases/latest/download/latest\.json') {
    throw "Depo adresi ayarlı değil. Bir kez şöyle çalıştırın: -Depo kullanici/depo"
}
$repo = $Matches[1]

# Sürüm iki yerde yazılı; ikisi birden değişir
$conf = [regex]::Replace($conf, '(?m)^(  "version": ")[^"]+(")', "`${1}$Surum`${2}")
$cargo = [regex]::Replace([IO.File]::ReadAllText($cargoPath), '(\[workspace\.package\]\s*version = ")[^"]+(")', "`${1}$Surum`${2}")
[IO.File]::WriteAllText($confPath, $conf, $utf8)
[IO.File]::WriteAllText($cargoPath, $cargo, $utf8)

& powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\build-setup.ps1"
if ($LASTEXITCODE -ne 0) { throw "Derleme başarısız (kod $LASTEXITCODE)" }

$out = "$root\dist\yayin\v$Surum"
New-Item -ItemType Directory -Force -Path $out | Out-Null
$setup = "$out\AnL-Record-Setup.exe"
Copy-Item -LiteralPath "$root\dist\AnL-Record-Setup.exe" $setup -Force

& node "$root\app\node_modules\@tauri-apps\cli\tauri.js" signer sign -f $Anahtar "--password=$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD" --app-version $Surum $setup | Out-Null
if ($LASTEXITCODE -ne 0) { throw "İmzalama başarısız (kod $LASTEXITCODE)" }
$sig = [IO.File]::ReadAllText("$setup.sig").Trim()
Remove-Item -LiteralPath "$setup.sig"

# Linux: AppImage, .deb ve .rpm; WSL'deki Ubuntu'da derlenir, imza burada atılır (anahtar Windows'tan çıkmaz).
$linux = [ordered]@{}
if (-not $LinuxYok) {
    & wsl.exe -d $Dagitim -- bash -lc 'cd ~/proj && bash scripts/linux/build.sh'
    if ($LASTEXITCODE -ne 0) { throw "Linux derlemesi başarısız (kod $LASTEXITCODE). Yalnızca Windows için: -LinuxYok" }
    foreach ($f in @(
            @{ Ad = "AnL-Record-x86_64.AppImage"; Turler = @("linux-x86_64", "linux-x86_64-appimage") },
            @{ Ad = "anl-record_amd64.deb"; Turler = @("linux-x86_64-deb") },
            @{ Ad = "anl-record.x86_64.rpm"; Turler = @("linux-x86_64-rpm") })) {
        $file = "$out\$($f.Ad)"
        Copy-Item -LiteralPath "$root\dist\linux\$($f.Ad)" $file -Force
        & node "$root\app\node_modules\@tauri-apps\cli\tauri.js" signer sign -f $Anahtar "--password=$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD" --app-version $Surum $file | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "İmzalama başarısız: $($f.Ad)" }
        $s = [IO.File]::ReadAllText("$file.sig").Trim()
        Remove-Item -LiteralPath "$file.sig"
        foreach ($t in $f.Turler) {
            $linux[$t] = [ordered]@{ signature = $s; url = "https://github.com/$repo/releases/download/v$Surum/$($f.Ad)" }
        }
    }
}

$list = { param($lines) ($lines | ForEach-Object { "- $_" }) -join "`n" }
$page = @(
    "## What is new", (& $list $notes.en),
    "## Yenilikler", (& $list $notes.tr),
    "<details><summary>Español</summary>", (& $list $notes.es), "</details>",
    "<details><summary>Français</summary>", (& $list $notes.fr), "</details>",
    "---",
    "Already installed? Use the update button in the app. New here? Windows: **AnL-Record-Setup.exe**. Linux: **AnL-Record-x86_64.AppImage** (any distribution), **anl-record_amd64.deb** (Ubuntu, Mint, Debian) or **anl-record.x86_64.rpm** (Fedora, openSUSE).",
    "Zaten kuruluysa uygulamadaki güncelleme düğmesine basın. İlk kez kuracaksanız Windows için **AnL-Record-Setup.exe**, Linux için **AnL-Record-x86_64.AppImage** (her dağıtım), **anl-record_amd64.deb** (Ubuntu, Mint, Debian) ya da **anl-record.x86_64.rpm** (Fedora, openSUSE) dosyasını indirin."
) -join "`n`n"
# Sessiz sürümde GitHub sayfasında da yalnızca kısa not durur.
if ($notes.quiet) { $page = (@($notes.en) + @($notes.tr)) -join "`n`n" }
[IO.File]::WriteAllText("$out\notlar.md", $page + "`n", $utf8)

$manifest = [ordered]@{
    version    = $Surum
    notes      = & $list $notes.en
    notes_i18n = [ordered]@{ en = @($notes.en); tr = @($notes.tr); es = @($notes.es); fr = @($notes.fr) }
    pub_date   = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms  = [ordered]@{ "windows-x86_64" = [ordered]@{
            signature = $sig
            url       = "https://github.com/$repo/releases/download/v$Surum/AnL-Record-Setup.exe"
        }
    }
}
foreach ($k in $linux.Keys) { $manifest.platforms[$k] = $linux[$k] }
# Sessiz sürüm: uygulamada pencere açılmaz, yalnızca sağ üstteki güncelleme düğmesi görünür.
if ($notes.quiet) { $manifest.quiet = $true }
[IO.File]::WriteAllText("$out\latest.json", ($manifest | ConvertTo-Json -Depth 5), $utf8)

Write-Host "`nHazır: $out" -ForegroundColor Green
Write-Host "1. https://github.com/$repo/releases/new sayfasını açın"
Write-Host "2. Etiket (tag) olarak v$Surum yazın, açıklamaya notlar.md dosyasının içeriğini yapıştırın"
Write-Host "3. Klasördeki dosyaların hepsini sürükleyip bırakın (notlar.md hariç): kurulum dosyaları ve latest.json"
Write-Host "4. 'Publish release' düğmesine basın"
