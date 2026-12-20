; AnL Record — Akıllı Kullanıcı Bazlı Kurulum & Yerinde Güncelleme Sihirbazı (NSIS 3.x Unicode)
; - Yönetici (UAC) izni GEREKTİRMEZ (%LOCALAPPDATA%\AnL Record)
; - Sabit uygulama kimliği (HKCU\...\Uninstall\app.anlrecord.desktop) sayesinde çift kayıt oluşturmaz
; - Mevcut kurulumu otomatik algılar: açıksa nazikçe kapatır, ayarları (%APPDATA%\AnL Record) ve
;   kayıtları koruyarak yalnızca uygulama dosyalarını yerinde günceller.

Unicode True

!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.5.1"
!endif

; Denemeler farklı ad ve kimlikle derlenebilsin diye dışarıdan verilebilir
!ifndef APP_NAME
  !define APP_NAME     "AnL Record"
!endif
!ifndef APP_ID
  !define APP_ID       "app.anlrecord.desktop"
!endif
!ifndef APP_SRC
  !define APP_SRC      "..\dist\AnL Record.exe"
!endif
!ifndef OUT_FILE
  !define OUT_FILE     "..\dist\AnL-Record-Setup.exe"
!endif
!define APP_PUBLISHER  "AnL Record"
!define APP_EXE        "${APP_NAME}.exe"
!define UNINST_KEY     "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"
!define WEBVIEW2_GUID  "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define WEBVIEW2_URL   "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
!define VCREDIST_URL   "https://aka.ms/vs/17/release/vc_redist.x64.exe"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\${APP_NAME}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails show
ShowUninstDetails show

SetCompressor /SOLID lzma
SetCompress auto

; Sürüm Bilgileri (Dosya Özellikleri -> Ayrıntılar)
VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey /LANG=1055 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1055 "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey /LANG=1055 "FileDescription" "${APP_NAME} Kurulum ve Güncelleme Sihirbazı"
VIAddVersionKey /LANG=1055 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1055 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1055 "LegalCopyright" "© 2026 ${APP_PUBLISHER}"

Var IsUpgrade
Var InAppUpdate
Var ExistingVer
Var ExistingDir
Var WelcomeTitle
Var WelcomeText
Var FinishTitle
Var FinishText

; Modern UI 2 Ayarları
!define MUI_ABORTWARNING
!define MUI_ICON "..\app\src-tauri\icons\icon.ico"
!define MUI_UNICON "..\app\src-tauri\icons\icon.ico"

!define MUI_WELCOMEPAGE_TITLE "$WelcomeTitle"
!define MUI_WELCOMEPAGE_TEXT "$WelcomeText"

!define MUI_FINISHPAGE_TITLE "$FinishTitle"
!define MUI_FINISHPAGE_TEXT "$FinishText"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "${APP_NAME} uygulamasını şimdi başlat"

; Sayfalar (Güncellemede klasör seçim sayfası otomatik atlanır ve mevcut klasör üzerine güncellenir)
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE PageDirPre
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Turkish"

