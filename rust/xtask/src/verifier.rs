//! `cargo xtask verifier` : la porte « le PPD commité est le bon ».
//!
//! Plusieurs familles de contrôles, toutes SANS réseau et sans rien exécuter du C :
//!
//! 1. chaque PPD commité (un par modèle : `packaging/m12w-natif.ppd`, `packaging/m11w-natif.ppd`, ... six en tout) et le tableau des modèles
//!    de `packaging/lib-m12w.sh` sont octet pour octet ce que `cargo xtask ppd` régénère depuis `data/options-m12w.txt` (aucune
//!    retouche à la main, aucune donnée modifiée sans régénération) ;
//! 2. les formats du fichier de données sont ceux de `PAPIERS[]` dans `src/page.c`, lus comme du texte (aucune des deux
//!    listes ne peut bouger sans que l'autre suive) ;
//! 3. chaque PPD commité, relu COMME LE FILTRE LE RELIT (`src/ppdmin.c`), donne les gabarits `*cupsPJL`, les défauts et les choix
//!    attendus, dans les bornes de `src/ppdmin.h` ; la règle `token_ok` du C a toujours la forme que le Rust reproduit ;
//! 4. les constantes de `m12w-core` (codes et textes d'erreur, plafonds du lecteur PPD, taille des messages du journal, plafonds
//!    de page et de ligne raster, table DMPAPER) sont celles du C, lues comme du texte : aucune liste n'existe deux fois sans
//!    qu'une garde les compare (R7) ;
//! 5. les tuiles de tramage de `m12w-core` (`rust/m12w-core/src/tuiles.rs`) sont octet pour octet ce que `cargo xtask tuiles`
//!    régénère depuis `src/halftone_tables.c` (D11 : même schéma que le PPD, aucune seconde copie tapée à la main) ;
//! 6. aucun mot-clé `unsafe` dans le code de `m12w-core` et de `xtask`, et dans `m12w-sys` seulement dans ses fichiers de liaison
//!    (un seul `allow(unsafe_code)` par fichier, `deny` gardé dans son `lib.rs`) : le contrôle MÉCANIQUE qui double les lints
//!    (D10 et D14, voir `unsafe_interdit.rs`) ;
//! 7. la table de lints de `m12w-sys` est celle de l'espace de travail avec ses deux seules différences voulues (D14, voir
//!    `lints.rs`) : une copie qui dérive affaiblirait justement le crate qui a de l'`unsafe`.
//!
//! Chaque écart est une phrase qui dit QUOI diverge, d'où à où. Un écart suffit à sortir en code 1.

use crate::c_source::{self, EntreePapier};
use crate::donnees::{self, Donnees};
use crate::lints;
use crate::modeles;
use crate::ppd;
use crate::ppd_lecture;
use crate::tuiles;
use crate::unsafe_interdit;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Fichier de données, relatif à la racine du dépôt.
pub const FICHIER_DONNEES: &str = "data/options-m12w.txt";
const FICHIER_PAGE_C: &str = "src/page.c";
const FICHIER_PPDMIN_C: &str = "src/ppdmin.c";
const FICHIER_PPDMIN_H: &str = "src/ppdmin.h";
const FICHIER_ERRORS_H: &str = "src/errors.h";
const FICHIER_LOG_H: &str = "src/log.h";
const FICHIER_LOG_C: &str = "src/log.c";
const FICHIER_PAGE_H: &str = "src/page.h";
const FICHIER_RASTER_IN_H: &str = "src/raster_in.h";
const FICHIER_JOB_H: &str = "src/job.h";
const FICHIER_SPOOL_H: &str = "src/spool.h";
const FICHIER_USTATUS_H: &str = "src/ustatus.h";
const FICHIER_PRINTER_H: &str = "src/printer.h";
const FICHIER_PRINTER_C: &str = "src/printer.c";
const FICHIER_TABLES_C: &str = "src/halftone_tables.c";
const FICHIER_TABLES_H: &str = "src/halftone_tables.h";

/// Les textes que le contrôle recoupe.
pub struct Sources<'a> {
    pub donnees: &'a str,
    /// Les PPD commités, dans l'ordre des `famille|` du fichier de données.
    pub ppds: Vec<&'a [u8]>,
    /// `packaging/lib-m12w.sh`, qui porte le tableau des modèles du shell.
    pub lib_sh: &'a str,
    pub page_c: &'a str,
    pub ppdmin_c: &'a str,
    pub ppdmin_h: &'a str,
    pub errors_h: &'a str,
    pub log_h: &'a str,
    pub log_c: &'a str,
    pub page_h: &'a str,
    pub raster_in_h: &'a str,
    pub job_h: &'a str,
    pub spool_h: &'a str,
    pub ustatus_h: &'a str,
    pub printer_h: &'a str,
    pub printer_c: &'a str,
    pub tables_c: &'a str,
    pub tables_h: &'a str,
    /// Le fichier Rust des tuiles, tel que commité.
    pub tuiles_rs: &'a [u8],
}

/// Ligne (numéro et texte) qui contient l'octet `i`.
fn ligne_autour(octets: &[u8], i: usize) -> (usize, String) {
    let avant = octets.get(..i).unwrap_or_default();
    let debut = avant
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |p| p.saturating_add(1));
    let numero = avant
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        .saturating_add(1);
    let depuis = octets.get(debut..).unwrap_or_default();
    let fin = depuis
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(depuis.len());
    let texte = String::from_utf8_lossy(depuis.get(..fin).unwrap_or_default()).into_owned();
    (numero, texte)
}

/// Premier écart entre un fichier régénéré (`attendu`) et celui du dépôt (`trouve`), ou `None` s'ils sont identiques. `commande`
/// est celle qui le régénère, citée dans le message.
fn ecart_regeneration(
    fichier: &str,
    commande: &str,
    attendu: &[u8],
    trouve: &[u8],
) -> Option<String> {
    if attendu == trouve {
        return None;
    }
    let i = attendu
        .iter()
        .zip(trouve.iter())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| attendu.len().min(trouve.len()));
    let (n, ligne_attendue) = ligne_autour(attendu, i);
    let (_, ligne_trouvee) = ligne_autour(trouve, i);
    Some(format!(
        "{fichier} diverge de la régénération à l'octet {i} (ligne {n}) : attendu « {ligne_attendue} », trouvé « {ligne_trouvee} » \
         ({} octets attendus, {} trouvés) ; relancer `{commande}` et commiter le résultat, ou annuler la retouche",
        attendu.len(),
        trouve.len()
    ))
}

/// Premier écart entre le PPD régénéré (`attendu`) et celui du dépôt (`trouve`, lu dans `fichier`).
fn ecart_ppd(fichier: &str, attendu: &[u8], trouve: &[u8]) -> Option<String> {
    ecart_regeneration(fichier, "cargo xtask ppd", attendu, trouve)
}

/// Plus long `*ShortNickName` que `cupstestppd` accepte (en octets, `strlen`) : au-delà il répond « ShortNickName erroné » et
/// rend le code 4. Le PPD de chaque modèle l'écrit `<nom court> (arm64)` ; la v0.3.0 en a livré sept à 32 sans que personne
/// ne rejoue ce contrôle, d'où cette règle (v0.3.1).
const SHORT_NICK_MAX: usize = 31;

/// Les `*ShortNickName` d'un texte de PPD qui dépassent [`SHORT_NICK_MAX`] : `(valeur, longueur)`.
fn short_nicks_trop_longs(ppd: &str) -> Vec<(String, usize)> {
    ppd.lines()
        .filter_map(|l| l.strip_prefix("*ShortNickName: \""))
        .filter_map(|l| l.strip_suffix('"'))
        .filter(|v| v.len() > SHORT_NICK_MAX)
        .map(|v| (v.to_owned(), v.len()))
        .collect()
}

