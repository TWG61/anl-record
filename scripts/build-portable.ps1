# Tek dosya, sıkıştırılmış, taşınabilir `dist\AnL Record.exe` üretir.
$root = Split-Path -Parent $PSScriptRoot
Push-Location (Join-Path $root 'app')
try {
    npm.cmd run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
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
