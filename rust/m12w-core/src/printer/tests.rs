//! Les tests de `printer` : le port de `tests/unit/test_printer.c` (le C joue ses lignes sur stderr capté par `dup2`, le Rust sur un
//! `Vec<u8>` qui est le journal), plus ce que le Rust ajoute (D19 : la composition avec une écriture bornée ; D20 : les deux preuves).
//!
//! L'horloge est celle d'un [`Monde`] : elle n'avance que si le test le dit ou si la pompe simulée fait passer du temps. Aucun test ne
//! dort. Les captures réelles de la M12w (`tests/unit/retour-reel/`) sont jouées telles quelles.

use super::*;
use crate::erreurs::Erreur;
use crate::flux::{Flux, Sortie};
use crate::travail::Travail;
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;

// ---------------------------------------------------------------------------------------------------------------- le monde simulé

/// L'heure et l'arrêt d'un banc. `Cell` ICI (un test) et nulle part dans la bibliothèque : c'est la pompe simulée qui fait avancer
/// l'heure que l'imprimante lit, donc les deux se partagent un état, ce que D19 évite dans le code livré.
struct Monde {
    now: Cell<u64>,
    appels_arret: Cell<u64>,
    arret_a: Cell<Option<u64>>,
}

impl Monde {
    fn new(now: u64) -> Self {
        Self {
            now: Cell::new(now),
            appels_arret: Cell::new(0),
            arret_a: Cell::new(None),
        }
    }

    fn avance(&self, ms: u64) {
        self.now.set(self.now.get().saturating_add(ms));
    }
}

struct HorlogeDe<'a>(&'a Monde);

impl Horloge for HorlogeDe<'_> {
    fn maintenant_ms(&mut self) -> u64 {
        self.0.now.get()
    }
}

struct ArretDe<'a>(&'a Monde);

impl Arret for ArretDe<'_> {
    fn demande(&mut self) -> bool {
        self.0
            .appels_arret
            .set(self.0.appels_arret.get().saturating_add(1));
        self.0.arret_a.get().is_some_and(|t| self.0.now.get() >= t)
    }
}

/// Une pompe qui rejoue un calendrier d'arrivées, puis une fermeture éventuelle ; le temps passe quand rien ne vient. Les dates sont
/// RELATIVES au premier tour de pompe (comme `base` dans le banc C) : un test pose son calendrier, laisse passer du temps, et la date
/// 5000 reste « 5 s après que l'imprimante a commencé à pomper ».
struct PompeDe<'a> {
    monde: &'a Monde,
    arrivees: VecDeque<(u64, Vec<u8>)>,
    ferme_a: Option<u64>,
    base: Option<u64>,
    ferme: bool,
    tampon: Vec<u8>,
    appels: u64,
    /// Tours demandés à 0 ms (le rafraîchissement d'une frontière, le vidage).
    delais_nuls: u64,
    /// Tours demandés hors de `1..=PAS_MS` (et pas à 0) : jamais d'attente sans borne.
    mauvais_delais: u64,
    dernier_delai: u32,
}

impl<'a> PompeDe<'a> {
    fn new(monde: &'a Monde) -> Self {
        Self {
            monde,
            arrivees: VecDeque::new(),
            ferme_a: None,
            base: None,
            ferme: false,
            tampon: Vec::new(),
            appels: 0,
            delais_nuls: 0,
            mauvais_delais: 0,
            dernier_delai: 0,
        }
    }

    /// Une pompe dont le calendrier est donné d'un coup : `(date relative en ms, octets)`.
    fn avec(monde: &'a Monde, arrivees: &[(u64, &[u8])]) -> Self {
        let mut p = Self::new(monde);
        for (dans, octets) in arrivees {
            p.arrive(*dans, octets);
        }
        p
    }

    /// Des octets qui arrivent `dans` ms après le premier tour de pompe (après les arrivées de même date déjà prévues).
    fn arrive(&mut self, dans: u64, octets: &[u8]) {
        if self.arrivees.back().is_none_or(|(t, _)| *t <= dans) {
            self.arrivees.push_back((dans, octets.to_vec()));
            return;
        }
        let pos = self
            .arrivees
            .iter()
            .position(|(t, _)| *t > dans)
            .unwrap_or(self.arrivees.len());
        self.arrivees.insert(pos, (dans, octets.to_vec()));
    }

    /// Le canal se ferme `dans` ms après le premier tour de pompe, une fois les arrivées prévues livrées.
    fn ferme_dans(&mut self, dans: u64) {
        self.ferme_a = Some(dans);
    }
}

impl Pompe for PompeDe<'_> {
    fn tour(&mut self, delai_ms: u32) -> Tour<'_> {
        let maintenant = self.monde.now.get();
        let base = *self.base.get_or_insert(maintenant);
        self.appels = self.appels.saturating_add(1);
        self.dernier_delai = delai_ms;
        if delai_ms == 0 {
            self.delais_nuls = self.delais_nuls.saturating_add(1);
        } else if delai_ms > PAS_MS {
            self.mauvais_delais = self.mauvais_delais.saturating_add(1);
        }
        assert!(self.appels < 3_000_000, "attente sans borne");
        if self.ferme {
            return Tour::Ferme;
        }
        let horizon = maintenant.saturating_add(u64::from(delai_ms));
        if let Some((a, _)) = self.arrivees.front()
            && base.saturating_add(*a) <= horizon
            && let Some((a, octets)) = self.arrivees.pop_front()
        {
            if base.saturating_add(a) > maintenant {
                self.monde.now.set(base.saturating_add(a));
            }
            self.tampon = octets;
            return Tour::Octets(&self.tampon);
        }
        if self.arrivees.is_empty()
            && let Some(f) = self.ferme_a
            && base.saturating_add(f) <= horizon
        {
            if base.saturating_add(f) > maintenant {
                self.monde.now.set(base.saturating_add(f));
            }
            self.ferme = true;
            return Tour::Ferme;
        }
        self.monde.avance(u64::from(delai_ms));
        Tour::Rien
    }
}

/// L'horloge qui laisse passer du temps ENTRE deux lectures (ce que la vraie fait pendant un traitement) : `pas` ms à chaque lecture.
struct HorlogePas<'a> {
    monde: &'a Monde,
    pas: &'a Cell<u64>,
}

