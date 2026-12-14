//! La table des codes d'état de l'imprimante (code -> raison IPP, classe et texte) et le choix de la langue. Miroir de `src/states.c`,
//! entrée pour entrée, texte pour texte (`cargo xtask differentiel states` compare les 100 000 codes, la table entière et le produit
//! des valeurs de langue). Fonctions PURES : rien n'est lu dans l'environnement (les valeurs de `LC_ALL`, `LC_MESSAGES` et `LANG` sont
//! des ARGUMENTS), rien n'est écrit.
//!
//! Les FAITS (quels codes, quelle raison) viennent de la table du filtre HP `rastertozjs` (extraite pour l'interopérabilité) ; les
//! TEXTES sont les nôtres, en français et en anglais. Un texte décrit l'action à faire sans citer un bouton que personne n'a vérifié
//! sur la M12w (jamais « Go »). Rien de ce que l'imprimante envoie (`DISPLAY`, `NAME`) n'entre dans ces textes : la clé est le CODE,
//! le texte est une constante.
//!
//! La raison est la clé IPP SANS le suffixe `-error` (`media-needed`...) : l'enregistreur (`crate::journal`) ajoute le suffixe et
//! n'accepte que `[a-z-]`, d'où la forme figée de ces chaînes.
//!
//! Types : le C rend des `const char *` (NULL = absent) ; ici ce sont des `Option<&'static str>`. `known` devient `connu: bool`.

use crate::jusqu_au_nul;
use crate::ustatus::EnLigne;

/// Ce que le code demande à l'appelant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classe {
    /// Prêt, ou ignoré : rien à afficher en erreur.
    Info,
    /// L'imprimante attend une intervention : on affiche, on attend dans la borne.
    Recuperable,
    /// Rien à attendre : échec immédiat.
    Fatale,
}

impl Classe {
    /// Le numéro du C (`m12w_state_class`) : 0 à 2. Sert au différentiel.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Info => 0,
            Self::Recuperable => 1,
            Self::Fatale => 2,
        }
    }
}

/// La langue des textes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Langue {
    En,
    Fr,
}

impl Langue {
    /// Le numéro du C (`m12w_lang`) : 0 pour l'anglais, 1 pour le français.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::En => 0,
            Self::Fr => 1,
        }
    }
}

/// Le résultat de [`consulter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Etat {
    /// `media-needed`, `media-empty`, `cover-open`, `toner-empty`, `media-jam`, `connecting-to-device`, `other` ; `None` pour « prêt »
    /// et pour « ignoré ».
    pub raison: Option<&'static str>,
    pub classe: Classe,
    /// Constante UTF-8 sans contrôle ; `None` si l'état est ignoré (`connu == false` et `raison == None`).
    pub texte: Option<&'static str>,
    /// `true` : le code est dans la table ; `false` : il vient d'une règle de famille ou du fourre-tout.
    pub connu: bool,
    /// Le code demandé, rendu tel quel : si `connu == false` et `raison.is_some()`, l'APPELANT écrit « texte (code N) ».
    pub code: u32,
}

/// Une ligne de la table : plage de codes (bornes comprises), raison, classe, textes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entree {
    /// `lo == hi` : un seul code.
    pub lo: u32,
    pub hi: u32,
    pub raison: Option<&'static str>,
    pub classe: Classe,
    pub texte_fr: &'static str,
    pub texte_en: &'static str,
}

const fn entree(
    lo: u32,
    hi: u32,
    raison: Option<&'static str>,
    classe: Classe,
    texte_fr: &'static str,
    texte_en: &'static str,
) -> Entree {
    Entree {
        lo,
        hi,
        raison,
        classe,
        texte_fr,
        texte_en,
    }
}

const PRET_FR: &str = "Imprimante prête";
const PRET_EN: &str = "Printer ready";
const MANUEL_FR: &str = "Recto-verso manuel : retournez la pile imprimée et rechargez-la dans le bac d'alimentation manuelle.";
const MANUEL_EN: &str =
    "Manual duplex: flip the printed stack and load it again in the manual feed tray.";
