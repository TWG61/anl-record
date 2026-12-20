//! Every text the Rust side shows to the user (notifications, tray menu, warnings, errors),
//! in all languages of the app. The window has its own table in `app/ui/src/lib/i18n.svelte.ts`.

use serde::{Deserialize, Serialize};
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Lang {
    En = 0,
    Tr = 1,
    Es = 2,
    Zh = 3,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::Tr, Lang::Es, Lang::Zh];

    /// Windows language id (as used by the installer and the display language).
    pub fn from_langid(id: u16) -> Option<Lang> {
        match id & 0x3FF {
            0x09 => Some(Lang::En),
            0x1F => Some(Lang::Tr),
            0x0A => Some(Lang::Es),
            0x04 => Some(Lang::Zh),
            _ => None,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    Lang::ALL[CURRENT.load(Ordering::Relaxed) as usize % Lang::ALL.len()]
}

/// The text in the current language.
pub fn tr(text: Text) -> &'static str {
    text.get(lang())
}

/// The text in the current language with `{0}`, `{1}`... filled in.
pub fn fill(text: Text, args: &[&dyn Display]) -> String {
    fill_in(tr(text), args)
}

fn fill_in(pattern: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut rest = pattern;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let b = rest.as_bytes();
        let arg = match (b.get(at + 1), b.get(at + 2)) {
            (Some(d), Some(b'}')) if d.is_ascii_digit() => args.get((d - b'0') as usize),
            _ => None,
        };
        match arg {
            Some(a) => {
                out.push_str(&a.to_string());
                rest = &rest[at + 3..];
            }
            None => {
                out.push('{');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

macro_rules! texts {
    ($($key:ident { $en:literal $tr:literal $es:literal $zh:literal })*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Text { $($key),* }

        impl Text {
            pub const ALL: &'static [Text] = &[$(Text::$key),*];

            pub fn get(self, lang: Lang) -> &'static str {
                let all: [&'static str; 4] = match self { $(Text::$key => [$en, $tr, $es, $zh]),* };
                all[lang as usize]
            }
        }
    };
}

texts! {
    // ── Tray ──
    TrayReady {
        "AnL Record: ready"
        "AnL Record: hazır"
        "AnL Record: listo"
        "AnL Record：就绪"
    }
    TrayRecording {
        "AnL Record: recording"
        "AnL Record: kayıt yapılıyor"
        "AnL Record: grabando"
        "AnL Record：正在录制"
    }
    TrayPaused {
        "AnL Record: paused"
        "AnL Record: duraklatıldı"
        "AnL Record: en pausa"
        "AnL Record：已暂停"
    }
    TrayReplay {
        "AnL Record: Instant Replay is on"
        "AnL Record: Anında Tekrar açık"
        "AnL Record: repetición instantánea activada"
        "AnL Record：即时回放已开启"
    }
    MenuShow {
        "Open AnL Record"
        "AnL Record'u aç"
        "Abrir AnL Record"
        "打开 AnL Record"
    }
    MenuRecord {
        "Start / stop recording"
        "Kaydı başlat / durdur"
        "Iniciar / detener la grabación"
        "开始 / 停止录制"
    }
    MenuPause {
        "Pause / resume"
        "Duraklat / devam et"
        "Pausar / reanudar"
        "暂停 / 继续"
    }
    MenuClip {
        "Save Instant Replay"
        "Anında Tekrar'ı kaydet"
        "Guardar la repetición instantánea"
        "保存即时回放"
    }
    MenuMic {
        "Mute / unmute microphone"
        "Mikrofonu kapat / aç"
        "Silenciar / activar el micrófono"
        "麦克风静音 / 取消静音"
    }
    MenuQuit {
        "Quit"
        "Çıkış"
        "Salir"
        "退出"
    }

    // ── Notifications ──
    NoteStarted {
        "Recording started"
        "Kayıt başladı"
        "Grabación iniciada"
        "录制已开始"
    }
    NoteStopped {
        "Recording stopped"
        "Kayıt durduruldu"
        "Grabación detenida"
        "录制已停止"
    }
    NoteSavedSize {
        "{0} · {1} MB saved"
        "{0} · {1} MB kaydedildi"
        "{0} · {1} MB guardados"
        "{0} · 已保存 {1} MB"
    }
    NotePaused {
        "Recording paused"
        "Kayıt duraklatıldı"
        "Grabación en pausa"
        "录制已暂停"
    }
    NotePausedHint {
        "Press the shortcut again to resume"
        "Devam etmek için kısayola tekrar basın"
        "Pulse el atajo otra vez para continuar"
        "再次按快捷键即可继续"
    }
    NoteResumed {
        "Recording resumed"
        "Kayıt devam ediyor"
        "Grabación reanudada"
        "继续录制"
    }
    NoteResumedHint {
        "The same file continues"
        "Aynı dosyaya devam ediliyor"
        "Continúa en el mismo archivo"
        "继续写入同一个文件"
    }
    NoteReplayOn {
        "Instant Replay is on"
        "Anında Tekrar açık"
        "Repetición instantánea activada"
        "即时回放已开启"
    }
    NoteReplayOnHint {
        "The last {0} seconds are kept ready"
        "Son {0} saniye hazır tutuluyor"
        "Se conservan los últimos {0} segundos"
        "随时可保存最近 {0} 秒"
    }
    NoteReplayStopped {
        "Instant Replay stopped"
        "Anında Tekrar durdu"
        "Repetición instantánea detenida"
        "即时回放已停止"
    }
    NoteClipSaved {
        "Clip saved"
        "Klip kaydedildi"
        "Clip guardado"
        "片段已保存"
    }
    NoteClipInfo {
        "{0} · {1} MB ({2} s)"
        "{0} · {1} MB ({2} sn)"
        "{0} · {1} MB ({2} s)"
        "{0} · {1} MB（{2} 秒）"
    }
    NoteMicOff {
        "Microphone muted"
        "Mikrofon kapatıldı"
        "Micrófono silenciado"
        "麦克风已静音"
    }
    NoteMicOn {
        "Microphone on"
        "Mikrofon açıldı"
        "Micrófono activado"
        "麦克风已开启"
    }
    NoteMicHint {
        "Only affects the recording"
        "Yalnızca kaydı etkiler"
        "Solo afecta a la grabación"
        "仅影响录制内容"
    }
    NoteRecordFailed {
        "Recording problem"
        "Kayıt sorunu"
        "Problema al grabar"
        "录制出现问题"
    }
    NotePauseFailed {
        "Could not pause"
        "Duraklatılamadı"
        "No se pudo pausar"
        "无法暂停"
    }
    NoteClipFailed {
        "Could not save the clip"
        "Klip kaydedilemedi"
        "No se pudo guardar el clip"
        "无法保存片段"
    }

    // ── Recording and replay errors ──
    AlreadyRecording {
        "A recording is already running."
        "Zaten bir kayıt sürüyor."
        "Ya hay una grabación en curso."
        "已有录制正在进行。"
    }
    NotRecording {
        "Nothing is being recorded."
        "Şu anda kayıt yapılmıyor."
        "No se está grabando nada."
        "当前没有在录制。"
    }
    StopFailed {
        "The recording could not be finished."
        "Kayıt sonlandırılamadı."
        "No se pudo finalizar la grabación."
        "无法结束录制。"
    }
    ReplayOff {
        "Instant Replay is off. Turn it on from the Instant Replay page first."
        "Anında Tekrar kapalı. Önce Anında Tekrar sayfasından açın."
        "La repetición instantánea está desactivada. Actívela primero en su página."
        "即时回放未开启，请先在“即时回放”页面中开启。"
    }
    ReplayNotReady {
        "Nothing to save yet. Wait 1–2 seconds and try again."
        "Henüz kaydedilecek görüntü yok. 1–2 saniye bekleyip yeniden deneyin."
        "Todavía no hay nada que guardar. Espere 1–2 segundos y vuelva a intentarlo."
        "暂时没有可保存的内容，请等待 1–2 秒后重试。"
    }
    ClipFailed {
        "The clip could not be saved."
        "Klip kaydedilemedi."
        "No se pudo guardar el clip."
        "无法保存该片段。"
    }
    NoEncoder {
        "No usable video encoder was found on this computer."
        "Bu bilgisayarda kullanılabilir bir video kodlayıcı bulunamadı."
        "No se encontró ningún codificador de vídeo utilizable en este equipo."
        "此电脑上没有可用的视频编码器。"
    }
    NoMonitor {
        "No connected monitor was found."
        "Bağlı monitör bulunamadı."
        "No se encontró ningún monitor conectado."
        "未找到已连接的显示器。"
    }
    ScreenBlocked {
        "The screen could not be captured (it may be locked, or another app is blocking it)"
        "Ekran alınamadı (kilitli olabilir ya da başka bir uygulama engelliyor)"
        "No se pudo capturar la pantalla (puede estar bloqueada u otra aplicación lo impide)"
        "无法捕获屏幕（屏幕可能已锁定，或被其他应用阻止）"
    }
    WindowGone {
        "The selected window is no longer open."
        "Seçilen pencere artık açık değil."
        "La ventana seleccionada ya no está abierta."
        "所选窗口已关闭。"
    }
    WindowClosed {
        "The recorded window was closed."
        "Kaydedilen pencere kapatıldı."
        "Se cerró la ventana que se estaba grabando."
        "正在录制的窗口已关闭。"
    }
    PictureLost {
        "The picture could not be captured: {0}"
        "Görüntü alınamadı: {0}"
        "No se pudo capturar la imagen: {0}"
        "无法捕获画面：{0}"
    }
    ResizeFailed {
        "Could not switch to the new resolution: {0}"
        "Yeni çözünürlüğe geçilemedi: {0}"
        "No se pudo cambiar a la nueva resolución: {0}"
        "无法切换到新的分辨率：{0}"
    }
    GpuMemory {
        "The graphics card is out of memory: {0}"
        "Ekran kartı belleği ayrılamadı: {0}"
        "La tarjeta gráfica no tiene memoria suficiente: {0}"
        "显卡内存不足：{0}"
    }
    SurfaceLost {
        "The encoder did not accept the picture."
        "Kodlayıcı görüntüyü almadı."
        "El codificador no aceptó la imagen."
        "编码器未接受画面。"
    }
    ConvertFailed {
        "The picture could not be converted: {0}"
        "Görüntü dönüştürülemedi: {0}"
        "No se pudo convertir la imagen: {0}"
        "无法转换画面：{0}"
    }
    EncodeFailed {
        "The video could not be encoded: {0}"
        "Video kodlanamadı: {0}"
        "No se pudo codificar el vídeo: {0}"
        "无法编码视频：{0}"
    }
    MkvCloseFailed {
        "The MKV file could not be closed: {0}"
        "MKV dosyası kapatılamadı: {0}"
        "No se pudo cerrar el archivo MKV: {0}"
        "无法关闭 MKV 文件：{0}"
    }
    Mp4Empty {
        "The MP4 could not be created, the MKV file was kept."
        "MP4 oluşturulamadı, MKV dosyası saklandı."
        "No se pudo crear el MP4; se conservó el archivo MKV."
        "无法生成 MP4，已保留 MKV 文件。"
    }
    Mp4Failed {
        "The MP4 could not be created ({0}), the MKV file was kept."
        "MP4 oluşturulamadı ({0}), MKV dosyası saklandı."
        "No se pudo crear el MP4 ({0}); se conservó el archivo MKV."
        "无法生成 MP4（{0}），已保留 MKV 文件。"
    }
    NoCopyEncoder {
        "no suitable encoder was found"
        "uygun kodlayıcı bulunamadı"
        "no se encontró un codificador adecuado"
        "未找到合适的编码器"
    }
    NoVideoInFile {
        "There is no video in this file."
        "Bu dosyada video yok."
        "Este archivo no contiene vídeo."
        "此文件中没有视频。"
    }
    PreviewFailed {
        "The preview could not be opened."
        "Önizleme açılamadı."
        "No se pudo abrir la vista previa."
        "无法打开预览。"
    }
    OutsideFolder {
        "The file is outside the recordings folder."
        "Dosya kayıt klasörünün dışında."
        "El archivo está fuera de la carpeta de grabaciones."
        "该文件不在录制文件夹中。"
    }

    // ── Sound ──
    SpeakerFallback {
        "The speaker or headphones you chose are not connected. Sound is recorded from the Windows default output."
        "Seçtiğiniz hoparlör ya da kulaklık bağlı değil. Ses, Windows'un varsayılan çıkışından kaydediliyor."
        "El altavoz o los auriculares elegidos no están conectados. El sonido se graba de la salida predeterminada de Windows."
        "您选择的扬声器或耳机未连接，正在从 Windows 默认输出设备录制声音。"
    }
    SpeakerNone {
        "No speaker or headphones are connected. Computer sound cannot be recorded."
        "Bağlı hoparlör ya da kulaklık yok. Bilgisayar sesi kaydedilemiyor."
        "No hay altavoces ni auriculares conectados. No se puede grabar el sonido del equipo."
        "未连接扬声器或耳机，无法录制电脑声音。"
    }
    SpeakerFailed {
        "Computer sound could not be opened. Another program may be using the audio device exclusively."
        "Bilgisayar sesi açılamadı. Başka bir program ses aygıtını tek başına kullanıyor olabilir."
        "No se pudo abrir el sonido del equipo. Otro programa puede estar usando el dispositivo en exclusiva."
        "无法打开电脑声音，可能有其他程序正在独占该音频设备。"
    }
    MicFallback {
        "The microphone you chose is not connected. The default microphone is used."
        "Seçtiğiniz mikrofon bağlı değil. Varsayılan mikrofon kullanılıyor."
        "El micrófono elegido no está conectado. Se usa el micrófono predeterminado."
        "您选择的麦克风未连接，正在使用默认麦克风。"
    }
    MicNone {
        "No microphone is connected. Your voice will not be recorded."
        "Bağlı mikrofon yok. Sesiniz kaydedilmeyecek."
        "No hay ningún micrófono conectado. Su voz no se grabará."
        "未连接麦克风，您的声音不会被录制。"
    }
    MicFailed {
        "The microphone could not be opened. Another program may be using it exclusively."
        "Mikrofon açılamadı. Başka bir program onu tek başına kullanıyor olabilir."
        "No se pudo abrir el micrófono. Otro programa puede estar usándolo en exclusiva."
        "无法打开麦克风，可能有其他程序正在独占使用。"
    }
    MicBlocked {
        "Windows is blocking the microphone. Allow desktop apps under Settings > Privacy > Microphone."
        "Windows mikrofona izin vermiyor. Ayarlar > Gizlilik > Mikrofon bölümünden masaüstü uygulamalarına izin verin."
        "Windows bloquea el micrófono. Permita las aplicaciones de escritorio en Configuración > Privacidad > Micrófono."
        "Windows 阻止了麦克风。请在“设置 > 隐私 > 麦克风”中允许桌面应用访问。"
    }
    TrackAll {
        "All sounds"
        "Tüm sesler"
        "Todos los sonidos"
        "全部声音"
    }
    TrackSystem {
        "Computer sound"
        "Bilgisayar sesi"
        "Sonido del equipo"
        "电脑声音"
    }
    TrackMic {
        "Microphone"
        "Mikrofon"
        "Micrófono"
        "麦克风"
    }

    // ── Shortcuts and dialogs ──
    KeyConflict {
        "{0}: {1} is already used for another AnL Record shortcut."
        "{0}: {1} tuşu başka bir AnL Record kısayolunda kullanılıyor."
        "{0}: {1} ya se usa en otro atajo de AnL Record."
        "{0}：{1} 已用于 AnL Record 的其他快捷键。"
    }
    KeyInvalid {
        "{0}: {1} cannot be used as a shortcut."
        "{0}: {1} kısayol olarak kullanılamaz."
        "{0}: {1} no se puede usar como atajo."
        "{0}：{1} 不能用作快捷键。"
    }
    PickRegion {
        "Drag to select an area  ·  Cancel: Esc or right click"
        "Bölge seçmek için sürükleyin  ·  Vazgeç: Esc ya da sağ tık"
        "Arrastre para seleccionar una zona  ·  Cancelar: Esc o clic derecho"
        "拖动以选择区域  ·  取消：Esc 或右键单击"
    }
    PickFolder {
        "Choose the folder for recordings"
        "Kayıtların gideceği klasörü seçin"
        "Elija la carpeta para las grabaciones"
        "选择保存录制文件的文件夹"
    }

    // ── Updates ──
    UpdateNoAddress {
        "The update address is not set yet."
        "Güncelleme adresi henüz ayarlanmamış."
        "La dirección de actualización aún no está configurada."
        "尚未设置更新地址。"
    }
    UpdateNotTrusted {
        "The downloaded file could not be verified, so it was not installed."
        "İndirilen dosya doğrulanamadı, bu yüzden kurulmadı."
        "No se pudo verificar el archivo descargado, por lo que no se instaló."
        "无法验证下载的文件，因此未安装。"
    }
    UpdateNoRelease {
        "No published version was found."
        "Yayınlanmış bir sürüm bulunamadı."
        "No se encontró ninguna versión publicada."
        "未找到已发布的版本。"
    }
    UpdateFailed {
        "The update failed. Check your internet connection and try again."
        "Güncelleme yapılamadı. İnternet bağlantınızı denetleyip yeniden deneyin."
        "No se pudo actualizar. Compruebe su conexión a Internet e inténtelo de nuevo."
        "更新失败，请检查网络连接后重试。"
    }
    UpdateBusy {
        "The update is already running."
        "Güncelleme zaten sürüyor."
        "La actualización ya está en curso."
        "更新正在进行中。"
    }
    UpdateWhileRecording {
        "A recording is running. You can update when it ends."
        "Kayıt sürüyor. Kayıt bitince güncelleyebilirsiniz."
        "Hay una grabación en curso. Podrá actualizar cuando termine."
        "正在录制，录制结束后即可更新。"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(s: &str) -> Vec<char> {
        let mut v: Vec<char> = s.match_indices('{').filter_map(|(i, _)| s[i + 1..].chars().next()).collect();
        v.sort();
        v
    }

    #[test]
    fn every_text_is_complete_in_every_language() {
        for t in Text::ALL {
            let en = t.get(Lang::En);
            for l in Lang::ALL {
                let s = t.get(l);
                assert!(!s.trim().is_empty(), "{t:?} {l:?}");
                assert_eq!(slots(s), slots(en), "{t:?} {l:?}");
            }
        }
    }

    #[test]
    fn fills_in_any_order_and_leaves_braces_in_values_alone() {
        assert_eq!(fill_in("{1} / {0}", &[&"a", &2]), "2 / a");
        assert_eq!(fill_in("x {0}", &[&"{1}"]), "x {1}");
        assert_eq!(fill_in("{ {9} {0}", &[&"ğ"]), "{ {9} ğ");
    }

    #[test]
    fn reads_windows_language_ids() {
        assert_eq!(Lang::from_langid(1055), Some(Lang::Tr));
        assert_eq!(Lang::from_langid(1034), Some(Lang::Es));
        assert_eq!(Lang::from_langid(0x080A), Some(Lang::Es)); // Mexico
        assert_eq!(Lang::from_langid(2052), Some(Lang::Zh));
        assert_eq!(Lang::from_langid(0x0809), Some(Lang::En)); // United Kingdom
        assert_eq!(Lang::from_langid(0x0407), None); // German
    }
}