/// Aucun `*ShortNickName` de plus de 31 caractères, ni dans les PPD régénérés (la cause : un nom court des données trop long),
/// ni dans ceux du dépôt (une retouche à la main). Règle de `cupstestppd`, vérifiée ici parce que ce contrôle ne tourne pas dans
/// les portes.
fn controler_noms_courts(attendus: &[(String, String)], trouves: &[&[u8]]) -> Vec<String> {
    let mut constats = Vec::new();
    for (fichier, attendu) in attendus {
        for (valeur, n) in short_nicks_trop_longs(attendu) {
            constats.push(format!(
                "{fichier} : ShortNickName « {valeur} » fait {n} caractères, plus que les {SHORT_NICK_MAX} de cupstestppd ; \
                 raccourcir le nom court de ce modèle dans {FICHIER_DONNEES}"
            ));
        }
    }
    for ((fichier, _), trouve) in attendus.iter().zip(trouves.iter()) {
        if let Ok(texte) = std::str::from_utf8(trouve) {
            for (valeur, n) in short_nicks_trop_longs(texte) {
                constats.push(format!(
                    "{fichier} du dépôt : ShortNickName « {valeur} » fait {n} caractères, plus que les {SHORT_NICK_MAX} de cupstestppd"
                ));
            }
        }
    }
    constats
}

/// Le tableau des modèles de `lib-m12w.sh` contre sa régénération depuis les données.
fn controler_tableau_des_modeles(d: &Donnees, lib_sh: &str) -> Vec<String> {
    let attendu = match modeles::bloc_shell(d).and_then(|b| modeles::remplacer_bloc(lib_sh, &b)) {
        Ok(t) => t,
        Err(e) => return vec![e],
    };
    ecart_regeneration(
        modeles::FICHIER,
        "cargo xtask ppd",
        attendu.as_bytes(),
        lib_sh.as_bytes(),
    )
    .into_iter()
    .collect()
}

/// Le fichier des tuiles du dépôt contre sa régénération depuis `src/halftone_tables.c` (D11).
fn controler_tuiles(s: &Sources<'_>) -> Vec<String> {
    let lues = match c_source::lire_tuiles(s.tables_c, s.tables_h) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    let attendu = match tuiles::generer(&lues) {
        Ok(t) => t,
        Err(e) => return vec![format!("génération des tuiles impossible : {e}")],
    };
    ecart_regeneration(
        tuiles::FICHIER_TUILES,
        "cargo xtask tuiles",
        attendu.as_bytes(),
        s.tuiles_rs,
    )
    .into_iter()
    .collect()
}

/// Formats du fichier de données contre `PAPIERS[]` : mêmes triplets {largeur, hauteur, DMPAPER}, dans les deux sens.
fn controler_papiers(d: &Donnees, page_c: &str) -> Vec<String> {
    let table = match c_source::lire_papiers(page_c) {
        Ok(t) => t,
        Err(e) => return vec![e],
    };
    let mut constats = Vec::new();
    let mut attendu: BTreeSet<EntreePapier> = BTreeSet::new();
    let mut codes: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for p in &d.papiers {
        let droit = (p.largeur, p.hauteur, p.code);
        let tourne = (p.hauteur, p.largeur, p.code_tourne);
        for (largeur, hauteur, code) in [droit, tourne] {
            if code == 0 {
                continue;
            }
            attendu.insert(EntreePapier {
                largeur,
                hauteur,
                code,
            });
            if let Some(autre) = codes.insert((largeur, hauteur), code)
                && autre != code
            {
                constats.push(format!(
                    "{FICHIER_DONNEES} : le format {largeur}x{hauteur} a deux codes DMPAPER ({autre} et {code}) ; \
                     src/page.c n'en lit qu'un"
                ));
            }
        }
    }
    let reel: BTreeSet<EntreePapier> = table.iter().copied().collect();
    if reel.len() != table.len() {
        constats.push(format!(
            "{FICHIER_PAGE_C} : PAPIERS[] a {} entrées mais {} distinctes",
            table.len(),
            reel.len()
        ));
    }
    for e in attendu.difference(&reel) {
        constats.push(format!(
            "format {}x{} -> DMPAPER {} : attendu par {FICHIER_DONNEES}, absent de PAPIERS[] dans {FICHIER_PAGE_C}",
            e.largeur, e.hauteur, e.code
        ));
    }
    for e in reel.difference(&attendu) {
        constats.push(format!(
            "format {}x{} -> DMPAPER {} : présent dans PAPIERS[] de {FICHIER_PAGE_C}, absent de {FICHIER_DONNEES}",
            e.largeur, e.hauteur, e.code
        ));
    }
    constats
}

/// Le PPD commité, relu comme le filtre le relit, recoupé avec les données.
fn controler_lecture_filtre(
    d: &Donnees,
    fichier: &str,
    ppd_texte: &str,
    s: &Sources<'_>,
) -> Vec<String> {
    let mut constats = Vec::new();
    if let Err(e) = c_source::controler_token_ok(s.ppdmin_c) {
        constats.push(e);
    }
    let limites = match c_source::lire_limites(s.ppdmin_h) {
        Ok(l) => l,
        Err(e) => {
            constats.push(e);
            return constats;
        }
    };
    if usize::try_from(limites.nom_max) != Ok(donnees::NOM_MAX.saturating_add(1)) {
        constats.push(format!(
            "{FICHIER_PPDMIN_H} : M12W_PPD_NAME_MAX vaut {} mais le fichier de données plafonne les noms à {} octets (NUL en plus) : \
             relire donnees::NOM_MAX",
            limites.nom_max,
            donnees::NOM_MAX
        ));
    }
    let lues = match ppd_lecture::lire_comme_le_filtre(ppd_texte, &limites) {
        Ok(l) => l,
        Err(problemes) => {
            constats.extend(
                problemes
                    .into_iter()
                    .map(|p| format!("{fichier} lu comme le filtre : {p}")),
            );
            return constats;
        }
    };
    if lues.len() != d.pjl.len() {
        constats.push(format!(
            "{fichier} : le filtre y lit {} option(s) à gabarit PJL, le fichier de données en déclare {}",
            lues.len(),
            d.pjl.len()
        ));
    }
    for o in &lues {
        match d.pjl.iter().find(|p| p.option == o.nom) {
            None => constats.push(format!(
                "{fichier} : *cupsPJL {} absent du fichier de données",
                o.nom
            )),
            Some(p) if p.gabarit != o.gabarit => constats.push(format!(
                "*cupsPJL {} : le filtre lit « {} », le fichier de données dit « {} »",
                o.nom, o.gabarit, p.gabarit
            )),
            Some(_) => {}
        }
        let attendus = donnees::noms_de_choix(d, &o.nom);
        if attendus != o.choix {
            constats.push(format!(
                "*{} : le filtre lit les choix {:?}, le fichier de données en a {:?}",
                o.nom, o.choix, attendus
            ));
        }
        let defaut = d
            .defauts
            .iter()
            .find(|e| e.option == o.nom)
            .map(|e| e.choix.as_str());
        if defaut != Some(o.defaut.as_str()) {
            constats.push(format!(
                "*Default{} : le filtre lit « {} », le fichier de données dit {:?}",
                o.nom, o.defaut, defaut
            ));
        }
    }
    constats
}

/// `src/errors.h` contre `m12w_core::erreurs` : mêmes noms, mêmes valeurs, mêmes textes, même texte pour une valeur inconnue.
fn controler_erreurs(errors_h: &str) -> Vec<String> {
    use m12w_core::erreurs::{MESSAGE_INCONNU, MESSAGE_OK, TOUTES};
    let lues = match c_source::lire_erreurs(errors_h) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    let mut constats = Vec::new();
    let attendus: Vec<(u8, &str, &str)> = TOUTES
        .iter()
        .map(|e| (e.code(), e.nom_c(), e.message()))
        .collect();
    if lues.noms.len() != attendus.len().saturating_add(1) {
        constats.push(format!(
            "{FICHIER_ERRORS_H} déclare {} membres de m12w_err (M12W_OK compris), m12w_core::erreurs en a {}",
            lues.noms.len(),
            attendus.len().saturating_add(1)
        ));
    }
    if lues.noms.first().map(String::as_str) != Some("M12W_OK") {
        constats.push(format!(
            "{FICHIER_ERRORS_H} : le premier membre de m12w_err n'est plus M12W_OK"
        ));
    }
    for (code, nom, message) in &attendus {
        let place = lues.noms.iter().position(|n| n == nom);
        if place != Some(usize::from(*code)) {
            constats.push(format!(
                "{nom} : m12w_core::erreurs lui donne la valeur {code}, {FICHIER_ERRORS_H} la place en position {place:?}"
            ));
        }
        match lues.messages.iter().find(|(n, _)| n == nom) {
            Some((_, texte)) if texte == message => {}
            Some((_, texte)) => constats.push(format!(
                "{nom} : {FICHIER_ERRORS_H} dit « {texte} », m12w_core::erreurs dit « {message} »"
            )),
            None => constats.push(format!(
                "{nom} : pas de `case` dans m12w_strerror ({FICHIER_ERRORS_H}), m12w_core::erreurs dit « {message} »"
            )),
        }
    }
    match lues.messages.iter().find(|(n, _)| n == "M12W_OK") {
        Some((_, texte)) if texte == MESSAGE_OK => {}
        autre => constats.push(format!(
            "M12W_OK : m12w_strerror rend {autre:?}, m12w_core::erreurs::MESSAGE_OK dit « {MESSAGE_OK} »"
        )),
    }
    if lues.inconnu != MESSAGE_INCONNU {
        constats.push(format!(
            "valeur hors table : m12w_strerror rend « {} », m12w_core::erreurs::MESSAGE_INCONNU dit « {MESSAGE_INCONNU} »",
            lues.inconnu
        ));
    }
    if lues.messages.len() != attendus.len().saturating_add(1) {
        constats.push(format!(
            "m12w_strerror a {} `case`, m12w_core::erreurs en attend {}",
            lues.messages.len(),
            attendus.len().saturating_add(1)
        ));
    }
    constats
}