impl Horloge for HorlogePas<'_> {
    fn maintenant_ms(&mut self) -> u64 {
        let v = self.monde.now.get();
        self.monde.avance(self.pas.get());
        v
    }
}

/// Un journal qui date chaque ligne à l'heure du monde : pour prouver QUAND une ligne s'écrit, pas seulement qu'elle s'écrit.
struct JournalDate<'a> {
    monde: &'a Monde,
    lignes: Vec<(u64, String)>,
}

impl Journal for JournalDate<'_> {
    fn ecrire(&mut self, ligne: &[u8]) {
        self.lignes.push((
            self.monde.now.get(),
            String::from_utf8_lossy(ligne).into_owned(),
        ));
    }
}

/// Une pompe qui rend toujours des octets (un canal bavard) en comptant ses tours.
struct PompeBavarde {
    appels: u64,
}

impl Pompe for PompeBavarde {
    fn tour(&mut self, _delai_ms: u32) -> Tour<'_> {
        self.appels = self.appels.saturating_add(1);
        Tour::Octets(b"z")
    }
}

/// Une pompe qui ne dit rien et laisse le temps où il est : le canal est ouvert, aucun octet.
struct PompeInerte;

impl Pompe for PompeInerte {
    fn tour(&mut self, _delai_ms: u32) -> Tour<'_> {
        Tour::Rien
    }
}

/// Une pompe de banc minimale qui annonce la fermeture dès le premier tour, en comptant ses appels : c'est chaque ATTENTE du filtre qui
/// doit dire la fermeture au différé, pas la pompe.
struct PompeFermee {
    appels: u64,
}

impl Pompe for PompeFermee {
    fn tour(&mut self, _delai_ms: u32) -> Tour<'_> {
        self.appels = self.appels.saturating_add(1);
        Tour::Ferme
    }
}

type Imp<'a> = Imprimante<HorlogeDe<'a>, Vec<u8>>;

fn durees_avec_rebond(ms: u32) -> Durees {
    Durees::defauts().avec(Delai::Rebond, Duree::depuis_ms(ms))
}

fn mk(monde: &Monde, langue: Langue) -> Imp<'_> {
    Imprimante::nouvelle(
        durees_avec_rebond(500),
        langue,
        HorlogeDe(monde),
        Vec::new(),
    )
}

fn mk_avec<'a>(monde: &'a Monde, durees: Durees, langue: Langue, preuve: Preuve) -> Imp<'a> {
    Imprimante::avec_preuve(durees, langue, preuve, HorlogeDe(monde), Vec::new())
}

/// Ce qui a été écrit depuis le dernier appel.
fn sortie<H: Horloge>(imp: &mut Imprimante<H, Vec<u8>>) -> String {
    String::from_utf8_lossy(&std::mem::take(imp.journal_mut())).into_owned()
}

fn trame_dev(code: u32, en_ligne: Option<&str>) -> String {
    match en_ligne {
        Some(o) => {
            format!("@PJL USTATUS DEVICE\r\nCODE={code}\r\nDISPLAY=\"x\"\r\nONLINE={o}\r\n\x0c")
        }
        None => format!("@PJL USTATUS DEVICE\r\nCODE={code}\r\nDISPLAY=\"x\"\r\n\x0c"),
    }
}

fn feed_str<H: Horloge>(imp: &mut Imprimante<H, Vec<u8>>, s: &str) {
    imp.alimenter(s.as_bytes());
}

fn feed_dev<H: Horloge>(imp: &mut Imprimante<H, Vec<u8>>, code: u32, en_ligne: Option<&str>) {
    feed_str(imp, &trame_dev(code, en_ligne));
}

fn fixture(nom: &str) -> Result<Vec<u8>, String> {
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

/// Les lignes qui COMMENCENT par `prefixe`, fin de ligne comprise : `"INFO:\n"` compte les effacements, `"INFO:"` tous les INFO.
fn lignes_commencant_par(sortie: &str, prefixe: &str) -> usize {
    sortie
        .split_inclusive('\n')
        .filter(|l| l.starts_with(prefixe))
        .count()
}

fn nombre_de_lignes(sortie: &str) -> usize {
    sortie.matches('\n').count()
}

/// Chaque `STATE: -x-error` retire un `STATE: +x-error` posé avant lui, jamais deux posés à la fois, jamais `STATE: none` ni un signe
/// absent ; `final_` : plus rien de posé à la fin.
fn lignes_etat_equilibrees(sortie: &str, final_: bool) -> bool {
    let mut posees: Vec<&str> = Vec::new();
    for ligne in sortie.split_inclusive('\n') {
        let Some(ligne) = ligne.strip_suffix('\n') else {
            return false; // une ligne sans fin n'est pas une ligne de cupsd
        };
        let Some(etat) = ligne.strip_prefix("STATE: ") else {
            continue;
        };
        let (pose, corps) = if let Some(c) = etat.strip_prefix('+') {
            (true, c)
        } else if let Some(c) = etat.strip_prefix('-') {
            (false, c)
        } else {
            return false;
        };
        let Some(raison) = corps.strip_suffix("-error") else {
            return false;
        };
        if raison.is_empty() || !raison.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
            return false;
        }
        match (pose, posees.iter().position(|p| *p == raison)) {
            (true, None) => posees.push(raison),
            (false, Some(i)) => {
                posees.swap_remove(i);
            }
            _ => return false,
        }
    }
    !final_ || posees.is_empty()
}

const EN_41102: &str = "The printer is waiting for a sheet in the manual feed tray: load one.";
const FR_41102: &str =
    "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la.";
const FINAL_41102: &str = "STATE: -media-needed-error\nINFO:\n";

/// La ligne DEBUG du plafond dit la règle telle qu'elle est, et les tests qui suivent la prouvent : un changement qui ne tient plus est
/// refusé EN ENTIER, un plus court peut encore passer (à 199 lignes : trois refusées, une acceptée), le retrait d'une raison posée et
/// le retrait final passent toujours (voir `le_plafond_de_lignes`).
const LIGNE_DEBUG_PLAFOND: &str = "DEBUG: plafond de 200 lignes d'état pour ce travail : un changement qui ne tient plus dans ce qui reste est refusé en entier (un plus court peut encore passer) ; le retrait d'une raison posée (STATE: -) et le retrait final passent toujours\n";