const BOURRAGE_ENTREE_FR: &str = "Bourrage papier à l'entrée : retirez la feuille coincée.";
const BOURRAGE_ENTREE_EN: &str = "Paper jam at the input: remove the jammed sheet.";
const BOURRAGE_SORTIE_FR: &str = "Bourrage papier à la sortie : retirez la feuille coincée.";
const BOURRAGE_SORTIE_EN: &str = "Paper jam at the output: remove the jammed sheet.";
const INTERNE_FR: &str = "Erreur interne de l'imprimante : éteignez-la puis rallumez-la.";
const INTERNE_EN: &str = "Internal printer error: turn it off, then on again.";

/// La table, triée par plages, sans recouvrement (le banc le vérifie), recherche linéaire : 19 lignes, un hachage n'apporterait rien.
static TABLE: [Entree; 19] = [
    // prêt : aucune raison
    entree(10001, 10001, None, Classe::Info, PRET_FR, PRET_EN),
    entree(10003, 10003, None, Classe::Info, PRET_FR, PRET_EN),
    entree(10023, 10023, None, Classe::Info, PRET_FR, PRET_EN),
    // capot
    entree(
        40021,
        40021,
        Some("cover-open"),
        Classe::Recuperable,
        "Le capot de l'imprimante est ouvert : refermez-le.",
        "The printer cover is open: close it.",
    ),
    // four et moteur (TRM 40050 à 40072) : rien à attendre
    entree(
        40050,
        40072,
        Some("other"),
        Classe::Fatale,
        "Défaut matériel de l'imprimante (fusion ou moteur) : éteignez-la puis rallumez-la.",
        "Printer hardware fault (fuser or engine): turn it off, then on again.",
    ),
    // recto-verso manuel : l'imprimante annonce elle-même qu'elle attend la pile retournée
    entree(
        40120,
        40121,
        Some("media-needed"),
        Classe::Recuperable,
        MANUEL_FR,
        MANUEL_EN,
    ),
    entree(
        40131,
        40131,
        Some("media-needed"),
        Classe::Recuperable,
        MANUEL_FR,
        MANUEL_EN,
    ),
    entree(
        40600,
        40600,
        Some("toner-empty"),
        Classe::Recuperable,
        "Cartouche de toner absente ou à remplacer : vérifiez la cartouche.",
        "Toner cartridge missing or needs replacing: check the cartridge.",
    ),
    // plus de papier
    entree(
        41002,
        41004,
        Some("media-empty"),
        Classe::Recuperable,
        "Plus de papier : chargez du papier dans le bac.",
        "Out of paper: load paper in the tray.",
    ),
    // alimentation manuelle : x = bac (1 = manuel), yy = taille ; HP couvre tout 411yy
    entree(
        41100,
        41199,
        Some("media-needed"),
        Classe::Recuperable,
        "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la.",
        "The printer is waiting for a sheet in the manual feed tray: load one.",
    ),
    // bourrages : 42000/2/4 à l'entrée, 42001/3 à la sortie, 42005 porte
    entree(
        42000,
        42000,
        Some("media-jam"),
        Classe::Recuperable,
        BOURRAGE_ENTREE_FR,
        BOURRAGE_ENTREE_EN,
    ),
    entree(
        42001,
        42001,
        Some("media-jam"),
        Classe::Recuperable,
        BOURRAGE_SORTIE_FR,
        BOURRAGE_SORTIE_EN,
    ),
    entree(
        42002,
        42002,
        Some("media-jam"),
        Classe::Recuperable,
        BOURRAGE_ENTREE_FR,
        BOURRAGE_ENTREE_EN,
    ),
    entree(
        42003,
        42003,
        Some("media-jam"),
        Classe::Recuperable,
        BOURRAGE_SORTIE_FR,
        BOURRAGE_SORTIE_EN,
    ),
    entree(
        42004,
        42004,
        Some("media-jam"),
        Classe::Recuperable,
        BOURRAGE_ENTREE_FR,
        BOURRAGE_ENTREE_EN,
    ),
    entree(
        42005,
        42005,
        Some("cover-open"),
        Classe::Recuperable,
        "Une porte de l'imprimante est ouverte : refermez-la.",
        "A printer door is open: close it.",
    ),
    // moteur, balayeur, communication interne
    entree(
        50003,
        50003,
        Some("connecting-to-device"),
        Classe::Fatale,
        INTERNE_FR,
        INTERNE_EN,
    ),
    entree(
        50005,
        50005,
        Some("connecting-to-device"),
        Classe::Fatale,
        INTERNE_FR,
        INTERNE_EN,
    ),
    entree(
        50007,
        50007,
        Some("connecting-to-device"),
        Classe::Fatale,
        INTERNE_FR,
        INTERNE_EN,
    ),
];