/// `n` en `u64`, saturé (aucune de nos constantes ne s'en approche : un dépassement ferait échouer la comparaison, pas passer).
fn en_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Les plafonds de `m12w-core` contre ceux du C (`src/ppdmin.h`, `src/log.h`, `src/log.c`, `src/page.h`, `src/raster_in.h`).
fn controler_plafonds_du_coeur(s: &Sources<'_>) -> Vec<String> {
    use m12w_core::{journal, page, ppd as lecteur, raster, spool, travail, ustatus};
    let mut constats = Vec::new();
    let mut comparer = |nom: &str, source: &str, c: Result<u64, String>, rust: u64| match c {
        Err(e) => constats.push(e),
        Ok(c) if rust == c => {}
        Ok(c) => constats.push(format!("{nom} : {source} dit {c}, m12w-core dit {rust}")),
    };
    let ppdmin = |nom: &str| c_source::lire_define(s.ppdmin_h, nom).map(u64::from);
    comparer(
        "OCTETS_MAX",
        "M12W_PPD_MAX_BYTES",
        ppdmin("M12W_PPD_MAX_BYTES"),
        en_u64(lecteur::OCTETS_MAX),
    );
    comparer(
        "LIGNE_MAX",
        "M12W_PPD_LINE_MAX",
        ppdmin("M12W_PPD_LINE_MAX"),
        en_u64(lecteur::LIGNE_MAX),
    );
    comparer(
        "PJL_MAX",
        "M12W_PPD_MAX_PJL",
        ppdmin("M12W_PPD_MAX_PJL"),
        en_u64(lecteur::PJL_MAX),
    );
    comparer(
        "CHOIX_MAX",
        "M12W_PPD_MAX_CHOICES",
        ppdmin("M12W_PPD_MAX_CHOICES"),
        en_u64(lecteur::CHOIX_MAX),
    );
    comparer(
        "NOM_MAX",
        "M12W_PPD_NAME_MAX",
        ppdmin("M12W_PPD_NAME_MAX"),
        en_u64(lecteur::NOM_MAX),
    );
    comparer(
        "GABARIT_MAX",
        "M12W_PPD_TMPL_MAX",
        ppdmin("M12W_PPD_TMPL_MAX"),
        en_u64(lecteur::GABARIT_MAX),
    );
    comparer(
        "RAISON_MAX",
        "M12W_REASON_MAX de src/log.h",
        c_source::lire_define_de(FICHIER_LOG_H, s.log_h, "M12W_REASON_MAX").map(u64::from),
        en_u64(journal::RAISON_MAX),
    );
    comparer(
        "MESSAGE_MAX + 1",
        "`char msg[…]` de src/log.c (NUL compris)",
        c_source::lire_tableau_char(FICHIER_LOG_C, s.log_c, "msg")
            .and_then(|n| u64::try_from(n).map_err(|_| "taille hors limites".to_string())),
        en_u64(journal::MESSAGE_MAX.saturating_add(1)),
    );
    // Les plafonds de la frontière hostile : tout ce qui borne une taille venue d'un en-tête ou d'un flux (A13, R7).
    let page_h = |nom: &str| c_source::lire_define_de(FICHIER_PAGE_H, s.page_h, nom).map(u64::from);
    comparer(
        "LARGEUR_MIN",
        "M12W_MIN_WIDTH de src/page.h",
        page_h("M12W_MIN_WIDTH"),
        u64::from(page::LARGEUR_MIN),
    );
    comparer(
        "LARGEUR_MAX",
        "M12W_MAX_WIDTH de src/page.h",
        page_h("M12W_MAX_WIDTH"),
        u64::from(page::LARGEUR_MAX),
    );
    comparer(
        "HAUTEUR_MAX",
        "M12W_MAX_HEIGHT de src/page.h",
        page_h("M12W_MAX_HEIGHT"),
        u64::from(page::HAUTEUR_MAX),
    );
    comparer(
        "BITMAP_MAX",
        "M12W_MAX_BITMAP de src/page.h",
        page_h("M12W_MAX_BITMAP"),
        en_u64(page::BITMAP_MAX),
    );
    comparer(
        "BANDE_JBIG",
        "M12W_JBIG_BAND de src/page.h",
        page_h("M12W_JBIG_BAND"),
        u64::from(page::BANDE_JBIG),
    );
    comparer(
        "PAD_Y",
        "M12W_PAD_Y de src/page.h",
        page_h("M12W_PAD_Y"),
        u64::from(page::PAD_Y),
    );
    comparer(
        "raster::LIGNE_MAX",
        "M12W_RASTER_LINE_MAX de src/raster_in.h",
        c_source::lire_define_de(FICHIER_RASTER_IN_H, s.raster_in_h, "M12W_RASTER_LINE_MAX")
            .map(u64::from),
        u64::from(raster::LIGNE_MAX),
    );
    // Les plafonds du travail et du spool : ce qui borne la mémoire qu'une entrée hostile peut faire tenir (A13, R7). Le Rust les
    // porte en `usize` ; le C les écrit en `…u` ou `(size_t)…u << …`, d'où la lecture comme texte.
    comparer(
        "REGLAGES_PJL_MAX",
        "M12W_PJL_SETTINGS_MAX de src/job.h",
        c_source::lire_define_de(FICHIER_JOB_H, s.job_h, "M12W_PJL_SETTINGS_MAX").map(u64::from),
        en_u64(travail::REGLAGES_PJL_MAX),
    );
    let spool_h =
        |nom: &str| c_source::lire_define_de(FICHIER_SPOOL_H, s.spool_h, nom).map(u64::from);
    comparer(
        "spool::PAGES_MAX",
        "M12W_SPOOL_PAGES_MAX de src/spool.h",
        spool_h("M12W_SPOOL_PAGES_MAX"),
        en_u64(spool::PAGES_MAX),
    );
    comparer(
        "spool::OCTETS_MAX",
        "M12W_SPOOL_BYTES_MAX de src/spool.h",
        spool_h("M12W_SPOOL_BYTES_MAX"),
        en_u64(spool::OCTETS_MAX),
    );
    // Les plafonds de l'analyseur des trames d'état : ce qui borne la mémoire et le travail que le canal retour, entrée non fiable,
    // peut imposer (A13, R7).
    let ustatus_h =
        |nom: &str| c_source::lire_define_de(FICHIER_USTATUS_H, s.ustatus_h, nom).map(u64::from);
    comparer(
        "ustatus::LIGNE_MAX",
        "M12W_USTATUS_LINE_MAX de src/ustatus.h",
        ustatus_h("M12W_USTATUS_LINE_MAX"),
        en_u64(ustatus::LIGNE_MAX),
    );
    comparer(
        "ustatus::LIGNES_MAX",
        "M12W_USTATUS_LINES_MAX de src/ustatus.h",
        ustatus_h("M12W_USTATUS_LINES_MAX"),
        u64::from(ustatus::LIGNES_MAX),
    );
    comparer(
        "ustatus::CODE_MAX",
        "M12W_USTATUS_CODE_MAX de src/ustatus.h",
        ustatus_h("M12W_USTATUS_CODE_MAX"),
        u64::from(ustatus::CODE_MAX),
    );
    comparer(
        "ustatus::JETON_MAX",
        "M12W_ECHO_TOKEN_MAX de src/ustatus.h",
        ustatus_h("M12W_ECHO_TOKEN_MAX"),
        en_u64(ustatus::JETON_MAX),
    );
    constats.extend(controler_printer(s));
    constats
}

