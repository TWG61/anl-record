# Kendi PowerShell oturumunuzda çalıştırın: gerçek ekran yakalama testi (10 sn).
# Kullanım:  .\scripts\test-record.ps1 [-Seconds 10] [-Monitor 0] [-Profile balanced] [-Codec hevc]
param(
    [int]$Seconds = 10,
    [int]$Monitor = 0,
    [ValidateSet('compact', 'balanced', 'hq')][string]$Profile = 'balanced',
    [ValidateSet('', 'av1', 'hevc', 'h264')][string]$Codec = ''
)
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\anl-bench.exe'
if (-not (Test-Path $exe)) {
    Write-Host 'Derleniyor...'
    cargo build --release -p anl-bench --manifest-path (Join-Path $root 'Cargo.toml')
}
$args = @('record', '--seconds', $Seconds, '--monitor', $Monitor, '--profile', $Profile, '--out', (Join-Path $root 'recordings'))
if ($Codec) { $args += @('--codec', $Codec) }
& $exe @args
