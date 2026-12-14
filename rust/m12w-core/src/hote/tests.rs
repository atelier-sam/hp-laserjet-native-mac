//! Les tests de l'hôte : le transport RÉEL et l'imprimante RÉELLE, ensemble, sur le faux système (`transport/faux.rs`). Rien ne dort : le
//! temps est celui du simulateur, donc « le refus arrive à 3000 ms » est une égalité.
//!
//! Ce que ces tests prouvent, que ni ceux du transport (qui parlent à un espion) ni ceux de l'imprimante (qui parlent à une pompe
//! scriptée) ne peuvent prouver : que les deux, branchés l'un sur l'autre par des emprunts disjoints (D19), donnent les mêmes octets, les
//! mêmes messages et les mêmes durées que `main.c` avec ses rappels et son pointeur partagé.

use super::{ENTREE, Hote, JournalFlux, RETOUR, SORTIE, principal, uri_sondee};
use crate::durees::{Delai, Duree, Durees};
use crate::flux::coupe_du_preambule;
use crate::printer::{FinDeTravail, Imprimante, Journal, jeton_d_execution};
use crate::raster::SourceMemoire;
use crate::raster::tests::{entete, page_brute};
use crate::spool::Spool;
use crate::states::Langue;
use crate::traitement::{Bilan, Crochets, traiter, traiter_hote};
use crate::transport::HorlogeSysteme;
use crate::transport::faux::{Canal, Evt, Faux};
use crate::travail::{self, Travail};
use crate::{erreurs::Erreur, ppd};
use m12w_sys::Systeme;
use std::path::PathBuf;

type Res = Result<(), String>;

/// Le pid que les bancs posent dans le jeton (le processus donne le sien).
const PID: u32 = 1234;

const DEV_PAPIER: &str = "@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c";
const DEV_PRET: &str = "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\x0c";
const DEV_FATAL: &str = "@PJL USTATUS DEVICE\r\nCODE=50003\r\nONLINE=FALSE\r\n\x0c";
const JOB_FIN_OK: &str = "@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\x0c";
const JOB_FIN_ANNULE: &str = "@PJL USTATUS JOB\r\nEND\r\nRESULT=USER_CANCELED\r\n\x0c";
const FR_41102: &str =
    "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la.";
const EN_41102: &str = "The printer is waiting for a sheet in the manual feed tray: load one.";

fn ko<E: std::fmt::Debug>(e: E) -> String {
    format!("{e:?}")
}

fn texte(octets: &[u8]) -> String {
    String::from_utf8_lossy(octets).into_owned()
}

fn compte(sortie: &str, prefixe: &str) -> usize {
    sortie
        .split_inclusive('\n')
        .filter(|l| l.starts_with(prefixe))
        .count()
}

/// Un flux raster d'une page.
fn raster() -> Result<Vec<u8>, String> {
    let h = entete(64, 16, 64);
    page_brute(&h, 16, false, false, true).map_err(ko)
}

/// Un flux raster d'une page dont le flux encodé fait plusieurs ko : de quoi remplir un tuyau de 1 ko en plein milieu de la page.
fn raster_gros() -> Result<Vec<u8>, String> {
    let h = entete(512, 512, 512);
    page_brute(&h, 512, false, false, true).map_err(ko)
}

fn travail_de_test() -> Travail {
    Travail {
        titre: b"essai".to_vec(),
        reglages_pjl: b"@PJL SET DENSITY = 3\r\n".to_vec(),
        econo: false,
        duplex_manuel: false,
    }
}

/// Le flux de HP : ce que le travail écrit sans transport ni imprimante.
fn flux_de_hp(raster: &[u8], t: &Travail) -> Vec<u8> {
    let mut sortie = Vec::new();
    let _ = traiter(SourceMemoire::new(raster), t, &mut sortie, &mut ());
    sortie
}

/// Le flux de HP avec la ligne d'écho de plus, au point de coupe de la porte : le flux exact d'un canal vivant.
fn avec_echo(hp: &[u8], jeton: &str) -> Result<Vec<u8>, String> {
    let coupe = coupe_du_preambule(hp).ok_or("le préambule n'a pas de point de coupe")?;
    Ok([
        hp.get(..coupe).unwrap_or_default(),
        b"@PJL ECHO ",
        jeton.as_bytes(),
        b"\r\n",
        hp.get(coupe..).unwrap_or_default(),
    ]
    .concat())
}

/// Le jeton que l'hôte arme au départ de l'horloge simulée (5000 ms).
fn jeton_attendu() -> String {
    jeton_d_execution(PID, 5_000_000_000, 0)
}

fn trame_echo(jeton: &str) -> Vec<u8> {
    format!("@PJL ECHO {jeton}\r\n\x0c").into_bytes()
}

/// Une sortie qui n'est jamais pleine : le fichier le plus grand possible.
fn sortie_libre() -> Faux {
    Faux::fichier(usize::MAX / 2)
}

fn imprimante<'s>(faux: &'s Faux, durees: Durees) -> Imprimante<HorlogeSysteme<'s, Faux>, Vec<u8>> {
    Imprimante::nouvelle(durees, Langue::En, HorlogeSysteme(faux), Vec::new())
}

