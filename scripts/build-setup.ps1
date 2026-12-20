# AnL Record — Tek Komutla Sürüm & Kurulum (AnL-Record-Setup.exe) Oluşturucu
# Kullanım: powershell -ExecutionPolicy Bypass -File .\scripts\build-setup.ps1

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$tauriConf = Get-Content ".\app\src-tauri\tauri.conf.json" -Raw | ConvertFrom-Json
$version = $tauriConf.version
Write-Host "=== AnL Record v$version Kurulum Derlemesi Başlıyor ===" -ForegroundColor Cyan

$env:LIBCLANG_PATH = "$root\tools\libclang"
$env:FFMPEG_DIR    = "$root\third_party\ffmpeg"
$env:PATH          = "$env:FFMPEG_DIR\bin;$env:PATH"

# Derleyici, kaynak dosyaların tam yolunu programa yazar; kullanıcı klasörünün adı görünmesin
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=anl-record" -join [char]0x1f

Write-Host "[1/4] Svelte arayüzü derleniyor..." -ForegroundColor Yellow
Push-Location ".\app\ui"
& npm.cmd run build
$ec = $LASTEXITCODE
Pop-Location
if ($ec -ne 0) { throw "UI derlemesi başarısız (kod $ec)" }

Write-Host "[2/4] Rust release binary derleniyor (v$version)..." -ForegroundColor Yellow
& cargo build --release -p anl-pack -p anl-record --features anl-record/custom-protocol
if ($LASTEXITCODE -ne 0) { throw "Cargo build başarısız (kod $LASTEXITCODE)" }

Write-Host "[3/4] FFmpeg gömülü tek-dosya AnL Record.exe paketleniyor..." -ForegroundColor Yellow
if (-not (Test-Path ".\dist")) { New-Item -ItemType Directory -Force -Path ".\dist" | Out-Null }
& ".\target\release\anl-pack.exe" ".\target\release\anl-record.exe" ".\third_party\ffmpeg\bin" ".\dist\AnL Record.exe"
if ($LASTEXITCODE -ne 0) { throw "anl-pack başarısız (kod $LASTEXITCODE)" }

Write-Host "[4/4] Akıllı NSIS kurulumu (AnL-Record-Setup.exe v$version) derleniyor..." -ForegroundColor Yellow
$makensis = (Get-ChildItem ".\tools\nsis" -Recurse -Filter makensis.exe | Select-Object -First 1).FullName
if (-not $makensis) { throw "makensis.exe tools\nsis altında bulunamadı" }
& $makensis /INPUTCHARSET UTF8 "/DAPP_VERSION=$version" ".\installer\anl-record-setup.nsi"
if ($LASTEXITCODE -ne 0) { throw "NSIS derlemesi başarısız (kod $LASTEXITCODE)" }

$fi = Get-Item ".\dist\AnL-Record-Setup.exe"
Write-Host ("`n✓ Hazır: .\dist\AnL-Record-Setup.exe ({0:N2} MB, v$version)" -f ($fi.Length / 1MB)) -ForegroundColor Green