fn pose_en_fr(langue: Langue) -> String {
    let texte = if langue == Langue::En {
        EN_41102
    } else {
        FR_41102
    };
    format!(
        "DEBUG: état ignoré : code 10209, imprimante en ligne\nSTATE: +media-needed-error\nINFO: {texte}\n"
    )
}

// ------------------------------------------------------------------------------------------------------------ captures réelles

/// La séquence réelle d'un travail manuel de 2 pages (26/10) : INFO STATUS 10209 TRUE, DEVICE 10023 TRUE, JOB START, DEVICE 41102
/// ONLINE=FALSE. Seul 41102 se voit ; 10209 (repos de la M12w) dit une ligne DEBUG ; 10023 est « prêt » et n'a rien à retirer ; JOB
/// START ne dit rien d'un état.
#[test]
fn la_capture_reelle_d_un_travail_manuel() -> Result<(), String> {
    let cap = fixture("essai-A-manuel-JOB-START-41102.bin")?;
    assert_eq!(cap.len(), 207);
    for langue in [Langue::En, Langue::Fr] {
        let monde = Monde::new(1000);
        let mut imp = mk(&monde, langue);
        imp.alimenter(&cap);
        let pose = sortie(&mut imp);
        assert_eq!(pose, pose_en_fr(langue));
        imp.terminer();
        let retrait = sortie(&mut imp);
        assert_eq!(retrait, FINAL_41102);
        // la pose et le retrait se répondent
        assert!(lignes_etat_equilibrees(&format!("{pose}{retrait}"), true));
    }
    // la sortie ne dépend pas du découpage : une coupe à CHAQUE position, puis un octet à la fois
    for coupe in 0..=cap.len() {
        let monde = Monde::new(1000);
        let mut imp = mk(&monde, Langue::En);
        let (a, b) = cap.split_at(coupe);
        imp.alimenter(a);
        imp.alimenter(b);
        assert_eq!(sortie(&mut imp), pose_en_fr(Langue::En), "coupe à {coupe}");
    }
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    for octet in &cap {
        imp.alimenter(std::slice::from_ref(octet));
    }
    assert_eq!(sortie(&mut imp), pose_en_fr(Langue::En));
    Ok(())
}

#[test]
fn les_autres_captures_reelles() -> Result<(), String> {
    let un_etat = |langue: Langue, nom: &str, octets: usize| -> Result<(Monde, Vec<u8>), String> {
        let _ = langue;
        let cap = fixture(nom)?;
        assert_eq!(cap.len(), octets, "{nom}");
        Ok((Monde::new(1000), cap))
    };

    // repos : 10209 TRUE est inconnu, une ligne DEBUG ; rien à retirer
    let (monde, cap) = un_etat(Langue::Fr, "repos-10209.bin", 56)?;
    let mut imp = mk(&monde, Langue::Fr);
    imp.alimenter(&cap);
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        "DEBUG: état ignoré : code 10209, imprimante en ligne\n"
    );

    // la réponse à INFO STATUS après un travail : 41102 FALSE, même état affiché que par une trame DEVICE
    let (monde, cap) = un_etat(Langue::Fr, "etat-41102-apres-travail.bin", 63)?;
    let mut imp = mk(&monde, Langue::Fr);
    imp.alimenter(&cap);
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {FR_41102}\n")
    );
    imp.terminer();
    assert_eq!(sortie(&mut imp), FINAL_41102);

    // deux réponses INFO STATUS dont une périmée : le même 10209 deux fois = UNE ligne
    let (monde, cap) = un_etat(Langue::En, "deux-INFO-STATUS-dont-une-perimee.bin", 112)?;
    let mut imp = mk(&monde, Langue::En);
    imp.alimenter(&cap);
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        "DEBUG: état ignoré : code 10209, imprimante en ligne\n"
    );

    // réponses dans l'ordre inverse : PAGECOUNT n'est pas un état, puis INFO STATUS
    let (monde, cap) = un_etat(Langue::En, "pagecount-puis-info-status.bin", 83)?;
    let mut imp = mk(&monde, Langue::En);
    imp.alimenter(&cap);
    assert_eq!(
        sortie(&mut imp),
        "DEBUG: état ignoré : code 10209, imprimante en ligne\n"
    );
    assert_eq!(imp.observer().analyseur.trames, 1);

    // des trames qui ne sont pas des états : aucune ligne. PAGECOUNT seul n'est aucune trame ; la réponse à ECHO en est une, mais
    // pas un état : elle ne produit ni STATE: ni INFO: ni DEBUG:, quel que soit le jeton.
    for (nom, trames) in [
        ("pagecount-seul-sans-trame-d-etat.bin", 0),
        ("echo-jeton-avec-pagecount-perime.bin", 1),
    ] {
        let cap = fixture(nom)?;
        assert!(!cap.is_empty(), "{nom}");
        let monde = Monde::new(1000);
        let mut imp = mk(&monde, Langue::En);
        imp.alimenter(&cap);
        imp.terminer();
        assert_eq!(sortie(&mut imp), "", "{nom}");
        assert_eq!(imp.observer().analyseur.trames, trames, "{nom}");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ comportement de l'émetteur d'états

#[test]
fn on_n_ecrit_qu_au_changement() {
    let monde = Monde::new(10_000);
    let mut imp = mk(&monde, Langue::En);

    // mille trames identiques = une pose
    for _ in 0..1000 {
        feed_dev(&mut imp, 41102, Some("FALSE"));
    }
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert_eq!(imp.observer().lignes, 2);

    // même raison, autre texte (recto-verso manuel) : le texte seul change, la raison n'est pas reposée
    monde.avance(500);
    feed_dev(&mut imp, 40120, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "INFO: Manual duplex: flip the printed stack and load it again in the manual feed tray.\n"
    );

    // autre raison : retrait, pose, texte, dans cet ordre
    monde.avance(500);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"
    );

    // « prêt » retire ce que NOUS avions posé et efface le message ; rien d'autre
    monde.avance(500);
    feed_dev(&mut imp, 10023, Some("TRUE"));
    assert_eq!(sortie(&mut imp), "STATE: -cover-open-error\nINFO:\n");

    // prêt à nouveau : plus rien à retirer
    monde.avance(500);
    feed_dev(&mut imp, 10001, Some("TRUE"));
    feed_dev(&mut imp, 10003, Some("TRUE"));
    imp.terminer();
    assert_eq!(sortie(&mut imp), "");
}