/// La table elle-même, en lecture seule, triée par `lo` et sans recouvrement.
#[must_use]
pub fn table() -> &'static [Entree] {
    &TABLE
}

// Règles de famille et fourre-tout : un code que la table ne connaît pas ne passe jamais en silence.
const FAMILLE_41_FR: &str = "L'imprimante attend du papier : vérifiez le bac d'alimentation.";
const FAMILLE_41_EN: &str = "The printer is waiting for paper: check the paper tray.";
const FAMILLE_40_FR: &str =
    "L'imprimante signale une erreur qui demande une intervention : éteignez-la puis rallumez-la.";
const FAMILLE_40_EN: &str =
    "The printer reports an error that needs attention: turn it off, then on again.";
const FAMILLE_50_FR: &str = "Défaut matériel de l'imprimante : éteignez-la puis rallumez-la.";
const FAMILLE_50_EN: &str = "Printer hardware fault: turn it off, then on again.";
const HORS_LIGNE_FR: &str = "Imprimante hors ligne";
const HORS_LIGNE_EN: &str = "Printer offline";

const fn etat(
    code: u32,
    raison: Option<&'static str>,
    classe: Classe,
    texte: Option<&'static str>,
    connu: bool,
) -> Etat {
    Etat {
        raison,
        classe,
        texte,
        connu,
        code,
    }
}

/// Ce que devient un code :
///
/// 1. dans la table : l'entrée, quel que soit `en_ligne` ;
/// 2. sinon, `ONLINE=TRUE` : classe [`Classe::Info`], `connu = false`, aucune raison (l'appelant écrira une ligne `DEBUG:`) ;
/// 3. sinon (`ONLINE=FALSE` ou inconnu), par famille : 41xxx -> `media-needed` récupérable ; 40xxx et 50xxx -> `other` fatale ;
/// 4. sinon `ONLINE=FALSE` -> `other` récupérable (« imprimante hors ligne ») ; `ONLINE` inconnu -> `Info`, `connu = false`.
///
/// 10209 (le repos de la M12w, `ONLINE=TRUE`) n'est PAS dans la table : il passe par la règle 2, faute de preuve de ce qu'il dit.
#[must_use]
pub fn consulter(code: u32, en_ligne: EnLigne, langue: Langue) -> Etat {
    let fr = langue == Langue::Fr;
    let choisir =
        |texte_fr: &'static str, texte_en: &'static str| if fr { texte_fr } else { texte_en };

    for e in &TABLE {
        if code < e.lo {
            break; // trié : plus rien en dessous
        }
        if code <= e.hi {
            return etat(
                code,
                e.raison,
                e.classe,
                Some(choisir(e.texte_fr, e.texte_en)),
                true,
            );
        }
    }

    // Imprimante en ligne et code inconnu : rien de fabriqué. Un FATAL qui ferait sortir le filtre en erreur sur un code que personne
    // n'a mesuré, alors que l'imprimante se dit en ligne, serait pire que l'ignorer (l'appelant écrit un DEBUG:).
    if en_ligne == EnLigne::Vrai {
        return etat(code, None, Classe::Info, None, false);
    }

    match code / 1000 {
        41 => {
            return etat(
                code,
                Some("media-needed"),
                Classe::Recuperable,
                Some(choisir(FAMILLE_41_FR, FAMILLE_41_EN)),
                false,
            );
        }
        40 => {
            return etat(
                code,
                Some("other"),
                Classe::Fatale,
                Some(choisir(FAMILLE_40_FR, FAMILLE_40_EN)),
                false,
            );
        }
        50 => {
            return etat(
                code,
                Some("other"),
                Classe::Fatale,
                Some(choisir(FAMILLE_50_FR, FAMILLE_50_EN)),
                false,
            );
        }
        _ => {}
    }

    if en_ligne == EnLigne::Faux {
        return etat(
            code,
            Some("other"),
            Classe::Recuperable,
            Some(choisir(HORS_LIGNE_FR, HORS_LIGNE_EN)),
            false,
        );
    }
    etat(code, None, Classe::Info, None, false) // ONLINE absent : on ne sait pas qu'elle est hors ligne
}

