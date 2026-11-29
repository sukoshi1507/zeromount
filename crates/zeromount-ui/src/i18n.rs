// SPDX-License-Identifier: MIT
//! French and English strings. Japanese and Chinese are not translated yet.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Fr,
    En,
}

impl Lang {
    /// From a locale such as `fr_FR.UTF-8` or `en`; anything unknown gives English.
    pub fn from_code(code: &str) -> Lang {
        if code.to_lowercase().starts_with("fr") { Lang::Fr } else { Lang::En }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }
    pub fn next(self) -> Lang {
        match self {
            Lang::Fr => Lang::En,
            Lang::En => Lang::Fr,
        }
    }
    /// Face of the Noto Sans CJK collection; the Latin letters are the same in every face.
    pub fn cjk_face(self) -> u32 {
        0
    }
}

macro_rules! strings {
    ($($name:ident => $fr:expr, $en:expr;)*) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Str { $($name),* }
        pub fn tr(lang: Lang, s: Str) -> &'static str {
            match s { $(Str::$name => match lang { Lang::Fr => $fr, Lang::En => $en }),* }
        }
    };
}

strings! {
    // Home
    NothingMounted => "Rien de monté", "Nothing mounted";
    ChooseImage => "Choisissez une image à présenter comme clé USB.", "Choose an image to present it as a USB drive.";
    MountedTag => "● MONTÉ", "● MOUNTED";
    PlusFiles => " + FICHIERS", " + FILES";
    Left => "rest.", "left";
    Free => "libres", "free";
    Unmount => "Démonter", "Unmount";
    ConnectionStatus => "État de la connexion", "Connection status";
    MyImages => "Mes images", "My images";
    DownloadImages => "Télécharger des images", "Download images";
    FilesOnly => "Monter le disque de fichiers seul", "Mount files drive only";
    Downloads => "Téléchargements", "Downloads";
    Settings => "Réglages", "Settings";
    HowToConnect => "Comment connecter", "How to connect";
    Finished => "terminés", "finished";
    // Connection summaries
    SumEjected => "Éjecté par l'ordinateur", "Ejected by computer";
    SumConnected => "Connecté à l'ordinateur", "Connected to computer";
    SumIdle => "Connecté, ordinateur au repos", "Connected, computer idle";
    SumNotPlugged => "Pas branché", "Not plugged in";
    // Status screen
    UsbDrive => "Clé USB", "USB drive";
    NothingIsMounted => "Rien n'est monté", "Nothing is mounted";
    KindCdrom => "CD-ROM", "CD-ROM";
    KindDisk => "Disque USB", "USB disk";
    Writable => "modifiable", "writable";
    ReadOnly => "lecture seule", "read-only";
    WithFilesDrive => "+ disque de fichiers", "+ files drive";
    EjectedTitle => "Éjecté", "Ejected";
    EjectedBody => "L'ordinateur a éjecté le disque. Vous pouvez démonter sans risque.", "The computer has ejected the drive. It is safe to unmount.";
    ConnectedTitle => "Connecté", "Connected";
    ConnectedBody => "Vous pouvez quitter l'app : le montage reste actif.", "You can leave the app while mounted.";
    IdleTitle => "Connecté, au repos", "Connected, idle";
    IdleBody => "L'ordinateur est éteint ou en veille. Allumez-le et choisissez le disque dans le menu de démarrage.", "The computer is off or asleep. Power it on and choose the drive in the boot menu.";
    PlugTitle => "Branchez l'USB", "Plug in USB";
    PlugBody => "Reliez le port USB-C C2 (près de l'interrupteur POWER) à l'ordinateur. Rien ? Vérifiez le curseur : côté écran.", "Connect the USB-C C2 port (next to the POWER switch) to the computer. Nothing? Check the slider: screen side.";
    UnmountsIn => "démontage dans", "unmounts in";
    TimerOff => "minuteur coupé", "timer off";
    // Keys
    KMove => "Haut/Bas", "Up/Down";
    KSelect => "Entrée", "Enter";
    KBack => "Échap", "Esc";
    KUnmount => "U", "U";
    KStopTimer => "T", "T";
    KHelp => "H", "H";
    KDelete => "D", "D";
    KOptions => "Entrée", "Enter";
    LMove => "choisir", "move";
    LSelect => "valider", "select";
    LBack => "retour", "back";
    LExit => "quitter", "exit";
    LUnmount => "démonter", "unmount";
    LStopTimer => "garder", "keep";
    LHelp => "aide", "help";
    LDelete => "suppr.", "delete";
    LChange => "changer", "change";
    LOptions => "options", "options";
    LDownload => "télécharger", "download";
    LCancel => "annuler", "cancel";
    LConfirm => "confirmer", "confirm";
    LAddList => "liste", "add to list";
    LStartList => "lancer la liste", "start list";
    LRemove => "retirer", "remove";
    LDismiss => "effacer", "dismiss";
    // Images
    NoImages => "Aucune image. Copiez des .iso ou .img dans ~/zeromount/images ou téléchargez-en.", "No images. Copy .iso or .img files into ~/zeromount/images or download some.";
    OptMountRo => "Monter en lecture seule", "Mount read-only";
    OptMountRw => "Monter en modifiable", "Mount writable";
    OptAsCdrom => "Monter comme CD-ROM", "Mount as CD-ROM";
    OptAsDisk => "Monter comme disque USB", "Mount as USB disk";
    OptSetDefault => "Monter au lancement", "Mount on launch";
    OptClearDefault => "Ne plus monter au lancement", "Stop mounting on launch";
    OptDelete => "Supprimer", "Delete";
    // Catalog
    Categories => "Catégories", "Categories";
    Installed => "installé", "installed";
    Verified => "vérifié", "verified";
    CatalogSize => "Taille", "Size";
    CatalogSha => "SHA-256", "SHA-256";
    NeedsSpace => "Espace requis", "Space needed";
    DoDownload => "Télécharger", "Download";
    ForTransfer => "Fichier à copier sur l'ordinateur (via le disque de fichiers), pas démarrable.", "A file to copy to the computer (with the files drive); not bootable.";
    NoSpace => "Pas assez d'espace libre", "Not enough free space";
    // Downloads
    DlListed => "dans la liste", "in the list";
    DlInterrupted => "interrompu", "interrupted";
    DlWaitingNetwork => "attente du réseau", "waiting for network";
    LResume => "reprendre", "resume";
    DlQueued => "en attente", "queued";
    DlDownloading => "téléchargement", "downloading";
    DlVerifying => "vérification", "verifying";
    DlUnpacking => "décompression", "unpacking";
    DlDone => "terminé", "done";
    DlError => "erreur", "error";
    NoDownloads => "Aucun téléchargement", "No downloads";
    // Settings
    SAutoUnmount => "Démontage auto", "Auto-unmount";
    SWritable => "Images disque", "Mount disk images";
    SDefaultImage => "Image au lancement", "Image on launch";
    SFilesDrive => "Disque de fichiers", "Files drive";
    SFormat => "Format du disque", "Files drive format";
    SSize => "Taille du disque", "Files drive size";
    SErase => "Effacer le disque", "Erase files drive";
    SMusic => "Musique (téléchargements)", "Music (downloads)";
    LMusic => "son", "sound";
    SLanguage => "Langue", "Language";
    SAbout => "À propos", "About";
    Off => "non", "off";
    On => "oui", "on";
    None_ => "aucune", "none";
    NotCreated => "non créé", "not created";
    HAutoUnmount => "Démonte l'image après ce délai. Il ne vérifie pas si l'ordinateur l'utilise encore : coupez-le pour les longues tâches.", "Unmounts automatically this long after mounting. It does not check whether a computer is still using the drive, so turn it off for long jobs.";
    HWritable => "Monte les images disque en lecture seule ou modifiables par défaut. Modifiable laisse l'ordinateur écrire dans l'image. Les ISO sont toujours en lecture seule.", "Whether disk images are mounted read-only or writable by default. Writable lets the computer save changes into the image. ISOs are always read-only.";
    HDefaultImage => "Monte cette image à l'ouverture si rien n'est monté. Choisissez-la dans les options d'une image. Entrée ici la désactive.", "Mounts this image when ZeroMount opens, if nothing is mounted. Choose it from an image's options. Press Enter here to turn it off.";
    HFilesDrive => "Ajoute un second disque USB modifiable à côté de l'image, pour pilotes et fichiers. Hors montage, son contenu est dans ~/zeromount/shared.", "Adds a second, writable USB drive next to the mounted image, for drivers and other files. While it is not mounted, its files are in ~/zeromount/shared.";
    HFormat => "FAT32 marche presque partout mais limite les fichiers à 4 Go. exFAT n'a pas de limite mais demande un système récent. S'applique à l'effacement.", "FAT32 works almost everywhere but limits files to 4 GB. exFAT has no limit but needs a newer system. Applies when you erase the files drive.";
    HSize => "Capacité du disque de fichiers. L'espace n'est utilisé qu'à mesure des fichiers. S'applique à l'effacement.", "The capacity of the files drive. Space is only used as files are added. Applies when you erase the files drive.";
    HErase => "Crée un nouveau disque de fichiers vide avec le format et la taille ci-dessus. Tout le contenu actuel est supprimé. Vos images restent.", "Creates a new, empty files drive with the format and size above. Everything on the current one is deleted. Your images are not affected.";
    HMusic => "Joue un petit chiptune pendant la page Téléchargements. M le coupe ou le remet. Nécessite pw-cat ou aplay.", "Plays a small chiptune on the Downloads page. M turns it off or on. Needs pw-cat or aplay.";
    HLanguage => "Langue de l'interface : français ou anglais.", "Interface language: French or English.";
    // Dialogs
    PasswordTitle => "Mot de passe", "Device password";
    PasswordBody => "ZeroMount a besoin du mot de passe de l'appareil pour piloter le port USB. Il n'est jamais enregistré.", "ZeroMount needs the device password to control the USB port. It is never saved.";
    WrongPassword => "Mot de passe incorrect", "Wrong password";
    Working => "En cours…", "Working…";
    AskUnmount => "Démonter le disque USB ?", "Unmount the USB drive?";
    AskUnmountBody => "Si l'ordinateur l'utilise encore, éjectez-le d'abord pour éviter de perdre des données.", "If the computer is still using it, eject it there first to avoid losing data.";
    AskDelete => "Supprimer cette image ?", "Delete this image?";
    AskErase => "Effacer le disque de fichiers ?", "Erase the files drive?";
    AskEraseBody => "Crée un disque vide avec le format et la taille actuels. Tout son contenu est effacé.", "Create a new, empty files drive with the current format and size? Everything on it is erased.";
    Yes => "Oui", "Yes";
    // The live "USB drive" page
    LiveNoSignal => "PAS DE SIGNAL", "NO SIGNAL";
    LiveNoSignalSub => "câble USB-C C2", "plug USB-C C2";
    LiveIdle => "EN VEILLE", "ASLEEP";
    LiveIdleSub => "l'ordinateur dort", "the computer is asleep";
    LiveEjected => "ÉJECTÉ", "EJECTED";
    LiveEjectedSub => "sans risque", "safe now";
    LTextVersion => "texte", "text";
    LLiveVersion => "démo", "demo";
    // The disk-activity page
    ActHeading => "Lecture de l'image par l'ordinateur · 37 s", "Image read by the computer · 37 s";
    ActNone => "Activité indisponible pour ce disque", "Activity not available for this drive";
    LActivity => "activité", "activity";
    // Messages
    ErrorTitle => "Erreur", "Error";
    SandboxTitle => "Bac à sable actif", "Sandbox is on";
    SandboxBody => "Gh0st OS lance cette app dans un bac à sable, qui empêche sudo de donner les droits root. Ouvrez Réglages > Apps > ZeroMount, désactivez Isolation, puis relancez ZeroMount. Installée depuis le Store, l'app est marquée « root » et n'a pas ce souci.", "Gh0st OS runs this app in a sandbox, which stops sudo from giving root. Open Settings > Apps > ZeroMount, turn Isolation off, then start ZeroMount again. Installed from the Store, the app is marked \"root\" and does not have this problem.";
    SandboxWarning => "⚠ Bac à sable : sudo bloqué (voir l'aide)", "⚠ Sandbox: sudo is blocked (see help)";
    // Toasts
    ToastMounted => "Monté", "Mounted";
    ToastUnmounted => "Démonté", "Unmounted";
    ToastTimerOff => "Minuteur coupé pour ce montage", "Auto-unmount off for this mount";
    ToastDriveErased => "Disque de fichiers recréé", "Files drive erased";
    ToastDeleted => "Image supprimée", "Image deleted";
    ToastDefaultSet => "Montée au lancement", "Mounts on launch";
    ToastDefaultOff => "Montage au lancement coupé", "Mount on launch is off";
    ToastPickDefault => "Choisissez-la dans les options d'une image", "Choose one from an image's options";
    ToastAddedToList => "Ajouté à la liste de téléchargement", "Added to the download list";
    ToastListStarted => "Liste lancée", "List started";
    ToastAlreadyRunning => "Les téléchargements sont déjà en cours", "Downloads are already running";
    ToastListEmpty => "La liste est vide", "The list is empty";
    InList => "en liste", "in list";
    ToastDownloadStarted => "Téléchargement lancé : il continue en arrière-plan", "Download started: it continues in the background";
    // Help
    HelpTitle => "Comment connecter", "How to connect";
    HelpSwitch => "1. Curseur : sur la tranche du port USB-A, un minuscule curseur est juste au-dessus du port. Glissez-le côté écran (repère « USB (CM0) »). C'est SLAVE, OBLIGATOIRE : le hub est alors coupé, donc USB-A, réseau filaire et USB-C1 ne marchent plus.", "1. Slider: on the USB-A edge, a tiny slider sits just above the port. Slide it to the screen side (the « USB (CM0) » mark). That is SLAVE, REQUIRED: the hub is then off, so USB-A, wired network and USB-C1 stop working.";
    HelpPort => "2. Port : reliez le port USB-C C2, sur l'autre extrémité près de l'interrupteur POWER, à l'ordinateur avec un câble de données.", "2. Port: connect the USB-C C2 port, on the other end next to the POWER switch, to the computer with a data cable.";
    HelpBoot => "3. Démarrage : allumez l'ordinateur et choisissez le disque dans son menu de démarrage.", "3. Boot: power the computer on and pick the drive in its boot menu.";
    // The "How to connect" demo
    DemoSub => "COMMENT CONNECTER", "HOW TO CONNECT";
    DemoTagline => "des images disque en USB", "disk images over USB";
    DemoS1T => "CURSEUR", "SLIDER";
    DemoS1B => "Sur la tranche du port USB-A, juste au-dessus du port : glissez le minuscule curseur vers le côté ÉCRAN (« USB (CM0) » sur l'autocollant). C'est SLAVE. OBLIGATOIRE.", "On the USB-A edge, just above the port: slide the tiny slider towards the SCREEN side (« USB (CM0) » on the sticker). That is SLAVE. REQUIRED.";
    DemoS2T => "PORT USB-C C2", "USB-C C2 PORT";
    DemoS2B => "Reliez le port USB-C C2, à l'autre extrémité près de l'interrupteur POWER, à l'ordinateur avec un câble de données.", "Connect the USB-C C2 port, on the other end next to the POWER switch, to the computer with a data cable.";
    DemoS3T => "DÉMARRAGE", "BOOT";
    DemoS3B => "Allumez l'ordinateur et choisissez le disque dans son menu de démarrage.", "Power the computer on and pick the drive in its boot menu.";
    DemoScroller => "   ZEROMOUNT ...   CURSEUR CÔTÉ ÉCRAN = SLAVE ...   CÂBLE DANS LE USB-C C2 ...   BON BOOT !   ", "   ZEROMOUNT ...   SLIDER TO SCREEN SIDE = SLAVE ...   CABLE IN THE USB-C C2 ...   HAVE A GOOD BOOT!   ";
    DemoSummary => "1 CURSEUR · 2 USB-C C2 · 3 MENU DE DÉMARRAGE", "1 SLIDER · 2 USB-C C2 · 3 BOOT MENU";
    DemoHints => "Z/C scènes   M son   T texte   Échap retour", "Z/C scenes   M sound   T text   Esc back";
    DemoReminder => "CURSEUR : CÔTÉ ÉCRAN = SLAVE", "SLIDER: SCREEN SIDE = SLAVE";
    DemoBoot1 => "Disque interne", "Internal disk";
    DemoBoot2 => "ZeroMount", "ZeroMount";
    DemoBoot3 => "Réseau", "Network";
    // About
    AboutVersion => "Version", "Version";
    AboutImages => "Images", "Images";
    AboutCatalog => "Catalogue", "Catalog";
    AboutProject => "Projet", "Project";
    // Problems
    NoController => "Pas de contrôleur USB (dtoverlay=dwc2 ?)", "No USB controller (dtoverlay=dwc2?)";
}
