// Penceredeki bütün yazılar, dört dilde. Bildirimler, simge menüsü ve hata yazıları
// Rust tarafındadır: crates/anl-core/src/i18n.rs

export type Lang = "en" | "tr" | "es" | "zh";

export const languages: { id: Lang; name: string }[] = [
  { id: "en", name: "English" },
  { id: "tr", name: "Türkçe" },
  { id: "es", name: "Español" },
  { id: "zh", name: "简体中文" },
];

const order: Record<Lang, number> = { en: 0, tr: 1, es: 2, zh: 3 };
const locales: Record<Lang, string> = { en: "en-GB", tr: "tr-TR", es: "es-ES", zh: "zh-CN" };

type Entry = readonly [en: string, tr: string, es: string, zh: string];

const texts = {
  // Pencere çerçevesi
  minimize: ["Minimize", "Simge durumuna küçült", "Minimizar", "最小化"],
  close: ["Close", "Kapat", "Cerrar", "关闭"],

  // Sol menü
  navRecord: ["Record", "Kayıt", "Grabar", "录制"],
  navSounds: ["Sounds", "Sesler", "Sonidos", "声音"],
  navReplay: ["Instant Replay", "Anında Tekrar", "Repetición", "即时回放"],
  navRecordings: ["Recordings", "Kayıtlarım", "Grabaciones", "录制文件"],
  navSettings: ["Settings", "Ayarlar", "Ajustes", "设置"],
  badgeRecording: ["Recording", "Kayıtta", "Grabando", "录制中"],
  badgeOn: ["On", "Açık", "Activa", "已开启"],

  // Kayıt
  start: ["Start recording", "Kaydı başlat", "Iniciar grabación", "开始录制"],
  stop: ["Stop", "Durdur", "Detener", "停止"],
  pause: ["Pause", "Duraklat", "Pausar", "暂停"],
  resume: ["Resume", "Devam et", "Reanudar", "继续"],
  stateRecording: ["Recording", "Kaydediliyor", "Grabando", "正在录制"],
  statePaused: ["Paused", "Duraklatıldı", "En pausa", "已暂停"],
  stateReady: ["Ready", "Hazır", "Listo", "就绪"],
  startHint: [
    "Press {0} to start from inside a game",
    "Oyun içinden {0} tuşuyla başlatabilirsiniz",
    "Pulse {0} para iniciar desde un juego",
    "在游戏中按 {0} 即可开始",
  ],
  framesSkipped: ["frames skipped: {0}", "{0} kare atlandı", "fotogramas omitidos: {0}", "已跳过 {0} 帧"],
  area: ["What to record", "Kaydedilecek alan", "Qué grabar", "录制内容"],
  screen: ["Screen", "Ekran", "Pantalla", "屏幕"],
  screenItem: ["Screen {0} ({1}×{2})", "{0}. ekran ({1}×{2})", "Pantalla {0} ({1}×{2})", "屏幕 {0}（{1}×{2}）"],
  modeFull: ["Full screen", "Tam ekran", "Pantalla completa", "全屏"],
  modeWindow: ["Window", "Pencere", "Ventana", "窗口"],
  modeRegion: ["Area", "Bölge", "Zona", "区域"],
  change: ["Change", "Değiştir", "Cambiar", "更改"],
  pickWindow: ["Choose window", "Pencere seç", "Elegir ventana", "选择窗口"],
  pickRegion: ["Choose area", "Bölge seç", "Elegir zona", "选择区域"],
  notPicked: ["Not chosen", "Seçilmedi", "Sin elegir", "未选择"],
  windowHint: [
    "For games, choose Full screen. It is easier on your computer.",
    "Oyun kaydederken tam ekranı seçin, bilgisayarı daha az yorar.",
    "Para los juegos, elija Pantalla completa: exige menos al equipo.",
    "录制游戏时请选择“全屏”，对电脑负担更小。",
  ],
  quality: ["Quality", "Kalite", "Calidad", "画质"],
  fps: ["Frame rate", "Kare hızı", "Fotogramas por segundo", "帧率"],
  profileLight: ["Light (720p)", "Hafif (720p)", "Ligera (720p)", "轻量（720p）"],
  profileCompact: ["Small file", "Küçük dosya", "Archivo pequeño", "小文件"],
  profileBalanced: ["Balanced", "Dengeli", "Equilibrada", "均衡"],
  profileHq: ["High quality", "Yüksek kalite", "Alta calidad", "高画质"],
  perMinute: ["about {0} MB per minute", "dakikada yaklaşık {0} MB", "unos {0} MB por minuto", "每分钟约 {0} MB"],
  lightHint: [
    "If your computer struggles, choose Light with 30 FPS. That pair puts the least load on the graphics card.",
    "Bilgisayarınız zorlanıyorsa Hafif ile 30 FPS'i seçin. Ekran kartını en az bu ikisi yorar.",
    "Si a su equipo le cuesta, elija Ligera con 30 FPS. Es la combinación que menos carga la tarjeta gráfica.",
    "如果电脑运行吃力，请选择“轻量”和 30 FPS，这一组合对显卡的负担最小。",
  ],
  sound: ["Sound", "Ses", "Sonido", "声音"],
  adjustApps: ["Adjust app sounds", "Uygulama seslerini ayarla", "Ajustar el sonido por aplicación", "调整各应用声音"],
  computerSound: ["Computer sound", "Bilgisayar sesi", "Sonido del equipo", "电脑声音"],
  microphone: ["Microphone", "Mikrofon", "Micrófono", "麦克风"],
  systemOff: [
    "Computer sound is not being recorded. You can turn it on in Settings.",
    "Bilgisayar sesi kaydedilmiyor. Ayarlar'dan açabilirsiniz.",
    "No se graba el sonido del equipo. Puede activarlo en Ajustes.",
    "未录制电脑声音，可在“设置”中开启。",
  ],
  micOff: [
    "The microphone is not being recorded. You can turn it on in Settings.",
    "Mikrofon kaydedilmiyor. Ayarlar'dan açabilirsiniz.",
    "No se graba el micrófono. Puede activarlo en Ajustes.",
    "未录制麦克风，可在“设置”中开启。",
  ],
  mute: ["Mute", "Sustur", "Silenciar", "静音"],
  unmute: ["Unmute", "Sesi aç", "Activar", "取消静音"],
  recent: ["Latest recordings", "Son kayıtlar", "Últimas grabaciones", "最近录制"],
  showAll: ["Show all ({0})", "Tümünü göster ({0})", "Ver todas ({0})", "显示全部（{0}）"],

  // Kayıt listeleri
  justNow: ["just now", "az önce", "ahora mismo", "刚刚"],
  playOf: ["Play the recording of {0}", "{0} kaydını oynat", "Reproducir la grabación de {0}", "播放 {0} 的录制"],
  clipOf: ["{0} (clip)", "{0} (klip)", "{0} (clip)", "{0}（片段）"],
  showInFolder: ["Show in folder", "Klasörde göster", "Mostrar en la carpeta", "在文件夹中显示"],
  remove: ["Delete", "Sil", "Eliminar", "删除"],
  sure: ["Are you sure?", "Emin misiniz?", "¿Seguro?", "确定删除？"],
  noRecordings: ["No recordings yet.", "Henüz kayıt yok.", "Todavía no hay grabaciones.", "还没有录制文件。"],
  noRecordingsHint: [
    "No recordings yet. Your first one will appear here.",
    "Henüz kayıt yok. İlk kaydınız burada görünecek.",
    "Todavía no hay grabaciones. La primera aparecerá aquí.",
    "还没有录制文件，首个录制会显示在这里。",
  ],
  videoCount: ["Videos: {0} ({1})", "{0} video, {1}", "Vídeos: {0} ({1})", "{0} 个视频，{1}"],
  searchRecordings: ["Search game or file", "Oyun ya da dosya ara", "Buscar juego o archivo", "搜索游戏或文件"],
  search: ["Search", "Ara", "Buscar", "搜索"],
  folder: ["Folder", "Klasör", "Carpeta", "文件夹"],
  all: ["All", "Tümü", "Todo", "全部"],
  clips: ["Clips", "Klipler", "Clips", "片段"],
  refresh: ["Refresh", "Yenile", "Actualizar", "刷新"],
  makeCopy: ["Make a copy", "Kopya oluştur", "Crear una copia", "创建副本"],
  copyShare: [
    "For sharing (opens everywhere)",
    "Paylaşım için (her yerde açılır)",
    "Para compartir (se abre en todas partes)",
    "用于分享（到处都能播放）",
  ],
  copySmall: [
    "For storage (smaller file)",
    "Arşiv için (daha küçük dosya)",
    "Para guardar (archivo más pequeño)",
    "用于存档（文件更小）",
  ],
  preparing: ["Preparing…", "Hazırlanıyor…", "Preparando…", "正在准备…"],
  deleteAgain: ["Click again to delete", "Silmek için yeniden tıklayın", "Pulse otra vez para eliminar", "再次点击即可删除"],
  deleteConfirm: ["Confirm delete", "Silmeyi onayla", "Confirmar eliminación", "确认删除"],
  noMatch: [
    "No recordings match your search.",
    "Aramaya uyan kayıt yok.",
    "Ninguna grabación coincide con la búsqueda.",
    "没有符合搜索条件的录制文件。",
  ],

  // Video oynatıcı
  player: ["Video player", "Video oynatıcı", "Reproductor de vídeo", "视频播放器"],
  play: ["Play", "Oynat", "Reproducir", "播放"],
  position: ["Position", "Konum", "Posición", "播放位置"],
  volume: ["Volume", "Ses düzeyi", "Volumen", "音量"],
  volumeOf: ["{0} volume", "{0} ses düzeyi", "Volumen de {0}", "{0} 音量"],
  fullscreen: ["Full screen", "Tam ekran", "Pantalla completa", "全屏"],
  loading: ["Loading…", "Yükleniyor…", "Cargando…", "正在加载…"],
  playFailed: [
    "The video could not be played. The file may have been moved or damaged.",
    "Video oynatılamadı. Dosya taşınmış ya da bozulmuş olabilir.",
    "No se pudo reproducir el vídeo. Puede que el archivo se haya movido o esté dañado.",
    "无法播放视频，文件可能已移动或损坏。",
  ],
  noVideo: ["No video to show.", "Gösterilecek video yok.", "No hay ningún vídeo que mostrar.", "没有可显示的视频。"],

  // Pencere seçici
  whichWindow: ["Which window?", "Hangi pencere?", "¿Qué ventana?", "选择哪个窗口？"],
  searchWindow: ["Search windows", "Pencere ara", "Buscar ventana", "搜索窗口"],
  scanning: ["Scanning…", "Taranıyor…", "Buscando…", "正在扫描…"],
  scanningWindows: [
    "Looking for open windows…",
    "Açık pencereler taranıyor…",
    "Buscando ventanas abiertas…",
    "正在查找打开的窗口…",
  ],
  noWindows: ["No open window was found.", "Açık pencere bulunamadı.", "No se encontró ninguna ventana abierta.", "未找到打开的窗口。"],
  noPreview: ["No preview", "Önizleme yok", "Sin vista previa", "无预览"],

  // Anında Tekrar
  replayTitle: ["Instant Replay", "Anında Tekrar", "Repetición instantánea", "即时回放"],
  replayIntro: [
    "While it is on, your last moments are always kept ready. When something good happens, one key saves it as a video.",
    "Açıkken son anlarınız hep hazır bekler. Güzel bir şey olunca tek tuşla video olarak kaydedersiniz.",
    "Mientras está activada, sus últimos momentos quedan siempre listos. Cuando pase algo bueno, guárdelo como vídeo con una sola tecla.",
    "开启后，最近的画面会随时待命。出现精彩时刻时，按一个键即可保存为视频。",
  ],
  howMuch: ["How much to keep?", "Ne kadarı saklansın?", "¿Cuánto conservar?", "保留多长时间？"],
  seconds: ["{0} seconds", "{0} saniye", "{0} segundos", "{0} 秒"],
  minute: ["1 minute", "1 dakika", "1 minuto", "1 分钟"],
  minutes: ["{0} minutes", "{0} dakika", "{0} minutos", "{0} 分钟"],
  replayMemory: [
    "Uses about {0} MB of memory and writes nothing to disk.",
    "Yaklaşık {0} MB bellek kullanır, diske yazmaz.",
    "Usa unos {0} MB de memoria y no escribe en el disco.",
    "约占用 {0} MB 内存，不写入磁盘。",
  ],
  isOn: ["On", "Açık", "Activada", "已开启"],
  isOff: ["Off", "Kapalı", "Desactivada", "已关闭"],
  turnOn: ["Turn on", "Aç", "Activar", "开启"],
  turnOff: ["Turn off", "Kapat", "Desactivar", "关闭"],
  replayBuffered: ["{0} seconds ready, {1} MB", "{0} saniye hazır, {1} MB", "{0} segundos listos, {1} MB", "已备好 {0} 秒，{1} MB"],
  replayIndependent: [
    "Works separately from recording, both can be on at the same time.",
    "Kayıttan bağımsız çalışır, ikisi aynı anda açık olabilir.",
    "Funciona aparte de la grabación; ambas pueden estar activas a la vez.",
    "与录制互不影响，两者可以同时开启。",
  ],
  replayKey: ["Press {0} in the game.", "Oyun içinde {0} tuşuna basın.", "Pulse {0} en el juego.", "在游戏中按 {0}。"],
  replayNoKey: [
    "You can choose a shortcut key in Settings.",
    "Ayarlar'dan bir kısayol tuşu seçebilirsiniz.",
    "Puede elegir un atajo en Ajustes.",
    "可在“设置”中选择快捷键。",
  ],
  saveLastSeconds: ["Save last {0} seconds", "Son {0} saniyeyi kaydet", "Guardar últimos {0} segundos", "保存最近 {0} 秒"],
  saveLastMinute: ["Save last minute", "Son 1 dakikayı kaydet", "Guardar último minuto", "保存最近 1 分钟"],
  saveLastMinutes: ["Save last {0} minutes", "Son {0} dakikayı kaydet", "Guardar últimos {0} minutos", "保存最近 {0} 分钟"],

  // Sesler
  mixerIntro: [
    "These settings only affect the recording, what you hear stays the same.",
    "Buradaki ayarlar yalnızca kaydı etkiler, duyduğunuz ses değişmez.",
    "Estos ajustes solo afectan a la grabación; lo que usted oye no cambia.",
    "这些设置只影响录制，不会改变您听到的声音。",
  ],
  percent: ["{0}%", "%{0}", "{0} %", "{0}%"],
  noiseRemoval: [
    "Remove background noise from the microphone",
    "Mikrofondaki arka plan gürültüsünü temizle",
    "Eliminar el ruido de fondo del micrófono",
    "消除麦克风的背景噪音",
  ],
  limiter: [
    "Keep loud shouting from distorting",
    "Bağırınca sesin patlamasını önle",
    "Evitar que la voz se distorsione al gritar",
    "防止大声喊叫时破音",
  ],
  apps: ["Apps", "Uygulamalar", "Aplicaciones", "应用"],
  perApp: ["Set each app separately", "Her uygulamayı ayrı ayarla", "Ajustar cada aplicación por separado", "分别调整每个应用"],
  noApps: [
    "No app is making sound right now. Open your game or music and press Refresh.",
    "Şu anda ses çıkaran bir uygulama yok. Oyunu ya da müziği açıp Yenile'ye basın.",
    "Ninguna aplicación está emitiendo sonido. Abra el juego o la música y pulse Actualizar.",
    "当前没有应用在发声。请打开游戏或音乐，然后点击“刷新”。",
  ],

  // Ayarlar
  savedAtOnce: [
    "Changes are saved right away.",
    "Değişiklikler hemen kaydedilir.",
    "Los cambios se guardan al instante.",
    "更改会立即保存。",
  ],
  language: ["App language", "Uygulama dili", "Idioma de la aplicación", "应用语言"],
  shortcuts: ["Shortcut keys", "Kısayol tuşları", "Atajos de teclado", "快捷键"],
  keyRecord: ["Start / stop recording", "Kaydı başlat / durdur", "Iniciar / detener la grabación", "开始 / 停止录制"],
  keyPause: ["Pause / resume", "Duraklat / devam et", "Pausar / reanudar", "暂停 / 继续"],
  keyClip: ["Save Instant Replay", "Anında Tekrar'ı kaydet", "Guardar la repetición instantánea", "保存即时回放"],
  keyMic: ["Mute / unmute microphone", "Mikrofonu kapat / aç", "Silenciar / activar el micrófono", "麦克风静音 / 取消静音"],
  pressKey: ["Press a key", "Bir tuşa basın", "Pulse una tecla", "请按一个键"],
  none: ["None", "Yok", "Ninguno", "无"],
  shortcutHint: [
    "Click a key to change it. Esc cancels, Backspace removes the shortcut.",
    "Değiştirmek için tuşa tıklayın. Esc vazgeçer, Backspace kısayolu kaldırır.",
    "Haga clic en una tecla para cambiarla. Esc cancela y Retroceso quita el atajo.",
    "点击按键即可更改。Esc 取消，Backspace 删除快捷键。",
  ],
  video: ["Video", "Video", "Vídeo", "视频"],
  outputFolder: ["Recordings folder", "Kayıt klasörü", "Carpeta de grabaciones", "录制文件夹"],
  format: ["Video format", "Video biçimi", "Formato de vídeo", "视频格式"],
  formatHint: [
    "HEVC takes less space. H.264 opens directly on every device and in Discord.",
    "HEVC daha az yer kaplar. H.264 her cihazda ve Discord'da doğrudan açılır.",
    "HEVC ocupa menos espacio. H.264 se abre directamente en todos los dispositivos y en Discord.",
    "HEVC 占用空间更小。H.264 在所有设备和 Discord 中都能直接播放。",
  ],
  auto: ["Automatic", "Otomatik", "Automático", "自动"],
  showCursor: ["Show the mouse pointer", "Fare imlecini göster", "Mostrar el puntero del ratón", "显示鼠标指针"],
  byGame: ["Sort into folders by game", "Oyunlara göre klasörle", "Ordenar en carpetas por juego", "按游戏分文件夹"],
  byGameHint: [
    "The recordings of each game go into their own folder.",
    "Her oyunun kayıtları kendi klasörüne gider.",
    "Las grabaciones de cada juego van a su propia carpeta.",
    "每个游戏的录制都会放入各自的文件夹。",
  ],
  recordSystem: ["Record computer sound", "Bilgisayar sesini kaydet", "Grabar el sonido del equipo", "录制电脑声音"],
  speakers: ["Speakers or headphones", "Hoparlör ya da kulaklık", "Altavoces o auriculares", "扬声器或耳机"],
  recordMic: ["Record the microphone", "Mikrofonu kaydet", "Grabar el micrófono", "录制麦克风"],
  windowsDefault: ["Windows default", "Windows varsayılanı", "Predeterminado de Windows", "Windows 默认设备"],
  unplugged: [
    "Chosen device (not connected)",
    "Seçili aygıt (bağlı değil)",
    "Dispositivo elegido (no conectado)",
    "所选设备（未连接）",
  ],
  soundQuality: ["Sound quality", "Ses kalitesi", "Calidad del sonido", "音质"],
  recommended: ["{0} (recommended)", "{0} (önerilen)", "{0} (recomendado)", "{0}（推荐）"],
  multiTrack: [
    "Also save sounds as separate tracks",
    "Sesleri ayrı kanallara da kaydet",
    "Guardar también los sonidos en pistas separadas",
    "同时将声音保存为独立音轨",
  ],
  multiTrackHint: [
    "The first track plays everything together. The extra tracks let you separate the game from the microphone when editing.",
    "İlk kanalda her şey birlikte duyulur. Ek kanallar, montajda oyunla mikrofonu ayırmanızı sağlar.",
    "En la primera pista se oye todo junto. Las demás permiten separar el juego del micrófono al editar.",
    "第一条音轨包含全部声音。其他音轨便于剪辑时将游戏声音与麦克风分开。",
  ],
  windowAndNotes: ["Window and notifications", "Pencere ve bildirimler", "Ventana y notificaciones", "窗口和通知"],
  showNotes: ["Show notifications", "Bildirim göster", "Mostrar notificaciones", "显示通知"],
  showNotesHint: [
    "A short message appears when a recording starts and ends. It is not visible in the video.",
    "Kayıt başlayınca ve bitince ekranda kısa bir yazı çıkar. Videoda görünmez.",
    "Aparece un mensaje breve al iniciar y al terminar una grabación. No se ve en el vídeo.",
    "录制开始和结束时会显示简短提示，不会出现在视频中。",
  ],
  noteSound: ["Play notification sound", "Bildirim sesi çal", "Reproducir sonido de notificación", "播放通知音"],
  closeWhileRecording: [
    "Close the window while recording",
    "Kayıt sırasında pencereyi kapat",
    "Cerrar la ventana durante la grabación",
    "录制时关闭窗口",
  ],
  closeWhileRecordingHint: [
    "Uses less memory. The app keeps running from its icon next to the clock.",
    "Bellek kullanımını azaltır. Uygulama saatin yanındaki simgede çalışmaya devam eder.",
    "Usa menos memoria. La aplicación sigue activa en el icono junto al reloj.",
    "可减少内存占用。应用会继续在时钟旁的图标中运行。",
  ],
  hideWindow: [
    "Hide the AnL Record window from recordings",
    "AnL Record penceresini kayıtta gizle",
    "Ocultar la ventana de AnL Record en las grabaciones",
    "在录制中隐藏 AnL Record 窗口",
  ],
  hideWindowHint: [
    "While recording, it is also hidden from a Discord stream.",
    "Kayıt sırasında Discord yayınında da görünmez.",
    "Durante la grabación tampoco se ve en una transmisión de Discord.",
    "录制期间，在 Discord 直播中也不可见。",
  ],
  about: ["About", "Hakkında", "Acerca de", "关于"],
  version: ["Version {0}", "Sürüm {0}", "Versión {0}", "版本 {0}"],
  checkUpdates: ["Check for updates", "Güncellemeleri denetle", "Buscar actualizaciones", "检查更新"],

  // Kısa bilgi yazıları
  savedRecording: ["Saved: {0}, {1} MB", "Kaydedildi: {0}, {1} MB", "Guardado: {0}, {1} MB", "已保存：{0}，{1} MB"],
  savedClip: ["Clip saved: {0}, {1} MB", "Klip kaydedildi: {0}, {1} MB", "Clip guardado: {0}, {1} MB", "片段已保存：{0}，{1} MB"],
  replayTurnedOn: ["Instant Replay is on.", "Anında Tekrar açık.", "Repetición instantánea activada.", "即时回放已开启。"],
  replayTurnedOff: [
    "Instant Replay is off.",
    "Anında Tekrar kapatıldı.",
    "Repetición instantánea desactivada.",
    "即时回放已关闭。",
  ],
  shareReady: [
    "The copy for sharing is ready ({0} MB)",
    "Paylaşım kopyası hazır ({0} MB)",
    "La copia para compartir está lista ({0} MB)",
    "分享副本已就绪（{0} MB）",
  ],
  smallReady: [
    "The smaller copy is ready: {1} MB instead of {0} MB",
    "Küçük kopya hazır: {0} MB yerine {1} MB",
    "La copia pequeña está lista: {1} MB en lugar de {0} MB",
    "小文件副本已就绪：由 {0} MB 减至 {1} MB",
  ],

  // Güncelleme
  updateButton: ["Update to new version", "Yeni sürüme güncelle", "Actualizar a la nueva versión", "更新到新版本"],
  updateTip: [
    "Downloads and installs version {0}, then the app opens again",
    "Sürüm {0} indirilip kurulur, uygulama yeniden açılır",
    "Descarga e instala la versión {0} y la aplicación se vuelve a abrir",
    "下载并安装版本 {0}，随后应用会重新打开",
  ],
  updateAfterRecording: [
    "You can update when the recording ends",
    "Kayıt bitince güncelleyebilirsiniz",
    "Podrá actualizar cuando termine la grabación",
    "录制结束后即可更新",
  ],
  updateAfterCopy: [
    "A copy is being prepared, you can update when it is done",
    "Kopya hazırlanıyor, bitince güncelleyebilirsiniz",
    "Se está preparando una copia; podrá actualizar cuando termine",
    "正在准备副本，完成后即可更新",
  ],
  downloading: ["Downloading {0}", "İndiriliyor {0}", "Descargando {0}", "正在下载 {0}"],
  installing: ["Installing…", "Kuruluyor…", "Instalando…", "正在安装…"],
  upToDate: [
    "You are using the latest version.",
    "En güncel sürümü kullanıyorsunuz.",
    "Ya tiene la última versión.",
    "您使用的已是最新版本。",
  ],
  updateTitle: ["A new version is ready", "Yeni sürüm hazır", "Hay una nueva versión", "有新版本可用"],
  updateFromTo: ["{0} is installed, {1} is available.", "Sizde {0} var, yenisi {1}.", "Tiene la {0}; está disponible la {1}.", "当前版本 {0}，新版本 {1}。"],
  updateNow: ["Update", "Güncelle", "Actualizar", "立即更新"],
  updateLater: ["Later", "Sonra", "Más tarde", "稍后"],
  updateSkip: ["Skip this version", "Bu sürümü atla", "Omitir esta versión", "跳过此版本"],
  updateNote: [
    "The app closes and opens again by itself. Your settings and recordings stay.",
    "Uygulama kapanıp kendiliğinden yeniden açılır. Ayarlarınız ve kayıtlarınız durur.",
    "La aplicación se cierra y se vuelve a abrir sola. Sus ajustes y grabaciones se conservan.",
    "应用会自动关闭并重新打开，您的设置和录制文件都会保留。",
  ],
  whatsNew: ["What is new", "Yenilikler", "Novedades", "新内容"],
  updatedTitle: ["AnL Record was updated", "AnL Record güncellendi", "AnL Record se ha actualizado", "AnL Record 已更新"],
  updatedTo: ["You are now using version {0}.", "Artık {0} sürümünü kullanıyorsunuz.", "Ahora usa la versión {0}.", "您现在使用的是版本 {0}。"],
  seeOnGithub: ["See on GitHub", "GitHub'da gör", "Ver en GitHub", "在 GitHub 上查看"],
  ok: ["OK", "Tamam", "Aceptar", "确定"],
} satisfies Record<string, Entry>;