/// Un travail joué de bout en bout sur `faux` : le raster vient de la mémoire, la sortie et le canal retour du faux système.
struct Jeu<'s> {
    bilan: Bilan,
    hote: Hote<'s, Faux, Vec<u8>>,
}

impl Jeu<'_> {
    fn journal(&self) -> String {
        texte(self.hote.imprimante().journal())
    }
}

fn jouer<'s>(faux: &'s Faux, durees: Durees, sonde: bool, raster: &[u8], t: &Travail) -> Jeu<'s> {
    let retour = faux.drapeaux_descripteur(RETOUR).ok().map(|_| RETOUR);
    let mut hote = Hote::new(faux, SORTIE, retour, imprimante(faux, durees));
    if sonde {
        hote.sonder_l_imprimante(PID);
    }
    let bilan = traiter_hote(
        SourceMemoire::new(raster),
        t,
        &mut hote,
        Spool::production(),
    );
    hote.terminer();
    Jeu { bilan, hote }
}

// ------------------------------------------------------------------------------------------------------------------ la garde d'URI

/// Port de `uri_guard` de `tests/unit/test_emit.c` : la liste est FERMÉE.
#[test]
fn la_garde_d_uri_est_une_liste_fermee() {
    for oui in [
        &b"usb://HP/LaserJet%20Pro%20M12w?serial=ABC"[..],
        b"usb:",
        b"socket://192.0.2.50:9100",
        b"socket:",
    ] {
        assert!(uri_sondee(Some(oui)), "{}", texte(oui));
    }
    for non in [
        &b""[..],
        b"ipp://imprimante.local/ipp/print",
        b"ipps://imprimante.local/ipp/print",
        b"dnssd://HP%20LaserJet._ipp._tcp.local./",
        b"lpd://192.0.2.50/queue",
        b"http://x/",
        b"file:///tmp/sortie",
        b"USB://HP/x",
        b" usb://HP/x",
        b"usb",
        b"usbx://HP/x",
        b"socket",
        b"sockets://x",
        b"xusb://HP/x",
    ] {
        assert!(!uri_sondee(Some(non)), "{}", texte(non));
    }
    assert!(!uri_sondee(None));
    // une URI qui n'est pas de l'UTF-8 se lit comme des octets, sans panique
    assert!(uri_sondee(Some(b"usb://\xff\xfe")));
    assert!(!uri_sondee(Some(b"\xffusb:")));
}

// ------------------------------------------------------------------------------------------------------------------ D19 : les deux ensemble

/// Hors d'une URI sondée : le flux de HP, ni jeton, ni ligne d'écho, ni attente, ni lecture du canal retour.
#[test]
fn sans_uri_sondee_le_flux_est_celui_de_hp() -> Res {
    let r = raster()?;
    let t = travail_de_test();
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    let jeu = jouer(&faux, Durees::defauts(), false, &r, &t);
    assert!(jeu.bilan.reussi);
    assert_eq!(faux.recu(), flux_de_hp(&r, &t));
    assert_eq!(jeu.hote.imprimante().jeton(), None);
    assert_eq!(faux.ecoule(), 0, "rien n'a attendu");
    assert_eq!(faux.lectures_retour(), 0, "le canal n'est jamais lu");
    assert_eq!(jeu.journal(), "PAGE: 1 1\n");
    Ok(())
}

/// URI sondée, imprimante qui répond : le flux de HP plus EXACTEMENT la ligne d'écho, le JOB END libère la sortie, aucune ligne de
/// journal que cupsd n'ait à lire.
#[test]
fn une_imprimante_qui_repond_donne_le_flux_de_hp_et_la_ligne_d_echo() -> Res {
    let r = raster()?;
    let t = travail_de_test();
    let jeton = jeton_attendu();
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(30, Evt::Retour(trame_echo(&jeton)));
    faux.a(500, Evt::Retour(JOB_FIN_OK.as_bytes().to_vec()));
    let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
    assert!(jeu.bilan.reussi, "{}", jeu.journal());
    assert_eq!(jeu.hote.imprimante().jeton(), Some(jeton.as_bytes()));
    assert_eq!(faux.recu(), avec_echo(&flux_de_hp(&r, &t), &jeton)?);
    assert!(jeu.hote.imprimante().a_repondu());
    assert_eq!(faux.ecoule(), 500, "on sort à l'arrivée du JOB END");
    assert_eq!(jeu.journal(), "PAGE: 1 1\n", "la seule ligne que cupsd lit");
    // les écritures du préambule sont séparées par la porte : la 1re part avant la réponse, la suite après
    let premiere = faux.ecritures().first().map(|e| e.0);
    let derniere = faux.ecritures().last().map(|e| e.0);
    assert_eq!(premiere, Some(0));
    assert_eq!(derniere, Some(30));
    // chaque délai passé à poll est entre 0 et 1000 ms : aucun rognage ne l'a rendu négatif ou démesuré
    assert!(faux.delais().iter().all(|d| (0..=1000).contains(d)));
    Ok(())
}

