// Penceredeki bütün yazılar, dört dilde. Bildirimler, simge menüsü ve hata yazıları
// Rust tarafındadır: crates/anl-core/src/i18n.rs

export type Lang = "en" | "tr" | "es" | "fr";

export const languages: { id: Lang; name: string }[] = [
  { id: "en", name: "English" },
  { id: "tr", name: "Türkçe" },
  { id: "es", name: "Español" },
  { id: "fr", name: "Français" },
];

const order: Record<Lang, number> = { en: 0, tr: 1, es: 2, fr: 3 };
const locales: Record<Lang, string> = { en: "en-GB", tr: "tr-TR", es: "es-ES", fr: "fr-FR" };

type Entry = readonly [en: string, tr: string, es: string, fr: string];

const texts = {
  // Pencere çerçevesi
  minimize: ["Minimize", "Simge durumuna küçült", "Minimizar", "Réduire"],
  close: ["Close", "Kapat", "Cerrar", "Fermer"],

  // Sol menü
  navRecord: ["Record", "Kayıt", "Grabar", "Enregistrer"],
  navSounds: ["Sounds", "Sesler", "Sonidos", "Sons"],
  navReplay: ["Instant Replay", "Anında Tekrar", "Repetición", "Relecture"],
  navRecordings: ["Recordings", "Kayıtlarım", "Grabaciones", "Enregistrements"],
  navSettings: ["Settings", "Ayarlar", "Ajustes", "Paramètres"],
  navReport: ["Report a problem", "Hata bildir", "Informar de un problema", "Signaler un problème"],

  // Hata bildir
  reportTitle: ["Report a problem", "Hata bildir", "Informar de un problema", "Signaler un problème"],
  reportIntro: [
    "Something not working? Write what you did and what happened. The report goes to the developer; if they answer, the answer appears here.",
    "Bir şey çalışmıyor mu? Ne yaptığınızı ve ne olduğunu yazın. Rapor geliştiriciye gider; cevap verirse cevabı burada görürsünüz.",
    "¿Algo no funciona? Escriba qué hizo y qué pasó. El informe llega al desarrollador; si responde, verá la respuesta aquí.",
    "Quelque chose ne marche pas ? Écrivez ce que vous avez fait et ce qui s'est passé. Le rapport va au développeur ; s'il répond, la réponse s'affiche ici.",
  ],
  reportPlaceholder: [
    "For example: When I press F9 during a game, the recording does not start and an error appears.",
    "Örneğin: Oyundayken F9'a basınca kayıt başlamıyor ve bir hata çıkıyor.",
    "Por ejemplo: Al pulsar F9 durante un juego, la grabación no empieza y aparece un error.",
    "Par exemple : quand j'appuie sur F9 en jeu, l'enregistrement ne démarre pas et une erreur s'affiche.",
  ],
  reportWithSystem: [
    "Add system details",
    "Sistem bilgisini ekle",
    "Añadir datos del sistema",
    "Ajouter les informations système",
  ],
  reportWithSystemHint: [
    "App version, Windows or Linux version, graphics cards, screens and recording settings. Your name and files are not sent.",
    "Uygulama sürümü, Windows ya da Linux sürümü, ekran kartları, ekranlar ve kayıt ayarları. Adınız ve dosyalarınız gönderilmez.",
    "Versión de la aplicación, de Windows o Linux, tarjetas gráficas, pantallas y ajustes de grabación. No se envían su nombre ni sus archivos.",
    "Version de l'application, de Windows ou Linux, cartes graphiques, écrans et réglages d'enregistrement. Votre nom et vos fichiers ne sont pas envoyés.",
  ],
  reportUnavailable: [
    "Problem reports open soon. Until then, please write to us on GitHub: TWG61/anl-record.",
    "Hata bildirme yakında açılacak. O zamana kadar GitHub'dan yazabilirsiniz: TWG61/anl-record.",
    "Los informes de problemas se abrirán pronto. Mientras tanto, escríbanos en GitHub: TWG61/anl-record.",
    "Les rapports de problème ouvrent bientôt. D'ici là, écrivez-nous sur GitHub : TWG61/anl-record.",
  ],
  reportNoInternet: [
    "No internet connection. Reports can be sent once the computer is online.",
    "İnternet bağlantısı yok. Bilgisayar internete bağlanınca rapor gönderebilirsiniz.",
    "No hay conexión a internet. Podrá enviar informes cuando el equipo esté conectado.",
    "Pas de connexion internet. Vous pourrez envoyer un rapport une fois l'ordinateur connecté.",
  ],
  reportBlocked: [
    "Reports are sent through Discord, and Discord cannot be reached from this connection. Where Discord is blocked, turn on a VPN and try again.",
    "Raporlar Discord üzerinden gider ve bu bağlantıdan Discord'a ulaşılamıyor. Discord'un kapalı olduğu yerlerde VPN açıp yeniden deneyin.",
    "Los informes se envían a través de Discord, y desde esta conexión no se puede acceder a Discord. Donde Discord esté bloqueado, active una VPN y vuelva a intentarlo.",
    "Les rapports passent par Discord, et Discord est inaccessible depuis cette connexion. Là où Discord est bloqué, activez un VPN et réessayez.",
  ],
  reportRetry: ["Try again", "Yeniden dene", "Reintentar", "Réessayer"],
  reportSend: ["Send", "Gönder", "Enviar", "Envoyer"],
  reportSending: ["Sending…", "Gönderiliyor…", "Enviando…", "Envoi…"],
  reportThanks: [
    "Your report was received, thank you. Report code: {0}",
    "Raporunuz alındı, teşekkürler. Rapor kodu: {0}",
    "Su informe se ha recibido, gracias. Código del informe: {0}",
    "Votre rapport a bien été reçu, merci. Code du rapport : {0}",
  ],
  myReports: ["My reports", "Raporlarım", "Mis informes", "Mes rapports"],
  reportChecking: ["Checking…", "Bakılıyor…", "Comprobando…", "Vérification…"],
  reportCheck: ["Check", "Durumuna bak", "Comprobar", "Vérifier"],
  reportOpen: ["Waiting", "Bekliyor", "En espera", "En attente"],
  reportClosed: ["Solved", "Çözüldü", "Resuelto", "Résolu"],
  reportCancelled: ["Cancelled", "İptal edildi", "Cancelado", "Annulé"],
  reportCancel: ["Cancel", "İptal et", "Cancelar", "Annuler"],
  reportCancelSure: ["Sure? Cancel", "Emin misiniz? İptal et", "¿Seguro? Cancelar", "Sûr ? Annuler"],
  reportReply: ["Answer", "Cevap", "Respuesta", "Réponse"],
  reportPrivacy: [
    "Reports reach the developer through Discord. AnL Record goes online only on this page and when it checks for updates.",
    "Raporlar geliştiriciye Discord üzerinden ulaşır. AnL Record internete yalnızca bu sayfada ve güncellemeleri denetlerken bağlanır.",
    "Los informes llegan al desarrollador a través de Discord. AnL Record solo se conecta a internet en esta página y al buscar actualizaciones.",
    "Les rapports parviennent au développeur via Discord. AnL Record ne se connecte à internet que sur cette page et pour vérifier les mises à jour.",
  ],
  badgeRecording: ["Recording", "Kayıtta", "Grabando", "En cours"],
  badgeOn: ["On", "Açık", "Activa", "Activée"],

  // Kayıt
  start: ["Start recording", "Kaydı başlat", "Iniciar grabación", "Démarrer l'enregistrement"],
  stop: ["Stop", "Durdur", "Detener", "Arrêter"],
  pause: ["Pause", "Duraklat", "Pausar", "Pause"],
  resume: ["Resume", "Devam et", "Reanudar", "Reprendre"],
  stateRecording: ["Recording", "Kaydediliyor", "Grabando", "Enregistrement en cours"],
  statePaused: ["Paused", "Duraklatıldı", "En pausa", "En pause"],
  stateReady: ["Ready", "Hazır", "Listo", "Prêt"],
  startHint: [
    "Press {0} to start from inside a game",
    "Oyun içinden {0} tuşuyla başlatabilirsiniz",
    "Pulse {0} para iniciar desde un juego",
    "Appuyez sur {0} pour démarrer depuis un jeu",
  ],
  framesSkipped: ["frames skipped: {0}", "{0} kare atlandı", "fotogramas omitidos: {0}", "images ignorées : {0}"],
  markCount: ["marks: {0}", "{0} işaret", "marcas: {0}", "repères : {0}"],
  markHint: ["{0} marks a moment", "{0} anı işaretler", "{0} marca un momento", "{0} marque un moment"],
  area: ["What to record", "Kaydedilecek alan", "Qué grabar", "Contenu à enregistrer"],
  screen: ["Screen", "Ekran", "Pantalla", "Écran"],
  screenItem: ["Screen {0} ({1}×{2})", "{0}. ekran ({1}×{2})", "Pantalla {0} ({1}×{2})", "Écran {0} ({1}×{2})"],
  modeFull: ["Full screen", "Tam ekran", "Pantalla completa", "Plein écran"],
  modeWindow: ["Window", "Pencere", "Ventana", "Fenêtre"],
  modeRegion: ["Area", "Bölge", "Zona", "Zone"],
  change: ["Change", "Değiştir", "Cambiar", "Modifier"],
  pickWindow: ["Choose window", "Pencere seç", "Elegir ventana", "Choisir une fenêtre"],
  pickRegion: ["Choose area", "Bölge seç", "Elegir zona", "Choisir une zone"],
  dragArea: [
    "Drag to select an area  ·  Cancel: Esc or right click",
    "Bölge seçmek için sürükleyin  ·  Vazgeç: Esc ya da sağ tık",
    "Arrastre para seleccionar una zona  ·  Cancelar: Esc o clic derecho",
    "Faites glisser pour sélectionner une zone  ·  Annuler : Échap ou clic droit",
  ],
  systemPicksWindow: [
    "Chosen when recording starts",
    "Kayıt başlarken seçilecek",
    "Se elige al empezar a grabar",
    "Choisie au début de l'enregistrement",
  ],
  systemPicksWindowHint: [
    "Your desktop asks which window to record when the recording starts. For games, choose Full screen. It is easier on your computer.",
    "Kayıt başlarken masaüstünüz hangi pencerenin kaydedileceğini sorar. Oyun kaydederken tam ekranı seçin, bilgisayarı daha az yorar.",
    "Al empezar la grabación, su escritorio pregunta qué ventana grabar. Para los juegos, elija Pantalla completa: exige menos al equipo.",
    "Au début de l'enregistrement, votre bureau demande quelle fenêtre enregistrer. Pour les jeux, choisissez Plein écran : c'est plus léger pour l'ordinateur.",
  ],
  notPicked: ["Not chosen", "Seçilmedi", "Sin elegir", "Pas encore choisie"],
  windowHint: [
    "For games, choose Full screen. It is easier on your computer.",
    "Oyun kaydederken tam ekranı seçin, bilgisayarı daha az yorar.",
    "Para los juegos, elija Pantalla completa: exige menos al equipo.",
    "Pour les jeux, choisissez Plein écran : cela demande moins à votre ordinateur.",
  ],
  quality: ["Quality", "Kalite", "Calidad", "Qualité"],
  fps: ["Frame rate", "Kare hızı", "Fotogramas por segundo", "Images par seconde"],
  profileLight: ["Light (720p)", "Hafif (720p)", "Ligera (720p)", "Légère (720p)"],
  profileCompact: ["Small file", "Küçük dosya", "Archivo pequeño", "Petit fichier"],
  profileBalanced: ["Balanced", "Dengeli", "Equilibrada", "Équilibrée"],
  profileHq: ["High quality", "Yüksek kalite", "Alta calidad", "Haute qualité"],
  perMinute: ["about {0} MB per minute", "dakikada yaklaşık {0} MB", "unos {0} MB por minuto", "environ {0} Mo par minute"],
  lightHint: [
    "If your computer struggles, choose Light with 30 FPS. That pair puts the least load on the graphics card.",
    "Bilgisayarınız zorlanıyorsa Hafif ile 30 FPS'i seçin. Ekran kartını en az bu ikisi yorar.",
    "Si a su equipo le cuesta, elija Ligera con 30 FPS. Es la combinación que menos carga la tarjeta gráfica.",
    "Si votre ordinateur peine, choisissez Légère avec 30 FPS. C'est la combinaison qui charge le moins la carte graphique.",
  ],
  sound: ["Sound", "Ses", "Sonido", "Son"],
  adjustApps: [
    "Adjust app sounds",
    "Uygulama seslerini ayarla",
    "Ajustar el sonido por aplicación",
    "Régler le son des applications",
  ],
  computerSound: ["Computer sound", "Bilgisayar sesi", "Sonido del equipo", "Son de l'ordinateur"],
  microphone: ["Microphone", "Mikrofon", "Micrófono", "Micro"],
  systemOff: [
    "Computer sound is not being recorded. You can turn it on in Settings.",
    "Bilgisayar sesi kaydedilmiyor. Ayarlar'dan açabilirsiniz.",
    "No se graba el sonido del equipo. Puede activarlo en Ajustes.",
    "Le son de l'ordinateur n'est pas enregistré. Vous pouvez l'activer dans les paramètres.",
  ],
  micOff: [
    "The microphone is not being recorded. You can turn it on in Settings.",
    "Mikrofon kaydedilmiyor. Ayarlar'dan açabilirsiniz.",
    "No se graba el micrófono. Puede activarlo en Ajustes.",
    "Le micro n'est pas enregistré. Vous pouvez l'activer dans les paramètres.",
  ],
  mute: ["Mute", "Sustur", "Silenciar", "Couper"],
  unmute: ["Unmute", "Sesi aç", "Activar", "Activer"],
  recent: ["Latest recordings", "Son kayıtlar", "Últimas grabaciones", "Derniers enregistrements"],
  showAll: ["Show all ({0})", "Tümünü göster ({0})", "Ver todas ({0})", "Tout afficher ({0})"],

  // Kayıt listeleri
  justNow: ["just now", "az önce", "ahora mismo", "à l'instant"],
  playOf: [
    "Play the recording of {0}",
    "{0} kaydını oynat",
    "Reproducir la grabación de {0}",
    "Lire l'enregistrement de {0}",
  ],
  clipOf: ["{0} (clip)", "{0} (klip)", "{0} (clip)", "{0} (clip)"],
  showInFolder: ["Show in folder", "Klasörde göster", "Mostrar en la carpeta", "Afficher dans le dossier"],
  remove: ["Delete", "Sil", "Eliminar", "Supprimer"],
  sure: ["Are you sure?", "Emin misiniz?", "¿Seguro?", "Confirmer ?"],
  noRecordings: [
    "No recordings yet.",
    "Henüz kayıt yok.",
    "Todavía no hay grabaciones.",
    "Aucun enregistrement pour l'instant.",
  ],
  noRecordingsHint: [
    "No recordings yet. Your first one will appear here.",
    "Henüz kayıt yok. İlk kaydınız burada görünecek.",
    "Todavía no hay grabaciones. La primera aparecerá aquí.",
    "Aucun enregistrement pour l'instant. Le premier apparaîtra ici.",
  ],
  videoCount: ["Videos: {0} ({1})", "{0} video, {1}", "Vídeos: {0} ({1})", "Vidéos : {0} ({1})"],
  searchRecordings: ["Search game or file", "Oyun ya da dosya ara", "Buscar juego o archivo", "Rechercher jeu ou fichier"],
  search: ["Search", "Ara", "Buscar", "Rechercher"],
  folder: ["Folder", "Klasör", "Carpeta", "Dossier"],
  all: ["All", "Tümü", "Todo", "Tout"],
  clips: ["Clips", "Klipler", "Clips", "Clips"],
  refresh: ["Refresh", "Yenile", "Actualizar", "Actualiser"],
  makeCopy: ["Make a copy", "Kopya oluştur", "Crear una copia", "Créer une copie"],
  copyShare: [
    "For sharing (opens everywhere)",
    "Paylaşım için (her yerde açılır)",
    "Para compartir (se abre en todas partes)",
    "Pour partager (se lit partout)",
  ],
  copySmall: [
    "For storage (smaller file)",
    "Arşiv için (daha küçük dosya)",
    "Para guardar (archivo más pequeño)",
    "Pour archiver (fichier plus petit)",
  ],
  preparing: ["Preparing…", "Hazırlanıyor…", "Preparando…", "Préparation…"],
  deleteAgain: [
    "Click again to delete",
    "Silmek için yeniden tıklayın",
    "Pulse otra vez para eliminar",
    "Cliquez encore une fois pour supprimer",
  ],
  deleteConfirm: ["Confirm delete", "Silmeyi onayla", "Confirmar eliminación", "Confirmer la suppression"],
  noMatch: [
    "No recordings match your search.",
    "Aramaya uyan kayıt yok.",
    "Ninguna grabación coincide con la búsqueda.",
    "Aucun enregistrement ne correspond à votre recherche.",
  ],

  // Video oynatıcı
  player: ["Video player", "Video oynatıcı", "Reproductor de vídeo", "Lecteur vidéo"],
  play: ["Play", "Oynat", "Reproducir", "Lire"],
  marks: ["Marks", "İşaretler", "Marcas", "Repères"],
  goTo: ["Go to {0}", "{0} anına git", "Ir a {0}", "Aller à {0}"],
  position: ["Position", "Konum", "Posición", "Position"],
  volume: ["Volume", "Ses düzeyi", "Volumen", "Volume"],
  volumeOf: ["{0} volume", "{0} ses düzeyi", "Volumen de {0}", "Volume : {0}"],
  fullscreen: ["Full screen", "Tam ekran", "Pantalla completa", "Plein écran"],
  loading: ["Loading…", "Yükleniyor…", "Cargando…", "Chargement…"],
  playFailed: [
    "The video could not be played. The file may have been moved or damaged.",
    "Video oynatılamadı. Dosya taşınmış ya da bozulmuş olabilir.",
    "No se pudo reproducir el vídeo. Puede que el archivo se haya movido o esté dañado.",
    "La vidéo n'a pas pu être lue. Le fichier a peut-être été déplacé ou endommagé.",
  ],
  noVideo: ["No video to show.", "Gösterilecek video yok.", "No hay ningún vídeo que mostrar.", "Aucune vidéo à afficher."],

  // Pencere seçici
  whichWindow: ["Which window?", "Hangi pencere?", "¿Qué ventana?", "Quelle fenêtre ?"],
  searchWindow: ["Search windows", "Pencere ara", "Buscar ventana", "Rechercher une fenêtre"],
  scanning: ["Scanning…", "Taranıyor…", "Buscando…", "Recherche…"],
  scanningWindows: [
    "Looking for open windows…",
    "Açık pencereler taranıyor…",
    "Buscando ventanas abiertas…",
    "Recherche des fenêtres ouvertes…",
  ],
  noWindows: [
    "No open window was found.",
    "Açık pencere bulunamadı.",
    "No se encontró ninguna ventana abierta.",
    "Aucune fenêtre ouverte n'a été trouvée.",
  ],
  noPreview: ["No preview", "Önizleme yok", "Sin vista previa", "Pas d'aperçu"],

  // Anında Tekrar
  replayTitle: ["Instant Replay", "Anında Tekrar", "Repetición instantánea", "Relecture instantanée"],
  replayIntro: [
    "While it is on, your last moments are always kept ready. When something good happens, one key saves it as a video.",
    "Açıkken son anlarınız hep hazır bekler. Güzel bir şey olunca tek tuşla video olarak kaydedersiniz.",
    "Mientras está activada, sus últimos momentos quedan siempre listos. Cuando pase algo bueno, guárdelo como vídeo con una sola tecla.",
    "Tant qu'elle est activée, vos derniers instants restent toujours prêts. Quand il se passe quelque chose de bien, une seule touche suffit pour en faire une vidéo.",
  ],
  howMuch: ["How much to keep?", "Ne kadarı saklansın?", "¿Cuánto conservar?", "Quelle durée garder ?"],
  seconds: ["{0} seconds", "{0} saniye", "{0} segundos", "{0} secondes"],
  minute: ["1 minute", "1 dakika", "1 minuto", "1 minute"],
  minutes: ["{0} minutes", "{0} dakika", "{0} minutos", "{0} minutes"],
  replayMemory: [
    "Uses about {0} MB of memory and writes nothing to disk.",
    "Yaklaşık {0} MB bellek kullanır, diske yazmaz.",
    "Usa unos {0} MB de memoria y no escribe en el disco.",
    "Utilise environ {0} Mo de mémoire et n'écrit rien sur le disque.",
  ],
  isOn: ["On", "Açık", "Activada", "Activée"],
  isOff: ["Off", "Kapalı", "Desactivada", "Désactivée"],
  turnOn: ["Turn on", "Aç", "Activar", "Activer"],
  turnOff: ["Turn off", "Kapat", "Desactivar", "Désactiver"],
  replayBuffered: [
    "{0} seconds ready, {1} MB",
    "{0} saniye hazır, {1} MB",
    "{0} segundos listos, {1} MB",
    "{0} secondes prêtes, {1} Mo",
  ],
  replayIndependent: [
    "Works separately from recording, both can be on at the same time.",
    "Kayıttan bağımsız çalışır, ikisi aynı anda açık olabilir.",
    "Funciona aparte de la grabación; ambas pueden estar activas a la vez.",
    "Fonctionne indépendamment de l'enregistrement ; les deux peuvent être actifs en même temps.",
  ],
  replayKey: [
    "Press {0} in the game.",
    "Oyun içinde {0} tuşuna basın.",
    "Pulse {0} en el juego.",
    "Appuyez sur {0} dans le jeu.",
  ],
  replayNoKey: [
    "You can choose a shortcut key in Settings.",
    "Ayarlar'dan bir kısayol tuşu seçebilirsiniz.",
    "Puede elegir un atajo en Ajustes.",
    "Vous pouvez choisir un raccourci dans les paramètres.",
  ],
  saveLastSeconds: [
    "Save last {0} seconds",
    "Son {0} saniyeyi kaydet",
    "Guardar últimos {0} segundos",
    "Garder les {0} dernières secondes",
  ],
  saveLastMinute: ["Save last minute", "Son 1 dakikayı kaydet", "Guardar último minuto", "Garder la dernière minute"],
  saveLastMinutes: [
    "Save last {0} minutes",
    "Son {0} dakikayı kaydet",
    "Guardar últimos {0} minutos",
    "Garder les {0} dernières minutes",
  ],

  // Sesler
  mixerIntro: [
    "These settings only affect the recording, what you hear stays the same.",
    "Buradaki ayarlar yalnızca kaydı etkiler, duyduğunuz ses değişmez.",
    "Estos ajustes solo afectan a la grabación; lo que usted oye no cambia.",
    "Ces réglages ne concernent que l'enregistrement ; ce que vous entendez ne change pas.",
  ],
  percent: ["{0}%", "%{0}", "{0} %", "{0} %"],
  noiseRemoval: [
    "Remove background noise from the microphone",
    "Mikrofondaki arka plan gürültüsünü temizle",
    "Eliminar el ruido de fondo del micrófono",
    "Supprimer le bruit de fond du micro",
  ],
  limiter: [
    "Keep loud shouting from distorting",
    "Bağırınca sesin patlamasını önle",
    "Evitar que la voz se distorsione al gritar",
    "Éviter la saturation quand vous criez",
  ],
  apps: ["Apps", "Uygulamalar", "Aplicaciones", "Applications"],
  perApp: [
    "Set each app separately",
    "Her uygulamayı ayrı ayarla",
    "Ajustar cada aplicación por separado",
    "Régler chaque application séparément",
  ],
  noApps: [
    "No app is making sound right now. Open your game or music and press Refresh.",
    "Şu anda ses çıkaran bir uygulama yok. Oyunu ya da müziği açıp Yenile'ye basın.",
    "Ninguna aplicación está emitiendo sonido. Abra el juego o la música y pulse Actualizar.",
    "Aucune application n'émet de son pour le moment. Ouvrez votre jeu ou votre musique, puis cliquez sur Actualiser.",
  ],

  // Ayarlar
  savedAtOnce: [
    "Changes are saved right away.",
    "Değişiklikler hemen kaydedilir.",
    "Los cambios se guardan al instante.",
    "Les modifications sont enregistrées immédiatement.",
  ],
  language: ["App language", "Uygulama dili", "Idioma de la aplicación", "Langue de l'application"],
  autostart: [
    "Open when the computer starts",
    "Bilgisayar açıldığında açılsın",
    "Abrir al encender el equipo",
    "Ouvrir au démarrage de l'ordinateur",
  ],
  autostartHint: [
    "It waits at its icon next to the clock without opening a window, and the shortcut keys work right away. Closing the window does not quit it; to quit, right-click the icon.",
    "Pencere açmadan saatin yanındaki simgede bekler, kısayol tuşları hemen çalışır. Pencereyi kapatınca da orada kalır; çıkmak için simgeye sağ tıklayın.",
    "Espera en el icono junto al reloj sin abrir ninguna ventana, y los atajos funcionan enseguida. Al cerrar la ventana sigue ahí; para salir, haga clic derecho en el icono.",
    "L'application attend dans son icône à côté de l'horloge, sans ouvrir de fenêtre, et les raccourcis fonctionnent aussitôt. Fermer la fenêtre ne la quitte pas ; pour quitter, faites un clic droit sur l'icône.",
  ],
  shortcuts: ["Shortcut keys", "Kısayol tuşları", "Atajos de teclado", "Raccourcis clavier"],
  keyRecord: [
    "Start / stop recording",
    "Kaydı başlat / durdur",
    "Iniciar / detener la grabación",
    "Démarrer / arrêter l'enregistrement",
  ],
  keyPause: ["Pause / resume", "Duraklat / devam et", "Pausar / reanudar", "Mettre en pause / reprendre"],
  keyClip: [
    "Save clip / mark moment",
    "Klip kaydet / anı işaretle",
    "Guardar clip / marcar momento",
    "Sauvegarder un clip / marquer",
  ],
  keyClipHint: [
    "While recording, it marks that moment in the video. If Instant Replay is on, it saves a clip.",
    "Kayıt sürerken o anı videoda işaretler. Anında Tekrar açıksa klip kaydeder.",
    "Durante la grabación marca ese momento en el vídeo. Si la repetición instantánea está activada, guarda un clip.",
    "Pendant l'enregistrement, ce moment est marqué dans la vidéo. Si la relecture instantanée est activée, un clip est sauvegardé.",
  ],
  keyMic: [
    "Mute / unmute microphone",
    "Mikrofonu kapat / aç",
    "Silenciar / activar el micrófono",
    "Couper / activer le micro",
  ],
  pressKey: ["Press a key", "Bir tuşa basın", "Pulse una tecla", "Appuyez sur une touche"],
  none: ["None", "Yok", "Ninguno", "Aucun"],
  shortcutHint: [
    "Click a key to change it. Esc cancels, Backspace removes the shortcut.",
    "Değiştirmek için tuşa tıklayın. Esc vazgeçer, Backspace kısayolu kaldırır.",
    "Haga clic en una tecla para cambiarla. Esc cancela y Retroceso quita el atajo.",
    "Cliquez sur une touche pour la modifier. Échap annule, Retour arrière supprime le raccourci.",
  ],
  video: ["Video", "Video", "Vídeo", "Vidéo"],
  outputFolder: ["Recordings folder", "Kayıt klasörü", "Carpeta de grabaciones", "Dossier des enregistrements"],
  format: ["Video format", "Video biçimi", "Formato de vídeo", "Format vidéo"],
  formatHint: [
    "HEVC takes less space. H.264 opens directly on every device and in Discord.",
    "HEVC daha az yer kaplar. H.264 her cihazda ve Discord'da doğrudan açılır.",
    "HEVC ocupa menos espacio. H.264 se abre directamente en todos los dispositivos y en Discord.",
    "HEVC prend moins de place. H.264 s'ouvre directement sur tous les appareils et dans Discord.",
  ],
  auto: ["Automatic", "Otomatik", "Automático", "Automatique"],
  encoderDevice: ["Encoding device", "Kodlama birimi", "Dispositivo de codificación", "Unité d'encodage"],
  deviceGpu: ["Graphics card", "Ekran kartı", "Tarjeta gráfica", "Carte graphique"],
  deviceCpu: ["Processor", "İşlemci", "Procesador", "Processeur"],
  deviceAutoHint: [
    "Uses the graphics card, which slows games the least. Switches to the processor when the card has no encoder, or when the card is full and the processor has room.",
    "Oyunu en az yavaşlatan ekran kartını kullanır. Ekran kartında kodlayıcı yoksa ya da kart doluyken işlemcide yer varsa işlemciye geçer.",
    "Usa la tarjeta gráfica, que es lo que menos ralentiza los juegos. Pasa al procesador si la tarjeta no tiene codificador, o si está llena y el procesador tiene margen.",
    "Utilise la carte graphique, ce qui ralentit le moins les jeux. Passe au processeur si la carte n'a pas d'encodeur, ou si elle est saturée et que le processeur a de la marge.",
  ],
  deviceGpuHint: [
    "The graphics card's encoder does the work. This slows games the least.",
    "Kaydı ekran kartının kodlayıcısı yapar. Oyunu en az yavaşlatan seçenek budur.",
    "Graba el codificador de la tarjeta gráfica. Es lo que menos ralentiza los juegos.",
    "C'est l'encodeur de la carte graphique qui travaille. C'est ce qui ralentit le moins les jeux.",
  ],
  deviceCpuHint: [
    "The processor does the work: good for computers without a graphics card, but it takes more of the processor during games. Recordings are H.264.",
    "Kaydı işlemci yapar: ekran kartı olmayan bilgisayarlar için iyidir, ama oyun sırasında işlemciyi daha çok kullanır. Kayıtlar H.264 olur.",
    "Graba el procesador: es bueno para equipos sin tarjeta gráfica, pero durante los juegos usa más el procesador. Las grabaciones son H.264.",
    "C'est le processeur qui encode : idéal pour les ordinateurs sans carte graphique, mais il est plus sollicité pendant les jeux. Les enregistrements sont en H.264.",
  ],
  noGpuEncoder: [
    "No graphics card encoder was found on this computer, so the processor records.",
    "Bu bilgisayarda ekran kartı kodlayıcısı bulunamadı, kaydı işlemci yapar.",
    "No se encontró un codificador de tarjeta gráfica en este equipo, así que graba el procesador.",
    "Aucun encodeur de carte graphique n'a été trouvé sur cet ordinateur, c'est donc le processeur qui enregistre.",
  ],
  noCpuEncoder: [
    "Recording with the processor does not work on this computer, so the graphics card records.",
    "İşlemciyle kayıt bu bilgisayarda çalışmıyor, kaydı ekran kartı yapar.",
    "La grabación con el procesador no funciona en este equipo, así que graba la tarjeta gráfica.",
    "L'enregistrement par le processeur ne fonctionne pas sur cet ordinateur, c'est donc la carte graphique qui enregistre.",
  ],
  showCursor: [
    "Show the mouse pointer",
    "Fare imlecini göster",
    "Mostrar el puntero del ratón",
    "Afficher le pointeur de la souris",
  ],
  byGame: [
    "Sort into folders by game",
    "Oyunlara göre klasörle",
    "Ordenar en carpetas por juego",
    "Classer dans un dossier par jeu",
  ],
  byGameHint: [
    "The recordings of each game go into their own folder.",
    "Her oyunun kayıtları kendi klasörüne gider.",
    "Las grabaciones de cada juego van a su propia carpeta.",
    "Les enregistrements de chaque jeu vont dans leur propre dossier.",
  ],
  recordSystem: [
    "Record computer sound",
    "Bilgisayar sesini kaydet",
    "Grabar el sonido del equipo",
    "Enregistrer le son de l'ordinateur",
  ],
  speakers: ["Speakers or headphones", "Hoparlör ya da kulaklık", "Altavoces o auriculares", "Haut-parleurs ou casque"],
  recordMic: ["Record the microphone", "Mikrofonu kaydet", "Grabar el micrófono", "Enregistrer le micro"],
  windowsDefault: ["Windows default", "Windows varsayılanı", "Predeterminado de Windows", "Choix par défaut de Windows"],
  systemDefault: ["System default", "Sistem varsayılanı", "Predeterminado del sistema", "Choix par défaut du système"],
  unplugged: [
    "Chosen device (not connected)",
    "Seçili aygıt (bağlı değil)",
    "Dispositivo elegido (no conectado)",
    "Appareil choisi (non connecté)",
  ],
  soundQuality: ["Sound quality", "Ses kalitesi", "Calidad del sonido", "Qualité du son"],
  recommended: ["{0} (recommended)", "{0} (önerilen)", "{0} (recomendado)", "{0} (recommandé)"],
  multiTrack: [
    "Also save sounds as separate tracks",
    "Sesleri ayrı kanallara da kaydet",
    "Guardar también los sonidos en pistas separadas",
    "Enregistrer aussi les sons sur des pistes séparées",
  ],
  multiTrackHint: [
    "The first track plays everything together. The extra tracks let you separate the game from the microphone when editing.",
    "İlk kanalda her şey birlikte duyulur. Ek kanallar, montajda oyunla mikrofonu ayırmanızı sağlar.",
    "En la primera pista se oye todo junto. Las demás permiten separar el juego del micrófono al editar.",
    "La première piste réunit tous les sons. Les autres permettent de séparer le jeu et le micro au montage.",
  ],
  windowAndNotes: [
    "Window and notifications",
    "Pencere ve bildirimler",
    "Ventana y notificaciones",
    "Fenêtre et notifications",
  ],
  showNotes: ["Show notifications", "Bildirim göster", "Mostrar notificaciones", "Afficher les notifications"],
  showNotesHint: [
    "A short message appears when a recording starts and ends. It is not visible in the video.",
    "Kayıt başlayınca ve bitince ekranda kısa bir yazı çıkar. Videoda görünmez.",
    "Aparece un mensaje breve al iniciar y al terminar una grabación. No se ve en el vídeo.",
    "Un court message apparaît au début et à la fin d'un enregistrement. Il n'est pas visible dans la vidéo.",
  ],
  noteSound: [
    "Play notification sound",
    "Bildirim sesi çal",
    "Reproducir sonido de notificación",
    "Jouer un son avec les notifications",
  ],
  closeWhileRecording: [
    "Close the window while recording",
    "Kayıt sırasında pencereyi kapat",
    "Cerrar la ventana durante la grabación",
    "Fermer la fenêtre pendant l'enregistrement",
  ],
  closeWhileRecordingHint: [
    "Uses less memory. The app keeps running from its icon next to the clock.",
    "Bellek kullanımını azaltır. Uygulama saatin yanındaki simgede çalışmaya devam eder.",
    "Usa menos memoria. La aplicación sigue activa en el icono junto al reloj.",
    "Utilise moins de mémoire. L'application reste active dans son icône à côté de l'horloge.",
  ],
  hideWindow: [
    "Hide the AnL Record window from recordings",
    "AnL Record penceresini kayıtta gizle",
    "Ocultar la ventana de AnL Record en las grabaciones",
    "Masquer la fenêtre d'AnL Record dans les enregistrements",
  ],
  hideWindowHint: [
    "While recording, it is also hidden from a Discord stream.",
    "Kayıt sırasında Discord yayınında da görünmez.",
    "Durante la grabación tampoco se ve en una transmisión de Discord.",
    "Pendant l'enregistrement, elle est aussi invisible dans un partage d'écran Discord.",
  ],
  about: ["About", "Hakkında", "Acerca de", "À propos"],
  version: ["Version {0}", "Sürüm {0}", "Versión {0}", "Version {0}"],
  checkUpdates: ["Check for updates", "Güncellemeleri denetle", "Buscar actualizaciones", "Rechercher des mises à jour"],

  // Kısa bilgi yazıları
  savedRecording: ["Saved: {0}, {1} MB", "Kaydedildi: {0}, {1} MB", "Guardado: {0}, {1} MB", "Sauvegardé : {0}, {1} Mo"],
  savedClip: [
    "Clip saved: {0}, {1} MB",
    "Klip kaydedildi: {0}, {1} MB",
    "Clip guardado: {0}, {1} MB",
    "Clip sauvegardé : {0}, {1} Mo",
  ],
  marked: ["Marked: {0}", "İşaretlendi: {0}", "Marcado: {0}", "Marqué : {0}"],
  replayTurnedOn: [
    "Instant Replay is on.",
    "Anında Tekrar açık.",
    "Repetición instantánea activada.",
    "La relecture instantanée est activée.",
  ],
  replayTurnedOff: [
    "Instant Replay is off.",
    "Anında Tekrar kapatıldı.",
    "Repetición instantánea desactivada.",
    "La relecture instantanée est désactivée.",
  ],
  shareReady: [
    "The copy for sharing is ready ({0} MB)",
    "Paylaşım kopyası hazır ({0} MB)",
    "La copia para compartir está lista ({0} MB)",
    "La copie à partager est prête ({0} Mo)",
  ],
  smallReady: [
    "The smaller copy is ready: {1} MB instead of {0} MB",
    "Küçük kopya hazır: {0} MB yerine {1} MB",
    "La copia pequeña está lista: {1} MB en lugar de {0} MB",
    "La petite copie est prête : {1} Mo au lieu de {0} Mo",
  ],

  // Güncelleme
  updateButton: [
    "Update to new version",
    "Yeni sürüme güncelle",
    "Actualizar a la nueva versión",
    "Passer à la nouvelle version",
  ],
  updateTip: [
    "Downloads and installs version {0}, then the app opens again",
    "Sürüm {0} indirilip kurulur, uygulama yeniden açılır",
    "Descarga e instala la versión {0} y la aplicación se vuelve a abrir",
    "Télécharge et installe la version {0}, puis l'application s'ouvre à nouveau",
  ],
  updateAfterRecording: [
    "You can update when the recording ends",
    "Kayıt bitince güncelleyebilirsiniz",
    "Podrá actualizar cuando termine la grabación",
    "Vous pourrez faire la mise à jour à la fin de l'enregistrement",
  ],
  updateAfterCopy: [
    "A copy is being prepared, you can update when it is done",
    "Kopya hazırlanıyor, bitince güncelleyebilirsiniz",
    "Se está preparando una copia; podrá actualizar cuando termine",
    "Une copie est en préparation, vous pourrez faire la mise à jour ensuite",
  ],
  downloading: ["Downloading {0}", "İndiriliyor {0}", "Descargando {0}", "Téléchargement {0}"],
  installing: ["Installing…", "Kuruluyor…", "Instalando…", "Installation…"],
  upToDate: [
    "You are using the latest version.",
    "En güncel sürümü kullanıyorsunuz.",
    "Ya tiene la última versión.",
    "Vous utilisez la dernière version.",
  ],
  updateTitle: ["A new version is ready", "Yeni sürüm hazır", "Hay una nueva versión", "Une nouvelle version est prête"],
  updateFromTo: [
    "{0} is installed, {1} is available.",
    "Sizde {0} var, yenisi {1}.",
    "Tiene la {0}; está disponible la {1}.",
    "Vous avez la {0}, la {1} est disponible.",
  ],
  updateNow: ["Update", "Güncelle", "Actualizar", "Mettre à jour"],
  updateLater: ["Later", "Sonra", "Más tarde", "Plus tard"],
  updateSkip: ["Skip this version", "Bu sürümü atla", "Omitir esta versión", "Ignorer cette version"],
  updateNote: [
    "The app closes and opens again by itself. Your settings and recordings stay.",
    "Uygulama kapanıp kendiliğinden yeniden açılır. Ayarlarınız ve kayıtlarınız durur.",
    "La aplicación se cierra y se vuelve a abrir sola. Sus ajustes y grabaciones se conservan.",
    "L'application se ferme puis s'ouvre à nouveau toute seule. Vos paramètres et vos enregistrements sont conservés.",
  ],
  whatsNew: ["What is new", "Yenilikler", "Novedades", "Nouveautés"],
  updatedTitle: [
    "AnL Record was updated",
    "AnL Record güncellendi",
    "AnL Record se ha actualizado",
    "AnL Record a été mis à jour",
  ],
  updatedTo: [
    "You are now using version {0}.",
    "Artık {0} sürümünü kullanıyorsunuz.",
    "Ahora usa la versión {0}.",
    "Vous utilisez maintenant la version {0}.",
  ],
  seeOnGithub: ["See on GitHub", "GitHub'da gör", "Ver en GitHub", "Voir sur GitHub"],
  ok: ["OK", "Tamam", "Aceptar", "OK"],
} satisfies Record<string, Entry>;