export type TextKey = keyof typeof texts;

export const i18n = $state<{ lang: Lang }>({ lang: "en" });

export function setLang(lang: Lang) {
  i18n.lang = lang;
  document.documentElement.lang = lang === "zh" ? "zh-CN" : lang;
}

/** Seçili dildeki yazı; `{0}`, `{1}`... yerine verilen değerler konur. */
export function t(key: TextKey, ...args: (string | number)[]): string {
  const text: string = texts[key][order[i18n.lang]];
  return args.length ? text.replace(/\{(\d)\}/g, (all, n) => String(args[Number(n)] ?? all)) : text;
}

export function percent(n: number): string {
  return t("percent", Math.round(n));
}

/** "3 dakika önce" */
export function timeAgo(unix: number): string {
  const s = Math.max(0, Date.now() / 1000 - unix);
  if (s < 60) return t("justNow");
  const f = new Intl.RelativeTimeFormat(locales[i18n.lang]);
  if (s < 3600) return f.format(-Math.floor(s / 60), "minute");
  if (s < 86400) return f.format(-Math.floor(s / 3600), "hour");
  return f.format(-Math.floor(s / 86400), "day");
}

/** "20 Aralık 17:36" */
export function dateTime(unix: number): string {
  return new Date(unix * 1000).toLocaleString(locales[i18n.lang], {
    day: "numeric",
    month: "long",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function saveLast(secs: number): string {
  if (secs < 60) return t("saveLastSeconds", secs);
  return secs === 60 ? t("saveLastMinute") : t("saveLastMinutes", secs / 60);
}

export function duration(secs: number): string {
  if (secs < 60) return t("seconds", secs);
  return secs === 60 ? t("minute") : t("minutes", secs / 60);
}
