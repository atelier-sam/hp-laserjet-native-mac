//! D24 : la ligne ET le code, sur un panic de toute forme, y compris dans un crochet du travail.

use super::{CODE_ECHEC, CODE_ECHEC_U8, installer_le_crochet_de_panique, proteger};
use m12w_core::journal::MESSAGE_MAX;
use m12w_core::raster::SourceMemoire;
use m12w_core::traitement::{Crochets, traiter};
use m12w_core::travail::Travail;
use std::io::{self, Write};
use std::panic;
use std::sync::Mutex;

/// Le crochet de panique et le lieu mémorisé sont globaux au processus, les tests tournent en parallèle : un seul à la fois.
static SERIE: Mutex<()> = Mutex::new(());

type Res = Result<(), String>;

/// Prend la série, installe le crochet de la garde (le même que `main`), et rend le verrou à garder pour la durée du test.
fn en_serie() -> std::sync::MutexGuard<'static, ()> {
    let verrou = SERIE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    installer_le_crochet_de_panique();
    verrou
}

/// Lance `travail` sous garde et rend (code, ce qui est parti sur stderr).
fn sous_garde(travail: impl FnOnce() -> i32) -> (i32, String) {
    let mut erreur: Vec<u8> = Vec::new();
    let code = proteger(travail, &mut erreur);
    (code, String::from_utf8_lossy(&erreur).into_owned())
}

/// Sépare `ERROR: erreur interne du filtre (<cause>, <fichier:ligne>)\n` en (cause, lieu).
fn decouper(ligne: &str) -> Result<(String, String), String> {
    let interieur = ligne
        .strip_prefix("ERROR: erreur interne du filtre (")
        .and_then(|s| s.strip_suffix(")\n"))
        .ok_or_else(|| format!("la ligne n'a pas la forme attendue : {ligne:?}"))?;
    let (cause, lieu) = interieur
        .rsplit_once(", ")
        .ok_or_else(|| format!("pas de lieu : {ligne:?}"))?;
    Ok((cause.to_owned(), lieu.to_owned()))
}

#[test]
fn un_travail_qui_aboutit_rend_son_code_et_ne_dit_rien() {
    let _s = en_serie();
    assert_eq!(sous_garde(|| 0), (0, String::new()));
    assert_eq!(sous_garde(|| 1), (1, String::new()));
}

#[test]
fn un_panic_donne_une_seule_ligne_error_et_le_code_d_echec() -> Res {
    let _s = en_serie();
    let (code, ligne) = sous_garde(|| panic!("boum"));
    assert_eq!(code, CODE_ECHEC, "un panic n'est jamais un succès");
    assert_eq!(ligne.matches('\n').count(), 1, "UNE ligne : {ligne:?}");
    let (cause, lieu) = decouper(&ligne)?;
    assert_eq!(cause, "boum");
    let (fichier, numero) = lieu
        .rsplit_once(':')
        .ok_or_else(|| format!("lieu sans numéro de ligne : {lieu:?}"))?;
    assert!(
        fichier.ends_with("garde/tests.rs"),
        "le lieu est celui du panic, pas de la garde : {lieu}"
    );
    assert!(
        numero.parse::<u32>().map_err(|e| e.to_string())? > 0,
        "{lieu}"
    );
    Ok(())
}

#[test]
fn le_code_d_echec_tient_dans_un_exit_code() {
    assert_eq!(u8::try_from(CODE_ECHEC), Ok(CODE_ECHEC_U8));
    assert_eq!(
        CODE_ECHEC, 1,
        "le code de main.c pour un travail qui échoue"
    );
}

#[test]
fn un_panic_formate_dit_sa_cause() -> Res {
    let _s = en_serie();
    let valeur = 7_u32;
    let (code, ligne) = sous_garde(|| panic!("indice {valeur} hors de la table"));
    assert_eq!(code, CODE_ECHEC);
    assert_eq!(decouper(&ligne)?.0, "indice 7 hors de la table");
    Ok(())
}

#[test]
fn une_charge_sans_texte_est_dite_sans_message() -> Res {
    let _s = en_serie();
    let (code, ligne) = sous_garde(|| panic::panic_any(42_u32));
    assert_eq!(code, CODE_ECHEC);
    assert_eq!(decouper(&ligne)?.0, "panique sans message");
    Ok(())
}

/// La cause d'un panic vient du programme (un `expect`, une indexation, un débordement) mais aussi de ce qu'il a lu : elle passe par le
/// même assainissement que toute ligne du journal, sinon un octet de contrôle d'un titre ferait deux lignes pour cupsd.
#[test]
fn la_cause_est_assainie_comme_toute_ligne_du_journal() -> Res {
    let _s = en_serie();
    let (code, ligne) = sous_garde(|| panic!("titre \x1b[31m\nfaux ERROR: autre ligne\r"));
    assert_eq!(code, CODE_ECHEC);
    assert_eq!(ligne.matches('\n').count(), 1, "{ligne:?}");
    assert!(
        !ligne.contains('\x1b') && !ligne.contains('\r'),
        "{ligne:?}"
    );
    assert!(
        ligne.contains("titre ?[31m?faux ERROR: autre ligne?"),
        "{ligne:?}"
    );
    Ok(())
}

#[test]
fn une_cause_enorme_est_tronquee_a_la_limite_du_journal() {
    let _s = en_serie();
    let enorme = "x".repeat(MESSAGE_MAX.saturating_mul(3));
    let (code, ligne) = sous_garde(|| panic!("{enorme}"));
    assert_eq!(code, CODE_ECHEC);
    assert!(
        ligne.len() <= MESSAGE_MAX.saturating_add("ERROR: \n".len()),
        "{} octets",
        ligne.len()
    );
    assert!(ligne.ends_with('\n') && ligne.starts_with("ERROR: erreur interne du filtre ("));
}

/// stderr peut être fermé (cupsd mort) : le code d'échec reste, et l'échec d'écriture n'est pas un second panic.
#[test]
fn un_stderr_en_panne_ne_change_pas_le_code() {
    struct Casse;
    impl Write for Casse {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let _s = en_serie();
    assert_eq!(proteger(|| panic!("boum"), &mut Casse), CODE_ECHEC);
}

/// Un crochet du travail qui panique, branché comme `main` branche l'hôte : la panique traverse `traiter`, la garde la rattrape, la ligne
/// dit la cause, le code est celui d'un échec. Sans la garde le processus mourrait avec le message par défaut de Rust.
#[test]
fn un_crochet_qui_panique_pendant_le_travail_est_rattrape() -> Res {
    struct Crochet;
    impl Crochets for Crochet {
        fn ligne(&mut self, _: &[u8]) {
            panic!("le crochet de journal est tombé");
        }
    }
    let _s = en_serie();
    let travail = Travail {
        titre: b"essai".to_vec(),
        reglages_pjl: Vec::new(),
        econo: false,
        duplex_manuel: false,
    };
    // Un flux qui n'est pas un raster : le travail ÉCHOUE, donc il parle, donc il appelle le crochet.
    let (code, ligne) = sous_garde(|| {
        let mut sortie: Vec<u8> = Vec::new();
        let bilan = traiter(
            SourceMemoire::new(b"ceci n'est pas un raster"),
            &travail,
            &mut sortie,
            &mut Crochet,
        );
        i32::from(!bilan.reussi)
    });
    assert_eq!(code, CODE_ECHEC);
    assert_eq!(decouper(&ligne)?.0, "le crochet de journal est tombé");
    Ok(())
}