#[test]
fn chaque_raison_de_la_table_avec_son_texte_en_anglais_et_en_francais() {
    let chaque = [
        (40021, "cover-open"),
        (40060, "other"),
        (40120, "media-needed"),
        (40600, "toner-empty"),
        (41003, "media-empty"),
        (41150, "media-needed"),
        (42001, "media-jam"),
        (42005, "cover-open"),
        (50005, "connecting-to-device"),
    ];
    for langue in [Langue::En, Langue::Fr] {
        for (code, raison) in chaque {
            let monde = Monde::new(5000);
            let mut imp = mk(&monde, langue);
            feed_dev(&mut imp, code, Some("FALSE"));
            let st = states::consulter(code, EnLigne::Faux, langue);
            assert!(st.connu);
            assert_eq!(st.raison, Some(raison));
            assert_eq!(
                sortie(&mut imp),
                format!(
                    "STATE: +{raison}-error\nINFO: {}\n",
                    st.texte.unwrap_or("?")
                ),
                "{code}"
            );
        }
    }
}

#[test]
fn les_codes_inconnus() {
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);

    // famille 41 hors table : media-needed, avec « (code N) » écrit par nous
    feed_dev(&mut imp, 41300, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "STATE: +media-needed-error\nINFO: The printer is waiting for paper: check the paper tray. (code 41300)\n"
    );
    monde.avance(500);
    feed_dev(&mut imp, 40099, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nSTATE: +other-error\nINFO: The printer reports an error that needs attention: turn it off, then on again. (code 40099)\n"
    );
    monde.avance(500);
    feed_dev(&mut imp, 12345, Some("FALSE"));
    assert_eq!(sortie(&mut imp), "INFO: Printer offline (code 12345)\n");
    imp.terminer();
    assert_eq!(sortie(&mut imp), "STATE: -other-error\nINFO:\n");

    // en ligne ou sans indication, code inconnu : une ligne DEBUG, JAMAIS un état ; et un état posé n'est pas effacé
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.avance(500);
    feed_dev(&mut imp, 10209, Some("TRUE"));
    feed_dev(&mut imp, 10209, Some("TRUE"));
    feed_dev(&mut imp, 12345, Some("TRUE"));
    feed_dev(&mut imp, 12345, None);
    feed_dev(&mut imp, 12345, None);
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nDEBUG: état ignoré : code 10209, imprimante en ligne\nDEBUG: état ignoré : code 12345, imprimante en ligne\nDEBUG: état ignoré : code 12345, sans indication de ligne\n"
        )
    );
    imp.terminer();
    assert_eq!(sortie(&mut imp), FINAL_41102);

    // fatal : même affichage, avec la raison de la table ; la sortie 1 n'est pas ici
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::Fr);
    feed_dev(&mut imp, 50003, Some("FALSE"));
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        "STATE: +connecting-to-device-error\nINFO: Erreur interne de l'imprimante : éteignez-la puis rallumez-la.\nSTATE: -connecting-to-device-error\nINFO:\n"
    );
}

/// Un code inconnu répété ne s'écrit qu'une fois ; après un AUTRE état entre-temps, le revoir est un fait nouveau.
#[test]
fn un_code_inconnu_repete_apres_un_etat_connu() {
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 10209, Some("TRUE"));
    feed_dev(&mut imp, 10209, Some("TRUE"));
    monde.now.set(2000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(3000);
    feed_dev(&mut imp, 10209, Some("TRUE"));
    feed_dev(&mut imp, 10209, Some("TRUE"));
    let sortie = sortie(&mut imp);
    assert_eq!(
        lignes_commencant_par(&sortie, "DEBUG: état ignoré : code 10209"),
        2
    );
    assert_eq!(lignes_commencant_par(&sortie, "STATE: "), 1);
}

#[test]
fn les_jobs_et_les_pages_ne_disent_rien() {
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_str(&mut imp, "@PJL USTATUS JOB\r\nSTART\r\n\x0c");
    feed_str(
        &mut imp,
        "@PJL USTATUS JOB\r\nEND\r\nPAGES=2\r\nRESULT=OK\r\n\x0c",
    );
    feed_str(
        &mut imp,
        "@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\x0c",
    );
    feed_str(&mut imp, "@PJL USTATUS PAGE\r\nPAGES=3\r\n\x0c");
    imp.terminer();
    assert_eq!(sortie(&mut imp), "");

    // Une trame JOB ou PAGE qui PORTERAIT un CODE n'est pas un état : l'analyseur la remet avec son code, c'est ici qu'on la laisse
    // passer sans rien afficher, et sans retirer l'état affiché (une trame « prêt » d'un autre genre ne le défait pas).
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    feed_str(
        &mut imp,
        "@PJL USTATUS JOB\r\nCODE=10001\r\nONLINE=TRUE\r\nSTART\r\n\x0c",
    );
    feed_str(
        &mut imp,
        "@PJL USTATUS PAGE\r\nCODE=40021\r\nONLINE=FALSE\r\nPAGES=1\r\n\x0c",
    );
    monde.now.set(9000);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert_eq!(imp.observer().stats.differes, 0);
    assert!(imp.observer().montre.actif);
}

// ----------------------------------------------------------------------------------------------------------------- anti-rebond