/// Les durées et les plafonds de `printer` contre le C (`src/printer.h`, `src/printer.c`) : ce qui borne le temps qu'une panne
/// d'imprimante peut faire attendre et la mémoire que ses messages peuvent faire tenir (A13, R7).
fn controler_printer(s: &Sources<'_>) -> Vec<String> {
    use m12w_core::{durees, printer};
    let mut constats = Vec::new();
    let mut comparer = |nom: &str, source: &str, c: Result<u64, String>, rust: u64| match c {
        Err(e) => constats.push(e),
        Ok(c) if rust == c => {}
        Ok(c) => constats.push(format!("{nom} : {source} dit {c}, m12w-core dit {rust}")),
    };
    let printer_h =
        |nom: &str| c_source::lire_define_de(FICHIER_PRINTER_H, s.printer_h, nom).map(u64::from);
    comparer(
        "durees::PLANCHER",
        "M12W_T_FLOOR_MS de src/printer.h",
        printer_h("M12W_T_FLOOR_MS"),
        u64::from(durees::PLANCHER.ms()),
    );
    comparer(
        "durees::PLAFOND",
        "M12W_T_CEIL_MS de src/printer.h",
        printer_h("M12W_T_CEIL_MS"),
        u64::from(durees::PLAFOND.ms()),
    );
    comparer(
        "printer::RAISONS_MAX",
        "M12W_PRINTER_REASONS_MAX de src/printer.h",
        printer_h("M12W_PRINTER_REASONS_MAX"),
        en_u64(printer::RAISONS_MAX),
    );
    comparer(
        "printer::LIGNES_MAX",
        "M12W_PRINTER_LINES_MAX de src/printer.h",
        printer_h("M12W_PRINTER_LINES_MAX"),
        u64::from(printer::LIGNES_MAX),
    );
    comparer(
        "printer::TEXTE_MAX",
        "M12W_PRINTER_TEXT_MAX de src/printer.h",
        printer_h("M12W_PRINTER_TEXT_MAX"),
        en_u64(printer::TEXTE_MAX),
    );
    comparer(
        "printer::PAS_MS",
        "M12W_WAIT_STEP_MS de src/printer.h",
        printer_h("M12W_WAIT_STEP_MS"),
        u64::from(printer::PAS_MS),
    );
    // La preuve de vie PAR DÉFAUT (D20) : `#define M12W_PROBE_BY_ECHO 1` du C est l'écho, 0 la trame. Le Rust la porte en paramètre, mais
    // son défaut (`PREUVE_PAR_DEFAUT`) doit rester celui du C : sinon `Imprimante::nouvelle` ne ferait plus ce que fait le filtre livré.
    comparer(
        "printer::PREUVE_PAR_DEFAUT",
        "M12W_PROBE_BY_ECHO (1 = écho) de src/printer.h",
        printer_h("M12W_PROBE_BY_ECHO"),
        u64::from(matches!(printer::PREUVE_PAR_DEFAUT, printer::Preuve::Echo)),
    );
    // Les sept durées : même ordre, même nom de variable d'environnement, même défaut. Le Rust numérote dans l'ordre du C et le
    // différentiel envoie les sept entiers dans cet ordre ; un décalage serait silencieux.
    match c_source::lire_durees(s.printer_h, s.printer_c) {
        Err(e) => constats.push(e),
        Ok(c) => {
            if c.len() != durees::DELAIS.len() {
                constats.push(format!(
                    "durées : {FICHIER_PRINTER_H} en déclare {}, m12w_core::durees::DELAIS en a {}",
                    c.len(),
                    durees::DELAIS.len()
                ));
            }
            for (rang, (c, d)) in c.iter().zip(durees::DELAIS.iter()).enumerate() {
                if d.indice() != rang {
                    constats.push(format!(
                        "durées : {:?} est au rang {rang} de m12w_core::durees::DELAIS mais porte l'indice {}",
                        d,
                        d.indice()
                    ));
                }
                if c.env != d.nom_env() {
                    constats.push(format!(
                        "durées, rang {rang} : {FICHIER_PRINTER_C} dit « {} », m12w_core::durees dit « {} »",
                        c.env,
                        d.nom_env()
                    ));
                }
                if c.defaut_ms != d.defaut().ms() {
                    constats.push(format!(
                        "durées, {} : {FICHIER_PRINTER_C} dit {} ms par défaut, m12w_core::durees dit {} ms",
                        c.env,
                        c.defaut_ms,
                        d.defaut().ms()
                    ));
                }
            }
        }
    }
    constats
}

/// La table DMPAPER de `m12w_core::page::PAPIERS` contre `PAPIERS[]` de `src/page.c`, ligne par ligne et dans le même ordre (le
/// Rust est ainsi une copie vérifiée du C : une ligne qui bouge d'un côté seul est un constat).
fn controler_table_dmpaper(page_c: &str) -> Vec<String> {
    let table = match c_source::lire_papiers(page_c) {
        Ok(t) => t,
        Err(e) => return vec![e],
    };
    let rust = m12w_core::page::PAPIERS;
    let mut constats = Vec::new();
    if table.len() != rust.len() {
        constats.push(format!(
            "PAPIERS : {FICHIER_PAGE_C} a {} lignes, m12w_core::page::PAPIERS en a {}",
            table.len(),
            rust.len()
        ));
    }
    for (i, (c, r)) in table.iter().zip(rust.iter()).enumerate() {
        let (largeur, hauteur, code) = *r;
        if (c.largeur, c.hauteur, c.code) != (largeur, hauteur, code) {
            constats.push(format!(
                "PAPIERS ligne {} : {FICHIER_PAGE_C} dit {{{}, {}, {}}}, m12w_core::page::PAPIERS dit {{{largeur}, {hauteur}, {code}}}",
                i.saturating_add(1),
                c.largeur,
                c.hauteur,
                c.code
            ));
        }
    }
    constats
}

/// Tous les contrôles sur des textes déjà lus. Vide = tout concorde.
pub fn controler_textes(s: &Sources<'_>) -> Vec<String> {
    let d = match donnees::lire(s.donnees) {
        Ok(d) => d,
        Err(e) => return vec![format!("{FICHIER_DONNEES} : {e}")],
    };
    let attendus = match ppd::generer_tous(&d) {
        Ok(t) => t,
        Err(e) => return vec![format!("génération des PPD impossible : {e}")],
    };
    let mut constats = Vec::new();
    if attendus.len() != s.ppds.len() {
        return vec![format!(
            "{} PPD fournis au contrôle pour {} familles dans {FICHIER_DONNEES}",
            s.ppds.len(),
            attendus.len()
        )];
    }
    for ((fichier, attendu), trouve) in attendus.iter().zip(s.ppds.iter()) {
        if let Some(e) = ecart_ppd(fichier, attendu.as_bytes(), trouve) {
            constats.push(e);
        }
    }
    constats.extend(controler_noms_courts(&attendus, &s.ppds));
    constats.extend(controler_tableau_des_modeles(&d, s.lib_sh));
    constats.extend(controler_papiers(&d, s.page_c));
    constats.extend(controler_erreurs(s.errors_h));
    constats.extend(controler_plafonds_du_coeur(s));
    constats.extend(controler_table_dmpaper(s.page_c));
    constats.extend(controler_tuiles(s));
    for ((fichier, _), trouve) in attendus.iter().zip(s.ppds.iter()) {
        match std::str::from_utf8(trouve) {
            Ok(texte) => constats.extend(controler_lecture_filtre(&d, fichier, texte, s)),
            Err(e) => constats.push(format!(
                "{fichier} n'est pas de l'UTF-8 valide (octet {})",
                e.valid_up_to()
            )),
        }
    }
    // Un constat qui vaut pour toutes les familles (une règle du C) n'est dit qu'une fois.
    let mut vus: BTreeSet<String> = BTreeSet::new();
    constats.retain(|c| vus.insert(c.clone()));
    constats
}