; ─────────────────────────── Yardımcı Fonksiyonlar ───────────────────────────

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "${APP_NAME} yalnızca 64-bit Windows 10 ve Windows 11 sistemlerde çalışır."
    Abort
  ${EndIf}
  SetRegView 64
  SetShellVarContext current
  InitPluginsDir

  ; Uygulamanın içindeki "Yeni sürüme güncelle" düğmesi kurulumu /S /UPDATE ile başlatır
  StrCpy $InAppUpdate "0"
  ${GetParameters} $R9
  ClearErrors
  ${GetOptions} $R9 "/UPDATE" $0
  ${IfNot} ${Errors}
    StrCpy $InAppUpdate "1"
  ${EndIf}
  ClearErrors

  StrCpy $IsUpgrade "0"
  StrCpy $ExistingVer ""
  StrCpy $ExistingDir ""

  ; Sabit kimlik anahtarından mevcut kurulumu algıla (HKCU)
  ReadRegStr $ExistingDir HKCU "${UNINST_KEY}" "InstallLocation"
  ReadRegStr $ExistingVer HKCU "${UNINST_KEY}" "DisplayVersion"

  ${If} $ExistingDir != ""
  ${AndIf} ${FileExists} "$ExistingDir\${APP_EXE}"
    StrCpy $IsUpgrade "1"
    StrCpy $INSTDIR "$ExistingDir"
    ${If} $ExistingVer == ""
      StrCpy $ExistingVer "eski sürüm"
    ${EndIf}
    StrCpy $WelcomeTitle "${APP_NAME} Güncellemesine Hoş Geldiniz"
    StrCpy $WelcomeText "Bilgisayarınızda mevcut bir ${APP_NAME} kurulumu algılandı (v$ExistingVer).$\r$\n$\r$\n• Hedef sürüm: v${APP_VERSION}$\r$\n• Kurulum konumu: $INSTDIR$\r$\n• Kısayollarınız, ses mikseri ayarlarınız (%APPDATA%\AnL Record) ve tüm video kayıtlarınız %100 korunacaktır.$\r$\n• Çift kayıt oluşturulmaz; yalnızca uygulama dosyaları yerinde güncellenir.$\r$\n$\r$\nGüncellemek için İleri'ye tıklayın."
    StrCpy $FinishTitle "${APP_NAME} Başarıyla Güncellendi"
    StrCpy $FinishText "${APP_NAME}, v${APP_VERSION} sürümüne güncellendi.$\r$\nTüm ayarlarınız ve kayıtlarınız korundu."
  ${Else}
    StrCpy $WelcomeTitle "${APP_NAME} ${APP_VERSION} Kurulumuna Hoş Geldiniz"
    StrCpy $WelcomeText "Bu sihirbaz bilgisayarınıza ${APP_NAME} ${APP_VERSION} ekran ve oyun kaydediciyi kuracaktır.$\r$\n$\r$\n• Yönetici izni (UAC) gerekmez (%LOCALAPPDATA%\AnL Record)$\r$\n• FFmpeg / HEVC / Opus motoru kurulumun içine gömülüdür$\r$\n• Eksik Windows gereksinimleri (WebView2) otomatik kontrol edilip indirilir$\r$\n• Sonraki sürümlerde ayarlarınız korunarak tek tıkla güncellenir$\r$\n$\r$\nDevam etmek için İleri'ye tıklayın."
    StrCpy $FinishTitle "${APP_NAME} Kurulumu Tamamlandı"
    StrCpy $FinishText "${APP_NAME} ${APP_VERSION} bilgisayarınıza başarıyla kuruldu.$\r$\n$\r$\nVarsayılan kısayollar:$\r$\n• F9: Kayıt Başlat / Durdur$\r$\n• F10: Duraklat / Devam Et$\r$\n• F8: Anında Klip Kaydet"
  ${EndIf}
FunctionEnd

; Uygulama içinden güncellemede sihirbaz görünmez; bitince (ya da olmazsa eski sürümle) uygulamayı yeniden aç
Function RestartAfterUpdate
  ${If} $InAppUpdate == "1"
  ${AndIf} ${FileExists} "$INSTDIR\${APP_EXE}"
    Exec '"$INSTDIR\${APP_EXE}"'
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  Call RestartAfterUpdate
FunctionEnd

Function .onInstFailed
  Call RestartAfterUpdate
FunctionEnd

Function PageDirPre
  ; Yerinde güncelleme modunda mevcut klasörü koru, klasör seçme adımını atla
  ${If} $IsUpgrade == "1"
    Abort
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext current
FunctionEnd

; Çalışan AnL Record örneğini önce nazikçe (WM_CLOSE), kapanmazsa zorla sonlandır
Function CloseRunningApp
  nsExec::ExecToStack 'tasklist.exe /FI "IMAGENAME eq ${APP_EXE}" /NH'
  Pop $0
  Pop $1
  ; Çıktıda uygulamanın adı yoksa zaten çalışmıyor
  nsExec::Exec 'cmd.exe /C tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | findstr /I "${APP_EXE}"'
  Pop $0
  ${If} $0 != 0
    Return
  ${EndIf}

  ; Uygulama içinden güncellemede zaten kendisi kapanıyor: en çok ~5 sn bekle
  ${If} $InAppUpdate == "1"
    ${For} $R4 1 15
      Sleep 300
      nsExec::Exec 'cmd.exe /C tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | findstr /I "${APP_EXE}"'
      Pop $0
      ${If} $0 != 0
        Return
      ${EndIf}
    ${Next}
  ${EndIf}

  DetailPrint "Çalışan ${APP_NAME} uygulaması nazikçe kapatılıyor..."
  nsExec::Exec 'taskkill.exe /IM "${APP_EXE}"'
  Pop $0
  Sleep 1500

  ; Hâlâ çalışıyorsa güvenli dosya yazımı için sonlandır
  nsExec::Exec 'cmd.exe /C tasklist /FI "IMAGENAME eq ${APP_EXE}" /NH | findstr /I "${APP_EXE}"'
  Pop $0
  ${If} $0 == 0
    DetailPrint "Uygulama yanıt vermiyor, işlem sonlandırılıyor..."
    nsExec::Exec 'taskkill.exe /F /IM "${APP_EXE}"'
    Pop $0
    Sleep 600
  ${EndIf}
