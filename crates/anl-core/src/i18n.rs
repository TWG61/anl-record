//! Every text the Rust side shows to the user (notifications, tray menu, warnings, errors),
//! in all languages of the app. The window has its own table in `app/ui/src/lib/i18n.svelte.ts`.

use serde::de::value::{Error as ValueError, StringDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Lang {
    En = 0,
    Tr = 1,
    Es = 2,
    Fr = 3,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::Tr, Lang::Es, Lang::Fr];

    /// Windows language id (as used by the installer and the display language).
    pub fn from_langid(id: u16) -> Option<Lang> {
        match id & 0x3FF {
            0x09 => Some(Lang::En),
            0x1F => Some(Lang::Tr),
            0x0A => Some(Lang::Es),
            0x0C => Some(Lang::Fr),
            _ => None,
        }
    }

    /// A POSIX locale name such as `tr_TR.UTF-8` (Linux `LANG`, `LC_MESSAGES`, `LANGUAGE`).
    pub fn from_locale(name: &str) -> Option<Lang> {
        let code: String = name.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        match code.to_ascii_lowercase().as_str() {
            "en" => Some(Lang::En),
            "tr" => Some(Lang::Tr),
            "es" => Some(Lang::Es),
            "fr" => Some(Lang::Fr),
            _ => None,
        }
    }
}