fn lire_texte(racine: &Path, relatif: &str) -> Result<String, String> {
    fs::read_to_string(racine.join(relatif)).map_err(|e| format!("{relatif} illisible : {e}"))
}

/// Tous les contrôles sur le dépôt de `racine`. Vide = tout concorde.
pub fn controler(racine: &Path) -> Vec<String> {
    // Chaque fichier illisible est un constat nommé ; les contrôles ne tournent que si TOUS se lisent.
    let mut illisibles: Vec<String> = Vec::new();
    let mut texte = |relatif: &str| -> String {
        lire_texte(racine, relatif).unwrap_or_else(|e| {
            illisibles.push(e);
            String::new()
        })
    };
    let donnees = texte(FICHIER_DONNEES);
    let page_c = texte(FICHIER_PAGE_C);
    let ppdmin_c = texte(FICHIER_PPDMIN_C);
    let ppdmin_h = texte(FICHIER_PPDMIN_H);
    let errors_h = texte(FICHIER_ERRORS_H);
    let log_h = texte(FICHIER_LOG_H);
    let log_c = texte(FICHIER_LOG_C);
    let page_h = texte(FICHIER_PAGE_H);
    let raster_in_h = texte(FICHIER_RASTER_IN_H);
    let job_h = texte(FICHIER_JOB_H);
    let spool_h = texte(FICHIER_SPOOL_H);
    let ustatus_h = texte(FICHIER_USTATUS_H);
    let printer_h = texte(FICHIER_PRINTER_H);
    let printer_c = texte(FICHIER_PRINTER_C);
    let tables_c = texte(FICHIER_TABLES_C);
    let tables_h = texte(FICHIER_TABLES_H);
    let lib_sh = texte(modeles::FICHIER);
    let mut octets = |relatif: &str| -> Vec<u8> {
        fs::read(racine.join(relatif)).unwrap_or_else(|e| {
            illisibles.push(format!("{relatif} illisible : {e}"));
            Vec::new()
        })
    };
    // Les PPD à lire sont ceux que déclare le fichier de données ; s'il ne se lit pas, `controler_textes` le dit.
    let fichiers_ppd: Vec<String> = donnees::lire(&donnees)
        .map(|d| d.familles.iter().map(|f| f.fichier.clone()).collect())
        .unwrap_or_default();
    let ppds: Vec<Vec<u8>> = fichiers_ppd.iter().map(|f| octets(f)).collect();
    let tuiles_rs = octets(tuiles::FICHIER_TUILES);
    let mut constats = if illisibles.is_empty() {
        controler_textes(&Sources {
            donnees: &donnees,
            ppds: ppds.iter().map(Vec::as_slice).collect(),
            lib_sh: &lib_sh,
            page_c: &page_c,
            ppdmin_c: &ppdmin_c,
            ppdmin_h: &ppdmin_h,
            errors_h: &errors_h,
            log_h: &log_h,
            log_c: &log_c,
            page_h: &page_h,
            raster_in_h: &raster_in_h,
            job_h: &job_h,
            spool_h: &spool_h,
            ustatus_h: &ustatus_h,
            printer_h: &printer_h,
            printer_c: &printer_c,
            tables_c: &tables_c,
            tables_h: &tables_h,
            tuiles_rs: &tuiles_rs,
        })
    } else {
        illisibles
    };
    // Le contrôle du mot-clé `unsafe` lit les sources Rust, pas les textes C : il ne dépend d'aucun des précédents.
    constats.extend(unsafe_interdit::controler(racine));
    constats.extend(lints::controler(racine));
    constats
}

#[cfg(test)]
mod tests {
    use super::*;

    const DONNEES: &str = include_str!("../../../data/options-m12w.txt");
    const PPD: &[u8] = include_bytes!("../../../packaging/m12w-natif.ppd");
    const PPD_A: &[u8] = include_bytes!("../../../packaging/m12a-natif.ppd");

    /// Les PPD commités (un par modèle), dans l'ordre du fichier de données : le contrôle en exige un par `famille|`.
    macro_rules! ppds_commites {
        ($($cle:literal),+ $(,)?) => {
            [$({
                const F: &[u8] = include_bytes!(concat!("../../../packaging/", $cle, "-natif.ppd"));
                F
            }),+]
        };
    }
    const PPDS: [&[u8]; 35] = ppds_commites![
        "m12w", "m11w", "m13cw", "m12a", "m11a", "m13c", "p1102", "p1104", "p1106", "p1107",
        "p1108", "p1109", "p1102w", "p1104w", "p1106w", "p1107w", "p1108w", "p1109w", "m1132",
        "m1134", "m1136", "m1137", "m1138", "m1139", "m1212nf", "m1213nf", "m1214nfh", "m1216nfh",
        "m1217nfw", "m1218nf", "m1219nf", "m1218nfs", "m1218nfg", "m1219nfs", "m1219nfg",
    ];

    /// Les PPD commités, avec `ppd` à la place de celui de la M12w (rang 0) : les mutations se jouent sur celui-là.
    fn ppds_avec(ppd: &[u8]) -> Vec<&[u8]> {
        let mut v = PPDS.to_vec();
        if let Some(premier) = v.first_mut() {
            *premier = ppd;
        }
        v
    }
    const LIB_SH: &str = include_str!("../../../packaging/lib-m12w.sh");
    const PAGE_C: &str = include_str!("../../../src/page.c");
    const PPDMIN_C: &str = include_str!("../../../src/ppdmin.c");
    const PPDMIN_H: &str = include_str!("../../../src/ppdmin.h");
    const ERRORS_H: &str = include_str!("../../../src/errors.h");
    const LOG_H: &str = include_str!("../../../src/log.h");
    const LOG_C: &str = include_str!("../../../src/log.c");
    const PAGE_H: &str = include_str!("../../../src/page.h");
    const RASTER_IN_H: &str = include_str!("../../../src/raster_in.h");
    const JOB_H: &str = include_str!("../../../src/job.h");
    const SPOOL_H: &str = include_str!("../../../src/spool.h");
    const USTATUS_H: &str = include_str!("../../../src/ustatus.h");
    const PRINTER_H: &str = include_str!("../../../src/printer.h");
    const PRINTER_C: &str = include_str!("../../../src/printer.c");
    const TABLES_C: &str = include_str!("../../../src/halftone_tables.c");
    const TABLES_H: &str = include_str!("../../../src/halftone_tables.h");
    const TUILES_RS: &[u8] = include_bytes!("../../m12w-core/src/tuiles.rs");

