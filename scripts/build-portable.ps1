# Tek dosya, sıkıştırılmış, taşınabilir `dist\AnL Record.exe` üretir.
$root = Split-Path -Parent $PSScriptRoot
Push-Location (Join-Path $root 'app')
try {
    npm.cmd run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
# Derleyici, kaynak dosyaların tam yolunu programa yazar; kullanıcı klasörünün adı görünmesin
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=anl-record" -join [char]0x1f

Push-Location $root
try {
    cargo build --release -p anl-record --features custom-protocol
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    cargo build --release -p anl-pack
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & (Join-Path $root 'target\release\anl-pack.exe')
} finally {
    Pop-Location
}