/// « fr » seul ou suivi d'un séparateur de locale (`_ . @ -`) : « frr_DE » ou « fro » ne sont pas du français.
fn est_francais(valeur: &[u8]) -> bool {
    match valeur.strip_prefix(b"fr") {
        Some(reste) => matches!(reste.first(), None | Some(b'_' | b'.' | b'@' | b'-')),
        None => false,
    }
}

/// La langue d'après les valeurs de `LC_ALL`, `LC_MESSAGES` et `LANG` (`None` = variable absente) : la PREMIÈRE NON VIDE décide ;
/// « fr », « `fr_FR.UTF-8` », « `fr_CA` », « fr@euro »... -> français ; tout le reste (en, C, POSIX, inconnue) et « aucune variable »
/// -> anglais. C'est la règle POSIX : `LC_ALL=C` l'emporte sur `LANG=fr_FR`.
///
/// Une valeur est une chaîne C : un NUL la coupe (`crate::jusqu_au_nul`), donc une valeur qui COMMENCE par un NUL est vide.
#[must_use]
pub fn choisir_langue(
    lc_all: Option<&[u8]>,
    lc_messages: Option<&[u8]>,
    lang: Option<&[u8]>,
) -> Langue {
    for valeur in [lc_all, lc_messages, lang].into_iter().flatten() {
        let valeur = jusqu_au_nul(valeur);
        if !valeur.is_empty() {
            return if est_francais(valeur) {
                Langue::Fr
            } else {
                Langue::En
            };
        }
    }
    Langue::En
}

#[cfg(test)]
mod tests {
    use super::*;

    type Essai = Result<(), String>;

    const INC: EnLigne = EnLigne::Inconnu;
    const VRAI: EnLigne = EnLigne::Vrai;
    const FAUX: EnLigne = EnLigne::Faux;
    const INFO: Classe = Classe::Info;
    const REC: Classe = Classe::Recuperable;
    const FATAL: Classe = Classe::Fatale;

    /// Un état attendu (raison, classe, connu), dans les deux langues.
    fn attend(
        code: u32,
        en_ligne: EnLigne,
        raison: Option<&str>,
        classe: Classe,
        connu: bool,
    ) -> Essai {
        for langue in [Langue::En, Langue::Fr] {
            let s = consulter(code, en_ligne, langue);
            if s.raison != raison || s.classe != classe || s.connu != connu || s.code != code {
                return Err(format!(
                    "code {code} en_ligne={en_ligne:?} {langue:?} : {s:?}, attendu {raison:?} {classe:?} connu={connu}"
                ));
            }
        }
        Ok(())
    }

    // ---- test_states.c : table_facts ----
    #[test]
    fn les_faits_de_la_table() -> Essai {
        for en_ligne in [INC, VRAI, FAUX] {
            // prêt : aucune raison
            for code in [10001, 10003, 10023] {
                attend(code, en_ligne, None, INFO, true)?;
            }
            attend(40021, en_ligne, Some("cover-open"), REC, true)?;
            for code in [40120, 40121, 40131] {
                attend(code, en_ligne, Some("media-needed"), REC, true)?; // recto-verso manuel
            }
            attend(40600, en_ligne, Some("toner-empty"), REC, true)?;
            for code in 41100..=41199 {
                attend(code, en_ligne, Some("media-needed"), REC, true)?;
            }
            for code in 41002..=41004 {
                attend(code, en_ligne, Some("media-empty"), REC, true)?;
            }
            for code in 42000..=42004 {
                attend(code, en_ligne, Some("media-jam"), REC, true)?; // 42000/2/4 entrée, 42001/3 sortie : même raison
            }
            attend(42005, en_ligne, Some("cover-open"), REC, true)?;
            for code in [50003, 50005, 50007] {
                attend(code, en_ligne, Some("connecting-to-device"), FATAL, true)?;
            }
            for code in 40050..=40072 {
                attend(code, en_ligne, Some("other"), FATAL, true)?; // four et moteur de la TRM
            }
        }
        Ok(())
    }

