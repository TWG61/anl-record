# AnL Record: yeni sürüm hazırlar (derler, imzalar, GitHub'a yüklenecek iki dosyayı üretir).
#
#   powershell -ExecutionPolicy Bypass -File .\scripts\yayinla.ps1 -Surum 0.5.4
#
# Önce docs\surumler\0.5.4.json dosyasına yenilikleri dört dilde yazın. Aynı metin uygulamadaki
# pencerelerde ve GitHub'daki sürüm sayfasında görünür.
#
# İlk kullanımda depo adresi bir kez verilir:  -Depo kullanici/depo
# Hiçbir şeyi internete göndermez; dosyaları siz yüklersiniz (docs\YAYINLAMA.md).

param(
    [Parameter(Mandatory = $true)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Surum,
    [ValidatePattern('^$|^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$')][string]$Depo = "",
    [string]$Anahtar = "$env:USERPROFILE\.anl-record\guncelleme.key"
)
$ErrorActionPreference = "Stop"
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

& node "$root\app\node_modules\@tauri-apps\cli\tauri.js" signer sign -f $Anahtar --app-version $Surum $setup | Out-Null
if ($LASTEXITCODE -ne 0) { throw "İmzalama başarısız (kod $LASTEXITCODE)" }
$sig = [IO.File]::ReadAllText("$setup.sig").Trim()
Remove-Item -LiteralPath "$setup.sig"

$list = { param($lines) ($lines | ForEach-Object { "- $_" }) -join "`n" }
$page = @(
    "## What is new", (& $list $notes.en),
    "## Yenilikler", (& $list $notes.tr),
    "<details><summary>Español</summary>", (& $list $notes.es), "</details>",
    "<details><summary>Français</summary>", (& $list $notes.fr), "</details>",
    "---",
    "Already installed? Use the update button in the app. New here? Download **AnL-Record-Setup.exe** below.",
    "Zaten kuruluysa uygulamadaki güncelleme düğmesine basın. İlk kez kuracaksanız aşağıdaki **AnL-Record-Setup.exe** dosyasını indirin."
) -join "`n`n"
[IO.File]::WriteAllText("$out\notlar.md", $page + "`n", $utf8)

$manifest = [ordered]@{
    version    = $Surum
    notes      = & $list $notes.en
    notes_i18n = [ordered]@{ en = @($notes.en); tr = @($notes.tr); es = @($notes.es); fr = @($notes.fr) }
    pub_date   = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms  = @{ "windows-x86_64" = [ordered]@{
            signature = $sig
            url       = "https://github.com/$repo/releases/download/v$Surum/AnL-Record-Setup.exe"
        }
    }
}
[IO.File]::WriteAllText("$out\latest.json", ($manifest | ConvertTo-Json -Depth 5), $utf8)

Write-Host "`nHazır: $out" -ForegroundColor Green
Write-Host "1. https://github.com/$repo/releases/new sayfasını açın"
Write-Host "2. Etiket (tag) olarak v$Surum yazın, açıklamaya notlar.md dosyasının içeriğini yapıştırın"
Write-Host "3. Klasördeki iki dosyayı sürükleyip bırakın: AnL-Record-Setup.exe ve latest.json"
Write-Host "4. 'Publish release' düğmesine basın"