export type TextKey = keyof typeof texts;

export const i18n = $state<{ lang: Lang }>({ lang: "en" });

export function setLang(lang: Lang) {
  i18n.lang = lang;
  document.documentElement.lang = lang;
}

/** Seçili dildeki yazı; `{0}`, `{1}`... yerine verilen değerler konur. */
export function t(key: TextKey, ...args: (string | number)[]): string {
  const text: string = texts[key][order[i18n.lang]];
  return args.length ? text.replace(/\{(\d)\}/g, (all, n) => String(args[Number(n)] ?? all)) : text;
}

export function percent(n: number): string {
  return t("percent", Math.round(n));
}

function decimal(n: number, digits: number): string {
  return new Intl.NumberFormat(locales[i18n.lang], { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false }).format(n);
}

/** Megabayt sayısı, birimsiz: "12,3" */
export function mb(n: number): string {
  return decimal(n, 1);
}

/** Dosya boyutu: "12,3 MB", "1,25 GB" */
export function fileSize(megabytes: number): string {
  const [giga, mega] = i18n.lang === "fr" ? ["Go", "Mo"] : ["GB", "MB"];
  return megabytes >= 1024 ? `${decimal(megabytes / 1024, 2)} ${giga}` : `${mb(megabytes)} ${mega}`;
}

/** Videodaki yer: "4:05", "1:04:05" */
export function clock(secs: number): string {
  const all = Math.max(0, Math.floor(secs));
  const two = (n: number) => String(n).padStart(2, "0");
  const [h, m, s] = [Math.floor(all / 3600), Math.floor(all / 60) % 60, all % 60];
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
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