    // ---- test_states.c : range_bounds ----
    #[test]
    fn les_bornes_des_plages() -> Essai {
        let ni = Some("media-needed");
        // 41100 à 41199 : alimentation manuelle ; autour, la règle de famille 41xxx (connu = false)
        attend(41099, FAUX, ni, REC, false)?;
        attend(41100, FAUX, ni, REC, true)?;
        attend(41199, FAUX, ni, REC, true)?;
        attend(41200, FAUX, ni, REC, false)?;
        // 41002 à 41004 : plus de papier ; 41001 et 41005 retombent sur la famille 41xxx
        attend(41001, FAUX, ni, REC, false)?;
        for code in 41002..=41004 {
            attend(code, FAUX, Some("media-empty"), REC, true)?;
        }
        attend(41005, FAUX, ni, REC, false)?;
        attend(41000, FAUX, ni, REC, false)?;
        attend(41999, FAUX, ni, REC, false)?;
        // 40050 à 40072 : four / moteur, définitifs ; 40049 et 40073 sont des 40xxx inconnus, définitifs aussi
        let autre = Some("other");
        attend(40049, FAUX, autre, FATAL, false)?;
        attend(40050, FAUX, autre, FATAL, true)?;
        attend(40072, FAUX, autre, FATAL, true)?;
        attend(40073, FAUX, autre, FATAL, false)?;
        // codes isolés : leurs voisins ne sont pas dans la table
        for code in [
            40020, 40022, 40119, 40122, 40130, 40132, 40599, 40601, 40000, 40999,
        ] {
            attend(code, FAUX, autre, FATAL, false)?;
        }
        attend(39999, FAUX, autre, REC, false)?; // hors famille : le fourre-tout
        for code in [50002, 50004, 50006, 50008, 50000, 50999] {
            attend(code, FAUX, autre, FATAL, false)?;
        }
        attend(51000, FAUX, autre, REC, false)?;
        attend(49999, FAUX, autre, REC, false)
        // 42xxx : pas de règle de famille (seuls 42000-42005 sont dans la table) ; 42006 retombe sur le fourre-tout (voir le suivant)
    }

    // ---- test_states.c : fallback ----
    #[test]
    fn le_fourre_tout() -> Essai {
        let autre = Some("other");
        // le repos de la M12w : 10209, ONLINE=TRUE : pas mappé « prêt » (non prouvé), il tombe dans le fourre-tout ignoré
        attend(10209, VRAI, None, INFO, false)?;
        assert_eq!(consulter(10209, VRAI, Langue::Fr).texte, None); // rien à écrire : l'appelant n'écrit qu'un DEBUG:
        // code inconnu : ONLINE=FALSE -> « hors ligne » récupérable ; ONLINE=TRUE -> ignoré ; ONLINE inconnu -> rien de fabriqué
        attend(10209, FAUX, autre, REC, false)?;
        attend(10209, INC, None, INFO, false)?;
        attend(30016, FAUX, autre, REC, false)?;
        attend(30016, VRAI, None, INFO, false)?;
        attend(35000, FAUX, autre, REC, false)?;
        attend(0, FAUX, autre, REC, false)?;
        attend(0, VRAI, None, INFO, false)?;
        attend(99999, FAUX, autre, REC, false)?;
        for code in [42006, 10000, 10002, 10004, 10022, 10024] {
            attend(code, FAUX, autre, REC, false)?;
        }
        // imprimante en ligne : AUCUNE règle de famille ne s'applique, un code inconnu n'abat pas le travail
        for code in [40022, 50004, 41200, 41001] {
            attend(code, VRAI, None, INFO, false)?;
        }
        // ... ONLINE inconnu : les familles s'appliquent (rien ne dit qu'elle va bien), pas le « hors ligne » générique
        attend(41200, INC, Some("media-needed"), REC, false)?;
        attend(40022, INC, autre, FATAL, false)?;
        attend(50004, INC, autre, FATAL, false)?;
        attend(42006, INC, None, INFO, false)?;

        // texte du fourre-tout : constant, sans le code (l'appelant l'ajoute), et le code est rendu
        let fr = consulter(12345, FAUX, Langue::Fr);
        let texte = fr.texte.ok_or("pas de texte")?;
        assert!(texte.contains("hors ligne"));
        assert!(!texte.contains('(') && !texte.contains("12345"));
        assert_eq!(fr.code, 12345);
        assert!(
            consulter(12345, FAUX, Langue::En)
                .texte
                .ok_or("pas de texte")?
                .contains("offline")
        );
        Ok(())
    }