#[test]
fn l_anti_rebond() {
    // A écrit à t=1000 ; B arrive à t=1100 : différé. Il s'écrit au premier tick après t=1500, pas avant.
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(1100);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    monde.now.set(1499);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert_eq!(imp.observer().stats.differes, 1);
    monde.now.set(1500);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"
    );
    assert!(imp.observer().en_attente.is_none()); // le différé écrit est consommé
    imp.tick();
    imp.tick();
    assert_eq!(sortie(&mut imp), "");

    // Cinquante trames identiques à l'état affiché, dans le délai : rien n'est différé (ce n'est pas un changement).
    let monde = Monde::new(30_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    for _ in 0..50 {
        monde.avance(5);
        feed_dev(&mut imp, 41102, Some("FALSE"));
    }
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert_eq!(imp.observer().stats.differes, 0);
    assert!(imp.observer().en_attente.is_none());

    // A, B, A à moins de 500 ms : silence total, le différé est annulé par le retour à l'état affiché
    let monde = Monde::new(10_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(10_100);
    feed_dev(&mut imp, 10023, Some("TRUE"));
    monde.now.set(10_200);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(20_000);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );

    // le dernier différé gagne : B puis C dans la fenêtre, seul C s'écrit
    let monde = Monde::new(30_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(30_050);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    monde.now.set(30_100);
    feed_dev(&mut imp, 42000, Some("FALSE"));
    monde.now.set(30_600);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nSTATE: -media-needed-error\nSTATE: +media-jam-error\nINFO: Paper jam at the input: remove the jammed sheet.\n"
        )
    );

    // un différé échu est écrit AVANT les évènements de l'arrivage suivant, et n'écrase pas ce qui vient ensuite
    let monde = Monde::new(40_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(40_100);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    monde.now.set(41_000);
    // échu : le capot s'écrit, puis « prêt » est trop proche de cette écriture : différé
    feed_dev(&mut imp, 10023, Some("TRUE"));
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nSTATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"
        )
    );
    monde.now.set(41_500);
    imp.alimenter(&[]); // octets vides : le temps a passé
    assert_eq!(sortie(&mut imp), "STATE: -cover-open-error\nINFO:\n");

    // la fin de travail oublie ce qui était différé : rien n'est écrit en plus du retrait
    let monde = Monde::new(50_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(50_010);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    imp.terminer();
    monde.now.set(99_999);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n{FINAL_41102}")
    );

    // le délai vient de la durée configurée, ici le plancher
    let monde = Monde::new(60_000);
    let mut imp = mk_avec(&monde, durees_avec_rebond(50), Langue::En, Preuve::Echo);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(60_049);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    monde.now.set(60_050);
    imp.tick();
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "STATE: +"), 2);
}

// -------------------------------------------------------------------------------------------------------------- plafond de lignes

#[test]
fn le_plafond_de_lignes() {
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    // deux états qui alternent, chaque changement après le délai : 2 lignes la première fois, puis 3 par changement. Le 67e remplit
    // exactement le plafond (2 + 66 x 3 = 200) ; le 68e (3 lignes de plus) est refusé EN ENTIER.
    for i in 0..67 {
        monde.avance(500);
        feed_dev(
            &mut imp,
            if i % 2 == 0 { 41102 } else { 40021 },
            Some("FALSE"),
        );
    }
    assert_eq!(imp.observer().lignes, 200);
    for i in 0..1000 {
        monde.avance(500);
        feed_dev(
            &mut imp,
            if i % 2 == 0 { 40021 } else { 41102 },
            Some("FALSE"),
        );
    }
    let sortie_complete = sortie(&mut imp);
    let o = imp.observer();
    assert_eq!(o.lignes, 200);
    assert_eq!(
        lignes_commencant_par(&sortie_complete, "STATE:")
            + lignes_commencant_par(&sortie_complete, "INFO:"),
        200
    );
    assert_eq!(lignes_commencant_par(&sortie_complete, "DEBUG:"), 1);
    assert!(sortie_complete.contains(LIGNE_DEBUG_PLAFOND));
    // un changement sur deux est une vraie tentative : l'autre est l'état déjà affiché
    assert!(o.stats.supprimes >= 500);
    assert!(lignes_etat_equilibrees(&sortie_complete, false));
    // media-needed est encore posé : le retrait final reste à écrire
    assert!(!lignes_etat_equilibrees(&sortie_complete, true));
    // ce qui est posé à la fin est le 67e état (41102, media-needed) : le retrait final passe outre le plafond
    imp.terminer();
    assert_eq!(sortie(&mut imp), FINAL_41102);

    // la pose isolée d'une raison est retenue par le plafond comme le reste, mais le retrait ne l'est jamais
    let mut imp = mk(&monde, Langue::En);
    imp.c.lignes = LIGNES_MAX;
    assert_eq!(imp.poser(b"media-needed"), Pose::Tue);
    assert!(imp.observer().posees.is_empty());
    imp.retirer(b"media-needed");
    assert_eq!(sortie(&mut imp), LIGNE_DEBUG_PLAFOND);

    // Le plafond compte les lignes DU changement : à 199, un changement de 3 lignes ne tient pas et est refusé en entier (ni le retrait
    // de l'ancienne raison, ni la pose de la nouvelle, ni le texte), une pose d'une ligne tient, et le retrait d'une raison que nous
    // avons posée passe quand même le plafond atteint.
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    imp.c.lignes = 199;
    monde.now.set(2000);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    let got = sortie(&mut imp);
    assert_eq!(imp.observer().lignes, 199);
    assert_eq!(lignes_commencant_par(&got, "STATE: -"), 0);
    // le seul de la première annonce
    assert_eq!(lignes_commencant_par(&got, "STATE: +"), 1);
    assert_eq!(lignes_commencant_par(&got, "DEBUG: plafond"), 1);
    assert_eq!(imp.observer().montre.raison, "media-needed"); // affichage inchangé
    let pose_aa = imp.poser(b"aa");
    let lignes_apres_aa = imp.observer().lignes;
    let pose_bb = imp.poser(b"bb");
    imp.retirer(b"aa");
    assert_eq!(pose_aa, Pose::Posee);
    assert_eq!(lignes_apres_aa, 200);
    assert_eq!(pose_bb, Pose::Tue);
    assert_eq!(sortie(&mut imp), "STATE: +aa-error\nSTATE: -aa-error\n");
}

// ------------------------------------------------------------------------------------------------------------ canal retour fermé