/// Un canal retour MORT (le `3</dev/null` de `lp` sans backend usb) : le flux de HP à l'octet près, et rien à attendre à la fin.
#[test]
fn un_canal_mort_donne_le_flux_de_hp_et_aucune_attente() -> Res {
    let r = raster()?;
    let t = travail_de_test();
    for canal in [Canal::DevNullMac, Canal::DevNullLinux, Canal::EcritureSeule] {
        let faux = sortie_libre().avec_retour(canal);
        let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
        assert!(jeu.bilan.reussi, "{canal:?} : {}", jeu.journal());
        assert_eq!(faux.recu(), flux_de_hp(&r, &t), "{canal:?}");
        assert!(!jeu.hote.imprimante().a_repondu(), "{canal:?}");
        assert_eq!(faux.ecoule(), 0, "{canal:?} : aucune attente");
        assert_eq!(jeu.journal(), "PAGE: 1 1\n", "{canal:?}");
    }
    // et un descripteur 3 absent : pas de canal du tout
    let faux = sortie_libre();
    let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
    assert!(jeu.bilan.reussi);
    assert_eq!(faux.recu(), flux_de_hp(&r, &t));
    assert!(!jeu.hote.transport().retour_ouvert());
    Ok(())
}

/// Une imprimante qui ne répond pas : la porte refuse au bout de `Sonde`, la 1re moitié du préambule (avec l'écho) est partie et RIEN
/// d'autre, un seul ERROR (celui de l'imprimante, la porte l'a déjà dit : le travail ne le répète pas).
#[test]
fn une_imprimante_muette_refuse_le_travail_apres_la_sonde() -> Res {
    let r = raster()?;
    let t = travail_de_test();
    let jeton = jeton_attendu();
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
    assert!(!jeu.bilan.reussi);
    assert_eq!(
        faux.ecoule(),
        u64::from(Delai::Sonde.defaut().ms()),
        "la sonde dure exactement Sonde"
    );
    let hp = flux_de_hp(&r, &t);
    let coupe = coupe_du_preambule(&hp).ok_or("pas de coupe")?;
    let attendu = [
        hp.get(..coupe).unwrap_or_default(),
        b"@PJL ECHO ",
        jeton.as_bytes(),
        b"\r\n",
    ]
    .concat();
    assert_eq!(faux.recu(), attendu, "la 1re moitié seule est partie");
    let journal = jeu.journal();
    assert_eq!(compte(&journal, "ERROR:"), 1, "{journal}");
    assert_eq!(
        compte(&journal, "INFO: l'imprimante ne répond pas encore"),
        1
    );
    assert!(jeu.hote.transport().porte_refusee());
    Ok(())
}

/// SIGTERM pendant la sonde : un INFO « arrêt demandé » et aucune ERROR, à la date exacte du signal.
#[test]
fn sigterm_pendant_la_sonde_est_un_info_pas_une_erreur() -> Res {
    let r = raster()?;
    let t = travail_de_test();
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(2000, Evt::Arret);
    let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
    assert!(!jeu.bilan.reussi);
    assert_eq!(faux.ecoule(), 2000);
    let journal = jeu.journal();
    assert_eq!(compte(&journal, "ERROR:"), 0, "{journal}");
    assert_eq!(
        compte(
            &journal,
            "INFO: arrêt demandé : écriture du préambule interrompu"
        ),
        1,
        "{journal}"
    );
    Ok(())
}

/// Une écriture BLOQUÉE quand une panne fatale est lue sur le canal retour : abandonnée à la date de la trame, un seul ERROR, celui de
/// l'imprimante. C'est le rappel `abort_fn` du C, sans pointeur partagé.
#[test]
fn une_panne_fatale_lue_pendant_une_ecriture_bloquee_l_abandonne() -> Res {
    let r = raster_gros()?;
    let t = travail_de_test();
    let jeton = jeton_attendu();
    assert!(flux_de_hp(&r, &t).len() > 4096, "le tuyau doit se remplir");
    let faux = Faux::tuyau(1024).avec_retour(Canal::Tuyau);
    faux.a(10, Evt::Retour(trame_echo(&jeton)));
    faux.a(2000, Evt::Retour(DEV_FATAL.as_bytes().to_vec()));
    let jeu = jouer(&faux, Durees::defauts(), true, &r, &t);
    assert!(!jeu.bilan.reussi);
    assert!(jeu.hote.transport().abandonnee());
    assert_eq!(faux.ecoule(), 2000, "abandonnée à l'arrivée de la panne");
    let journal = jeu.journal();
    assert_eq!(compte(&journal, "ERROR:"), 1, "{journal}");
    assert!(
        journal.contains("ERROR: l'imprimante signale une panne qu'attendre ne règle pas : "),
        "{journal}"
    );
    // l'abandon est relu au plus tous les 100 ms pendant le blocage
    assert!(faux.delais().iter().all(|d| (0..=1000).contains(d)));
    assert!(faux.delais().contains(&100));
    Ok(())
}