    /// Rejoue la table par une écriture indépendante (listes explicites, autre forme que le tableau) : (raison, classe, connu).
    fn oracle(c: u32, en_ligne: EnLigne) -> (Option<&'static str>, Classe, bool) {
        if matches!(c, 10001 | 10003 | 10023) {
            (None, INFO, true)
        } else if matches!(c, 40021 | 42005) {
            (Some("cover-open"), REC, true)
        } else if (40050..=40072).contains(&c) {
            (Some("other"), FATAL, true)
        } else if matches!(c, 40120 | 40121 | 40131) {
            (Some("media-needed"), REC, true)
        } else if c == 40600 {
            (Some("toner-empty"), REC, true)
        } else if (41002..=41004).contains(&c) {
            (Some("media-empty"), REC, true)
        } else if (41100..=41199).contains(&c) {
            (Some("media-needed"), REC, true)
        } else if (42000..=42004).contains(&c) {
            (Some("media-jam"), REC, true)
        } else if matches!(c, 50003 | 50005 | 50007) {
            (Some("connecting-to-device"), FATAL, true)
        } else if en_ligne == VRAI {
            (None, INFO, false)
        } else if c / 1000 == 41 {
            (Some("media-needed"), REC, false)
        } else if c / 1000 == 40 || c / 1000 == 50 {
            (Some("other"), FATAL, false)
        } else if en_ligne == FAUX {
            (Some("other"), REC, false)
        } else {
            (None, INFO, false)
        }
    }