/// Un canal fermé n'a plus de trame à venir : l'anti-rebond n'a plus d'objet, et le changement d'état DIFFÉRÉ s'écrit tout de suite
/// ([`Imprimante::fermer`]). Sans cela le dernier état lu n'était jamais affiché : deux trames lues d'un bloc, la seconde dans le délai,
/// puis la fin de fichier (rouge intermittent de tests/e2e/test_states.py, test_nine_distinct_states_in_a_row).
#[test]
fn le_canal_ferme_ecrit_le_dernier_etat() {
    // LE cas qui rougissait : deux trames dans la MÊME lecture, la seconde tombe dans le délai (différée), puis la fermeture. Un tick
    // dans le délai n'écrit rien : seule la fermeture fait paraître la seconde.
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    let deux = format!(
        "{}{}",
        trame_dev(12345, Some("FALSE")),
        trame_dev(41102, Some("FALSE"))
    );
    feed_str(&mut imp, &deux);
    assert!(imp.observer().en_attente.is_some());
    monde.now.set(1010);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        "STATE: +other-error\nINFO: Printer offline (code 12345)\n"
    );
    imp.fermer();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: -other-error\nSTATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    let o = imp.observer();
    assert!(o.en_attente.is_none());
    assert_eq!(o.montre.raison, "media-needed"); // l'affichage est le dernier état lu
    assert!(o.ferme);
    assert_eq!(o.stats.differes, 1);
    imp.terminer();
    assert_eq!(sortie(&mut imp), FINAL_41102);

    // la fermeture PENDANT les 500 ms d'anti-rebond (un réveil au repos y perdait encore le dernier changement) : B arrive à 100 ms de
    // l'écriture de A, la fermeture à 200 ms ; le délai n'est pas échu et B s'écrit quand même
    let monde = Monde::new(5000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(5100);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    monde.now.set(5200);
    imp.tick(); // le réveil au repos, lui, n'écrit rien dans le délai
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert!(imp.observer().en_attente.is_some());
    imp.fermer();
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"
    );
    assert_eq!(imp.observer().montre.raison, "cover-open");

    // idempotente : une seconde fermeture, mille autres, n'écrivent rien de plus ; après la fermeture rien n'est plus différé
    for _ in 0..1000 {
        imp.fermer();
    }
    assert_eq!(sortie(&mut imp), "");
    monde.now.set(5210);
    // 10 ms après la dernière écriture : avant la fermeture il aurait été différé
    feed_dev(&mut imp, 10023, Some("TRUE"));
    assert_eq!(sortie(&mut imp), "STATE: -cover-open-error\nINFO:\n");
    assert!(imp.observer().en_attente.is_none());
    assert_eq!(imp.observer().stats.differes, 1); // le seul différé est celui de B

    // rien de différé : aucune ligne (c'est le cas du jeu d'or, `3</dev/null`, et de tout travail sans changement d'état en cours)
    let monde = Monde::new(7000);
    let mut imp = mk(&monde, Langue::En);
    imp.fermer();
    assert_eq!(sortie(&mut imp), "");
    assert_eq!(imp.observer().lignes, 0);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let _ = sortie(&mut imp);
    imp.fermer();
    assert_eq!(sortie(&mut imp), "");

    // A, B, A dans le délai : le différé a été annulé par le retour à l'état affiché, la fermeture n'a rien à écrire
    let monde = Monde::new(8000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(8100);
    feed_dev(&mut imp, 10023, Some("TRUE"));
    monde.now.set(8200);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    imp.fermer();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );

    // après `terminer` (qui a tout retiré et jeté le différé), la fermeture n'écrit rien : jamais une raison posée APRÈS le retrait final
    let monde = Monde::new(9000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(9010);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    imp.terminer();
    imp.fermer();
    let got = sortie(&mut imp);
    assert_eq!(
        got,
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n{FINAL_41102}")
    );
    assert!(lignes_etat_equilibrees(&got, true));

    // un retour à « prêt » différé s'écrit aussi : le dernier état lu est « prêt », l'écran doit le dire (et non « bac manuel »)
    let monde = Monde::new(11_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(11_100);
    feed_dev(&mut imp, 10023, Some("TRUE"));
    assert!(imp.observer().en_attente.is_some());
    imp.fermer();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n{FINAL_41102}")
    );
    assert!(!imp.observer().montre.actif);

    // PLAFOND : le différé écrit à la fermeture est budgété comme toute ligne. Il lui faut 3 lignes (STATE: -, STATE: +, INFO:).
    for lignes in 195..=200_u32 {
        let monde = Monde::new(20_000);
        let mut imp = mk(&monde, Langue::En);
        feed_dev(&mut imp, 41102, Some("FALSE"));
        imp.c.lignes = lignes;
        monde.now.set(20_100);
        feed_dev(&mut imp, 40021, Some("FALSE")); // différé
        assert!(imp.observer().en_attente.is_some());
        imp.fermer();
        let got = sortie(&mut imp);
        let o = imp.observer();
        assert!(o.en_attente.is_none());
        assert!(o.lignes <= LIGNES_MAX); // jamais une 201e ligne
        if lignes + 3 <= LIGNES_MAX {
            assert_eq!(o.lignes, lignes + 3);
            assert_eq!(o.montre.raison, "cover-open"); // sous le plafond, le différé s'écrit
            assert_eq!(lignes_commencant_par(&got, "DEBUG:"), 0);
        } else {
            assert_eq!(o.lignes, lignes); // refusé EN ENTIER : ni retrait, ni pose, ni texte
            assert_eq!(o.montre.raison, "media-needed"); // au plafond, l'affichage reste
            assert_eq!(lignes_commencant_par(&got, "STATE: -"), 0);
            // le seul de la première annonce
            assert_eq!(lignes_commencant_par(&got, "STATE: +"), 1);
            assert_eq!(lignes_commencant_par(&got, "DEBUG: plafond"), 1);
        }
        assert!(lignes_etat_equilibrees(&got, false));
    }

    // à 199 : le différé de 3 lignes est refusé, la ligne DEBUG le dit UNE fois (une seconde fermeture ne la répète pas), et le retrait
    // final passe quand même le plafond : l'écran n'est jamais laissé avec une raison posée
    let monde = Monde::new(30_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    imp.c.lignes = 199;
    monde.now.set(30_100);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    imp.fermer();
    imp.fermer();
    imp.terminer();
    let got = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&got, "DEBUG: plafond"), 1);
    assert_eq!(lignes_commencant_par(&got, "STATE: +"), 1);
    assert_eq!(lignes_commencant_par(&got, "STATE: -"), 1); // le retrait final seulement
    assert!(lignes_etat_equilibrees(&got, true));
    assert_eq!(imp.observer().stats.supprimes, 1);

    // à 199 un différé d'UNE ligne (même raison, texte autre : un code inconnu de la même famille) tient : il passe à 200
    let monde = Monde::new(40_000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 12345, Some("FALSE"));
    imp.c.lignes = 199;
    monde.now.set(40_100);
    feed_dev(&mut imp, 12346, Some("FALSE"));
    assert!(imp.observer().en_attente.is_some());
    imp.fermer();
    assert_eq!(imp.observer().lignes, 200);
    assert_eq!(
        sortie(&mut imp),
        "STATE: +other-error\nINFO: Printer offline (code 12345)\nINFO: Printer offline (code 12346)\n"
    );
}

// ------------------------------------------------------------------------------------------------------- tableau des raisons