/// Une écriture BLOQUÉE sans fin : l'échéance `AttenteMilieu` expire, à la milliseconde, avec son texte ; la fin du travail n'est pas
/// écrite (elle ne ferait qu'attendre `Fermeture` de plus).
#[test]
fn une_ecriture_qui_expire_dit_pourquoi_et_n_ecrit_pas_la_fin() -> Res {
    let r = raster_gros()?;
    let t = travail_de_test();
    let jeton = jeton_attendu();
    let durees = Durees::defauts().avec(Delai::AttenteMilieu, Duree::depuis_ms(3000));
    let faux = Faux::tuyau(1024).avec_retour(Canal::Tuyau);
    faux.a(10, Evt::Retour(trame_echo(&jeton)));
    let jeu = jouer(&faux, durees, true, &r, &t);
    // un tuyau n'est prêt que s'il y reste ECRITURE_MAX (512) octets : il est « plein » dès qu'il en tient plus de 1024 - 512
    assert!(
        (513..=1024).contains(&faux.recu().len()),
        "le tuyau est plein : {}",
        faux.recu().len()
    );
    assert!(!jeu.bilan.reussi);
    assert_eq!(
        faux.ecoule(),
        3010,
        "10 ms de porte, puis 3000 ms sans progrès"
    );
    let journal = jeu.journal();
    assert_eq!(compte(&journal, "ERROR:"), 1, "{journal}");
    assert!(
        journal.contains("(aucun octet accepté en 3 s)"),
        "{journal}"
    );
    assert!(!jeu.hote.transport().abandonnee());
    assert_eq!(
        jeu.hote.transport().limite_atteinte(),
        Some(Duree::depuis_ms(3000))
    );
    assert!(jeu.hote.bloquee);
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------------ les crochets

/// Un hôte armé dont l'imprimante a déjà reçu `deja_la` du canal retour.
fn hote_arme<'s>(faux: &'s Faux, durees: Durees) -> Hote<'s, Faux, Vec<u8>> {
    let mut hote = Hote::new(faux, SORTIE, Some(RETOUR), imprimante(faux, durees));
    hote.sonder_l_imprimante(PID);
    hote
}

/// Fait lire à l'imprimante ce qui est sur le canal (un tour de pompe sans attente).
fn lire_le_canal(hote: &mut Hote<'_, Faux, Vec<u8>>) {
    for _ in 0..64 {
        let _ = hote.imprimante.pomper(&mut hote.transport, 0);
    }
}

#[test]
fn frontiere_ne_fait_rien_hors_d_une_uri_sondee() {
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(DEV_PAPIER.as_bytes().to_vec()));
    let mut hote = Hote::new(
        &faux,
        SORTIE,
        Some(RETOUR),
        imprimante(&faux, Durees::defauts()),
    );
    assert!(!hote.frontiere());
    assert_eq!(faux.ecoule(), 0);
    assert!(!hote.attendre_la_fin());
}

#[test]
fn frontiere_attend_l_intervention_puis_laisse_passer() {
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(DEV_PAPIER.as_bytes().to_vec()));
    faux.a(800, Evt::Retour(DEV_PRET.as_bytes().to_vec()));
    let mut hote = hote_arme(&faux, Durees::defauts());
    assert!(
        !hote.frontiere(),
        "l'intervention est faite : le travail continue"
    );
    assert_eq!(faux.ecoule(), 800);
}

#[test]
fn frontiere_refuse_une_panne_fatale_tout_de_suite() {
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(DEV_FATAL.as_bytes().to_vec()));
    let mut hote = hote_arme(&faux, Durees::defauts());
    assert!(hote.frontiere());
    assert_eq!(faux.ecoule(), 0);
    assert_eq!(compte(&texte(hote.imprimante().journal()), "ERROR:"), 1);
}

#[test]
fn frontiere_s_arrete_sur_sigterm_avec_un_info() {
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(DEV_PAPIER.as_bytes().to_vec()));
    faux.a(400, Evt::Arret);
    let mut hote = hote_arme(&faux, Durees::defauts());
    assert!(hote.frontiere());
    assert_eq!(faux.ecoule(), 400);
    let journal = texte(hote.imprimante().journal());
    assert_eq!(compte(&journal, "ERROR:"), 0, "{journal}");
    assert!(
        journal.contains(
            "INFO: arrêt demandé : le travail est interrompu pendant l'attente de l'imprimante\n"
        ),
        "{journal}"
    );
}

#[test]
fn frontiere_dit_l_echeance_sans_intervention() {
    let durees = Durees::defauts().avec(Delai::AttenteMilieu, Duree::depuis_ms(2000));
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(DEV_PAPIER.as_bytes().to_vec()));
    let mut hote = hote_arme(&faux, durees);
    assert!(hote.frontiere());
    assert_eq!(faux.ecoule(), 2000);
    assert_eq!(compte(&texte(hote.imprimante().journal()), "ERROR:"), 1);
}

