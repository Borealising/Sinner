//! Every sentence shown to the player, in the five languages.

use crate::disc::{Failure, Kind, Language, Problem, Step};

/// Language of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ui {
    En,
    Fr,
    De,
    It,
    Es,
}

impl Ui {
    pub fn from_locale(locale: &str) -> Ui {
        match locale.get(..2).unwrap_or("").to_ascii_lowercase().as_str() {
            "fr" => Ui::Fr,
            "de" => Ui::De,
            "it" => Ui::It,
            "es" => Ui::Es,
            _ => Ui::En,
        }
    }

    /// `OPENFAYTH_LANG` if set, else the system's language.
    pub fn system() -> Ui {
        let locale = std::env::var("OPENFAYTH_LANG").ok().or_else(sys_locale::get_locale);
        Ui::from_locale(locale.as_deref().unwrap_or("en"))
    }

    fn pick(self, all: [&'static str; 5]) -> &'static str {
        all[self as usize]
    }
}

macro_rules! sentences {
    ($($name:ident: $en:expr, $fr:expr, $de:expr, $it:expr, $es:expr;)*) => {
        impl Ui {
            $(pub fn $name(self) -> &'static str { self.pick([$en, $fr, $de, $it, $es]) })*
        }
    };
}

sentences! {
    subtitle:
        "Creates the optional language and voice files from your own Final Fantasy X discs.",
        "Crée les fichiers optionnels de langue et de voix à partir de vos disques de Final Fantasy X.",
        "Erstellt die optionalen Sprach- und Stimmdateien aus Ihren eigenen Final-Fantasy-X-Discs.",
        "Crea i file opzionali di lingua e voci dai tuoi dischi di Final Fantasy X.",
        "Crea los archivos opcionales de idioma y voces a partir de tus discos de Final Fantasy X.";
    drop_here:
        "Drop your disc images here", "Déposez vos images de disque ici", "Disc-Abbilder hier ablegen",
        "Trascina qui le immagini dei dischi", "Arrastra aquí tus imágenes de disco";
    drop_hint:
        "ISO files of the PlayStation 2 game — European or Japanese",
        "Fichiers ISO du jeu PlayStation 2 — version européenne ou japonaise",
        "ISO-Dateien des PlayStation-2-Spiels — europäisch oder japanisch",
        "File ISO del gioco PlayStation 2 — versione europea o giapponese",
        "Archivos ISO del juego de PlayStation 2 — versión europea o japonesa";
    choose:
        "Choose a disc image", "Choisir une image de disque", "Disc-Abbild auswählen",
        "Scegli un'immagine disco", "Elegir una imagen de disco";
    output:
        "Output folder", "Dossier de sortie", "Zielordner", "Cartella di destinazione", "Carpeta de destino";
    change:
        "Change…", "Modifier…", "Ändern…", "Cambia…", "Cambiar…";
    not_writable:
        "This folder cannot be written to: choose another one.",
        "Impossible d'écrire dans ce dossier : choisissez-en un autre.",
        "In diesen Ordner kann nicht geschrieben werden: wählen Sie einen anderen.",
        "Impossibile scrivere in questa cartella: scegline un'altra.",
        "No se puede escribir en esta carpeta: elige otra.";
    convert:
        "Convert", "Convertir", "Konvertieren", "Converti", "Convertir";
    cancel:
        "Cancel", "Annuler", "Abbrechen", "Annulla", "Cancelar";
    cancelling:
        "Cancelling…", "Annulation…", "Wird abgebrochen…", "Annullamento…", "Cancelando…";
    again:
        "Convert again", "Reconvertir", "Erneut konvertieren", "Converti di nuovo", "Convertir de nuevo";
    remove:
        "Remove", "Retirer", "Entfernen", "Rimuovi", "Quitar";
    checking_image:
        "Checking the disc image…", "Vérification de l'image…", "Disc-Abbild wird geprüft…",
        "Controllo dell'immagine…", "Comprobando la imagen…";
    open_folder:
        "Open folder", "Ouvrir le dossier", "Ordner öffnen", "Apri cartella", "Abrir carpeta";
    success_one:
        "Done! The file is ready.", "Terminé ! Le fichier est prêt.", "Fertig! Die Datei ist bereit.",
        "Fatto! Il file è pronto.", "¡Listo! El archivo está preparado.";
    success_many:
        "Done! The files are ready.", "Terminé ! Les fichiers sont prêts.", "Fertig! Die Dateien sind bereit.",
        "Fatto! I file sono pronti.", "¡Listo! Los archivos están preparados.";
    copy_one:
        "Copy this file next to the game, then choose the language in the menu, Audio.",
        "Copiez ce fichier à côté du jeu, puis choisissez la langue dans le menu, Audio.",
        "Kopieren Sie diese Datei neben das Spiel und wählen Sie dann die Sprache im Menü unter Audio.",
        "Copia questo file accanto al gioco, poi scegli la lingua nel menu, Audio.",
        "Copia este archivo junto al juego y elige después el idioma en el menú, Audio.";
    copy_many:
        "Copy these files next to the game, then choose the language in the menu, Audio.",
        "Copiez ces fichiers à côté du jeu, puis choisissez la langue dans le menu, Audio.",
        "Kopieren Sie diese Dateien neben das Spiel und wählen Sie dann die Sprache im Menü unter Audio.",
        "Copia questi file accanto al gioco, poi scegli la lingua nel menu, Audio.",
        "Copia estos archivos junto al juego y elige después el idioma en el menú, Audio.";
    stopped:
        "Cancelled. Nothing was left half-written.", "Annulé. Aucun fichier incomplet n'a été laissé.",
        "Abgebrochen. Es blieb keine unvollständige Datei zurück.",
        "Annullato. Non è rimasto alcun file incompleto.", "Cancelado. No ha quedado ningún archivo a medias.";
    some_failed:
        "The conversion failed: see the message above.", "La conversion a échoué : voir le message ci-dessus.",
        "Die Konvertierung ist fehlgeschlagen: siehe Meldung oben.",
        "Conversione non riuscita: vedi il messaggio sopra.", "La conversión ha fallado: consulta el mensaje de arriba.";
    same_as_above:
        "Same version as an image above: it is only converted once.",
        "Même version qu'une image ci-dessus : convertie une seule fois.",
        "Gleiche Version wie ein Abbild weiter oben: wird nur einmal konvertiert.",
        "Stessa versione di un'immagine qui sopra: convertita una sola volta.",
        "Misma versión que una imagen de arriba: solo se convierte una vez.";
}

impl Ui {
    pub fn language_name(self, l: Language) -> &'static str {
        self.pick(match l {
            Language::English => ["English", "anglais", "Englisch", "inglese", "inglés"],
            Language::French => ["French", "français", "Französisch", "francese", "francés"],
            Language::German => ["German", "allemand", "Deutsch", "tedesco", "alemán"],
            Language::Italian => ["Italian", "italien", "Italienisch", "italiano", "italiano"],
            Language::Spanish => ["Spanish", "espagnol", "Spanisch", "spagnolo", "español"],
        })
    }

    pub fn size(self, bytes: u64) -> String {
        let (value, unit) = if bytes >= 1_000_000_000 {
            (format!("{:.1}", bytes as f64 / 1e9), ["GB", "Go", "GB", "GB", "GB"])
        } else {
            (format!("{}", (bytes + 500_000) / 1_000_000), ["MB", "Mo", "MB", "MB", "MB"])
        };
        let value = if self == Ui::En { value } else { value.replace('.', ",") };
        format!("{value} {}", self.pick(unit))
    }

    /// "European disc, Spanish: will create language-spanish.bin, 43 MB"
    pub fn ready(self, kind: Kind, size: u64) -> String {
        let (file, size) = (kind.file_name(), self.size(size));
        match kind {
            Kind::European(l) => {
                let l = self.language_name(l);
                match self {
                    Ui::En => format!("European disc, {l}: will create {file}, {size}."),
                    Ui::Fr => format!("Disque européen, {l} : créera {file}, {size}."),
                    Ui::De => format!("Europäische Disc, {l}: erstellt {file}, {size}."),
                    Ui::It => format!("Disco europeo, {l}: creerà {file}, {size}."),
                    Ui::Es => format!("Disco europeo, {l}: creará {file}, {size}."),
                }
            }
            Kind::Japanese => match self {
                Ui::En => format!("Japanese disc: will create {file} (Japanese voices), about {size}."),
                Ui::Fr => format!("Disque japonais : créera {file} (voix japonaises), environ {size}."),
                Ui::De => format!("Japanische Disc: erstellt {file} (japanische Stimmen), etwa {size}."),
                Ui::It => format!("Disco giapponese: creerà {file} (voci giapponesi), circa {size}."),
                Ui::Es => format!("Disco japonés: creará {file} (voces japonesas), unos {size}."),
            },
        }
    }

    pub fn already(self, file: &str) -> String {
        match self {
            Ui::En => format!("Already converted: {file} is in the output folder."),
            Ui::Fr => format!("Disque déjà converti : {file} est dans le dossier de sortie."),
            Ui::De => format!("Bereits konvertiert: {file} liegt im Zielordner."),
            Ui::It => format!("Disco già convertito: {file} è nella cartella di destinazione."),
            Ui::Es => format!("Disco ya convertido: {file} está en la carpeta de destino."),
        }
    }

    pub fn created(self, file: &str, size: u64) -> String {
        let size = self.size(size);
        match self {
            Ui::En => format!("Created {file}, {size}."),
            Ui::Fr => format!("{file} créé, {size}."),
            Ui::De => format!("{file} erstellt, {size}."),
            Ui::It => format!("{file} creato, {size}."),
            Ui::Es => format!("{file} creado, {size}."),
        }
    }

    pub fn problem(self, p: &Problem) -> String {
        match p {
            Problem::Unreadable(detail) => format!("{} ({detail})", self.pick([
                "This file cannot be read. Check that it still exists and that you are allowed to open it.",
                "Impossible de lire ce fichier. Vérifiez qu'il existe toujours et que vous avez le droit de l'ouvrir.",
                "Diese Datei kann nicht gelesen werden. Prüfen Sie, ob sie noch existiert und Sie sie öffnen dürfen.",
                "Impossibile leggere il file. Controlla che esista ancora e che tu possa aprirlo.",
                "No se puede leer este archivo. Comprueba que aún existe y que tienes permiso para abrirlo.",
            ])),
            Problem::Folder => self.pick([
                "This is a folder. Choose the disc image file itself.",
                "Ceci est un dossier. Choisissez le fichier image du disque lui-même.",
                "Das ist ein Ordner. Wählen Sie die Abbilddatei selbst.",
                "Questa è una cartella. Scegli il file immagine del disco.",
                "Esto es una carpeta. Elige el propio archivo de imagen del disco.",
            ]).into(),
            Problem::Compressed(format) => match self {
                Ui::En => format!("This is a compressed image ({format}). Convert or unpack it to a plain .iso file first."),
                Ui::Fr => format!("Image compressée ({format}). Convertissez-la ou décompressez-la d'abord en fichier .iso."),
                Ui::De => format!("Komprimiertes Abbild ({format}). Wandeln oder entpacken Sie es zuerst in eine .iso-Datei."),
                Ui::It => format!("Immagine compressa ({format}). Prima convertila o estraila in un file .iso."),
                Ui::Es => format!("Imagen comprimida ({format}). Conviértela o descomprímela primero en un archivo .iso."),
            },
            Problem::AlreadyOutput => self.pick([
                "This file was already converted: copy it next to the game. Choose a disc image here.",
                "Ce fichier est déjà converti : copiez-le à côté du jeu. Choisissez ici une image de disque.",
                "Diese Datei ist bereits konvertiert: Kopieren Sie sie neben das Spiel. Wählen Sie hier ein Disc-Abbild.",
                "Questo file è già convertito: copialo accanto al gioco. Qui scegli un'immagine disco.",
                "Este archivo ya está convertido: cópialo junto al juego. Aquí elige una imagen de disco.",
            ]).into(),
            Problem::NotDisc => self.pick([
                "This is not a disc image. Choose the .iso file made from your game disc.",
                "Ce n'est pas une image de disque. Choisissez le fichier .iso tiré de votre disque de jeu.",
                "Das ist kein Disc-Abbild. Wählen Sie die .iso-Datei Ihrer Spieldisc.",
                "Non è un'immagine disco. Scegli il file .iso ricavato dal tuo disco di gioco.",
                "No es una imagen de disco. Elige el archivo .iso creado a partir de tu disco del juego.",
            ]).into(),
            Problem::Truncated(have, need) => {
                let (have, need) = (self.size(*have), self.size(*need));
                match self {
                    Ui::En => format!("The file is incomplete: {have} of {need}. Copy or dump the disc again."),
                    Ui::Fr => format!("Fichier tronqué : {have} sur {need}. Recopiez ou relisez le disque."),
                    Ui::De => format!("Die Datei ist unvollständig: {have} von {need}. Kopieren oder lesen Sie die Disc erneut ein."),
                    Ui::It => format!("File incompleto: {have} su {need}. Copia o rileggi di nuovo il disco."),
                    Ui::Es => format!("Archivo incompleto: {have} de {need}. Vuelve a copiar o volcar el disco."),
                }
            }
            Problem::OtherGame(program) => {
                let found = if program.is_empty() { String::new() } else { format!(" ({program})") };
                let text = self.pick([
                    "This is another game, not Final Fantasy X",
                    "C'est un autre jeu, pas Final Fantasy X",
                    "Das ist ein anderes Spiel, nicht Final Fantasy X",
                    "È un altro gioco, non Final Fantasy X",
                    "Es otro juego, no Final Fantasy X",
                ]);
                let then = self.pick([
                    "Choose a European or Japanese Final Fantasy X disc.",
                    "Choisissez un disque européen ou japonais de Final Fantasy X.",
                    "Wählen Sie eine europäische oder japanische Final-Fantasy-X-Disc.",
                    "Scegli un disco europeo o giapponese di Final Fantasy X.",
                    "Elige un disco europeo o japonés de Final Fantasy X.",
                ]);
                format!("{text}{found}. {then}")
            }
            Problem::American => self.pick([
                "American version: not supported. Use a European or Japanese disc.",
                "Version américaine : non prise en charge. Utilisez un disque européen ou japonais.",
                "Amerikanische Version: wird nicht unterstützt. Verwenden Sie eine europäische oder japanische Disc.",
                "Versione americana: non supportata. Usa un disco europeo o giapponese.",
                "Versión americana: no es compatible. Usa un disco europeo o japonés.",
            ]).into(),
            Problem::International => self.pick([
                "International version: not supported (its voices are in English). For Japanese voices, use the original Japanese disc.",
                "Version International : non prise en charge (ses voix sont en anglais). Pour les voix japonaises, utilisez le disque japonais d'origine.",
                "International-Version: wird nicht unterstützt (ihre Stimmen sind englisch). Für japanische Stimmen braucht es die japanische Originaldisc.",
                "Versione International: non supportata (le voci sono in inglese). Per le voci giapponesi usa il disco giapponese originale.",
                "Versión International: no es compatible (sus voces están en inglés). Para las voces japonesas, usa el disco japonés original.",
            ]).into(),
            Problem::Damaged => self.pick([
                "This looks like Final Fantasy X, but its contents are damaged or modified. Dump your disc again.",
                "Cela ressemble à Final Fantasy X, mais le contenu est abîmé ou modifié. Relisez votre disque.",
                "Das sieht nach Final Fantasy X aus, aber der Inhalt ist beschädigt oder verändert. Lesen Sie Ihre Disc neu ein.",
                "Sembra Final Fantasy X, ma il contenuto è danneggiato o modificato. Rileggi il tuo disco.",
                "Parece Final Fantasy X, pero su contenido está dañado o modificado. Vuelve a volcar tu disco.",
            ]).into(),
            Problem::SplitJapanese => self.pick([
                "The Japanese disc is split into parts. Join them into a single .iso file first.",
                "Le disque japonais est coupé en morceaux. Réunissez-les d'abord en un seul fichier .iso.",
                "Die japanische Disc ist in Teile zerlegt. Fügen Sie sie zuerst zu einer .iso-Datei zusammen.",
                "Il disco giapponese è diviso in parti. Prima uniscile in un unico file .iso.",
                "El disco japonés está dividido en partes. Únelas primero en un solo archivo .iso.",
            ]).into(),
        }
    }

    pub fn failure(self, f: &Failure) -> String {
        match f {
            Failure::Cancelled => self.stopped().into(),
            Failure::NotWritable(detail) => format!("{} ({detail})", self.not_writable()),
            Failure::NoSpace(need, free) => {
                let (need, free) = (self.size(*need), self.size(*free));
                match self {
                    Ui::En => format!("Not enough disk space: {need} needed, {free} free. Free some space or choose another folder."),
                    Ui::Fr => format!("Espace disque insuffisant : {need} nécessaires, {free} libres. Libérez de la place ou choisissez un autre dossier."),
                    Ui::De => format!("Nicht genug Speicherplatz: {need} benötigt, {free} frei. Schaffen Sie Platz oder wählen Sie einen anderen Ordner."),
                    Ui::It => format!("Spazio insufficiente: servono {need}, liberi {free}. Libera spazio o scegli un'altra cartella."),
                    Ui::Es => format!("No hay espacio suficiente: se necesitan {need}, quedan {free}. Libera espacio o elige otra carpeta."),
                }
            }
            Failure::Read(detail) => format!("{} ({detail})", self.pick([
                "Reading the disc image failed: it seems damaged. Dump your disc again.",
                "La lecture de l'image a échoué : elle semble abîmée. Relisez votre disque.",
                "Das Abbild konnte nicht gelesen werden: Es scheint beschädigt zu sein. Lesen Sie Ihre Disc neu ein.",
                "Lettura dell'immagine non riuscita: sembra danneggiata. Rileggi il tuo disco.",
                "No se ha podido leer la imagen: parece dañada. Vuelve a volcar tu disco.",
            ])),
            Failure::Verify(detail) => format!("{} ({detail})", self.pick([
                "The written file did not pass the check and was discarded. Try again.",
                "Le fichier écrit n'a pas passé la vérification et a été écarté. Réessayez.",
                "Die geschriebene Datei hat die Prüfung nicht bestanden und wurde verworfen. Versuchen Sie es erneut.",
                "Il file scritto non ha superato il controllo ed è stato scartato. Riprova.",
                "El archivo escrito no ha superado la comprobación y se ha descartado. Inténtalo de nuevo.",
            ])),
            Failure::Replace(detail) => format!("{} ({detail})", self.pick([
                "The old file could not be replaced. Close the game, then try again.",
                "Impossible de remplacer l'ancien fichier. Fermez le jeu, puis réessayez.",
                "Die alte Datei konnte nicht ersetzt werden. Beenden Sie das Spiel und versuchen Sie es erneut.",
                "Impossibile sostituire il vecchio file. Chiudi il gioco e riprova.",
                "No se ha podido sustituir el archivo anterior. Cierra el juego y vuelve a intentarlo.",
            ])),
        }
    }

    pub fn step(self, step: Step, kind: Kind) -> &'static str {
        self.pick(match (step, kind) {
            (Step::Extracting, Kind::European(_)) => ["Copying the texts", "Copie des textes", "Texte werden kopiert", "Copia dei testi", "Copiando los textos"],
            (Step::Extracting, Kind::Japanese) => ["Copying the voices", "Copie des voix", "Stimmen werden kopiert", "Copia delle voci", "Copiando las voces"],
            (Step::Saving, _) => ["Saving to the drive", "Enregistrement sur le disque", "Wird auf das Laufwerk geschrieben", "Salvataggio su disco", "Guardando en la unidad"],
            (Step::Checking, _) => ["Checking the result", "Vérification du résultat", "Ergebnis wird geprüft", "Controllo del risultato", "Comprobando el resultado"],
        })
    }

    pub fn disc_of(self, n: usize, total: usize) -> String {
        match self {
            Ui::En => format!("Disc {n} of {total}"),
            Ui::Fr => format!("Disque {n} sur {total}"),
            Ui::De => format!("Disc {n} von {total}"),
            Ui::It => format!("Disco {n} di {total}"),
            Ui::Es => format!("Disco {n} de {total}"),
        }
    }

    pub fn time_left(self, seconds: u64) -> String {
        let t = if seconds >= 60 { format!("{} min {:02} s", seconds / 60, seconds % 60) } else { format!("{seconds} s") };
        match self {
            Ui::En => format!("{t} left"),
            Ui::Fr => format!("reste {t}"),
            Ui::De => format!("noch {t}"),
            Ui::It => format!("{t} rimanenti"),
            Ui::Es => format!("quedan {t}"),
        }
    }
}