#[test]
fn le_tableau_des_raisons_posees() {
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    let huit = ["aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh"];
    for r in huit {
        assert_eq!(imp.poser(r.as_bytes()), Pose::Posee);
    }
    assert_eq!(imp.poser(b"aa"), Pose::Posee); // déjà posée : pas de seconde ligne
    assert_eq!(imp.observer().posees.len(), 8);
    assert_eq!(imp.poser(b"ii"), Pose::Refusee); // la 9e : refusée, sans plantage
    assert_eq!(imp.poser(b"jj"), Pose::Refusee);
    assert_eq!(imp.observer().posees.len(), 8);
    assert_eq!(imp.observer().stats.refuses, 2);
    assert_eq!(
        sortie(&mut imp),
        "STATE: +aa-error\nSTATE: +bb-error\nSTATE: +cc-error\nSTATE: +dd-error\nSTATE: +ee-error\nSTATE: +ff-error\nSTATE: +gg-error\nSTATE: +hh-error\nDEBUG: raison d'état refusée : trop de raisons posées à la fois\n"
    );

    // retirer en libère une ; une raison jamais posée par nous n'est jamais retirée
    imp.retirer(b"dd");
    imp.retirer(b"dd");
    imp.retirer(b"connecting-to-device"); // le mot du backend USB : jamais à nous
    assert_eq!(imp.poser(b"ii"), Pose::Posee);
    assert_eq!(sortie(&mut imp), "STATE: -dd-error\nSTATE: +ii-error\n");

    // fin : tout, une fois, dans l'ordre inverse de la pose, sans « none »
    imp.terminer();
    imp.terminer();
    let got = sortie(&mut imp);
    assert_eq!(
        got,
        "STATE: -ii-error\nSTATE: -hh-error\nSTATE: -gg-error\nSTATE: -ff-error\nSTATE: -ee-error\nSTATE: -cc-error\nSTATE: -bb-error\nSTATE: -aa-error\n"
    );
    assert!(!got.contains("none"));

    // une raison qui pourrait injecter une ligne ou un second mot est refusée, rien n'est écrit
    let mauvaises: [&[u8]; 12] = [
        b"",
        b"Media",
        b"media needed",
        b"x\nSTATE: +evil",
        b"x\r\n",
        b"-x",
        b"x_y",
        b"x1",
        b"x;y",
        "é".as_bytes(),
        b"media-needed-error\n",
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ];
    let mut imp = mk(&monde, Langue::En);
    for r in mauvaises {
        assert_eq!(
            imp.poser(r),
            Pose::Refusee,
            "{}",
            String::from_utf8_lossy(r)
        );
    }
    assert!(imp.observer().posees.is_empty());
    imp.terminer();
    let got = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&got, "STATE:"), 0);
    assert_eq!(lignes_commencant_par(&got, "DEBUG:"), 1); // une ligne, pas une par refus
    assert_eq!(nombre_de_lignes(&got), 1);
}

// ------------------------------------------------------------------------------------------------------------------- hostilité

#[test]
fn rien_de_ce_que_dit_l_imprimante_n_atteint_le_journal() {
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    // un titre piégé dans une trame JOB, un DISPLAY qui cherche à fabriquer une ligne STATE: et un texte à lui, une trame qui commence
    // mal : rien de tout cela n'atteint le journal
    feed_str(
        &mut imp,
        "@PJL USTATUS JOB\r\nSTART\r\nNAME=\"x CODE=40021\"\r\n\x0c",
    );
    feed_str(
        &mut imp,
        "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"ZZ-SECRET-ZZ\r\nSTATE: +evil-error\r\nINFO: pwned\"\r\nONLINE=TRUE\r\n\x0c",
    );
    feed_str(
        &mut imp,
        "@PJL USTATUS DEVICE\r\nDISPLAY=\"CODE=40021\"\r\nONLINE=FALSE\r\n\x0c",
    );
    feed_str(
        &mut imp,
        "@PJL USTATUS DEVICE\r\nCODE=41102\r\nDISPLAY=\"ZZ-SECRET-ZZ\"\r\nONLINE=FALSE\r\n\x0c",
    );
    imp.terminer();
    let got = sortie(&mut imp);
    assert_eq!(
        got,
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n{FINAL_41102}")
    );
    assert!(!got.contains("SECRET") && !got.contains("evil") && !got.contains("pwned"));
}

// ------------------------------------------------------------------------------------------------------- D19 : la composition

/// L'écriture bornée du futur `emit`, en miniature : une [`Sortie`] qui, ENTRE deux écritures, tire ce qui est déjà arrivé sur la pompe
/// (délai 0), le donne à l'imprimante et lui demande si elle est en panne fatale. Elle tient UNE `&mut Imprimante` et UNE `&mut` pompe ;
/// c'est le [`Flux`] de la mission 9 qui l'appelle, avec ses vrais gabarits. Si D19 ne se composait pas, ce test ne compilerait pas.
struct EcritureBornee<'a, 'm> {
    imprimante: &'a mut Imp<'m>,
    pompe: &'a mut PompeDe<'m>,
    monde: &'m Monde,
    recu: Vec<u8>,
    pompages: Vec<Pompage>,
    questions_fatale: usize,
}

impl Sortie for EcritureBornee<'_, '_> {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        let pompage = self.imprimante.pomper(self.pompe, 0);
        self.pompages.push(pompage);
        self.questions_fatale = self.questions_fatale.saturating_add(1);
        if self.imprimante.fatale() {
            self.imprimante.dire_fatal();
            return Err(Erreur::Io);
        }
        let n = octets.len().min(7); // le transport avale par petits morceaux : beaucoup d'écritures
        self.recu
            .extend_from_slice(octets.get(..n).ok_or(Erreur::Io)?);
        self.monde.avance(10); // chaque écriture prend 10 ms
        Ok(n)
    }
}