    fn avec<'a>(donnees: &'a str, ppd: &'a [u8], page_c: &'a str) -> Sources<'a> {
        Sources {
            donnees,
            ppds: ppds_avec(ppd),
            lib_sh: LIB_SH,
            page_c,
            ppdmin_c: PPDMIN_C,
            ppdmin_h: PPDMIN_H,
            errors_h: ERRORS_H,
            log_h: LOG_H,
            log_c: LOG_C,
            page_h: PAGE_H,
            raster_in_h: RASTER_IN_H,
            job_h: JOB_H,
            spool_h: SPOOL_H,
            ustatus_h: USTATUS_H,
            printer_h: PRINTER_H,
            printer_c: PRINTER_C,
            tables_c: TABLES_C,
            tables_h: TABLES_H,
            tuiles_rs: TUILES_RS,
        }
    }

    /// Le dépôt, avec UN texte du C remplacé.
    fn constats_avec<'a>(modifie: impl FnOnce(&mut Sources<'a>)) -> Vec<String> {
        let mut s: Sources<'a> = avec(DONNEES, PPD, PAGE_C);
        modifie(&mut s);
        controler_textes(&s)
    }

    #[test]
    fn le_depot_tel_quel_ne_diverge_pas() {
        assert_eq!(
            controler_textes(&avec(DONNEES, PPD, PAGE_C)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn un_octet_change_dans_le_ppd_est_nomme() -> Result<(), String> {
        let mut ppd = PPD.to_vec();
        let i = ppd
            .windows(b"*DefaultpjlDensity: 3".len())
            .position(|w| w == b"*DefaultpjlDensity: 3")
            .ok_or("ligne de densité introuvable")?;
        let cible = ppd.get_mut(i.saturating_add(20)).ok_or("hors du PPD")?;
        *cible = b'4';
        let constats = controler_textes(&avec(DONNEES, &ppd, PAGE_C));
        assert!(
            constats.iter().any(
                |c| c.contains("diverge de la régénération") && c.contains("DefaultpjlDensity")
            )
        );
        Ok(())
    }

    #[test]
    fn une_valeur_de_donnees_changee_sans_regeneration_est_refusee() {
        // La densité par défaut passe de 3 à 4 dans les données, le PPD commité reste celui de 3.
        let donnees = DONNEES.replace("defaut|pjlDensity|3", "defaut|pjlDensity|4");
        assert_ne!(donnees, DONNEES);
        let constats = controler_textes(&avec(&donnees, PPD, PAGE_C));
        assert!(
            constats
                .iter()
                .any(|c| c.contains("diverge de la régénération"))
        );
    }

    #[test]
    fn une_taille_de_papiers_dans_le_c_qui_bouge_est_refusee() {
        let page_c = PAGE_C.replace("{595, 842, 9}", "{596, 842, 9}");
        assert_ne!(page_c, PAGE_C);
        let constats = controler_textes(&avec(DONNEES, PPD, &page_c));
        assert!(
            constats
                .iter()
                .any(|c| c.contains("595x842 -> DMPAPER 9") && c.contains("absent de PAPIERS[]"))
        );
        assert!(
            constats.iter().any(|c| c.contains("596x842 -> DMPAPER 9")
                && c.contains("absent de data/options-m12w.txt"))
        );
    }

    #[test]
    fn un_code_dmpaper_qui_change_dans_le_c_est_refuse() {
        let page_c = PAGE_C.replace("{595, 842, 9}", "{595, 842, 10}");
        let constats = controler_textes(&avec(DONNEES, PPD, &page_c));
        assert!(!constats.is_empty());
    }

    #[test]
    fn un_nom_de_choix_hors_du_jeu_du_filtre_est_refuse() {
        // `#` n'est pas dans [A-Za-z0-9_.+-] : le filtre ne lirait pas ce choix, il refuserait le PPD.
        let ppd = String::from_utf8_lossy(PPD).replace("*pjlDensity 5/5:", "*pjlDensity 5#/5:");
        let constats = controler_textes(&avec(DONNEES, ppd.as_bytes(), PAGE_C));
        assert!(constats.iter().any(|c| c.contains("lu comme le filtre")));
    }

    #[test]
    fn une_regle_token_ok_modifiee_dans_le_c_est_signalee() {
        let ppdmin_c = PPDMIN_C.replace("c == '-'", "c == '-' || c == '#'");
        let constats = constats_avec(|s| s.ppdmin_c = &ppdmin_c);
        assert!(constats.iter().any(|c| c.contains("token_ok")));
    }

    #[test]
    fn un_texte_d_erreur_modifie_dans_le_c_est_refuse() {
        let errors_h = ERRORS_H.replace("valeur hors des plafonds", "valeur hors plafond");
        assert_ne!(errors_h, ERRORS_H);
        let constats = constats_avec(|s| s.errors_h = &errors_h);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("M12W_E_RANGE") && c.contains("valeur hors plafond")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_code_d_erreur_deplace_ou_ajoute_dans_le_c_est_refuse() {
        // Deux membres permutés : les valeurs implicites changent.
        let permute = ERRORS_H
            .replace("M12W_E_ARG,", "M12W_E_TMP,")
            .replace("M12W_E_RANGE,", "M12W_E_ARG,")
            .replace("M12W_E_TMP,", "M12W_E_RANGE,");
        let constats = constats_avec(|s| s.errors_h = &permute);
        assert!(
            constats.iter().any(|c| c.contains("position")),
            "{constats:?}"
        );
        // Un membre de plus.
        let ajoute = ERRORS_H.replace("M12W_E_TIMEOUT /*", "M12W_E_TIMEOUT, M12W_E_NOUVEAU /*");
        assert_ne!(ajoute, ERRORS_H);
        let constats = constats_avec(|s| s.errors_h = &ajoute);
        assert!(
            constats.iter().any(|c| c.contains("membres de m12w_err")),
            "{constats:?}"
        );
    }

    #[test]
    fn le_texte_d_une_valeur_inconnue_et_celui_de_ok_sont_gardes() {
        let inconnu = ERRORS_H.replace("erreur inconnue", "erreur indéterminée");
        let constats = constats_avec(|s| s.errors_h = &inconnu);
        assert!(
            constats.iter().any(|c| c.contains("valeur hors table")),
            "{constats:?}"
        );
        let ok = ERRORS_H.replace("return \"ok\"", "return \"bon\"");
        assert_ne!(ok, ERRORS_H);
        let constats = constats_avec(|s| s.errors_h = &ok);
        assert!(
            constats.iter().any(|c| c.contains("M12W_OK")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_plafond_du_c_qui_bouge_est_refuse() {
        let ppdmin_h = PPDMIN_H.replace("M12W_PPD_MAX_CHOICES 16u", "M12W_PPD_MAX_CHOICES 32u");
        assert_ne!(ppdmin_h, PPDMIN_H);
        let constats = constats_avec(|s| s.ppdmin_h = &ppdmin_h);
        assert!(
            constats.iter().any(|c| c.contains("CHOIX_MAX")),
            "{constats:?}"
        );
        let log_c = LOG_C.replace("char msg[1024]", "char msg[2048]");
        assert_ne!(log_c, LOG_C);
        let constats = constats_avec(|s| s.log_c = &log_c);
        assert!(
            constats.iter().any(|c| c.contains("MESSAGE_MAX")),
            "{constats:?}"
        );
        let log_h = LOG_H.replace("M12W_REASON_MAX 47u", "M12W_REASON_MAX 48u");
        assert_ne!(log_h, LOG_H);
        let constats = constats_avec(|s| s.log_h = &log_h);
        assert!(
            constats.iter().any(|c| c.contains("RAISON_MAX")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_plafond_de_page_ou_de_ligne_qui_bouge_dans_le_c_est_refuse() {
        // R7 : chacune des sept constantes de la frontière hostile, modifiée seule côté C, fait rougir la porte et se nomme.
        let cas = [
            ("M12W_MIN_WIDTH 13u", "M12W_MIN_WIDTH 12u", "LARGEUR_MIN"),
            (
                "M12W_MAX_WIDTH 20000u",
                "M12W_MAX_WIDTH 20001u",
                "LARGEUR_MAX",
            ),
            (
                "M12W_MAX_HEIGHT 30000u",
                "M12W_MAX_HEIGHT 30001u",
                "HAUTEUR_MAX",
            ),
            ("((size_t)256u << 20)", "((size_t)512u << 20)", "BITMAP_MAX"),
            ("M12W_JBIG_BAND 128u", "M12W_JBIG_BAND 64u", "BANDE_JBIG"),
            ("M12W_PAD_Y 12u", "M12W_PAD_Y 24u", "PAD_Y"),
        ];
        for (avant, apres, nom) in cas {
            let page_h = PAGE_H.replace(avant, apres);
            assert_ne!(page_h, PAGE_H, "{avant} introuvable dans src/page.h");
            let constats = constats_avec(|s| s.page_h = &page_h);
            assert!(
                constats.iter().any(|c| c.starts_with(nom)),
                "{nom} : {constats:?}"
            );
        }
        let raster_in_h = RASTER_IN_H.replace(
            "M12W_RASTER_LINE_MAX (1u << 20)",
            "M12W_RASTER_LINE_MAX (2u << 20)",
        );
        assert_ne!(raster_in_h, RASTER_IN_H);
        let constats = constats_avec(|s| s.raster_in_h = &raster_in_h);
        assert!(
            constats.iter().any(|c| c.starts_with("raster::LIGNE_MAX")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_plafond_du_travail_ou_du_spool_qui_bouge_dans_le_c_est_refuse() {
        // Reprise de la relecture de la mission 9 : ces trois plafonds bornent la mémoire d'un travail hostile et n'étaient pas
        // recoupés. Chacun, modifié seul côté C, fait rougir la porte et se nomme.
        let cas = [
            (
                "job.h",
                "M12W_PJL_SETTINGS_MAX 4096u",
                "M12W_PJL_SETTINGS_MAX 8192u",
                "REGLAGES_PJL_MAX",
            ),
            (
                "spool.h",
                "M12W_SPOOL_PAGES_MAX 10000u",
                "M12W_SPOOL_PAGES_MAX 20000u",
                "spool::PAGES_MAX",
            ),
            (
                "spool.h",
                "((size_t)256u << 20)",
                "((size_t)512u << 20)",
                "spool::OCTETS_MAX",
            ),
        ];
        for (fichier, avant, apres, nom) in cas {
            let source = if fichier == "job.h" { JOB_H } else { SPOOL_H };
            let modifie = source.replace(avant, apres);
            assert_ne!(modifie, source, "{avant} introuvable dans src/{fichier}");
            let constats = constats_avec(|s| {
                if fichier == "job.h" {
                    s.job_h = &modifie;
                } else {
                    s.spool_h = &modifie;
                }
            });
            assert!(
                constats.iter().any(|c| c.starts_with(nom)),
                "{nom} : {constats:?}"
            );
        }
    }

    #[test]
    fn un_plafond_de_l_analyseur_d_etat_qui_bouge_dans_le_c_est_refuse() {
        // Les quatre plafonds de src/ustatus.h, chacun modifié seul côté C : la porte rougit et nomme le plafond.
        let cas = [
            (
                "M12W_USTATUS_LINE_MAX 128u",
                "M12W_USTATUS_LINE_MAX 256u",
                "ustatus::LIGNE_MAX",
            ),
            (
                "M12W_USTATUS_LINES_MAX 32u",
                "M12W_USTATUS_LINES_MAX 64u",
                "ustatus::LIGNES_MAX",
            ),
            (
                "M12W_USTATUS_CODE_MAX 99999u",
                "M12W_USTATUS_CODE_MAX 999999u",
                "ustatus::CODE_MAX",
            ),
            (
                "M12W_ECHO_TOKEN_MAX 40u",
                "M12W_ECHO_TOKEN_MAX 64u",
                "ustatus::JETON_MAX",
            ),
        ];
        for (avant, apres, nom) in cas {
            let modifie = USTATUS_H.replace(avant, apres);
            assert_ne!(modifie, USTATUS_H, "{avant} introuvable dans src/ustatus.h");
            let constats = constats_avec(|s| s.ustatus_h = &modifie);
            assert!(
                constats.iter().any(|c| c.starts_with(nom)),
                "{nom} : {constats:?}"
            );
        }
    }

    #[test]
    fn un_plafond_ou_une_duree_de_printer_qui_bouge_dans_le_c_est_refuse() {
        // Les six plafonds et la preuve par défaut de src/printer.h, puis chacune des sept durées (défaut, nom de variable) de src/printer.c, modifiés seuls
        // côté C : la porte rougit et nomme ce qui a bougé.
        let entete = [
            (
                "M12W_T_FLOOR_MS 50 ",
                "M12W_T_FLOOR_MS 60 ",
                "durees::PLANCHER",
            ),
            (
                "M12W_T_CEIL_MS 3600000 ",
                "M12W_T_CEIL_MS 7200000 ",
                "durees::PLAFOND",
            ),
            (
                "M12W_PRINTER_REASONS_MAX 8u",
                "M12W_PRINTER_REASONS_MAX 9u",
                "printer::RAISONS_MAX",
            ),
            (
                "M12W_PRINTER_LINES_MAX 200u",
                "M12W_PRINTER_LINES_MAX 201u",
                "printer::LIGNES_MAX",
            ),
            (
                "M12W_PRINTER_TEXT_MAX 192u",
                "M12W_PRINTER_TEXT_MAX 193u",
                "printer::TEXTE_MAX",
            ),
            (
                "M12W_WAIT_STEP_MS 200 ",
                "M12W_WAIT_STEP_MS 250 ",
                "printer::PAS_MS",
            ),
            (
                "#define M12W_PROBE_BY_ECHO 1",
                "#define M12W_PROBE_BY_ECHO 0",
                "printer::PREUVE_PAR_DEFAUT",
            ),
        ];
        for (avant, apres, nom) in entete {
            let modifie = PRINTER_H.replace(avant, apres);
            assert_ne!(modifie, PRINTER_H, "{avant} introuvable dans src/printer.h");
            let constats = constats_avec(|s| s.printer_h = &modifie);
            assert!(
                constats.iter().any(|c| c.starts_with(nom)),
                "{nom} : {constats:?}"
            );
        }
        let table = [
            (
                "\"M12W_T_PROBE_SOFT_MS\", 5000}",
                "\"M12W_T_PROBE_SOFT_MS\", 6000}",
                "M12W_T_PROBE_SOFT_MS",
            ),
            (
                "\"M12W_T_PROBE_MS\", 45000}",
                "\"M12W_T_PROBE_MS\", 40000}",
                "M12W_T_PROBE_MS",
            ),
            (
                "\"M12W_T_ATTENTION_PRE_MS\", 600000}",
                "\"M12W_T_ATTENTION_PRE_MS\", 300000}",
                "M12W_T_ATTENTION_PRE_MS",
            ),
            (
                "\"M12W_T_ATTENTION_MID_MS\", 600000}",
                "\"M12W_T_ATTENTION_MID_MS\", 300000}",
                "M12W_T_ATTENTION_MID_MS",
            ),
            (
                "\"M12W_T_CLOSE_MS\", 5000}",
                "\"M12W_T_CLOSE_MS\", 4000}",
                "M12W_T_CLOSE_MS",
            ),
            (
                "\"M12W_T_JOBEND_MS\", 60000}",
                "\"M12W_T_JOBEND_MS\", 30000}",
                "M12W_T_JOBEND_MS",
            ),
            (
                "\"M12W_T_DEBOUNCE_MS\", 500}",
                "\"M12W_T_DEBOUNCE_MS\", 400}",
                "M12W_T_DEBOUNCE_MS",
            ),
        ];
        for (avant, apres, nom) in table {
            let modifie = PRINTER_C.replace(avant, apres);
            assert_ne!(modifie, PRINTER_C, "{avant} introuvable dans src/printer.c");
            let constats = constats_avec(|s| s.printer_c = &modifie);
            assert!(
                constats.iter().any(|c| c.starts_with("durées")
                    && c.contains(nom)
                    && c.contains("par défaut")),
                "{nom} : {constats:?}"
            );
        }
        // Un nom de variable renommé côté C (ligne et énumération ensemble) : le Rust garde l'ancien.
        let h = PRINTER_H.replace("M12W_T_CLOSE_MS,", "M12W_T_FERMETURE_MS,");
        let c = PRINTER_C.replace(
            "[M12W_T_CLOSE_MS] = {\"M12W_T_CLOSE_MS\"",
            "[M12W_T_FERMETURE_MS] = {\"M12W_T_FERMETURE_MS\"",
        );
        assert_ne!(c, PRINTER_C);
        let constats = constats_avec(|s| {
            s.printer_h = &h;
            s.printer_c = &c;
        });
        assert!(
            constats
                .iter()
                .any(|c| c.starts_with("durées, rang 4") && c.contains("M12W_T_FERMETURE_MS")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_plafond_de_page_h_illisible_est_un_constat_pas_un_silence() {
        let page_h = PAGE_H.replace("M12W_PAD_Y 12u", "M12W_PAD_Y douze");
        let constats = constats_avec(|s| s.page_h = &page_h);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("M12W_PAD_Y") && c.contains("illisible")),
            "{constats:?}"
        );
    }

    #[test]
    fn une_ligne_de_dmpaper_du_c_qui_bouge_est_refusee_cote_rust_aussi() {
        // Le code d'un format : le Rust garde l'ancien, le C change.
        let page_c = PAGE_C.replace("{595, 842, 9}", "{595, 842, 10}");
        let constats = constats_avec(|s| s.page_c = &page_c);
        assert!(
            constats.iter().any(|c| c.starts_with("PAPIERS ligne 4")
                && c.contains("m12w_core::page::PAPIERS dit {595, 842, 9}")),
            "{constats:?}"
        );
        // Deux lignes permutées : mêmes triplets, autre ordre, donc la copie n'est plus fidèle.
        let permute = PAGE_C
            .replace("{612, 792, 1}", "{TMP}")
            .replace("{792, 612, 75}", "{612, 792, 1}")
            .replace("{TMP}", "{792, 612, 75}");
        assert_ne!(permute, PAGE_C);
        let constats = constats_avec(|s| s.page_c = &permute);
        assert!(
            constats.iter().any(|c| c.starts_with("PAPIERS ligne 1")),
            "{constats:?}"
        );
        // Une ligne de plus.
        let ajoute = PAGE_C.replace("{624, 312, 113}", "{624, 312, 113}, {1, 2, 3}");
        let constats = constats_avec(|s| s.page_c = &ajoute);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("a 24 lignes") && c.contains("en a 23")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_seuil_change_dans_le_c_sans_regeneration_est_refuse() {
        // Un seuil de la tuile 401 bouge dans le C ; le fichier Rust commité garde l'ancien.
        let tables_c = TABLES_C.replace("{11, 10, 8}", "{11, 10, 9}");
        assert_ne!(tables_c, TABLES_C);
        let constats = constats_avec(|s| s.tables_c = &tables_c);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("rust/m12w-core/src/tuiles.rs")
                    && c.contains("diverge de la régénération")
                    && c.contains("cargo xtask tuiles")),
            "{constats:?}"
        );
    }

    #[test]
    fn une_retouche_a_la_main_du_fichier_des_tuiles_est_refusee_et_localisee() -> Result<(), String>
    {
        let mut rust = TUILES_RS.to_vec();
        let i = rust
            .windows(b"[46, 39, 31]".len())
            .position(|w| w == b"[46, 39, 31]")
            .ok_or("case introuvable dans tuiles.rs")?;
        let cible = rust.get_mut(i.saturating_add(1)).ok_or("hors du fichier")?;
        *cible = b'7'; // 46 -> 76
        let constats = constats_avec(|s| s.tuiles_rs = &rust);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("tuiles.rs diverge de la régénération")
                    && c.contains("[76, 39, 31]")),
            "{constats:?}"
        );
        Ok(())
    }

    #[test]
    fn un_fichier_de_tuiles_tronque_ou_vide_est_refuse() {
        let constats = constats_avec(|s| s.tuiles_rs = b"");
        assert!(
            constats.iter().any(|c| c.contains("tuiles.rs diverge")),
            "{constats:?}"
        );
        let moitie = TUILES_RS.get(..TUILES_RS.len() / 2).unwrap_or_default();
        let constats = constats_avec(|s| s.tuiles_rs = moitie);
        assert!(
            constats.iter().any(|c| c.contains("tuiles.rs diverge")),
            "{constats:?}"
        );
    }

    #[test]
    fn des_tables_c_illisibles_sont_un_constat_pas_un_silence() {
        let tables_c = TABLES_C.replace("m12w_seuils_cc1[", "m12w_seuils_un[");
        let constats = constats_avec(|s| s.tables_c = &tables_c);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("halftone_tables.c") && c.contains("introuvable")),
            "{constats:?}"
        );
    }

    #[test]
    fn chaque_ppd_est_controle_comme_celui_de_la_m12w() {
        let ppd_a = String::from_utf8_lossy(PPD_A)
            .replace("HP LaserJet Pro M12a)", "HP LaserJet Pro M12b)");
        assert_ne!(ppd_a.as_bytes(), PPD_A);
        let mut s = avec(DONNEES, PPD, PAGE_C);
        // Le rang 3 est la M12a (ordre du fichier de données).
        if let Some(m12a) = s.ppds.get_mut(3) {
            *m12a = ppd_a.as_bytes();
        }
        let constats = controler_textes(&s);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("packaging/m12a-natif.ppd")
                    && c.contains("diverge de la régénération")),
            "{constats:?}"
        );
        assert!(
            !constats
                .iter()
                .any(|c| c.contains("packaging/m12w-natif.ppd")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_modele_ajoute_aux_donnees_sans_regeneration_est_refuse() {
        // Le modèle existe dans les données, mais ni les PPD ni le tableau du shell ne l'ont reçu.
        let donnees = DONNEES.replace(
            "version|1.2",
            "famille|m14a|HP|HP LaserJet Pro M14a|HP LaserJet M14a|m14anat.ppd|03f0:942a|packaging/m14a-natif.ppd|HP_LaserJet_Pro_M14a_natif.ppd\nmodele|m14a|HP LaserJet Pro M14a|MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M14a|untested\nversion|1.2",
        );
        assert_ne!(donnees, DONNEES);
        let mut s = avec(&donnees, PPD, PAGE_C);
        // Le septième PPD (celui de la M14a) n'existe pas encore : on fournit un PPD qui n'est pas le sien.
        s.ppds.push(PPD);
        let constats = controler_textes(&s);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("packaging/lib-m12w.sh")
                    && c.contains("diverge de la régénération")),
            "{constats:?}"
        );
        assert!(
            constats
                .iter()
                .any(|c| c.contains("packaging/m14a-natif.ppd") && c.contains("diverge")),
            "{constats:?}"
        );
    }

    #[test]
    fn une_ligne_du_tableau_des_modeles_retouchee_a_la_main_est_refusee() {
        let lib = LIB_SH.replace(
            "M11a|m11a|HP LaserJet Pro M11a|03f0:942a",
            "M11a|m11a|HP LaserJet Pro M11a|03f0:952a",
        );
        assert_ne!(lib, LIB_SH);
        let mut s = avec(DONNEES, PPD, PAGE_C);
        s.lib_sh = &lib;
        let constats = controler_textes(&s);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("packaging/lib-m12w.sh")
                    && c.contains("diverge de la régénération")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_short_nick_name_est_refuse_a_32_caracteres_et_accepte_a_31() {
        // 31 octets : la limite de cupstestppd, acceptée.
        let a_31 = format!("*ShortNickName: \"{}\"\n", "a".repeat(31));
        assert!(short_nicks_trop_longs(&a_31).is_empty());
        // 32 octets : « ShortNickName erroné », refusé.
        let a_32 = format!("*ShortNickName: \"{}\"\n", "a".repeat(32));
        assert_eq!(
            short_nicks_trop_longs(&a_32),
            vec![("a".repeat(32), 32usize)]
        );
    }

    #[test]
    fn un_nom_court_des_donnees_qui_fait_32_caracteres_avec_le_suffixe_est_refuse() {
        // Le cas réel de la v0.3.0 : « HP LaserJet M1214nfh MFP (arm64) » = 32.
        let donnees = DONNEES.replace(
            "|HP LaserJet M1214nfh|m1214nfh.ppd|",
            "|HP LaserJet M1214nfh MFP|m1214nfh.ppd|",
        );
        assert_ne!(donnees, DONNEES);
        let constats = controler_textes(&avec(&donnees, PPD, PAGE_C));
        assert!(
            constats.iter().any(|c| c.contains("m1214nfh")
                && c.contains("ShortNickName")
                && c.contains("32 caractères")),
            "{constats:?}"
        );
    }

    #[test]
    fn un_short_nick_name_retouche_a_la_main_a_32_dans_un_ppd_du_depot_est_refuse() {
        let long = String::from_utf8_lossy(PPD).replace("M12w (arm64)", "M12w abcdefg (arm64)");
        assert_ne!(long.as_bytes(), PPD);
        let constats = controler_textes(&avec(DONNEES, long.as_bytes(), PAGE_C));
        assert!(
            constats.iter().any(|c| c.contains("du dépôt")
                && c.contains("ShortNickName")
                && c.contains("32 caractères")),
            "{constats:?}"
        );
        // À 31 (« M12w abcdef (arm64) ») la règle se tait : il ne reste que l'écart de régénération.
        let limite = String::from_utf8_lossy(PPD).replace("M12w (arm64)", "M12w abcdef (arm64)");
        let constats = controler_textes(&avec(DONNEES, limite.as_bytes(), PAGE_C));
        assert!(
            !constats.iter().any(|c| c.contains("cupstestppd")),
            "{constats:?}"
        );
    }

    #[test]
    fn l_ecart_de_longueur_est_signale() {
        let ecart = ecart_ppd("x.ppd", b"a\nb\n", b"a\n");
        assert!(ecart.is_some_and(|e| e.contains("ligne 2")));
    }
}
