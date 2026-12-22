<#
Bir hata raporuna cevap yazar. Cevap, rapor gönderen kişinin uygulamasında
"Hata bildir" sayfasında, raporun altında görünür.

Discord'da rapor mesajına sağ tıklayın > "Mesaj Bağlantısını Kopyala", sonra:

  powershell -ExecutionPolicy Bypass -File .\scripts\cevapla.ps1 -Mesaj "<bağlantı>" -Cevap "Düzeltildi, 0.6.2'ye güncelleyin."

Raporu "Çözüldü" yapmak için Discord'da mesaja ✅ tepkisi ekleyin.
#>
param(
    [Parameter(Mandatory = $true)][string]$Mesaj,
    [Parameter(Mandatory = $true)][string]$Cevap
)
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# docs\rapor.txt: webhook adresi, tersten yazılıp base64 yapılmış hâli.
$dosya = Join-Path $PSScriptRoot "..\docs\rapor.txt"
if (-not (Test-Path $dosya)) { throw "docs\rapor.txt yok: önce Discord adresi ayarlanmalı." }
$ters = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String((Get-Content $dosya -Raw).Trim()))
$arr = $ters.ToCharArray(); [Array]::Reverse($arr); $webhook = (-join $arr).TrimEnd('/')

# Bağlantının sonundaki sayı mesajın numarasıdır.
$id = ($Mesaj.Trim().TrimEnd('/') -split '/')[-1]
if ($id -notmatch '^\d{15,22}$') { throw "Bu bir Discord mesaj bağlantısı değil: $Mesaj" }
if ($Cevap.Length -gt 1000) { throw "Cevap en fazla 1000 harf olabilir." }

# Discord yazı tipini belirtmediği için PowerShell 5.1 Türkçe harfleri bozar: UTF-8 olarak okunur.
try { $m = [Text.Encoding]::UTF8.GetString((Invoke-WebRequest "$webhook/messages/$id" -UseBasicParsing).RawContentStream.ToArray()) | ConvertFrom-Json }
catch { throw "Mesaj bulunamadı. Uygulamanın gönderdiği bir rapor mu? ($($_.Exception.Message))" }
$e = $m.embeds[0]

$alanlar = @()
foreach ($f in @($e.fields)) { if ($f) { $alanlar += [ordered]@{ name = $f.name; value = $f.value } } }
if ($alanlar.Count -ge 25) { throw "Bu rapora daha fazla cevap eklenemiyor." }
$zaman = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$alanlar += [ordered]@{ name = "$([char]::ConvertFromUtf32(0x1F4AC)) Cevap ($zaman)"; value = $Cevap }

$yeni = [ordered]@{ title = $e.title; description = $e.description; color = $e.color; fields = $alanlar }
if ($e.timestamp) { $yeni.timestamp = $e.timestamp }
if ($e.footer.text) { $yeni.footer = @{ text = $e.footer.text } }
$govde = @{ embeds = @($yeni); allowed_mentions = @{ parse = @() } } | ConvertTo-Json -Depth 8
Invoke-RestMethod "$webhook/messages/$id" -Method Patch -ContentType "application/json; charset=utf-8" -Body ([Text.Encoding]::UTF8.GetBytes($govde)) | Out-Null
"Cevap eklendi: $($e.title)"