FunctionEnd

; $R0 = URL, $R1 = hedef dosya yolu -> çıkış $R2 ("0" = başarılı)
Function DownloadFile
  DetailPrint "İndiriliyor: $R0"
  nsExec::ExecToLog 'curl.exe -fL --retry 2 --connect-timeout 20 -o "$R1" "$R0"'
  Pop $R2
  ${If} $R2 == 0
    ${If} ${FileExists} "$R1"
      Return
    ${EndIf}
  ${EndIf}
  DetailPrint "Yedek indirme motoru (PowerShell TLS 1.2) deneniyor..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -UseBasicParsing -Uri ''$R0'' -OutFile ''$R1''"'
  Pop $R2
FunctionEnd

Function EnsureWebView2
  DetailPrint "Microsoft Edge WebView2 Runtime kontrol ediliyor..."
  SetRegView 32
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  SetRegView 64
  ${If} $0 != ""
  ${AndIf} $0 != "0.0.0.0"
    DetailPrint "Microsoft Edge WebView2 Runtime zaten kurulu (v$0)."
    Return
  ${EndIf}

  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  ${If} $0 != ""
  ${AndIf} $0 != "0.0.0.0"
    DetailPrint "Microsoft Edge WebView2 Runtime zaten kurulu (v$0)."
    Return
  ${EndIf}

  ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  ${If} $0 != ""
  ${AndIf} $0 != "0.0.0.0"
    DetailPrint "Microsoft Edge WebView2 Runtime zaten kurulu (v$0)."
    Return
  ${EndIf}

  DetailPrint "Microsoft Edge WebView2 Runtime eksik — Microsoft'tan indiriliyor..."
  StrCpy $R0 "${WEBVIEW2_URL}"
  StrCpy $R1 "$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe"
  Call DownloadFile
  ${If} $R2 == 0
    DetailPrint "Microsoft Edge WebView2 Runtime kullanıcı profiline kuruluyor..."
    ExecWait '"$R1" /silent /install' $1
    ${If} $1 == 0
      DetailPrint "Microsoft Edge WebView2 Runtime başarıyla kuruldu."
    ${Else}
      DetailPrint "Uyarı: WebView2 kurulumu çıkış kodu $1 döndürdü."
    ${EndIf}
  ${Else}
    DetailPrint "Uyarı: WebView2 Runtime indirilemedi."
    IfSilent +2 0
      MessageBox MB_ICONEXCLAMATION|MB_OK "Microsoft Edge WebView2 Runtime indirilemedi. Arayüzün açılması için internet bağlantısı ile kurulumu yeniden çalıştırın veya şu adresten yükleyin:$\r$\n${WEBVIEW2_URL}"
  ${EndIf}
FunctionEnd

Function EnsureVcRedist
  ReadRegDWORD $0 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
  ${If} $0 == 1
    DetailPrint "Visual C++ 2015-2022 (x64) zaten kurulu."
    Return
  ${EndIf}
  ; Windows 10/11 yerleşik UCRT yeterli olduğundan sadece gerekirse indir
  DetailPrint "Visual C++ 2015-2022 (x64) indiriliyor..."
  StrCpy $R0 "${VCREDIST_URL}"
  StrCpy $R1 "$PLUGINSDIR\vc_redist.x64.exe"
  Call DownloadFile
  ${If} $R2 == 0
    ExecWait '"$R1" /install /quiet /norestart' $1
    DetailPrint "Visual C++ kontrolü tamamlandı (kod $1)."
  ${EndIf}