#[test]
fn attendre_la_fin_juge_ce_que_l_imprimante_en_dit() {
    // elle n'a jamais répondu : rien à attendre (un canal muet ne dira rien)
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    let mut hote = hote_arme(&faux, Durees::defauts());
    assert!(!hote.attendre_la_fin());
    assert_eq!(faux.ecoule(), 0);

    for (trame, echec, ecoule) in [(JOB_FIN_OK, false, 300), (JOB_FIN_ANNULE, true, 300)] {
        let faux = sortie_libre().avec_retour(Canal::Tuyau);
        faux.a(0, Evt::Retour(trame_echo(&jeton_attendu())));
        faux.a(300, Evt::Retour(trame.as_bytes().to_vec()));
        let mut hote = hote_arme(&faux, Durees::defauts());
        lire_le_canal(&mut hote);
        assert!(hote.imprimante().a_repondu(), "{trame:?}");
        hote.epilogue_ecrit();
        assert_eq!(hote.attendre_la_fin(), echec, "{trame:?}");
        assert_eq!(faux.ecoule(), ecoule, "{trame:?}");
        let erreurs = compte(&texte(hote.imprimante().journal()), "ERROR:");
        assert_eq!(erreurs, usize::from(echec), "{trame:?}");
    }

    // SIGTERM pendant l'attente : un INFO, pas une ERROR
    let faux = sortie_libre().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(trame_echo(&jeton_attendu())));
    faux.a(900, Evt::Arret);
    let mut hote = hote_arme(&faux, Durees::defauts());
    lire_le_canal(&mut hote);
    hote.epilogue_ecrit();
    assert!(hote.attendre_la_fin());
    assert_eq!(faux.ecoule(), 900);
    let journal = texte(hote.imprimante().journal());
    assert!(
        journal.contains("INFO: arrêt demandé : l'attente de la fin du travail est interrompue\n"),
        "{journal}"
    );
    assert_eq!(compte(&journal, "ERROR:"), 0);
}

#[test]
fn ecriture_expliquee_ne_redit_rien_d_une_panne_inconnue() {
    // un backend mort (EPIPE) ou un fichier plein n'a pas de texte à l'imprimante : le travail garde le sien
    let faux = sortie_libre();
    let mut hote = Hote::new(&faux, SORTIE, None, imprimante(&faux, Durees::defauts()));
    for (e, fermeture) in [
        (Erreur::Io, false),
        (Erreur::Io, true),
        (Erreur::Stop, false),
        (Erreur::Timeout, false),
    ] {
        assert!(!hote.ecriture_expliquee(e, fermeture), "{e:?} {fermeture}");
    }
    assert!(!hote.imprimante_bloquee());
    assert_eq!(texte(hote.imprimante().journal()), "");
}

// ------------------------------------------------------------------------------------------------------------------ les captures réelles

fn capture(nom: &str) -> Result<Vec<u8>, String> {
    let chemin: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "tests",
        "unit",
        "retour-reel",
        nom,
    ]
    .iter()
    .collect();
    std::fs::read(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))
}

/// Les trames de `avant` sont déjà sur le canal à la marque de l'épilogue ; celles de `arrivees` arrivent à leur date (ms après la
/// marque). Le canal les livre `par` octets à la fois. Rend le verdict, la durée de l'attente et le journal APRÈS `terminer`.
fn rejouer(
    avant: &[u8],
    arrivees: &[(u64, &[u8])],
    par: usize,
    durees: Durees,
) -> (FinDeTravail, u64, String) {
    let faux = Faux::ouvert()
        .avec_retour(Canal::Tuyau)
        .avec_retour_deja_la(avant)
        .avec_lecture_max(par);
    for (t, trame) in arrivees {
        faux.a(*t, Evt::Retour(trame.to_vec()));
    }
    let mut hote = Hote::new(&faux, SORTIE, Some(RETOUR), imprimante(&faux, durees));
    hote.arme = true;
    let Hote {
        imprimante,
        transport,
        sys,
        ..
    } = &mut hote;
    imprimante.epilogue_ecrit(transport);
    let t0 = faux.ecoule();
    let mut arret = crate::transport::ArretSysteme(*sys);
    let verdict = imprimante.attendre_fin_de_travail(transport, &mut arret);
    let duree = faux.ecoule().saturating_sub(t0);
    hote.terminer();
    (verdict, duree, texte(hote.imprimante().journal()))
}

/// Le canal livre une capture RÉELLE d'un bloc, par 7 octets, puis un octet à la fois : le même verdict, à la même heure, le même
/// journal. Le transport ne change rien à ce que l'imprimante lit (P5, `travail-auto-1page.bin`).
#[test]
fn la_capture_reelle_d_un_travail_d_une_page_traverse_le_transport() -> Res {
    let cap = capture("travail-auto-1page.bin")?;
    assert_eq!(cap.len(), 300);
    let tranche = |a: usize, b: usize| cap.get(a..b).ok_or(format!("{a}..{b} hors de la capture"));
    let avant = tranche(0, 174)?;
    let page = tranche(174, 197)?;
    let fin = tranche(197, 241)?;
    let repos = tranche(241, 300)?;
    let arrivees: [(u64, &[u8]); 3] = [(6670, page), (6690, fin), (6780, repos)];

    let (v, d, journal) = rejouer(avant, &arrivees, usize::MAX, Durees::defauts());
    assert_eq!((v, d), (FinDeTravail::Fait, 6690));
    assert_eq!(
        journal, "DEBUG: état ignoré : code 10209, imprimante en ligne\n",
        "même sortie que la lecture directe de printer/tests/fin.rs"
    );
    for par in [7, 1] {
        let (v, d, j) = rejouer(avant, &arrivees, par, Durees::defauts());
        assert_eq!((v, d), (FinDeTravail::Fait, 6690), "par {par}");
        assert_eq!(j, journal, "par {par}");
    }
    Ok(())
}