    fn texte_propre(t: Option<&str>) -> bool {
        t.is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b >= 0x20 && b != 0x7f))
    }

    // ---- test_states.c : sweep ----
    #[test]
    fn le_balayage_de_tous_les_codes() {
        let mut mauvais = 0u64;
        let mut avec_texte = 0u64;
        let supplementaires = [100_000u32, 123_456, u32::MAX, 2_147_483_648];
        for c in (0..100_000u32).chain(supplementaires) {
            for en_ligne in [INC, VRAI, FAUX] {
                let (raison, classe, connu) = oracle(c, en_ligne);
                for langue in [Langue::En, Langue::Fr] {
                    let s = consulter(c, en_ligne, langue);
                    if s.raison != raison || s.classe != classe || s.connu != connu || s.code != c {
                        mauvais += 1;
                    }
                    // un texte pour tout ce qui s'affiche ; aucun pour ce qui est ignoré
                    let affiche = raison.is_some() || connu;
                    if affiche != s.texte.is_some() {
                        mauvais += 1;
                    }
                    if affiche {
                        avec_texte += 1;
                        if !texte_propre(s.texte) {
                            mauvais += 1;
                        }
                    }
                    if s.raison.is_none() && s.classe != INFO {
                        mauvais += 1; // pas de raison : jamais une erreur
                    }
                    if s.raison.is_some() && s.classe == INFO {
                        mauvais += 1; // une raison est toujours une attente ou un échec
                    }
                }
            }
        }
        assert_eq!(mauvais, 0);
        assert!(avec_texte > 0);
    }

    fn mentionne_un_bouton(t: &str) -> bool {
        // Ni « Go », ni bouton, ni « appuyez » : le guide M11-M13 ne parle d'aucun bouton Go (décision de conception).
        const MAUVAIS: [&str; 11] = [
            "Go ", " Go", "GO ", "bouton", "button", "Bouton", "Button", "appuy", "press", "Press",
            "Appuy",
        ];
        MAUVAIS.iter().any(|m| t.contains(m)) || t.ends_with("Go")
    }

    fn raison_bien_formee(r: &str) -> bool {
        !r.is_empty()
            && r.len() <= 32
            && r.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            && !r.starts_with('-')
            && !r.ends_with('-')
            && !r.contains("--")
    }

    // ---- test_states.c : table_invariants ----
    #[test]
    fn les_invariants_de_la_table() -> Essai {
        let t = table();
        assert_eq!(t.len(), 19); // la table HP : 3 prêts, 40021, four/moteur, 2 plages 401xx, 40600, 41002-4, 41100-99, 6 bourrages/porte, 3 moteur
        assert!(std::ptr::eq(table().as_ptr(), t.as_ptr()));
        let raisons = [
            "media-needed",
            "media-empty",
            "cover-open",
            "toner-empty",
            "media-jam",
            "connecting-to-device",
            "other",
        ];
        let mut vues = [false; 7];
        for (i, e) in t.iter().enumerate() {
            assert!(e.lo <= e.hi);
            if let Some(suivante) = t.get(i + 1) {
                assert!(
                    e.hi < suivante.lo,
                    "{e:?} : trié, sans recouvrement ni contiguïté"
                );
            }
            for texte in [e.texte_fr, e.texte_en] {
                assert!(texte_propre(Some(texte)));
                assert!(!mentionne_un_bouton(texte), "{texte}");
                assert!(
                    texte.chars().count() < 160,
                    "une ligne INFO: reste lisible : {texte}"
                );
            }
            assert_ne!(e.texte_fr, e.texte_en); // les deux langues existent vraiment
            match e.raison {
                None => assert_eq!(e.classe, INFO),
                Some(r) => {
                    assert_ne!(e.classe, INFO);
                    assert!(raison_bien_formee(r));
                    assert!(
                        !r.ends_with("-error"),
                        "le suffixe est posé par l'enregistreur"
                    );
                    let k = raisons
                        .iter()
                        .position(|x| *x == r)
                        .ok_or("raison hors contrat")?;
                    *vues.get_mut(k).ok_or("indice")? = true;
                }
            }
        }
        assert!(
            vues.iter().all(|v| *v),
            "chaque raison du contrat est portée par au moins une ligne"
        );
        // les textes de règles de famille et du fourre-tout, vus par `consulter` : les deux langues, propres, sans bouton
        for code in [41200, 40022, 50004, 12345] {
            let fr = consulter(code, FAUX, Langue::Fr);
            let en = consulter(code, FAUX, Langue::En);
            assert!(texte_propre(fr.texte) && texte_propre(en.texte));
            assert_ne!(fr.texte, en.texte);
            assert!(
                !mentionne_un_bouton(fr.texte.ok_or("texte")?)
                    && !mentionne_un_bouton(en.texte.ok_or("texte")?)
            );
            assert!(raison_bien_formee(fr.raison.ok_or("raison")?));
        }
        Ok(())
    }

    // ---- test_states.c : texts_follow_the_language ----
    #[test]
    fn les_textes_suivent_la_langue() -> Essai {
        let fr = consulter(41102, FAUX, Langue::Fr).texte.ok_or("texte")?;
        let en = consulter(41102, FAUX, Langue::En).texte.ok_or("texte")?;
        assert!(fr.contains("bac d'alimentation manuelle"));
        assert!(en.contains("manual feed tray"));
        // un français avec accents, en UTF-8 (un `&str` Rust l'est par construction)
        assert!(
            consulter(42000, FAUX, Langue::Fr)
                .texte
                .ok_or("texte")?
                .contains("à l'entrée")
        );
        // la table ne renvoie jamais le texte de l'imprimante : le même code donne le même texte, quelle que soit la trame
        assert_eq!(
            consulter(41102, FAUX, Langue::Fr).texte,
            consulter(41102, VRAI, Langue::Fr).texte
        );
        Ok(())
    }

    fn langue(lc_all: Option<&str>, lc_messages: Option<&str>, lang: Option<&str>) -> Langue {
        choisir_langue(
            lc_all.map(str::as_bytes),
            lc_messages.map(str::as_bytes),
            lang.map(str::as_bytes),
        )
    }

    // ---- test_states.c : language_matrix ----
    #[test]
    fn la_matrice_de_langue() {
        let (en, fr) = (Langue::En, Langue::Fr);
        // aucune variable, ou toutes vides : anglais
        assert_eq!(langue(None, None, None), en);
        assert_eq!(langue(Some(""), Some(""), Some("")), en);
        assert_eq!(langue(Some(""), None, Some("")), en);
        // la première NON VIDE décide : LC_ALL, puis LC_MESSAGES, puis LANG
        assert_eq!(langue(Some("fr_FR.UTF-8"), None, None), fr);
        assert_eq!(langue(Some(""), Some("fr_FR.UTF-8"), None), fr);
        assert_eq!(langue(Some(""), Some(""), Some("fr_FR.UTF-8")), fr);
        assert_eq!(langue(None, None, Some("fr_FR.UTF-8")), fr);
        assert_eq!(
            langue(Some("en_US.UTF-8"), Some("fr_FR"), Some("fr_FR")),
            en
        );
        assert_eq!(langue(Some(""), Some("en_US.UTF-8"), Some("fr_FR")), en);
        assert_eq!(langue(Some("fr_FR"), Some("en_US"), Some("en_US")), fr);
        assert_eq!(langue(Some(""), Some("fr_CA"), Some("en_US")), fr);
        // LC_ALL=C l'emporte sur LANG=fr_FR (POSIX) ; C, POSIX et inconnue : anglais
        assert_eq!(langue(Some("C"), None, Some("fr_FR.UTF-8")), en);
        assert_eq!(langue(Some(""), Some("C"), Some("fr_FR.UTF-8")), en);
        assert_eq!(langue(Some(""), Some(""), Some("C")), en);
        assert_eq!(langue(Some("POSIX"), None, Some("fr")), en);
        for v in ["de_DE.UTF-8", "ja_JP", "xx_YY@zz", "en"] {
            assert_eq!(langue(None, None, Some(v)), en, "{v}");
        }
        // les écritures du français
        for v in [
            "fr",
            "fr_FR",
            "fr_FR.UTF-8",
            "fr_CA.UTF-8",
            "fr_BE",
            "fr.UTF-8",
            "fr@euro",
            "fr-FR",
            "fr_FR@euro",
        ] {
            assert_eq!(langue(None, None, Some(v)), fr, "{v}");
        }
        // ce qui commence par « fr » sans être du français, ou ne suit pas la forme des noms de locale : anglais
        for v in [
            "frr_DE", "fro", "fra", "fr1", "FR", "Fr", "fR", "FR_fr", "f", "r", " fr", "xfr",
            "english", "france", "ffr", "é",
        ] {
            assert_eq!(langue(None, None, Some(v)), en, "{v}");
        }
        assert_eq!(choisir_langue(None, None, Some(b"fr\xff")), en);
        // une valeur énorme ne pose pas de problème (seuls les trois premiers octets sont lus)
        let mut gros = vec![b'a'; 4095];
        assert_eq!(choisir_langue(Some(&gros), None, None), en);
        gros.splice(0..5, *b"fr_FR");
        assert_eq!(choisir_langue(None, None, Some(&gros)), fr); // seuls les trois premiers octets comptent : « fr_ »
    }

    /// Le C lit des chaînes : un NUL coupe la valeur. Une valeur qui COMMENCE par un NUL est vide, la suivante décide.
    #[test]
    fn le_nul_coupe_la_valeur_comme_en_c() {
        assert_eq!(
            choisir_langue(Some(b"\0fr"), None, Some(b"fr_FR")),
            Langue::Fr
        ); // vide -> LANG décide
        assert_eq!(
            choisir_langue(Some(b"\0fr"), Some(b"C"), Some(b"fr_FR")),
            Langue::En
        );
        assert_eq!(choisir_langue(Some(b"fr\0xx"), None, None), Langue::Fr); // « fr » puis fin de chaîne
        assert_eq!(choisir_langue(Some(b"frx\0"), None, None), Langue::En);
        assert_eq!(
            choisir_langue(Some(b"\0"), Some(b"\0"), Some(b"\0")),
            Langue::En
        );
    }
}