FunctionEnd

; ─────────────────────────── Kurulum / Yerinde Güncelleme ───────────────────────────

Section "AnL Record" SecMain
  SectionIn RO

  ; 1. Çalışan AnL Record varsa nazikçe kapat
  Call CloseRunningApp

  ; 2. Eksik sistem gereksinimlerini kontrol et (zaten kuruluysa anında atlar)
  Call EnsureWebView2
  Call EnsureVcRedist

  ; 3. Uygulama dosyalarını mevcut/hedef klasöre yaz (kullanıcı ayarları ve kayıtları %APPDATA% & Videos altında güvende)
  SetOutPath "$INSTDIR"
  ${If} $IsUpgrade == "1"
    DetailPrint "${APP_NAME} v$ExistingVer -> v${APP_VERSION} yerinde güncelleniyor..."
  ${Else}
    DetailPrint "${APP_NAME} v${APP_VERSION} kuruluyor..."
  ${EndIf}
  ; Önce yanına yaz, sonra yer değiştir: yarıda kalan bir kurulum çalışan sürümü bozmasın
  File "/oname=${APP_EXE}.yeni" "${APP_SRC}"
  ${For} $R4 1 40
    ClearErrors
    ${If} ${FileExists} "$INSTDIR\${APP_EXE}"
      Delete "$INSTDIR\${APP_EXE}"
    ${EndIf}
    ${IfNot} ${Errors}
      Rename "$INSTDIR\${APP_EXE}.yeni" "$INSTDIR\${APP_EXE}"
      ${ExitFor}
    ${EndIf}
    Sleep 250
  ${Next}
  ${If} ${FileExists} "$INSTDIR\${APP_EXE}.yeni"
    Delete "$INSTDIR\${APP_EXE}.yeni"
    Abort "${APP_EXE} değiştirilemedi. Uygulamayı kapatıp kurulumu yeniden çalıştırın."
  ${EndIf}
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; 4. Kısayolları yerinde güncelle (önce eski kısayolu temizle, asla çift Masaüstü simgesi oluşturma)
  SetShellVarContext current
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME} Kaldır.lnk"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME} Kaldır.lnk" "$INSTDIR\Uninstall.exe"
  ; Eski sürümden kalma kopya varsa temizle; yalnızca tek bir Masaüstü kısayolu oluştur/güncelle
  ${If} $IsUpgrade != "1"
  ${OrIf} ${FileExists} "$DESKTOP\${APP_NAME}.lnk"
    Delete "$DESKTOP\${APP_NAME}.lnk"
    CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  ${EndIf}

  ; 5. Sabit HKCU Uninstall anahtarını güncelle (Windows "Yüklü Uygulamalar"da tek kayıt!)
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayName"          "${APP_NAME}"
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayVersion"       "${APP_VERSION}"
  WriteRegStr   HKCU "${UNINST_KEY}" "Publisher"            "${APP_PUBLISHER}"
  WriteRegStr   HKCU "${UNINST_KEY}" "InstallLocation"      "$INSTDIR"
  WriteRegStr   HKCU "${UNINST_KEY}" "DisplayIcon"          "$INSTDIR\${APP_EXE},0"
  WriteRegStr   HKCU "${UNINST_KEY}" "UninstallString"      '"$INSTDIR\Uninstall.exe"'
  WriteRegStr   HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize"        $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify"             1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair"             1

  DetailPrint "İşlem tamamlandı (v${APP_VERSION})."
SectionEnd

; ─────────────────────────── Kaldırma Bölümü ───────────────────────────

Section "Uninstall"
  nsExec::Exec 'taskkill.exe /IM "${APP_EXE}"'
  Pop $0
  Sleep 800
  nsExec::Exec 'taskkill.exe /F /IM "${APP_EXE}"'
  Pop $0
  Sleep 300

  SetShellVarContext current
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME} Kaldır.lnk"
  RMDir  "$SMPROGRAMS\${APP_NAME}"

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir  "$INSTDIR"

  DeleteRegKey HKCU "${UNINST_KEY}"
  ; NOT: %APPDATA%\AnL Record ayarları ve Videolar\AnL Record kayıtları bilerek KORUNUR!
SectionEnd