/// La page tenue au bac manuel (41104, puis plus rien) : à l'échéance de l'intervention, l'état est l'erreur. Même issue d'un bloc, par 7
/// octets et par 1.
#[test]
fn la_capture_reelle_de_la_page_tenue_traverse_le_transport() -> Res {
    let tenue = capture("travail-manuel-page-tenue-41104.bin")?;
    assert_eq!(tenue.len(), 241);
    let durees = Durees::defauts().avec(Delai::AttenteMilieu, Duree::depuis_ms(300_000));
    let (v, d, journal) = rejouer(&tenue, &[], usize::MAX, durees);
    assert_eq!((v, d), (FinDeTravail::Echec, 300_000));
    assert_eq!(compte(&journal, "ERROR:"), 1, "{journal}");
    assert!(
        journal.contains(&format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")),
        "{journal}"
    );
    // chaque état posé est retiré par `terminer` : la file n'en garde aucun
    assert_eq!(
        compte(&journal, "STATE: +"),
        compte(&journal, "STATE: -"),
        "{journal}"
    );
    for par in [7, 1] {
        let (v, d, j) = rejouer(&tenue, &[], par, durees);
        assert_eq!((v, d), (FinDeTravail::Echec, 300_000), "par {par}");
        assert_eq!(j, journal, "par {par}");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------------ principal

fn args(titre: &str, options: &str) -> Vec<Vec<u8>> {
    args_octets(titre.as_bytes(), options)
}

/// Les cinq arguments de CUPS, le titre en octets (cupsd ne promet pas de l'UTF-8).
fn args_octets(titre: &[u8], options: &str) -> Vec<Vec<u8>> {
    [
        b"rastertom12w".as_slice(),
        b"1",
        b"sam",
        titre,
        b"1",
        options.as_bytes(),
    ]
    .iter()
    .map(|s| s.to_vec())
    .collect()
}

fn ppd_de_test() -> Vec<u8> {
    concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/m12w-min.ppd"
    )
    .as_bytes()
    .to_vec()
}

fn env_de<'a>(paires: &'a [(&'a str, Vec<u8>)]) -> impl Fn(&str) -> Option<Vec<u8>> + 'a {
    move |nom| {
        paires
            .iter()
            .find(|(n, _)| *n == nom)
            .map(|(_, v)| v.clone())
    }
}

/// Le faux système d'un filtre lancé par cupsd : le raster arrive sur l'entrée, la sortie est libre.
fn faux_de_cupsd(raster: &[u8], par: usize) -> Faux {
    let faux = sortie_libre()
        .avec_entree(Canal::Tuyau)
        .avec_lecture_max(par);
    faux.a(0, Evt::Entree(raster.to_vec()));
    faux.a(0, Evt::EntreeFerme);
    faux
}

/// Ce que `principal` doit écrire pour ce PPD, ce titre et ces options : le flux de HP du travail que `travail::creer` construit.
fn flux_de_hp_du_ppd(raster: &[u8], titre: &str, options: &str) -> Result<Vec<u8>, String> {
    let p = ppd::charger(std::path::Path::new(&texte(&ppd_de_test()))).map_err(ko)?;
    let t = travail::creer(titre.as_bytes(), options.as_bytes(), &p, &mut |_| {}).map_err(ko)?;
    Ok(flux_de_hp(raster, &t))
}

#[test]
fn principal_rend_le_flux_de_hp_hors_d_une_uri_sondee() -> Res {
    let r = raster()?;
    let attendu = flux_de_hp_du_ppd(&r, "essai", "")?;
    // l'entrée arrive d'un bloc, par morceaux de 100 octets, puis d'un octet à la fois : le même flux
    for par in [usize::MAX, 100, 1] {
        for uri in [
            None,
            Some("ipp://imprimante.local/ipp/print"),
            Some("file:///x"),
        ] {
            let faux = faux_de_cupsd(&r, par);
            let mut paires = vec![("PPD", ppd_de_test())];
            if let Some(u) = uri {
                paires.push(("DEVICE_URI", u.as_bytes().to_vec()));
            }
            let mut journal: Vec<u8> = Vec::new();
            let code = principal(&faux, &args("essai", ""), &env_de(&paires), &mut journal);
            assert_eq!(code, 0, "par {par} {uri:?} : {}", texte(&journal));
            assert_eq!(faux.recu(), attendu, "par {par} {uri:?}");
            assert_eq!(texte(&journal), "PAGE: 1 1\n", "par {par} {uri:?}");
        }
    }
    Ok(())
}

#[test]
fn principal_arme_sans_canal_retour_donne_aussi_le_flux_de_hp() -> Res {
    let r = raster()?;
    let attendu = flux_de_hp_du_ppd(&r, "essai", "")?;
    for canal in [Canal::Aucun, Canal::DevNullMac, Canal::DevNullLinux] {
        let faux = faux_de_cupsd(&r, usize::MAX).avec_retour(canal);
        let paires = [
            ("PPD", ppd_de_test()),
            ("DEVICE_URI", b"usb://HP/LaserJet%20Pro%20M12w".to_vec()),
        ];
        let mut journal: Vec<u8> = Vec::new();
        let code = principal(&faux, &args("essai", ""), &env_de(&paires), &mut journal);
        assert_eq!(code, 0, "{canal:?} : {}", texte(&journal));
        assert_eq!(faux.recu(), attendu, "{canal:?}");
        assert_eq!(faux.ecoule(), 0, "{canal:?} : aucune attente");
    }
    Ok(())
}

/// Le travail complet, tel que cupsd le lance sur une M12w branchée en USB : l'écho, la porte, le JOB END, la sortie 0.
#[test]
fn principal_arme_avec_une_imprimante_qui_repond_sort_a_son_job_end() -> Res {
    let r = raster()?;
    let hp = flux_de_hp_du_ppd(&r, "essai", "")?;
    let jeton = jeton_d_execution(std::process::id(), 5_000_000_000, 0);
    for par in [usize::MAX, 7, 1] {
        let faux = faux_de_cupsd(&r, usize::MAX)
            .avec_retour(Canal::Tuyau)
            .avec_lecture_max(par);
        faux.a(20, Evt::Retour(trame_echo(&jeton)));
        faux.a(400, Evt::Retour(JOB_FIN_OK.as_bytes().to_vec()));
        let paires = [
            ("PPD", ppd_de_test()),
            ("DEVICE_URI", b"usb://HP/LaserJet%20Pro%20M12w".to_vec()),
        ];
        let mut journal: Vec<u8> = Vec::new();
        let code = principal(&faux, &args("essai", ""), &env_de(&paires), &mut journal);
        assert_eq!(code, 0, "par {par} : {}", texte(&journal));
        assert_eq!(faux.recu(), avec_echo(&hp, &jeton)?, "par {par}");
        assert_eq!(faux.ecoule(), 400, "par {par}");
        assert_eq!(texte(&journal), "PAGE: 1 1\n", "par {par}");
    }
    Ok(())
}

/// Une imprimante muette : la durée de la sonde vient de l'ENVIRONNEMENT (octets), le refus est un code 1 et un ERROR.
#[test]
fn principal_lit_les_durees_dans_l_environnement() -> Res {
    let r = raster()?;
    let faux = faux_de_cupsd(&r, usize::MAX).avec_retour(Canal::Tuyau);
    let paires = [
        ("PPD", ppd_de_test()),
        ("DEVICE_URI", b"socket://192.0.2.50:9100".to_vec()),
        (Delai::Sonde.nom_env(), b"3000".to_vec()),
    ];
    let mut journal: Vec<u8> = Vec::new();
    let code = principal(&faux, &args("essai", ""), &env_de(&paires), &mut journal);
    assert_eq!(code, 1);
    assert_eq!(faux.ecoule(), 3000);
    let sortie = texte(&journal);
    assert_eq!(compte(&sortie, "ERROR:"), 1, "{sortie}");
    assert!(sortie.contains("(aucune réponse en 3 s)"), "{sortie}");
    Ok(())
}

/// LANG, LC_MESSAGES et LC_ALL choisissent la langue des états (la première variable non vide décide, `LC_ALL=C` l'emporte).
#[test]
fn principal_choisit_la_langue_comme_posix() -> Res {
    let r = raster()?;
    let jeton = jeton_d_execution(std::process::id(), 5_000_000_000, 0);
    for (variables, texte_attendu) in [
        (vec![("LANG", &b"fr_FR.UTF-8"[..])], FR_41102),
        (vec![("LC_MESSAGES", b"fr_CA")], FR_41102),
        (vec![("LC_ALL", b"fr_FR"), ("LANG", b"en_US")], FR_41102),
        (vec![("LC_ALL", b"C"), ("LANG", b"fr_FR.UTF-8")], EN_41102),
        (vec![("LANG", b"en_US.UTF-8")], EN_41102),
        (vec![], EN_41102),
    ] {
        let faux = faux_de_cupsd(&r, usize::MAX).avec_retour(Canal::Tuyau);
        faux.a(0, Evt::Retour(DEV_PAPIER.as_bytes().to_vec()));
        faux.a(10, Evt::Retour(trame_echo(&jeton)));
        faux.a(900, Evt::Retour(DEV_PRET.as_bytes().to_vec()));
        faux.a(1500, Evt::Retour(JOB_FIN_OK.as_bytes().to_vec()));
        let mut paires = vec![
            ("PPD", ppd_de_test()),
            ("DEVICE_URI", b"usb://HP/x".to_vec()),
        ];
        paires.extend(variables.iter().map(|(n, v)| (*n, v.to_vec())));
        let mut journal: Vec<u8> = Vec::new();
        let code = principal(&faux, &args("essai", ""), &env_de(&paires), &mut journal);
        let sortie = texte(&journal);
        assert_eq!(code, 0, "{variables:?} : {sortie}");
        assert!(
            sortie.contains(&format!("INFO: {texte_attendu}\n")),
            "{variables:?} : {sortie}"
        );
    }
    Ok(())
}

/// Les arguments d'abord, comme `main` : ni PPD lu, ni imprimante créée, ni octet écrit.
#[test]
fn principal_refuse_un_nombre_d_arguments_inattendu() {
    let usage = "ERROR: usage: rastertom12w job utilisateur titre copies options [fichier]\n";
    for n in [0, 1, 5, 8, 9] {
        let faux = sortie_libre();
        let mut journal: Vec<u8> = Vec::new();
        let paires = [("PPD", ppd_de_test())];
        let a: Vec<Vec<u8>> = (0..n).map(|i| format!("a{i}").into_bytes()).collect();
        let code = principal(&faux, &a, &env_de(&paires), &mut journal);
        assert_eq!(code, 1, "{n} arguments");
        assert_eq!(texte(&journal), usage, "{n} arguments");
        assert_eq!(faux.recu(), b"", "{n} arguments");
    }
}

#[test]
fn principal_dit_ce_qui_manque_ou_se_lit_mal() {
    let faux = sortie_libre();
    let a = args("essai", "");
    // PPD absente, puis vide
    for paires in [vec![], vec![("PPD", Vec::new())]] {
        let mut journal: Vec<u8> = Vec::new();
        assert_eq!(principal(&faux, &a, &env_de(&paires), &mut journal), 1);
        assert_eq!(
            texte(&journal),
            "ERROR: la variable PPD est absente : cupsd ne l'a pas fournie\n"
        );
    }
    // PPD illisible : le chemin est cité TEL QUEL, octets non UTF-8 compris, avec le texte du code d'erreur
    let paires = [("PPD", b"/nonexistent/\xff.ppd".to_vec())];
    let mut journal: Vec<u8> = Vec::new();
    assert_eq!(principal(&faux, &a, &env_de(&paires), &mut journal), 1);
    let attendu = [
        "ERROR: PPD « ".as_bytes(),
        b"/nonexistent/\xff.ppd",
        " » : ".as_bytes(),
        Erreur::Io.message().as_bytes(),
        b"\n",
    ]
    .concat();
    assert_eq!(journal, attendu);
    assert_eq!(faux.recu(), b"");
}

#[test]
fn principal_dit_le_fichier_raster_qu_il_ne_peut_pas_ouvrir() {
    let faux = sortie_libre();
    let mut a = args("essai", "");
    a.push(b"/nonexistent/entr\xe9e.ras".to_vec());
    let paires = [("PPD", ppd_de_test())];
    let mut journal: Vec<u8> = Vec::new();
    assert_eq!(principal(&faux, &a, &env_de(&paires), &mut journal), 1);
    assert_eq!(
        journal,
        [
            "ERROR: impossible d'ouvrir le fichier raster « ".as_bytes(),
            b"/nonexistent/entr\xe9e.ras",
            " »\n".as_bytes(),
        ]
        .concat()
    );
}

// « Avec un sixième argument, le raster vient de CE fichier et non de l'entrée standard » n'est PAS joué ici mais dans son propre
// processus : `tests/fichier_d_argv_6.rs`. POURQUOI. `principal` ouvre un VRAI fichier et passe son VRAI numéro de descripteur au faux
// système, qui donne un sens aux numéros 0, 1 et 3. Dans ce binaire, des dizaines de tests ouvrent et ferment des fichiers en
// parallèle (le PPD, les fixtures) : le numéro que reçoit le fichier dépend de l'instant, et une fois sur sept il tombait sur 3, le
// canal retour du faux, que rien ne rend jamais lisible : `SourceDescripteur` attendait cupsd sans fin sur une horloge fausse (51 Go
// puis 84 Go de mémoire, deux paniques du Mac). Occuper les numéros bas ne tient pas : un autre test les libère à tout moment.

/// Un titre qui n'est pas de l'UTF-8 ni une chaîne propre traverse `principal` sans panique ; une option inconnue du PPD est un
/// WARNING que cupsd lira, le travail continue.
#[test]
fn principal_passe_les_octets_du_titre_et_dit_les_options_inconnues() -> Res {
    let r = raster()?;
    let faux = faux_de_cupsd(&r, usize::MAX);
    let a = args_octets(b"Rapport \xe9t\xe9 \x1b[31m", "pjlDensity=9");
    let paires = [("PPD", ppd_de_test())];
    let mut journal: Vec<u8> = Vec::new();
    let code = principal(&faux, &a, &env_de(&paires), &mut journal);
    let sortie = texte(&journal);
    assert_eq!(code, 0, "{sortie}");
    assert!(
        sortie.starts_with(
            "WARNING: pjlDensity: valeur « 9 » inconnue du PPD, choix par défaut « 3 »\n"
        ),
        "{sortie}"
    );
    assert!(
        faux.recu()
            .windows(b"Rapport \xe9t\xe9  [31m".len())
            .any(|w| w == b"Rapport \xe9t\xe9  [31m"),
        "les octets du titre passent tels quels, le contrôle (ESC) devient une espace"
    );
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------------ le journal

#[test]
fn le_journal_de_production_ecrit_chaque_ligne_en_une_fois() {
    struct Espion(Vec<usize>, Vec<u8>);
    impl std::io::Write for Espion {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.len());
            self.1.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut j = JournalFlux(Espion(Vec::new(), Vec::new()));
    j.ecrire(b"INFO: un\n");
    j.ecrire(b"ERROR: deux\n");
    assert_eq!(j.0.0, vec![9, 12], "une écriture par ligne");
    assert_eq!(j.0.1, b"INFO: un\nERROR: deux\n");
    // un flux qui échoue ne fait pas échouer le filtre
    struct Casse;
    impl std::io::Write for Casse {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    JournalFlux(Casse).ecrire(b"INFO: perdu\n");
}

#[test]
fn les_descripteurs_du_filtre_sont_ceux_de_cups() {
    assert_eq!((ENTREE, SORTIE, RETOUR), (0, 1, 3));
}