#[test]
fn une_boucle_d_ecriture_borne_se_compose_avec_la_pompe_et_l_imprimante() -> Result<(), Erreur> {
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    let mut pompe = PompeDe::new(&monde);
    // l'imprimante manque de papier à +15 ms, puis tombe en panne fatale à +55 ms
    pompe.arrive(15, trame_dev(41102, Some("FALSE")).as_bytes());
    pompe.arrive(55, trame_dev(50003, Some("FALSE")).as_bytes());

    let travail = Travail {
        titre: b"essai de composition".to_vec(),
        reglages_pjl: b"@PJL SET DENSITY = 3\r\n".to_vec(),
        econo: false,
        duplex_manuel: false,
    };
    let mut flux = Flux::new(EcritureBornee {
        imprimante: &mut imp,
        pompe: &mut pompe,
        monde: &monde,
        recu: Vec::new(),
        pompages: Vec::new(),
        questions_fatale: 0,
    });
    // un préambule d'une centaine d'octets : une quinzaine d'écritures, donc la panne tombe EN COURS d'écriture
    let resultat = flux.debuter(&travail, 0);
    assert_eq!(resultat, Err(Erreur::Io));
    assert!(flux.coupe(), "des octets sont partis avant la panne");
    let sink = flux.into_sortie();
    // entre deux écritures, la pompe a été tirée à chaque fois, et la question « fatale ? » posée à chaque fois
    assert!(sink.questions_fatale >= 3);
    assert_eq!(sink.pompages.len(), sink.questions_fatale);
    assert!(sink.pompages.contains(&Pompage::Octets));
    assert!(sink.pompages.contains(&Pompage::Rien));
    assert!(!sink.recu.is_empty());
    // la `&mut Imprimante` est rendue : le test reprend la main sur la même instance
    let o = imp.observer();
    assert!(o.fatale);
    assert_eq!(o.att_classe, Classe::Fatale);
    assert!(o.fatal_dit);
    let ecrit = sortie(&mut imp);
    // la première trame a posé media-needed (écrit), la seconde est dans le délai de l'anti-rebond (différée) mais a déjà jugé l'état
    assert!(ecrit.starts_with(&format!(
        "STATE: +media-needed-error\nINFO: {EN_41102}\nERROR: l'imprimante signale une panne qu'attendre ne règle pas : "
    )));
    assert!(ecrit.ends_with("; le travail est abandonné\n"));
    assert_eq!(imp.observer().stats.differes, 1);
    imp.terminer();
    assert_eq!(sortie(&mut imp), FINAL_41102);
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------- la suite du port
//
// Le reste de `test_printer.c`, par thème : l'état et son affichage (`etat`), la sonde et l'attente d'intervention (`sonde`), la fin du
// travail, les frontières et la fermeture vue par chaque attente (`fin`).

mod etat;
mod fin;
mod sonde;

const TOK: &str = "1a2b-3c4d5e6f-0";
const ECHO_NOTRE: &str = "@PJL ECHO 1a2b-3c4d5e6f-0\r\n\x0c";
const ECHO_PERIME: &str = "@PJL ECHO 1a2b-3c4d5e6f-1\r\n\x0c";
const LIGNE_DOUCE: &str =
    "INFO: l'imprimante ne répond pas encore : attente de sa réponse (au plus 45 s)\n";
const LIGNE_DURE: &str = "ERROR: l'imprimante ne répond pas (aucune réponse en 45 s) : vérifiez qu'elle est allumée et reliée à ce Mac, éteignez-la puis rallumez-la, puis relancez l'impression\n";

const DEV_PRET: &str = "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\x0c";
const DEV_PAPIER: &str = "@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c";
const DEV_FATAL: &str = "@PJL USTATUS DEVICE\r\nCODE=50003\r\nONLINE=FALSE\r\n\x0c";
const JOB_DEBUT: &str = "@PJL USTATUS JOB\r\nSTART\r\n\x0c";
const PAGE: &str = "@PJL USTATUS PAGE\r\nPAGES=1\r\n\x0c";
const JOB_FIN_OK: &str = "@PJL USTATUS JOB\r\nEND\r\nNAME=\"x\"\r\nPAGES=1\r\nRESULT=OK\r\n\x0c";
const JOB_FIN_OK_ENTETE: &str = "@PJL USTATUS JOB END\r\nPAGES=1\r\nRESULT=OK\r\n\x0c";
const JOB_FIN_UTILISATEUR: &str = "@PJL USTATUS JOB\r\nEND\r\nRESULT=USER_CANCELED\r\n\x0c";
const JOB_FIN_ORDINATEUR: &str = "@PJL USTATUS JOB END\r\nRESULT=HOST_CANCELED\r\n\x0c";
const JOB_FIN_RESSOURCES: &str = "@PJL USTATUS JOB\r\nEND\r\nRESULT=RESOURCE_CANCELED\r\n\x0c";
const JOB_ANNULE_NU: &str = "@PJL USTATUS JOB CANCELED\r\n\x0c";
const JOB_ANNULE_CORPS: &str = "@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\x0c";
const JOB_FIN_SANS_RESULTAT: &str = "@PJL USTATUS JOB\r\nEND\r\nPAGES=1\r\n\x0c";
const JOB_FIN_ETRANGE: &str = "@PJL USTATUS JOB\r\nEND\r\nRESULT=SOMETHING\r\n\x0c";
const AVERT_60S: &str = "WARNING: l'imprimante n'a pas confirmé la fin du travail 60 s après l'épilogue : on ne peut pas savoir s'il a été imprimé\n";

/// Une imprimante armée du jeton de banc, aux durées par défaut (doux 5 s, dur 45 s, intervention 10 minutes, rebond 500 ms), dans un
/// monde à une heure quelconque : seules les différences comptent.
fn mk_probe(monde: &Monde) -> Imp<'_> {
    monde.now.set(1_000_000);
    let mut imp = mk(monde, Langue::En);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    imp
}

/// Comme `mk_probe`, avec les trois durées de la fin de travail au choix (0 : le défaut).
fn mk_p3(monde: &Monde, pre: u32, mid: u32, fin: u32) -> Imp<'_> {
    monde.now.set(1_000_000);
    let mut durees = durees_avec_rebond(500);
    if pre > 0 {
        durees = durees.avec(Delai::AttenteAvant, Duree::depuis_ms(pre));
    }
    if mid > 0 {
        durees = durees.avec(Delai::AttenteMilieu, Duree::depuis_ms(mid));
    }
    if fin > 0 {
        durees = durees.avec(Delai::FinDeTravail, Duree::depuis_ms(fin));
    }
    let mut imp = mk_avec(monde, durees, Langue::En, Preuve::Echo);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    imp
}

/// Le temps écoulé depuis `t0`.
fn depuis(monde: &Monde, t0: u64) -> u64 {
    monde.now.get().saturating_sub(t0)
}