/// For settings files: a language this version does not have counts as not chosen. Anything else
/// would make the whole file unreadable (0.5.3 could store "zh").
pub fn known<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Lang>, D::Error> {
    let id = Option::<String>::deserialize(d)?;
    Ok(id.and_then(|s| Lang::deserialize(StringDeserializer::<ValueError>::new(s)).ok()))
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

/// A number with one digit after the decimal mark of the current language.
pub fn decimal(n: f64) -> String {
    let s = format!("{n:.1}");
    if lang() == Lang::En { s } else { s.replace('.', ",") }
}

/// A position in a video: "4:05", "1:04:05".
pub fn clock(secs: f64) -> String {
    let all = secs.max(0.0) as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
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
    ($($key:ident { $en:literal $tr:literal $es:literal $fr:literal })*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Text { $($key),* }

        impl Text {
            pub const ALL: &'static [Text] = &[$(Text::$key),*];

            pub fn get(self, lang: Lang) -> &'static str {
                let all: [&'static str; 4] = match self { $(Text::$key => [$en, $tr, $es, $fr]),* };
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
        "AnL Record : prêt"
    }
    TrayRecording {
        "AnL Record: recording"
        "AnL Record: kayıt yapılıyor"
        "AnL Record: grabando"
        "AnL Record : enregistrement en cours"
    }
    TrayPaused {
        "AnL Record: paused"
        "AnL Record: duraklatıldı"
        "AnL Record: en pausa"
        "AnL Record : en pause"
    }
    TrayReplay {
        "AnL Record: Instant Replay is on"
        "AnL Record: Anında Tekrar açık"
        "AnL Record: repetición instantánea activada"
        "AnL Record : relecture instantanée activée"
    }
    MenuShow {
        "Open AnL Record"
        "AnL Record'u aç"
        "Abrir AnL Record"
        "Ouvrir AnL Record"
    }
    MenuRecord {
        "Start / stop recording"
        "Kaydı başlat / durdur"
        "Iniciar / detener la grabación"
        "Démarrer / arrêter l'enregistrement"
    }
    MenuPause {
        "Pause / resume"
        "Duraklat / devam et"
        "Pausar / reanudar"
        "Mettre en pause / reprendre"
    }
    MenuClip {
        "Save clip / mark moment"
        "Klip kaydet / anı işaretle"
        "Guardar clip / marcar momento"
        "Sauvegarder un clip / marquer"
    }
    MenuMic {
        "Mute / unmute microphone"
        "Mikrofonu kapat / aç"
        "Silenciar / activar el micrófono"
        "Couper / activer le micro"
    }
    MenuQuit {
        "Quit"
        "Çıkış"
        "Salir"
        "Quitter"
    }

    // ── Notifications ──
    NoteStarted {
        "Recording started"
        "Kayıt başladı"
        "Grabación iniciada"
        "Enregistrement démarré"
    }
    NoteStopped {
        "Recording stopped"
        "Kayıt durduruldu"
        "Grabación detenida"
        "Enregistrement arrêté"
    }
    NoteSavedSize {
        "{0} · {1} MB saved"
        "{0} · {1} MB kaydedildi"
        "{0} · {1} MB guardados"
        "{0} · {1} Mo sauvegardés"
    }
    NotePaused {
        "Recording paused"
        "Kayıt duraklatıldı"
        "Grabación en pausa"
        "Enregistrement en pause"
    }
    NotePausedHint {
        "Press the shortcut again to resume"
        "Devam etmek için kısayola tekrar basın"
        "Pulse el atajo otra vez para continuar"
        "Appuyez à nouveau pour reprendre"
    }
    NoteResumed {
        "Recording resumed"
        "Kayıt devam ediyor"
        "Grabación reanudada"
        "Enregistrement repris"
    }
    NoteResumedHint {
        "The same file continues"
        "Aynı dosyaya devam ediliyor"
        "Continúa en el mismo archivo"
        "La suite va dans le même fichier"
    }
    NoteReplayOn {
        "Instant Replay is on"
        "Anında Tekrar açık"
        "Repetición instantánea activada"
        "Relecture instantanée activée"
    }
    NoteReplayOnHint {
        "The last {0} seconds are kept ready"
        "Son {0} saniye hazır tutuluyor"
        "Se conservan los últimos {0} segundos"
        "Les {0} dernières secondes restent prêtes"
    }
    NoteReplayStopped {
        "Instant Replay stopped"
        "Anında Tekrar durdu"
        "Repetición instantánea detenida"
        "Relecture instantanée arrêtée"
    }
    NoteClipSaved {
        "Clip saved"
        "Klip kaydedildi"
        "Clip guardado"
        "Clip sauvegardé"
    }
    NoteClipInfo {
        "{0} · {1} MB ({2} s)"
        "{0} · {1} MB ({2} sn)"
        "{0} · {1} MB ({2} s)"
        "{0} · {1} Mo ({2} s)"
    }
    NoteMarked {
        "Marked: {0}"
        "İşaretlendi: {0}"
        "Marcado: {0}"
        "Marqué : {0}"
    }
    NoteMarkedHint {
        "You can jump to it while watching the video"
        "Videoyu izlerken bu ana atlayabilirsiniz"
        "Podrá saltar a ese momento al ver el vídeo"
        "Vous le retrouverez en regardant la vidéo"
    }
    NoteReady {
        "AnL Record is ready"
        "AnL Record hazır"
        "AnL Record está listo"
        "AnL Record est prêt"
    }
    NoteReadyHint {
        "Press {0} to start recording"
        "Kaydı başlatmak için {0} tuşuna basın"
        "Pulse {0} para empezar a grabar"
        "Appuyez sur {0} pour enregistrer"
    }
    NoteMicOff {
        "Microphone muted"
        "Mikrofon kapatıldı"
        "Micrófono silenciado"
        "Micro coupé"
    }
    NoteMicOn {
        "Microphone on"
        "Mikrofon açıldı"
        "Micrófono activado"
        "Micro activé"
    }
    NoteMicHint {
        "Only affects the recording"
        "Yalnızca kaydı etkiler"
        "Solo afecta a la grabación"
        "N'affecte que l'enregistrement"
    }
    NoteRecordFailed {
        "Recording problem"
        "Kayıt sorunu"
        "Problema al grabar"
        "Problème d'enregistrement"
    }
    NotePauseFailed {
        "Could not pause"
        "Duraklatılamadı"
        "No se pudo pausar"
        "Impossible de mettre en pause"
    }
    NoteClipFailed {
        "Could not save the clip"
        "Klip kaydedilemedi"
        "No se pudo guardar el clip"
        "Clip non sauvegardé"
    }

    // ── Recording and replay errors ──
    AlreadyRecording {
        "A recording is already running."
        "Zaten bir kayıt sürüyor."
        "Ya hay una grabación en curso."
        "Un enregistrement est déjà en cours."
    }
    NotRecording {
        "Nothing is being recorded."
        "Şu anda kayıt yapılmıyor."
        "No se está grabando nada."
        "Aucun enregistrement n'est en cours."
    }
    StopFailed {
        "The recording could not be finished."
        "Kayıt sonlandırılamadı."
        "No se pudo finalizar la grabación."
        "L'enregistrement n'a pas pu être finalisé."
    }
    ReplayOff {
        "Instant Replay is off. Turn it on from the Instant Replay page first."
        "Anında Tekrar kapalı. Önce Anında Tekrar sayfasından açın."
        "La repetición instantánea está desactivada. Actívela primero en su página."
        "La relecture instantanée est désactivée. Activez-la d'abord sur sa page."
    }
    ReplayNotReady {
        "Nothing to save yet. Wait 1–2 seconds and try again."
        "Henüz kaydedilecek görüntü yok. 1–2 saniye bekleyip yeniden deneyin."
        "Todavía no hay nada que guardar. Espere 1–2 segundos y vuelva a intentarlo."
        "Rien à sauvegarder pour l'instant. Attendez 1 à 2 secondes et réessayez."
    }
    ClipFailed {
        "The clip could not be saved."
        "Klip kaydedilemedi."
        "No se pudo guardar el clip."
        "Le clip n'a pas pu être sauvegardé."
    }
    NoEncoder {
        "No usable video encoder was found on this computer."
        "Bu bilgisayarda kullanılabilir bir video kodlayıcı bulunamadı."
        "No se encontró ningún codificador de vídeo utilizable en este equipo."
        "Aucun encodeur vidéo utilisable n'a été trouvé sur cet ordinateur."
    }
    NoMonitor {
        "No connected monitor was found."
        "Bağlı monitör bulunamadı."
        "No se encontró ningún monitor conectado."
        "Aucun écran connecté n'a été trouvé."
    }
    ScreenOnOtherGpu {
        "The screen could not be captured: Windows runs AnL Record on the graphics card, but the screen is connected to the other graphics chip. In Windows Settings > Display > Graphics settings, set AnL Record to \"Power saving\" and start it again."
        "Ekran alınamadı: Windows AnL Record'u ekran kartında çalıştırıyor ama ekran diğer grafik birimine bağlı. Windows Ayarlar > Ekran > Grafik ayarları'nda AnL Record'u \"Güç tasarrufu\" yapıp uygulamayı yeniden açın."
        "No se pudo capturar la pantalla: Windows ejecuta AnL Record en la tarjeta gráfica, pero la pantalla está conectada al otro chip gráfico. En Configuración de Windows > Pantalla > Configuración de gráficos, ponga AnL Record en \"Ahorro de energía\" y vuelva a abrirlo."
        "L'écran n'a pas pu être capturé : Windows exécute AnL Record sur la carte graphique, mais l'écran est relié à l'autre puce graphique. Dans Paramètres Windows > Affichage > Paramètres graphiques, réglez AnL Record sur « Économie d'énergie » puis rouvrez-le."
    }
    ScreenBlocked {
        "The screen could not be captured (it may be locked, or another app is blocking it)"
        "Ekran alınamadı (kilitli olabilir ya da başka bir uygulama engelliyor)"
        "No se pudo capturar la pantalla (puede estar bloqueada u otra aplicación lo impide)"
        "L'écran n'a pas pu être capturé (il est peut-être verrouillé, ou une autre application l'empêche)"
    }
    ShareRefused {
        "Screen sharing was not allowed, so nothing was recorded. Choose a screen or window in the system window that opens."
        "Ekran paylaşımına izin verilmedi, bu yüzden kayıt başlamadı. Açılan sistem penceresinden bir ekran ya da pencere seçin."
        "No se permitió compartir la pantalla, así que no se grabó nada. Elija una pantalla o ventana en la ventana del sistema que se abre."
        "Le partage d'écran n'a pas été autorisé, rien n'a donc été enregistré. Choisissez un écran ou une fenêtre dans la fenêtre système qui s'ouvre."
    }
    ShareFailed {
        "The screen could not be opened for recording: {0}"
        "Ekran kayıt için açılamadı: {0}"
        "No se pudo abrir la pantalla para grabar: {0}"
        "L'écran n'a pas pu être ouvert pour l'enregistrement : {0}"
    }
    NoScreenShare {
        "This desktop does not offer screen recording to apps. Install the xdg-desktop-portal package for your desktop (for example xdg-desktop-portal-gnome or -kde) and sign in again."
        "Bu masaüstü uygulamalara ekran kaydı izni vermiyor. Masaüstünüze uygun xdg-desktop-portal paketini kurun (örneğin xdg-desktop-portal-gnome ya da -kde) ve oturumu yeniden açın."
        "Este escritorio no ofrece la grabación de pantalla a las aplicaciones. Instale el paquete xdg-desktop-portal de su escritorio (por ejemplo xdg-desktop-portal-gnome o -kde) y vuelva a iniciar sesión."
        "Ce bureau ne propose pas l'enregistrement d'écran aux applications. Installez le paquet xdg-desktop-portal de votre bureau (par exemple xdg-desktop-portal-gnome ou -kde) puis reconnectez-vous."
    }
    NoDisplay {
        "No screen was found to record (neither Wayland nor X11 is running)."
        "Kaydedilecek ekran bulunamadı (ne Wayland ne X11 çalışıyor)."
        "No se encontró ninguna pantalla para grabar (no se está ejecutando ni Wayland ni X11)."
        "Aucun écran à enregistrer n'a été trouvé (ni Wayland ni X11 ne fonctionne)."
    }
    HotkeysNeedSettings {
        "This desktop does not let apps take keys everywhere. Add the shortcuts in the system keyboard settings instead, with the commands \"anl-record --toggle-record\", \"--save-clip\", \"--toggle-pause\" and \"--toggle-mic\"."
        "Bu masaüstü uygulamaların her yerde tuş yakalamasına izin vermiyor. Kısayolları sistemin klavye ayarlarından ekleyin; komutlar: \"anl-record --toggle-record\", \"--save-clip\", \"--toggle-pause\" ve \"--toggle-mic\"."
        "Este escritorio no permite que las aplicaciones capturen teclas en todas partes. Añada los atajos en los ajustes de teclado del sistema con los comandos \"anl-record --toggle-record\", \"--save-clip\", \"--toggle-pause\" y \"--toggle-mic\"."
        "Ce bureau ne permet pas aux applications de capter les touches partout. Ajoutez les raccourcis dans les réglages clavier du système avec les commandes « anl-record --toggle-record », « --save-clip », « --toggle-pause » et « --toggle-mic »."
    }
    WindowGone {
        "The selected window is no longer open."
        "Seçilen pencere artık açık değil."
        "La ventana seleccionada ya no está abierta."
        "La fenêtre choisie n'est plus ouverte."
    }
    WindowClosed {
        "The recorded window was closed."
        "Kaydedilen pencere kapatıldı."
        "Se cerró la ventana que se estaba grabando."
        "La fenêtre enregistrée a été fermée."
    }
    PictureLost {
        "The picture could not be captured: {0}"
        "Görüntü alınamadı: {0}"
        "No se pudo capturar la imagen: {0}"
        "L'image n'a pas pu être capturée : {0}"
    }
    ResizeFailed {
        "Could not switch to the new resolution: {0}"
        "Yeni çözünürlüğe geçilemedi: {0}"
        "No se pudo cambiar a la nueva resolución: {0}"
        "Impossible de passer à la nouvelle résolution : {0}"
    }
    GpuMemory {
        "The graphics card is out of memory: {0}"
        "Ekran kartı belleği ayrılamadı: {0}"
        "La tarjeta gráfica no tiene memoria suficiente: {0}"
        "La carte graphique n'a plus assez de mémoire : {0}"
    }
    SurfaceLost {
        "The encoder did not accept the picture."
        "Kodlayıcı görüntüyü almadı."
        "El codificador no aceptó la imagen."
        "L'encodeur n'a pas accepté l'image."
    }
    ConvertFailed {
        "The picture could not be converted: {0}"
        "Görüntü dönüştürülemedi: {0}"
        "No se pudo convertir la imagen: {0}"
        "L'image n'a pas pu être convertie : {0}"
    }
    EncodeFailed {
        "The video could not be encoded: {0}"
        "Video kodlanamadı: {0}"
        "No se pudo codificar el vídeo: {0}"
        "La vidéo n'a pas pu être encodée : {0}"
    }
    MkvCloseFailed {
        "The MKV file could not be closed: {0}"
        "MKV dosyası kapatılamadı: {0}"
        "No se pudo cerrar el archivo MKV: {0}"
        "Le fichier MKV n'a pas pu être fermé : {0}"
    }
    Mp4Empty {
        "The MP4 could not be created, the MKV file was kept."
        "MP4 oluşturulamadı, MKV dosyası saklandı."
        "No se pudo crear el MP4; se conservó el archivo MKV."
        "Le MP4 n'a pas pu être créé ; le fichier MKV a été conservé."
    }
    Mp4Failed {
        "The MP4 could not be created ({0}), the MKV file was kept."
        "MP4 oluşturulamadı ({0}), MKV dosyası saklandı."
        "No se pudo crear el MP4 ({0}); se conservó el archivo MKV."
        "Le MP4 n'a pas pu être créé ({0}) ; le fichier MKV a été conservé."
    }
    NoCopyEncoder {
        "no suitable encoder was found"
        "uygun kodlayıcı bulunamadı"
        "no se encontró un codificador adecuado"
        "aucun encodeur adapté n'a été trouvé"
    }
    NoVideoInFile {
        "There is no video in this file."
        "Bu dosyada video yok."
        "Este archivo no contiene vídeo."
        "Ce fichier ne contient pas de vidéo."
    }
    PreviewFailed {
        "The preview could not be opened."
        "Önizleme açılamadı."
        "No se pudo abrir la vista previa."
        "L'aperçu n'a pas pu être ouvert."
    }
    OutsideFolder {
        "The file is outside the recordings folder."
        "Dosya kayıt klasörünün dışında."
        "El archivo está fuera de la carpeta de grabaciones."
        "Le fichier se trouve en dehors du dossier des enregistrements."
    }

    // ── Chapter names of marked moments, shown by other players ──
    ChapterStart {
        "Start"
        "Başlangıç"
        "Inicio"
        "Début"
    }
    ChapterMark {
        "Mark {0}"
        "İşaret {0}"
        "Marca {0}"
        "Repère {0}"
    }

    // ── Sound ──
    SpeakerFallback {
        "The speaker or headphones you chose are not connected. Sound is recorded from the Windows default output."
        "Seçtiğiniz hoparlör ya da kulaklık bağlı değil. Ses, Windows'un varsayılan çıkışından kaydediliyor."
        "El altavoz o los auriculares elegidos no están conectados. El sonido se graba de la salida predeterminada de Windows."
        "Le haut-parleur ou le casque choisi n'est pas connecté. Le son est enregistré depuis la sortie par défaut de Windows."
    }
    SpeakerNone {
        "No speaker or headphones are connected. Computer sound cannot be recorded."
        "Bağlı hoparlör ya da kulaklık yok. Bilgisayar sesi kaydedilemiyor."
        "No hay altavoces ni auriculares conectados. No se puede grabar el sonido del equipo."
        "Aucun haut-parleur ni casque n'est connecté. Le son de l'ordinateur ne peut pas être enregistré."
    }
    SpeakerFailed {
        "Computer sound could not be opened. Another program may be using the audio device exclusively."
        "Bilgisayar sesi açılamadı. Başka bir program ses aygıtını tek başına kullanıyor olabilir."
        "No se pudo abrir el sonido del equipo. Otro programa puede estar usando el dispositivo en exclusiva."
        "Le son de l'ordinateur n'a pas pu être ouvert. Un autre programme utilise peut-être le périphérique audio en mode exclusif."
    }
    MicFallback {
        "The microphone you chose is not connected. The default microphone is used."
        "Seçtiğiniz mikrofon bağlı değil. Varsayılan mikrofon kullanılıyor."
        "El micrófono elegido no está conectado. Se usa el micrófono predeterminado."
        "Le micro choisi n'est pas connecté. Le micro par défaut est utilisé."
    }
    MicNone {
        "No microphone is connected. Your voice will not be recorded."
        "Bağlı mikrofon yok. Sesiniz kaydedilmeyecek."
        "No hay ningún micrófono conectado. Su voz no se grabará."
        "Aucun micro n'est connecté. Votre voix ne sera pas enregistrée."
    }
    MicFailed {
        "The microphone could not be opened. Another program may be using it exclusively."
        "Mikrofon açılamadı. Başka bir program onu tek başına kullanıyor olabilir."
        "No se pudo abrir el micrófono. Otro programa puede estar usándolo en exclusiva."
        "Le micro n'a pas pu être ouvert. Un autre programme l'utilise peut-être en mode exclusif."
    }
    MicBlocked {
        "Windows is blocking the microphone. Allow desktop apps under Settings > Privacy > Microphone."
        "Windows mikrofona izin vermiyor. Ayarlar > Gizlilik > Mikrofon bölümünden masaüstü uygulamalarına izin verin."
        "Windows bloquea el micrófono. Permita las aplicaciones de escritorio en Configuración > Privacidad > Micrófono."
        "Windows bloque le micro. Autorisez les applications de bureau dans Paramètres > Confidentialité > Microphone."
    }
    TrackAll {
        "All sounds"
        "Tüm sesler"
        "Todos los sonidos"
        "Tous les sons"
    }
    TrackSystem {
        "Computer sound"
        "Bilgisayar sesi"
        "Sonido del equipo"
        "Son de l'ordinateur"
    }
    TrackMic {
        "Microphone"
        "Mikrofon"
        "Micrófono"
        "Micro"
    }

    // ── Shortcuts and dialogs ──
    KeyConflict {
        "{0}: {1} is already used for another AnL Record shortcut."
        "{0}: {1} tuşu başka bir AnL Record kısayolunda kullanılıyor."
        "{0}: {1} ya se usa en otro atajo de AnL Record."
        "{0} : {1} est déjà utilisé pour un autre raccourci d'AnL Record."
    }
    KeyInvalid {
        "{0}: {1} cannot be used as a shortcut."
        "{0}: {1} kısayol olarak kullanılamaz."
        "{0}: {1} no se puede usar como atajo."
        "{0} : {1} ne peut pas servir de raccourci."
    }
    PickRegion {
        "Drag to select an area  ·  Cancel: Esc or right click"
        "Bölge seçmek için sürükleyin  ·  Vazgeç: Esc ya da sağ tık"
        "Arrastre para seleccionar una zona  ·  Cancelar: Esc o clic derecho"
        "Faites glisser pour sélectionner une zone  ·  Annuler : Échap ou clic droit"
    }
    PickFolder {
        "Choose the folder for recordings"
        "Kayıtların gideceği klasörü seçin"
        "Elija la carpeta para las grabaciones"
        "Choisissez le dossier des enregistrements"
    }
    NoFolderDialog {
        "No folder dialog was found. Install xdg-desktop-portal, zenity or kdialog, or type the folder in the settings file."
        "Klasör seçme penceresi bulunamadı. xdg-desktop-portal, zenity ya da kdialog kurun veya klasörü ayar dosyasına yazın."
        "No se encontró ningún diálogo de carpetas. Instale xdg-desktop-portal, zenity o kdialog, o escriba la carpeta en el archivo de ajustes."
        "Aucune fenêtre de choix de dossier n'a été trouvée. Installez xdg-desktop-portal, zenity ou kdialog, ou indiquez le dossier dans le fichier de réglages."
    }
    AutostartFailed {
        "The startup setting could not be changed: {0}"
        "Açılışta başlatma ayarı değiştirilemedi: {0}"
        "No se pudo cambiar el ajuste de inicio: {0}"
        "Le réglage de démarrage n'a pas pu être modifié : {0}"
    }

    // ── Problem reports ──
    ReportTooShort {
        "Please describe the problem in a few more words."
        "Lütfen sorunu birkaç kelimeyle daha anlatın."
        "Describa el problema con algunas palabras más."
        "Décrivez le problème en quelques mots de plus."
    }
    ReportTooMany {
        "Too many reports in a short time. Please try again in a few minutes."
        "Kısa sürede çok fazla rapor gönderildi. Lütfen birkaç dakika sonra yeniden deneyin."
        "Demasiados informes en poco tiempo. Vuelva a intentarlo en unos minutos."
        "Trop de rapports en peu de temps. Réessayez dans quelques minutes."
    }
    ReportUnknown {
        "This report was not found."
        "Bu rapor bulunamadı."
        "No se encontró este informe."
        "Ce rapport est introuvable."
    }
    ReportOffline {
        "Discord, where reports are sent, could not be reached. Check the internet connection; where Discord is blocked, turn on a VPN and try again."
        "Raporların gittiği Discord'a bağlanılamadı. İnternet bağlantısını denetleyin; Discord'un kapalı olduğu yerlerde VPN açıp yeniden deneyin."
        "No se pudo conectar con Discord, adonde se envían los informes. Compruebe la conexión a internet; donde Discord esté bloqueado, active una VPN y vuelva a intentarlo."
        "Impossible de joindre Discord, où les rapports sont envoyés. Vérifiez la connexion internet ; là où Discord est bloqué, activez un VPN et réessayez."
    }
    ReportFailed {
        "The report could not be sent. Please try again later."
        "Rapor gönderilemedi. Lütfen daha sonra yeniden deneyin."
        "No se pudo enviar el informe. Vuelva a intentarlo más tarde."
        "Le rapport n'a pas pu être envoyé. Réessayez plus tard."
    }

    // ── Updates ──
    UpdateNoAddress {
        "The update address is not set yet."
        "Güncelleme adresi henüz ayarlanmamış."
        "La dirección de actualización aún no está configurada."
        "L'adresse de mise à jour n'est pas encore configurée."
    }
    UpdateNotTrusted {
        "The downloaded file could not be verified, so it was not installed."
        "İndirilen dosya doğrulanamadı, bu yüzden kurulmadı."
        "No se pudo verificar el archivo descargado, por lo que no se instaló."
        "Le fichier téléchargé n'a pas pu être vérifié, il n'a donc pas été installé."
    }
    UpdateNoRelease {
        "No published version was found."
        "Yayınlanmış bir sürüm bulunamadı."
        "No se encontró ninguna versión publicada."
        "Aucune version publiée n'a été trouvée."
    }
    UpdateFailed {
        "The update failed. Check your internet connection and try again."
        "Güncelleme yapılamadı. İnternet bağlantınızı denetleyip yeniden deneyin."
        "No se pudo actualizar. Compruebe su conexión a Internet e inténtelo de nuevo."
        "La mise à jour a échoué. Vérifiez votre connexion Internet et réessayez."
    }
    UpdateBusy {
        "The update is already running."
        "Güncelleme zaten sürüyor."
        "La actualización ya está en curso."
        "La mise à jour est déjà en cours."
    }
    UpdateWhileRecording {
        "A recording is running. You can update when it ends."
        "Kayıt sürüyor. Kayıt bitince güncelleyebilirsiniz."
        "Hay una grabación en curso. Podrá actualizar cuando termine."
        "Un enregistrement est en cours. Vous pourrez faire la mise à jour quand il sera terminé."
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
    fn writes_positions_like_a_clock() {
        assert_eq!(clock(0.4), "0:00");
        assert_eq!(clock(754.9), "12:34");
        assert_eq!(clock(3845.0), "1:04:05");
    }

    #[test]
    fn reads_windows_language_ids() {
        assert_eq!(Lang::from_langid(1055), Some(Lang::Tr));
        assert_eq!(Lang::from_langid(1034), Some(Lang::Es));
        assert_eq!(Lang::from_langid(0x080A), Some(Lang::Es)); // Mexico
        assert_eq!(Lang::from_langid(1036), Some(Lang::Fr));
        assert_eq!(Lang::from_langid(0x0C0C), Some(Lang::Fr)); // Canada
        assert_eq!(Lang::from_langid(0x0809), Some(Lang::En)); // United Kingdom
        assert_eq!(Lang::from_langid(0x0407), None); // German
        assert_eq!(Lang::from_langid(2052), None); // Chinese, offered by 0.5.3 only
    }

    #[test]
    fn reads_linux_locale_names() {
        assert_eq!(Lang::from_locale("tr_TR.UTF-8"), Some(Lang::Tr));
        assert_eq!(Lang::from_locale("es_MX"), Some(Lang::Es));
        assert_eq!(Lang::from_locale("fr_CA.utf8@euro"), Some(Lang::Fr));
        assert_eq!(Lang::from_locale("en"), Some(Lang::En));
        assert_eq!(Lang::from_locale("de_DE.UTF-8"), None);
        assert_eq!(Lang::from_locale("C"), None);
    }
}
