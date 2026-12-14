//! Les tests du transport, jouées sur le faux système (`faux.rs`) : le temps est simulé, aucun ne dort.
//!
//! Ils portent un à un les scénarios de `tests/unit/test_emit.c` (la table R17 de `docs/dev/RUST-ARCHITECTURE.md` dit lequel devient lequel)
//! et y ajoutent ce que le C ne pouvait pas dire : le temps est EXACT ici (« expire à 300 ms » est une égalité, pas une fenêtre de
//! tolérance), et chaque délai passé à `poll` est enregistré, donc les rognages de durée (`delai_i32`, `jusqu_a`) sont épinglés
//! pour la configuration optimisée (audit E : une mauvaise compilation de `pas()` par rustc 1.99.1 a déjà coûté cher).

use super::faux::{Canal, EFBIG, Evt, Faux, Plafonds, RETOUR, SORTIE};
use super::{
    ABANDON_MS, ArretSysteme, ECRITURE_MAX, GRACE_ARRET_MS, HorlogeSysteme, LECTURE_RETOUR,
    POLL_MS, Puits, SourceDescripteur, Transport, delai_i32, jusqu_a,
};
use crate::durees::Duree;
use crate::erreurs::Erreur;
use crate::flux::{Ecrit, Flux, PREAMBULE_MAX, Segment, Sortie, coupe_du_preambule};
use crate::pjl;
use crate::printer::{Arret, Horloge, Pompe, Tour};
use crate::raster::{ErreurSource, Source};
use crate::tampon::Tampon;
use crate::travail::Travail;
use crate::zjs::{self, Item, chunk, item};
use m12w_sys::{EAGAIN, EINTR, EINVAL, POLLHUP, POLLIN, POLLNVAL, PollFd, Systeme};
use std::cell::Cell;

type Res = Result<(), Erreur>;

/// Les octets qui, vus sur le canal retour, rendent la panne fatale pour l'espion (le vrai puits le décide d'une trame d'état).
const MARQUE_FATALE: &[u8] = b"FATAL";

fn plus1(n: u32) -> u32 {
    n.saturating_add(1)
}

fn dans(x: u64, bas: u64, haut: u64) -> bool {
    (bas..=haut).contains(&x)
}

/// `n` octets qui ne se répètent pas avant 251 : une coupe ou un doublon se voit.
fn motif(n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| u8::try_from(i.rem_euclid(251)).unwrap_or(0))
        .collect()
}

fn travail(titre: &[u8]) -> Travail {
    Travail {
        titre: titre.to_vec(),
        reglages_pjl: b"@PJL SET DENSITY = 3\r\n".to_vec(),
        econo: false,
        duplex_manuel: false,
    }
}

/// Le préambule que `Flux::debuter` écrit (assemblage 1).
fn preambule_attendu(t: &Travail) -> Result<Vec<u8>, Erreur> {
    let mut b = Tampon::new(PREAMBULE_MAX);
    pjl::preambule(&mut b, &t.titre, &t.reglages_pjl)?;
    zjs::ecrire_signature(&mut b)?;
    zjs::ecrire_chunk(
        &mut b,
        chunk::START_DOC,
        &[Item {
            genre: item::DMCOLLATE,
            valeur: 1,
        }],
    )?;
    Ok(b.into_octets())
}

fn fin_attendue() -> Result<Vec<u8>, Erreur> {
    let mut b = Tampon::new(PREAMBULE_MAX);
    zjs::ecrire_chunk(&mut b, chunk::END_DOC, &[])?;
    pjl::epilogue(&mut b)?;
    Ok(b.into_octets())
}

/// Le préambule avec la ligne d'écho insérée au point de coupe : ce que la 1re écriture porte de plus que HP.
fn preambule_avec_echo(pre: &[u8], jeton: &[u8]) -> Result<(Vec<u8>, usize), Erreur> {
    let coupe = coupe_du_preambule(pre).ok_or(Erreur::Io)?;
    let mut sortie = pre.get(..coupe).ok_or(Erreur::Io)?.to_vec();
    sortie.extend_from_slice(b"@PJL ECHO ");
    sortie.extend_from_slice(jeton);
    sortie.extend_from_slice(b"\r\n");
    let premier = sortie.len();
    sortie.extend_from_slice(pre.get(coupe..).ok_or(Erreur::Io)?);
    Ok((sortie, premier))
}

/// Le puits de test : il note tout ce que le transport lui dit et répond ce qu'on lui a scripté.
#[derive(Debug)]
struct Espion<'a> {
    faux: &'a Faux,
    octets: Vec<u8>,
    appels: Vec<usize>,
    quand: Vec<u64>,
    temps: u32,
    fermetures: u32,
    fatale: bool,
    consultee: Cell<u32>,
    verdict: Result<(), Erreur>,
    portes: u32,
    vu_a_la_porte: Vec<u8>,
    pompe_a: Option<u32>,
    pompe_vu: Vec<u8>,
}

impl<'a> Espion<'a> {
    fn new(faux: &'a Faux) -> Self {
        Self {
            faux,
            octets: Vec::new(),
            appels: Vec::new(),
            quand: Vec::new(),
            temps: 0,
            fermetures: 0,
            fatale: false,
            consultee: Cell::new(0),
            verdict: Ok(()),
            portes: 0,
            vu_a_la_porte: Vec::new(),
            pompe_a: None,
            pompe_vu: Vec::new(),
        }
    }
}

impl Puits for Espion<'_> {
    fn octets(&mut self, octets: &[u8]) {
        self.octets.extend_from_slice(octets);
        self.appels.push(octets.len());
        self.quand.push(self.faux.ecoule());
        if octets
            .windows(MARQUE_FATALE.len())
            .any(|w| w == MARQUE_FATALE)
        {
            self.fatale = true;
        }
    }

    fn temps(&mut self) {
        self.temps = plus1(self.temps);
    }

    fn ferme(&mut self) {
        self.fermetures = plus1(self.fermetures);
    }

    fn panne_fatale(&self) -> bool {
        self.consultee.set(plus1(self.consultee.get()));
        self.fatale
    }

    fn porte(&mut self, pompe: &mut dyn Pompe, _arret: &mut dyn Arret) -> Result<(), Erreur> {
        self.portes = plus1(self.portes);
        self.vu_a_la_porte = self.faux.recu();
        if let Some(d) = self.pompe_a
            && let Tour::Octets(b) = pompe.tour(d)
        {
            self.pompe_vu.extend_from_slice(b);
        }
        self.verdict
    }
}

/// Le transport et son espion, ensemble : c'est la `Sortie` que `Flux` écrit (le futur `Hote` fait de même avec l'imprimante).
struct Branche<'a> {
    transport: Transport<'a, Faux>,
    puits: Espion<'a>,
}

impl<'a> Branche<'a> {
    fn new(faux: &'a Faux, retour: Option<i32>) -> Self {
        Self {
            transport: Transport::new(faux, SORTIE, retour),
            puits: Espion::new(faux),
        }
    }

    fn ecrire(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        self.transport.ecrire_tout(octets, segment, &mut self.puits)
    }

    fn stall(&mut self, ms: u32) {
        self.transport.poser_stall(Duree::depuis_ms(ms));
    }
}

impl Sortie for Branche<'_> {
    fn ecrire(&mut self, _octets: &[u8]) -> Result<usize, Erreur> {
        Err(Erreur::Io) // jamais appelée : `ecrire_tout` est redéfinie plus bas
    }

    fn ecrire_tout(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        self.transport.ecrire_tout(octets, segment, &mut self.puits)
    }
}

/// Ce qu'un tour de pompe a rendu, détaché du tampon du transport.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Vu {
    Octets(Vec<u8>),
    Rien,
    Ferme,
}

fn tour(t: &mut impl Pompe, delai: u32) -> Vu {
    match t.tour(delai) {
        Tour::Octets(b) => Vu::Octets(b.to_vec()),
        Tour::Rien => Vu::Rien,
        Tour::Ferme => Vu::Ferme,
    }
}

// ───────────────────────────── l'écriture, sans borne ─────────────────────────────

#[test]
fn une_ecriture_part_par_morceaux_de_pipe_buf_et_arrive_entiere() {
    let faux = Faux::ouvert();
    let mut b = Branche::new(&faux, None);
    let data = motif(10_000);
    let e = b.ecrire(&data, Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert!(!e.coupe);
    assert_eq!(faux.recu(), data);
    let ecr = faux.ecritures();
    assert!(ecr.iter().all(|&(_, n)| n > 0 && n <= ECRITURE_MAX));
    assert_eq!(ecr.iter().map(|&(_, n)| n).sum::<usize>(), data.len());
    assert_eq!(
        faux.ecoule(),
        0,
        "une sortie qui avale ne coûte aucun temps"
    );
}

#[test]
fn une_tranche_vide_ne_demande_rien_au_systeme() {
    let faux = Faux::ouvert();
    let mut b = Branche::new(&faux, Some(RETOUR));
    let e = b.ecrire(&[], Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert!(faux.sondages().is_empty() && faux.ecritures().is_empty());
}

#[test]
fn une_sortie_en_fichier_a_la_limite_coupe_l_ecriture() {
    let faux = Faux::fichier(100);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(300), Segment::Corps);
    assert_eq!(e.resultat, Err(Erreur::Io));
    assert!(e.coupe, "100 octets sont partis : l'élément est coupé");
    assert_eq!(faux.recu().len(), 100);
    let faux = Faux::fichier(0);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(300), Segment::Corps);
    assert_eq!(e.resultat, Err(Erreur::Io));
    assert!(!e.coupe, "rien n'est parti : rien n'est coupé");
    assert_eq!(EFBIG, 27);
}

#[test]
fn une_sortie_invalide_ou_en_erreur_est_une_panne_pas_une_boucle() {
    let faux = Faux::ouvert().avec_sortie_invalide();
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(10), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Io), false));
    let faux = Faux::ouvert();
    faux.echec_sondage(EINVAL, 1);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(10), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Io), false));
}

#[test]
fn un_poll_interrompu_sans_arret_est_rejoue() {
    let faux = Faux::ouvert();
    faux.echec_sondage(EINTR, 3);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(1000), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(faux.recu(), motif(1000));
}

// ───────────────────────────── SIGTERM ─────────────────────────────

#[test]
fn l_arret_avant_le_premier_octet_s_arrete_des_que_le_backend_n_avale_pas() -> Res {
    let t = travail(b"arret");
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.leve_l_arret();
    let mut f = Flux::new(Branche::new(&faux, None));
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Stop));
    assert!(!f.commence() && !f.coupe(), "aucun octet n'est parti");
    assert_eq!(faux.ecoule(), POLL_MS, "un poll entier, puis l'arrêt");
    assert_eq!(f.terminer(), Ok(()));
    assert!(
        faux.recu().is_empty(),
        "rien n'est ajouté à un flux jamais commencé"
    );
    Ok(())
}

#[test]
fn l_arret_entre_deux_elements_ne_coupe_pas_le_flux() -> Res {
    let t = travail(b"entre");
    let faux = Faux::tuyau(65_536);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    let apres_preambule = faux.recu().len();
    faux.remplir();
    faux.leve_l_arret();
    assert_eq!(f.page(&motif(100)), Err(Erreur::Stop));
    assert!(f.commence() && !f.coupe());
    assert_eq!(
        faux.recu().len(),
        apres_preambule,
        "la page n'est pas partie"
    );
    faux.vider();
    assert_eq!(
        f.terminer(),
        Ok(()),
        "le backend avale : le flux est clos proprement"
    );
    let fin = fin_attendue()?;
    assert_eq!(faux.recu().get(apres_preambule..), Some(fin.as_slice()));
    Ok(())
}

#[test]
fn l_arret_en_pleine_page_laisse_deux_secondes_puis_coupe_le_flux() -> Res {
    let t = travail(b"milieu");
    let faux = Faux::tuyau(65_536);
    faux.a(300, Evt::Arret); // SIGTERM pendant qu'un poll attend
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    let avant = faux.recu().len();
    assert_eq!(f.page(&motif(300_000)), Err(Erreur::Stop));
    assert_eq!(
        faux.ecoule(),
        GRACE_ARRET_MS,
        "2 s depuis le DERNIER octet accepté (le tuyau s'est rempli à t=0), pas depuis SIGTERM"
    );
    assert!(
        f.coupe() && f.commence(),
        "des octets sont partis : le flux est coupé"
    );
    let parti = faux.recu().len();
    assert!(parti > avant && parti < avant.saturating_add(300_000));
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert_eq!(
        faux.recu().len(),
        parti,
        "rien n'est ajouté à un flux coupé"
    );
    assert!(!f.commence());
    Ok(())
}

#[test]
fn l_arret_pendant_que_le_backend_lit_encore_laisse_finir_l_ecriture() -> Res {
    let t = travail(b"lent");
    let faux = Faux::tuyau(4096);
    // ~100 Ko/s : 512 octets toutes les 5 ms
    faux.vide_regulierement(0, 5, 400, 512);
    faux.a(100, Evt::Arret);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    assert_eq!(f.page(&motif(100_000)), Ok(()));
    assert!(
        faux.arret_demande(),
        "SIGTERM est bien arrivé en cours d'écriture"
    );
    assert!(!f.coupe(), "un backend qui avale n'est jamais abandonné");
    assert!(dans(faux.ecoule(), 900, 1100), "{} ms", faux.ecoule());
    assert_eq!(f.terminer(), Ok(()));
    Ok(())
}

#[test]
fn sigterm_interrompt_un_poll_qui_attend_quand_rien_n_est_parti() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.a(300, Evt::Arret);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Stop), false));
    assert_eq!(
        faux.ecoule(),
        300,
        "EINTR : on s'arrête tout de suite, sans finir le poll"
    );
}

#[test]
fn un_canal_retour_bavard_ne_cache_pas_sigterm_quand_rien_n_est_parti() {
    // Revue terminale (11/11/2026) : SIGTERM arrive ENTRE deux poll (le drapeau est levé, aucun poll n'est interrompu), le tuyau
    // est plein et le backend parle sans cesse : chaque poll rend « prêt » grâce au canal retour, jamais `pret == 0` ni EINTR. Le
    // drapeau n'était relu qu'à ces deux endroits quand rien du tampon n'est parti : SIGTERM restait ignoré tant que le canal
    // parlait, jusqu'à la borne de blocage (ici aucune : jusqu'à la fin du bavardage + un poll entier).
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    for k in 1..=50u64 {
        faux.a(k.saturating_mul(10), Evt::Retour(b"x".to_vec()));
    }
    faux.leve_l_arret();
    let mut b = Branche::new(&faux, Some(RETOUR));
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Stop), false));
    assert!(
        faux.ecoule() < 100,
        "l'arrêt est vu au premier réveil du canal retour, pas après le dernier bavardage : {} ms",
        faux.ecoule()
    );
    assert!(
        faux.recu().is_empty(),
        "le tuyau est plein : rien n'est parti"
    );
}

#[test]
fn l_arret_pendant_une_attente_sans_progres_est_borne_par_le_delai_de_grace() {
    // Une moitié du tampon est partie, le backend ne lit plus : SIGTERM à 300 ms, mais on ne renonce qu'à 2 s.
    let faux = Faux::tuyau(2048);
    faux.a(300, Evt::Arret);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(10_000), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Stop), true));
    assert!(faux.ecoule() < 2500, "{} ms", faux.ecoule());
}

// ───────────────────────────── le backend meurt ─────────────────────────────

#[test]
fn le_backend_qui_meurt_en_pleine_page_coupe_le_flux() -> Res {
    let t = travail(b"mort");
    let faux = Faux::tuyau(4096);
    faux.a(200, Evt::LecteurFerme);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    assert_eq!(f.page(&motif(20_000)), Err(Erreur::Io));
    assert_eq!(faux.ecoule(), 200);
    assert!(f.coupe() && f.commence());
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert!(!f.commence());
    Ok(())
}

#[test]
fn un_lecteur_parti_annonce_par_hup_rend_epipe_a_l_ecriture() {
    let faux = Faux::tuyau(1024).avec_lecteur_ferme_annonce(POLLHUP);
    faux.a(100, Evt::LecteurFerme);
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(5000), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Io), true));
    assert_eq!(faux.ecoule(), 100);
}

#[test]
fn une_limite_de_fichier_dans_le_preambule_le_coupe() -> Res {
    let t = travail(b"coupe");
    let faux = Faux::fichier(100);
    let mut f = Flux::new(Branche::new(&faux, None));
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Io));
    assert!(f.coupe() && f.commence());
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert_eq!(faux.recu().len(), 100);
    Ok(())
}

#[test]
fn une_limite_de_fichier_pile_au_preambule_laisse_la_page_en_erreur_sans_couper() -> Res {
    let t = travail(b"pile");
    let pre = preambule_attendu(&t)?;
    let faux = Faux::fichier(pre.len());
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    assert_eq!(f.page(&motif(100)), Err(Erreur::Io));
    assert!(
        !f.coupe() && f.commence(),
        "la page n'a pas laissé un octet : le flux n'est pas coupé"
    );
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert!(!f.commence());
    assert_eq!(faux.recu(), pre);
    Ok(())
}

// ───────────────────────────── le canal retour pendant l'écriture ─────────────────────────────

#[test]
fn le_puits_recoit_ce_que_le_backend_envoie_par_morceaux_de_4096() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    let retour = motif(60_000);
    faux.a(0, Evt::Retour(retour.clone()));
    faux.a(500, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(b.puits.octets, retour, "tout est arrivé, dans l'ordre");
    assert!(b.puits.appels.iter().all(|&n| n > 0 && n <= LECTURE_RETOUR));
    assert!(
        b.puits.appels.len() >= 15,
        "{} appels",
        b.puits.appels.len()
    );
    assert_eq!(b.puits.fermetures, 0);
    assert_eq!(faux.lectures_retour(), b.puits.appels.len());
}

#[test]
fn un_canal_retour_se_vide_meme_quand_personne_n_en_veut_les_octets() {
    // Le C : sans sink, le canal est tout de même lu (sinon un backend bavard se bloque sur son propre tuyau).
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(motif(20_000)));
    faux.a(500, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert!(faux.lectures_retour() >= 5);
    let mut tampon = [0u8; 16];
    assert_eq!(
        faux.lire(RETOUR, &mut tampon).map_err(|e| e.errno()),
        Err(EAGAIN),
        "plus rien à lire : tout est parti au puits"
    );
}

#[test]
fn le_temps_qui_passe_pendant_une_attente_est_dit_au_puits() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(1400, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(faux.ecoule(), 1400);
    assert_eq!(
        b.puits.temps, 1,
        "un poll de 1000 ms a expiré sans rien voir"
    );
    assert!(b.puits.appels.is_empty());
}

#[test]
fn une_trame_du_canal_retour_est_lue_des_son_arrivee_sortie_presque_pleine() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(
        300,
        Evt::Retour(b"\x1b%-12345X@PJL USTATUS DEVICE\r\n".to_vec()),
    );
    faux.a(1500, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(b.puits.appels.len(), 1, "donnée une seule fois");
    assert_eq!(
        b.puits.quand,
        vec![300],
        "à son arrivée, pas au prochain poll de 1000 ms"
    );
    assert_eq!(faux.ecoule(), 1500);
}

#[test]
fn des_octets_et_la_fermeture_dans_le_meme_poll_sont_lus_avant_la_fermeture() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(100, Evt::Retour(b"abc".to_vec()));
    faux.a(100, Evt::RetourFerme);
    faux.a(400, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert_eq!(b.puits.octets, b"abc", "les octets avant la fermeture");
    assert_eq!(b.puits.fermetures, 1, "puis la fermeture, une seule fois");
    assert!(!b.transport.retour_ouvert());
}

#[test]
fn la_fermeture_du_canal_sans_octets_previent_une_seule_fois() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(100, Evt::RetourFerme);
    faux.a(900, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert_eq!(b.puits.fermetures, 1);
    assert!(b.puits.octets.is_empty());
    assert_eq!(faux.ecoule(), 900);
}

#[test]
fn la_fermeture_arrive_apres_que_le_puits_a_recu_trois_octets() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(100, Evt::Retour(b"xyz".to_vec()));
    faux.a(200, Evt::RetourFerme);
    faux.a(900, Evt::Vide(4096));
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert_eq!(b.puits.octets, b"xyz");
    assert_eq!(b.puits.fermetures, 1);
}

// ───────────────────────────── canal_vivant ─────────────────────────────

#[test]
fn canal_vivant_dit_vivant_pour_un_tuyau_ouvert_et_vide() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(b.transport.canal_vivant(&mut b.puits));
    assert_eq!((b.puits.fermetures, b.puits.appels.len()), (0, 0));
    assert!(b.transport.retour_ouvert());
}

#[test]
fn canal_vivant_lit_les_octets_perimes_et_reste_vivant() {
    let faux = Faux::ouvert()
        .avec_retour(Canal::Tuyau)
        .avec_retour_deja_la(b"perime");
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(b.transport.canal_vivant(&mut b.puits));
    assert_eq!(b.puits.octets, b"perime");
}

#[test]
fn canal_vivant_sans_canal_est_faux_sans_prevenir_personne() {
    let faux = Faux::ouvert();
    let mut b = Branche::new(&faux, None);
    assert!(!b.transport.canal_vivant(&mut b.puits));
    assert_eq!(b.puits.fermetures, 0);
    assert!(faux.sondages().is_empty());
}

#[test]
fn canal_vivant_dit_mort_la_fin_de_fichier_sans_lacher_le_descripteur() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::RetourFerme);
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(!b.transport.canal_vivant(&mut b.puits));
    assert!(
        b.transport.retour_ouvert(),
        "HUP seul : le C ne lâche pas le descripteur"
    );
    assert_eq!(b.puits.fermetures, 0);
}

#[test]
fn canal_vivant_lit_les_octets_puis_dit_mort_si_le_canal_se_ferme_avec() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(b"xy".to_vec()));
    faux.a(0, Evt::RetourFerme);
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(!b.transport.canal_vivant(&mut b.puits));
    assert_eq!(
        b.puits.octets, b"xy",
        "les octets sont allés au puits malgré tout"
    );
}

#[test]
fn canal_vivant_dit_mort_les_descripteurs_inutilisables_et_previent_une_fois() {
    let cas = [
        Canal::Aucun,
        Canal::EcritureSeule,
        Canal::DevNullMac,
        Canal::DevNullLinux,
        Canal::ErreurPoll,
        Canal::LectureEnErreur(5),
    ];
    for canal in cas {
        let faux = Faux::ouvert().avec_retour(canal);
        let mut b = Branche::new(&faux, Some(RETOUR));
        assert!(!b.transport.canal_vivant(&mut b.puits), "{canal:?}");
        assert_eq!(b.puits.fermetures, 1, "{canal:?}");
        assert!(!b.transport.retour_ouvert(), "{canal:?}");
        assert!(
            !b.transport.canal_vivant(&mut b.puits),
            "{canal:?} (2e fois)"
        );
        assert_eq!(b.puits.fermetures, 1, "{canal:?} : jamais deux fois");
    }
}

#[test]
fn canal_vivant_sur_un_poll_en_erreur_dit_mort() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.echec_sondage(EINVAL, 1);
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(!b.transport.canal_vivant(&mut b.puits));
    assert_eq!(b.puits.fermetures, 1);
}

#[test]
fn canal_vivant_rejoue_un_poll_interrompu() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.echec_sondage(EINTR, 2);
    let mut b = Branche::new(&faux, Some(RETOUR));
    assert!(b.transport.canal_vivant(&mut b.puits));
    assert_eq!(faux.sondages().len(), 3);
}

// ───────────────────────────── la pompe ─────────────────────────────

#[test]
fn la_pompe_sur_un_canal_silencieux_laisse_passer_le_delai_demande() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 150), Vu::Rien);
    assert_eq!(faux.ecoule(), 150);
    assert_eq!(tour(&mut t, 0), Vu::Rien);
    assert_eq!(faux.ecoule(), 150, "un délai de 0 ne laisse rien passer");
    assert_eq!(faux.delais(), vec![150, 0]);
}

#[test]
fn la_pompe_rend_les_octets_par_morceaux_de_4096() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(motif(10_000)));
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    let mut recu = Vec::new();
    let mut tailles = Vec::new();
    // Borne dure : trois tours attendus ; une pompe qui rendrait des octets sans fin fait échouer le test, elle ne le fait pas grossir.
    let mut fini = false;
    for _ in 0..16 {
        match tour(&mut t, 100) {
            Vu::Octets(o) => {
                tailles.push(o.len());
                recu.extend_from_slice(&o);
            }
            Vu::Rien => {
                fini = true;
                break;
            }
            Vu::Ferme => panic!("le canal n'est pas fermé"),
        }
    }
    assert!(fini, "la pompe a encore rendu des octets au 16e tour");
    assert_eq!(recu, motif(10_000));
    assert_eq!(
        tailles,
        vec![4096, 4096, 1808],
        "trois tours, jamais plus d'un tampon"
    );
}

#[test]
fn la_pompe_sur_un_poll_interrompu_rend_rien() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.echec_sondage(EINTR, 1);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 100), Vu::Rien);
    assert!(t.retour_ouvert());
}

#[test]
fn la_pompe_rend_les_octets_puis_ferme_puis_ferme_sans_attendre() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(b"fin".to_vec()));
    faux.a(0, Evt::RetourFerme);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 100), Vu::Octets(b"fin".to_vec()));
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    let appels = faux.sondages().len();
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    assert_eq!(
        faux.sondages().len(),
        appels,
        "plus de descripteur : plus de poll"
    );
    assert_eq!(faux.ecoule(), 0);
}

#[test]
fn la_pompe_sans_descripteur_ou_sur_un_descripteur_invalide_ferme() {
    let faux = Faux::ouvert();
    let mut t = Transport::new(&faux, SORTIE, None);
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    let mut t = Transport::new(&faux, SORTIE, Some(99));
    assert_eq!(tour(&mut t, 100), Vu::Ferme, "POLLNVAL");
    assert!(!t.retour_ouvert());
    let faux = Faux::ouvert().avec_retour(Canal::DevNullMac);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    assert_eq!(POLLNVAL, 0x20);
}

#[test]
fn la_pompe_sur_un_poll_en_erreur_ferme_le_canal() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.echec_sondage(EINVAL, 1);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    assert!(!t.retour_ouvert());
}

#[test]
fn la_pompe_sur_un_canal_bavard_rend_huit_tampons_pleins() {
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(0, Evt::Retour(motif(8 * LECTURE_RETOUR)));
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    for _ in 0..8 {
        match tour(&mut t, 100) {
            Vu::Octets(o) => assert_eq!(o.len(), LECTURE_RETOUR),
            autre => panic!("{autre:?}"),
        }
    }
    assert_eq!(tour(&mut t, 0), Vu::Rien);
}

#[test]
fn la_pompe_sur_une_lecture_qui_echoue_ferme_le_canal() {
    let faux = Faux::ouvert().avec_retour(Canal::LectureEnErreur(5));
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(tour(&mut t, 100), Vu::Ferme);
    let faux = Faux::ouvert().avec_retour(Canal::DevNullLinux);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    assert_eq!(
        tour(&mut t, 100),
        Vu::Ferme,
        "POLLIN puis read = 0 : fin de fichier"
    );
}

// ───────────────────────────── la porte (P2) ─────────────────────────────

const JETON: &[u8] = b"m12w-42-0";

/// Un flux à porte posée sur un canal retour VIVANT, prêt à `debuter`.
fn flux_a_porte<'a>(faux: &'a Faux, jeton: Option<&[u8]>) -> Flux<Branche<'a>> {
    let mut b = Branche::new(faux, Some(RETOUR));
    b.transport.poser_porte(jeton.map(<[u8]>::to_vec));
    Flux::new(b)
}

#[test]
fn sans_canal_vivant_le_flux_est_celui_de_hp_a_l_octet_pres() -> Res {
    let t = travail(b"sans canal");
    let pre = preambule_attendu(&t)?;
    for canal in [Canal::DevNullMac, Canal::DevNullLinux, Canal::Aucun] {
        let faux = Faux::ouvert().avec_retour(canal);
        let mut f = flux_a_porte(&faux, Some(JETON));
        f.debuter(&t, 1)?;
        assert_eq!(faux.recu(), pre, "{canal:?}");
        assert_eq!(
            f.sortie().puits.portes,
            0,
            "{canal:?} : la porte n'est jamais ouverte"
        );
    }
    let faux = Faux::ouvert();
    let mut b = Branche::new(&faux, None);
    b.transport.poser_porte(Some(JETON.to_vec()));
    let mut f = Flux::new(b);
    f.debuter(&t, 1)?;
    assert_eq!(faux.recu(), pre, "pas de descripteur du tout");
    Ok(())
}

#[test]
fn avec_un_canal_vivant_le_flux_porte_exactement_la_ligne_d_echo_de_plus() -> Res {
    let t = travail(b"avec canal");
    let pre = preambule_attendu(&t)?;
    let (attendu, premier) = preambule_avec_echo(&pre, JETON)?;
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, Some(JETON));
    f.debuter(&t, 1)?;
    assert!(f.commence() && !f.coupe());
    assert_eq!(faux.recu(), attendu);
    let p = &f.sortie().puits;
    assert_eq!(p.portes, 1);
    assert_eq!(
        p.vu_a_la_porte.as_slice(),
        attendu.get(..premier).unwrap_or_default()
    );
    f.page(b"PAGE")?;
    f.terminer()?;
    Ok(())
}

#[test]
fn des_octets_perimes_sur_le_canal_ne_changent_pas_le_flux() -> Res {
    let t = travail(b"perime");
    let pre = preambule_attendu(&t)?;
    let (attendu, _) = preambule_avec_echo(&pre, JETON)?;
    let faux = Faux::ouvert()
        .avec_retour(Canal::Tuyau)
        .avec_retour_deja_la(b"@PJL ECHO d-une-session-precedente\r\n");
    let mut f = flux_a_porte(&faux, Some(JETON));
    f.debuter(&t, 1)?;
    assert_eq!(faux.recu(), attendu);
    assert_eq!(
        f.sortie().puits.octets.len(),
        36,
        "lus, donnés au puits, jamais pris pour la réponse"
    );
    Ok(())
}

#[test]
fn sans_jeton_la_porte_ne_change_pas_un_octet_du_flux() -> Res {
    let t = travail(b"sans jeton");
    let pre = preambule_attendu(&t)?;
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, None);
    f.debuter(&t, 1)?;
    assert_eq!(faux.recu(), pre);
    assert_eq!(f.sortie().puits.portes, 1);
    Ok(())
}

#[test]
fn la_porte_refuse_le_travail_apres_le_premier_message_sans_rien_commencer() -> Res {
    let t = travail(b"refus");
    let pre = preambule_attendu(&t)?;
    let (attendu, premier) = preambule_avec_echo(&pre, JETON)?;
    for verdict in [Erreur::Timeout, Erreur::Stop, Erreur::Io, Erreur::Arg] {
        let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
        let mut f = flux_a_porte(&faux, Some(JETON));
        f.sortie_mut().puits.verdict = Err(verdict);
        assert_eq!(f.debuter(&t, 1), Err(verdict));
        assert_eq!(
            faux.recu().as_slice(),
            attendu.get(..premier).unwrap_or_default(),
            "{verdict:?}"
        );
        assert!(!f.commence() && !f.coupe(), "{verdict:?}");
        assert!(f.sortie().transport.porte_refusee(), "{verdict:?}");
        assert_eq!(f.page(b"X"), Err(Erreur::Arg));
        assert_eq!(f.pause(), Err(Erreur::Arg));
        assert_eq!(f.terminer(), Ok(()), "rien à clore : pas même un UEL seul");
        assert_eq!(faux.recu().len(), premier, "{verdict:?}");
        // le préambule suivant efface le refus
        f.sortie_mut().puits.verdict = Ok(());
        f.debuter(&t, 1)?;
        assert!(!f.sortie().transport.porte_refusee());
        assert!(f.commence());
    }
    Ok(())
}

#[test]
fn la_porte_voit_le_canal_retour_par_la_pompe_qu_on_lui_prete() -> Res {
    let t = travail(b"pompe");
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    faux.a(50, Evt::Retour(b"@PJL ECHO m12w-42-0\r\n".to_vec()));
    let mut f = flux_a_porte(&faux, Some(JETON));
    f.sortie_mut().puits.pompe_a = Some(100);
    f.debuter(&t, 1)?;
    assert_eq!(f.sortie().puits.pompe_vu, b"@PJL ECHO m12w-42-0\r\n");
    assert_eq!(
        faux.ecoule(),
        50,
        "la pompe est rentrée dès l'arrivée de la réponse"
    );
    Ok(())
}

#[test]
fn un_jeton_qui_ne_passerait_pas_pour_une_ligne_de_l_imprimante_n_atteint_jamais_le_fil() -> Res {
    let t = travail(b"jeton");
    let long = "0123456789012345678901234567890123456789a".as_bytes(); // 41
    let mauvais: [&[u8]; 8] = [
        b"",
        b"a b",
        b"x\r\n@PJL EOJ",
        b"\x1b%-12345X",
        b"tab\t",
        "é".as_bytes(),
        b"a:b",
        long,
    ];
    for jeton in mauvais {
        let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
        let mut f = flux_a_porte(&faux, Some(jeton));
        assert_eq!(f.debuter(&t, 1), Err(Erreur::Arg), "{jeton:?}");
        assert!(faux.recu().is_empty(), "{jeton:?} : pas un octet");
        assert_eq!(f.sortie().puits.portes, 0, "{jeton:?}");
        assert!(!f.sortie().transport.porte_refusee(), "{jeton:?}");
        assert!(!f.commence() && !f.coupe());
    }
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let bon = &long.get(..40).unwrap_or_default();
    let mut f = flux_a_porte(&faux, Some(bon));
    f.debuter(&t, 1)?; // 40 octets : la limite, acceptée
    Ok(())
}

#[test]
fn un_titre_hostile_ne_deplace_pas_le_point_de_coupe() -> Res {
    let t = travail(b"@PJL INFO STATUS\r\n@PJL ECHO faux\r\n");
    let pre = preambule_attendu(&t)?;
    let (attendu, premier) = preambule_avec_echo(&pre, JETON)?;
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, Some(JETON));
    f.debuter(&t, 1)?;
    assert_eq!(faux.recu(), attendu);
    assert_eq!(
        f.sortie().puits.vu_a_la_porte.len(),
        premier,
        "la porte voit exactement la 1re moitié"
    );
    Ok(())
}

#[test]
fn la_premiere_ecriture_coupee_au_milieu_n_ouvre_pas_la_porte() -> Res {
    let t = travail(b"coupee");
    let faux = Faux::fichier(60).avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, Some(JETON));
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Io));
    assert_eq!(f.sortie().puits.portes, 0);
    assert!(f.coupe() && f.commence());
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert_eq!(faux.recu().len(), 60);
    Ok(())
}

#[test]
fn la_seconde_ecriture_qui_ne_part_pas_du_tout_ne_coupe_ni_ne_commence() -> Res {
    let t = travail(b"rien");
    let pre = preambule_attendu(&t)?;
    let (attendu, premier) = preambule_avec_echo(&pre, JETON)?;
    let faux = Faux::fichier(premier).avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, Some(JETON));
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Io));
    assert_eq!(f.sortie().puits.portes, 1);
    assert!(!f.sortie().transport.porte_refusee());
    assert!(
        !f.coupe() && !f.commence(),
        "la 1re moitié est entière, la 2e n'a rien fait partir"
    );
    assert_eq!(f.terminer(), Ok(()));
    assert_eq!(
        faux.recu().as_slice(),
        attendu.get(..premier).unwrap_or_default()
    );
    Ok(())
}

#[test]
fn la_seconde_ecriture_coupee_au_milieu_coupe_le_flux() -> Res {
    let t = travail(b"moitie");
    let pre = preambule_attendu(&t)?;
    let (_, premier) = preambule_avec_echo(&pre, JETON)?;
    let faux = Faux::fichier(premier.saturating_add(10)).avec_retour(Canal::Tuyau);
    let mut f = flux_a_porte(&faux, Some(JETON));
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Io));
    assert!(f.coupe() && f.commence());
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert_eq!(faux.recu().len(), premier.saturating_add(10));
    Ok(())
}

// ───────────────────────────── les bornes de durée ─────────────────────────────

#[test]
fn stall_borne_l_absence_de_progres_au_poll_pres() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    let mut b = Branche::new(&faux, None);
    b.stall(300);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Timeout), false));
    assert_eq!(faux.ecoule(), 300);
    assert_eq!(b.transport.limite_atteinte(), Some(Duree::depuis_ms(300)));
    assert!(!b.transport.abandonnee());
    assert_eq!(
        faux.delais(),
        vec![300],
        "un seul poll, de la durée exacte qui reste"
    );
}

#[test]
fn sans_borne_on_attend_le_backend_aussi_longtemps_qu_il_faut() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.a(1500, Evt::Vide(4096));
    let mut b = Branche::new(&faux, None);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(faux.ecoule(), 1500);
    assert_eq!(b.transport.limite_atteinte(), None);
    assert_eq!(b.puits.temps, 1);
}

#[test]
fn des_octets_acceptes_remettent_la_borne_a_zero() {
    // 4096 octets d'avance, puis 8 lectures de 512 octets toutes les 250 ms : l'écriture dure 2 s, la borne est de 1,5 s.
    let faux = Faux::tuyau(4096).avec_retour(Canal::Tuyau);
    faux.vide_regulierement(250, 250, 8, 512);
    for k in 1..=40 {
        faux.a(k * 50, Evt::Retour(vec![b'.'; 10])); // un canal bavard : le poll rend la main toutes les 50 ms
    }
    let mut b = Branche::new(&faux, Some(RETOUR));
    b.stall(1500);
    let e = b.ecrire(&motif(8192), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(faux.ecoule(), 2000);
    assert_eq!(b.transport.limite_atteinte(), None);
    // sans progrès du tout, la même borne coupe à 1,5 s, canal bavard ou non
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    for k in 1..=40 {
        faux.a(k * 50, Evt::Retour(vec![b'.'; 10]));
    }
    let mut b = Branche::new(&faux, Some(RETOUR));
    b.stall(1500);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Err(Erreur::Timeout));
    assert_eq!(faux.ecoule(), 1500);
}

#[test]
fn un_canal_bavard_ne_repousse_pas_la_borne() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    for k in 1..=100 {
        faux.a(k * 20, Evt::Retour(vec![b'.'; 10]));
    }
    let mut b = Branche::new(&faux, Some(RETOUR));
    b.stall(400);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Err(Erreur::Timeout));
    assert_eq!(faux.ecoule(), 400);
    assert_eq!(b.transport.limite_atteinte(), Some(Duree::depuis_ms(400)));
}

#[test]
fn l_epilogue_est_borne_en_tout_par_close_meme_si_stall_est_bien_plus_long() -> Res {
    let t = travail(b"epilogue");
    let faux = Faux::tuyau(65_536);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.debuter(&t, 1)?;
    f.sortie_mut().transport.poser_close(Duree::depuis_ms(300));
    f.sortie_mut().stall(60_000);
    faux.remplir();
    let avant = faux.ecoule();
    assert_eq!(f.terminer(), Err(Erreur::Timeout));
    assert_eq!(faux.ecoule().saturating_sub(avant), 300);
    assert_eq!(
        f.sortie().transport.limite_atteinte(),
        Some(Duree::depuis_ms(300))
    );
    assert!(!f.commence() && !f.coupe());
    Ok(())
}

#[test]
fn la_borne_de_l_epilogue_laisse_passer_un_backend_qui_lit() {
    let faux = Faux::tuyau(1024);
    faux.vide_regulierement(10, 10, 40, 512);
    let mut b = Branche::new(&faux, None);
    b.transport.poser_close(Duree::depuis_ms(300));
    b.stall(60_000);
    let e = b.ecrire(&motif(2000), Segment::Fin);
    assert_eq!(e.resultat, Ok(()));
    assert!(faux.ecoule() < 300, "{} ms", faux.ecoule());
}

#[test]
fn close_ne_borne_que_la_fin_pas_les_pages() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.a(900, Evt::Vide(4096));
    let mut b = Branche::new(&faux, None);
    b.transport.poser_close(Duree::depuis_ms(300));
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert_eq!(faux.ecoule(), 900);
}

#[test]
fn chaque_element_du_flux_est_borne_et_un_debut_refuse_ne_commence_rien() -> Res {
    let t = travail(b"elements");
    let faux = Faux::tuyau(65_536).avec_tuyau_rempli(65_536);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.sortie_mut().stall(250);
    assert_eq!(f.debuter(&t, 1), Err(Erreur::Timeout));
    assert!(!f.commence() && !f.coupe());
    assert_eq!(faux.ecoule(), 250);
    // un flux commencé : la pause puis la page sont bornées chacune
    let faux = Faux::tuyau(65_536);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.sortie_mut().stall(250);
    f.debuter(&t, 1)?;
    faux.remplir();
    assert_eq!(f.pause(), Err(Erreur::Timeout));
    assert_eq!(faux.ecoule(), 250);
    assert_eq!(f.page(&motif(100)), Err(Erreur::Timeout));
    assert_eq!(faux.ecoule(), 500);
    assert!(!f.coupe(), "rien n'est parti de ces éléments");
    Ok(())
}

// ───────────────────────────── l'abandon sur panne fatale ─────────────────────────────

#[test]
fn l_abandon_n_est_pas_demande_tant_que_la_sortie_avale() {
    let faux = Faux::ouvert();
    let mut b = Branche::new(&faux, None);
    b.transport.poser_abandon(true);
    b.puits.fatale = true;
    let e = b.ecrire(&motif(300), Segment::Corps);
    assert_eq!(e.resultat, Ok(()));
    assert_eq!(
        b.puits.consultee.get(),
        0,
        "le puits n'est jamais interrogé sur une sortie qui avale"
    );
    assert!(!b.transport.abandonnee());
}

#[test]
fn une_ecriture_bloquee_sur_panne_fatale_est_coupee_au_prochain_poll_de_100_ms() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    let mut b = Branche::new(&faux, None);
    b.transport.poser_abandon(true);
    b.puits.fatale = true;
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!((e.resultat, e.coupe), (Err(Erreur::Io), false));
    assert!(b.transport.abandonnee());
    assert_eq!(
        b.transport.limite_atteinte(),
        None,
        "ce n'est pas une échéance"
    );
    assert_eq!(faux.ecoule(), ABANDON_MS);
    assert_eq!(faux.delais(), vec![100]);
}

#[test]
fn la_trame_fatale_qui_arrive_pendant_l_attente_coupe_l_ecriture_a_son_arrivee() {
    let faux = Faux::tuyau(4096)
        .avec_tuyau_rempli(4096)
        .avec_retour(Canal::Tuyau);
    faux.a(250, Evt::Retour(MARQUE_FATALE.to_vec()));
    let mut b = Branche::new(&faux, Some(RETOUR));
    b.transport.poser_abandon(true);
    b.stall(60_000);
    let e = b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(e.resultat, Err(Erreur::Io));
    assert!(b.transport.abandonnee());
    assert!(dans(faux.ecoule(), 240, 900), "{} ms", faux.ecoule());
    assert_eq!(faux.ecoule(), 250);
}

#[test]
fn l_abandon_au_milieu_d_une_page_coupe_le_flux() -> Res {
    let t = travail(b"abandon");
    let faux = Faux::tuyau(2048);
    let mut f = Flux::new(Branche::new(&faux, None));
    f.sortie_mut().transport.poser_abandon(true);
    f.debuter(&t, 1)?;
    f.sortie_mut().puits.fatale = true;
    assert_eq!(f.page(&motif(3000)), Err(Erreur::Io));
    assert!(f.sortie().transport.abandonnee());
    assert!(f.coupe() && f.commence());
    assert_eq!(f.terminer(), Err(Erreur::Io));
    assert!(!f.commence());
    Ok(())
}

#[test]
fn l_abandon_arme_rogne_le_poll_a_100_ms_meme_sans_aucune_borne() {
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.a(350, Evt::Vide(4096));
    let mut b = Branche::new(&faux, None);
    b.transport.poser_abandon(true);
    assert_eq!(b.ecrire(&motif(100), Segment::Corps).resultat, Ok(()));
    assert_eq!(faux.delais(), vec![100, 100, 100, 100]);
    assert_eq!(b.puits.consultee.get(), 3, "relue à chaque poll qui expire");
}

// ───────────────────────────── épingles de la configuration optimisée (audit E) ─────────────────────────────

#[test]
fn epingle_delai_i32_rogne_et_ne_deborde_jamais() {
    assert_eq!(delai_i32(0), 0);
    assert_eq!(delai_i32(1), 1);
    assert_eq!(delai_i32(1000), 1000);
    assert_eq!(delai_i32(u64::from(u32::MAX)), i32::MAX);
    assert_eq!(delai_i32(u64::MAX), i32::MAX);
    assert_eq!(delai_i32(2_147_483_647), i32::MAX);
    assert_eq!(delai_i32(2_147_483_648), i32::MAX);
}

#[test]
fn epingle_jusqu_a_est_toujours_entre_1_et_poll_ms() {
    // (maintenant, depuis, limite) -> attendu
    let cas: [(u64, u64, u32, u64); 12] = [
        (5000, 5000, 300, 300),
        (5100, 5000, 300, 200),
        (5299, 5000, 300, 1),
        (5300, 5000, 300, 1),
        (9999, 5000, 300, 1),
        (5000, 5000, 60_000, POLL_MS),
        (5000, 5000, 1000, 1000),
        (5000, 5000, 1001, 1000),
        (5000, 5000, 1, 1),
        (4000, 5000, 300, 300),
        (0, u64::MAX, 300, 300),
        (u64::MAX, 0, u32::MAX, 1),
    ];
    for (maintenant, depuis, limite, attendu) in cas {
        assert_eq!(
            jusqu_a(maintenant, depuis, limite),
            attendu,
            "{maintenant} {depuis} {limite}"
        );
    }
    for ecoule in 0..=2200u64 {
        for limite in [1u32, 50, 300, 999, 1000, 1500, 60_000] {
            let v = jusqu_a(5000u64.saturating_add(ecoule), 5000, limite);
            assert!((1..=POLL_MS).contains(&v), "{ecoule} {limite} -> {v}");
            let reste = u64::from(limite).saturating_sub(ecoule);
            assert_eq!(v, reste.clamp(1, POLL_MS), "{ecoule} {limite}");
        }
    }
}

#[test]
fn epingle_les_delais_passes_a_poll_sont_ceux_de_la_table() {
    // sans borne ni abandon : 1000 ms à chaque tour, jamais le reste d'une échéance qui n'existe pas
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    faux.a(2500, Evt::Vide(4096));
    let mut b = Branche::new(&faux, None);
    b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(faux.delais(), vec![1000, 1000, 1000]);
    // stall 1500 sans progrès : 1000 puis 500 exactement
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    let mut b = Branche::new(&faux, None);
    b.stall(1500);
    b.ecrire(&motif(100), Segment::Corps);
    assert_eq!(faux.delais(), vec![1000, 500]);
    // close 300 contre stall 60000 : 300
    let faux = Faux::tuyau(4096).avec_tuyau_rempli(4096);
    let mut b = Branche::new(&faux, None);
    b.transport.poser_close(Duree::depuis_ms(300));
    b.stall(60_000);
    b.ecrire(&motif(100), Segment::Fin);
    assert_eq!(faux.delais(), vec![300]);
    // la grâce de l'arrêt : 2000 ms depuis le dernier octet, un poll d'au plus 1000 ms
    let faux = Faux::tuyau(2048);
    faux.a(300, Evt::Arret);
    let mut b = Branche::new(&faux, None);
    b.ecrire(&motif(10_000), Segment::Corps);
    let d = faux.delais();
    assert_eq!(d.last().copied(), Some(700), "{d:?}");
    assert!(d.iter().all(|&x| (1..=1000).contains(&x)), "{d:?}");
    // la pompe passe le délai tel quel, rogné seulement au-delà de i32
    let faux = Faux::ouvert().avec_retour(Canal::Tuyau);
    let mut t = Transport::new(&faux, SORTIE, Some(RETOUR));
    let _ = tour(&mut t, 0);
    let _ = tour(&mut t, 1);
    let _ = tour(&mut t, 2000);
    assert_eq!(faux.delais(), vec![0, 1, 2000]);
    assert!(
        !faux.sondage_infini_vu(),
        "le transport ne demande jamais un poll sans borne"
    );
}

#[test]
fn epingle_la_grace_de_l_arret_vaut_exactement_deux_secondes_apres_le_dernier_octet() {
    for derniere_arrivee in [0u64, 400, 1750] {
        let faux = Faux::tuyau(2048);
        faux.a(derniere_arrivee.saturating_add(10), Evt::Arret);
        if derniere_arrivee > 0 {
            faux.a(derniere_arrivee, Evt::Vide(512));
        }
        let mut b = Branche::new(&faux, None);
        let e = b.ecrire(&motif(100_000), Segment::Corps);
        assert_eq!(e.resultat, Err(Erreur::Stop), "{derniere_arrivee}");
        assert_eq!(
            faux.ecoule(),
            derniere_arrivee.saturating_add(GRACE_ARRET_MS),
            "{derniere_arrivee}"
        );
    }
}

// ───────────────────────────── les adaptateurs ─────────────────────────────

#[test]
fn la_source_sur_descripteur_lit_attend_et_rend_la_fin() {
    let faux = Faux::ouvert().avec_entree(Canal::Tuyau);
    faux.a(2500, Evt::Entree(b"bonjour".to_vec()));
    faux.a(2600, Evt::EntreeFerme);
    let mut s = SourceDescripteur::new(&faux, 0);
    let mut buf = [0u8; 16];
    assert_eq!(
        s.remplir(&mut buf),
        Ok(7),
        "attend 2,5 s en trois poll de 1 s au plus"
    );
    assert_eq!(buf.get(..7), Some(b"bonjour".as_slice()));
    assert_eq!(faux.delais(), vec![1000, 1000, 1000]);
    assert_eq!(s.remplir(&mut buf), Ok(0), "fin du flux");
}

#[test]
fn la_source_sur_descripteur_obeit_a_l_arret_et_aux_erreurs() {
    let faux = Faux::ouvert().avec_entree(Canal::Tuyau);
    faux.a(300, Evt::Arret);
    let mut s = SourceDescripteur::new(&faux, 0);
    let mut buf = [0u8; 16];
    assert_eq!(s.remplir(&mut buf), Err(ErreurSource::Stop));
    assert_eq!(
        faux.ecoule(),
        300,
        "SIGTERM interrompt le poll, la boucle relit l'arrêt"
    );
    let faux = Faux::ouvert().avec_entree(Canal::Tuyau);
    faux.echec_sondage(EINVAL, 1);
    let mut s = SourceDescripteur::new(&faux, 0);
    assert_eq!(s.remplir(&mut buf), Err(ErreurSource::Es));
    let faux = Faux::ouvert().avec_entree(Canal::LectureEnErreur(5));
    let mut s = SourceDescripteur::new(&faux, 0);
    assert_eq!(s.remplir(&mut buf), Err(ErreurSource::Es));
    let faux = Faux::ouvert().avec_entree(Canal::Tuyau);
    faux.echec_sondage(EINTR, 2);
    faux.a(0, Evt::Entree(b"ok".to_vec()));
    let mut s = SourceDescripteur::new(&faux, 0);
    assert_eq!(s.remplir(&mut buf), Ok(2), "EINTR : on réessaie");
}

#[test]
fn l_horloge_et_l_arret_du_systeme_sont_ceux_du_faux() {
    let faux = Faux::ouvert();
    let mut h = HorlogeSysteme(&faux);
    let mut a = ArretSysteme(&faux);
    assert_eq!(h.maintenant_ms(), 5000);
    assert!(!a.demande());
    faux.leve_l_arret();
    assert!(a.demande());
    let mut fds = [PollFd {
        fd: 99,
        events: 1,
        revents: 0,
    }];
    assert_eq!(faux.sonder(&mut fds, 250), Ok(1));
    assert_eq!(
        h.maintenant_ms(),
        5000,
        "un poll prêt ne fait pas passer de temps"
    );
}

// ───────────────────── les plafonds du faux système (la preuve que rien ne boucle sans fin en mémoire) ─────────────────────
//
// Contexte : deux paniques du Mac les 10/11 (51 Go puis 84 Go) venaient d'un test dont le transport sondait SANS FIN un descripteur
// qui ne devient jamais prêt, sur une horloge fausse que seul `poll` fait avancer. Chaque test ci-dessous joue la boucle fautive avec
// des plafonds minuscules et exige l'échec net, nommé : il ne tourne ni ne grossit.

/// Le plus de tours qu'une boucle de ces épreuves fait, plafond ou pas : deux fois le plafond par défaut des sondages. Au-delà, c'est le
/// plafond testé qui manque, et le test échoue (`should_panic` sans panique) au lieu de tourner sans fin.
const BORNE_TOURS: usize = 400_000;

fn sondage_de(fd: i32) -> [PollFd; 1] {
    [PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    }]
}

#[test]
#[should_panic(expected = "a sondé 7 fois sans rendre la main")]
fn un_descripteur_jamais_pret_sonde_sans_fin_echoue_net_au_plafond_des_sondages() {
    let faux = Faux::ouvert().avec_plafonds(Plafonds {
        sondages: 7,
        ..Plafonds::default()
    });
    // Le descripteur 5 n'existe pas pour le faux : jamais prêt, `poll` rend 0 à chaque délai, comme la source qui attend cupsd.
    // La boucle du test est bornée elle aussi (BORNE_TOURS) : si le plafond sautait, le test échouerait, il ne grossirait pas.
    for _ in 0..BORNE_TOURS {
        let mut fds = sondage_de(5);
        let _ = faux.sonder(&mut fds, 1000);
    }
}

#[test]
#[should_panic(expected = "a sondé 200000 fois sans rendre la main")]
fn le_plafond_des_sondages_par_defaut_est_celui_qui_a_ete_mesure() {
    let faux = Faux::ouvert();
    for _ in 0..BORNE_TOURS {
        let mut fds = sondage_de(5);
        let _ = faux.sonder(&mut fds, 1000);
    }
}

#[test]
fn la_source_sur_un_descripteur_qui_ne_vient_jamais_est_arretee_par_le_plafond_et_non_par_la_memoire()
 {
    // Le cas exact des deux paniques : l'entrée raster est un descripteur que le faux ne connaît pas (le numéro 3 d'un fichier ouvert
    // par erreur sur le canal retour). `SourceDescripteur` attend cupsd par construction, sans délai propre : seul le plafond l'arrête.
    let faux = Faux::ouvert().avec_plafonds(Plafonds {
        sondages: 50,
        ..Plafonds::default()
    });
    let resultat = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut source = SourceDescripteur::new(&faux, RETOUR);
        let mut tampon = [0u8; 16];
        source.remplir(&mut tampon)
    }));
    assert!(
        resultat.is_err(),
        "la source aurait dû être arrêtée par le plafond"
    );
    assert_eq!(
        faux.sondages().len(),
        50,
        "arrêtée au plafond, pas avant, pas après"
    );
}

#[test]
#[should_panic(expected = "a écrit 5 fois sans finir")]
fn des_ecritures_de_zero_octet_sans_fin_echouent_net_au_plafond_des_ecritures() {
    let faux = Faux::ouvert().avec_plafonds(Plafonds {
        ecritures: 5,
        ..Plafonds::default()
    });
    for _ in 0..BORNE_TOURS {
        let _ = faux.ecrire(SORTIE, &[]);
    }
}

#[test]
#[should_panic(expected = "a reçu plus de 1000 octets")]
fn une_ecriture_sans_fin_echoue_net_au_plafond_d_octets() {
    let faux = Faux::ouvert().avec_plafonds(Plafonds {
        octets: 1000,
        ..Plafonds::default()
    });
    let morceau = motif(300);
    for _ in 0..BORNE_TOURS {
        let _ = faux.ecrire(SORTIE, &morceau);
    }
}

#[test]
#[should_panic(expected = "plus de 100 appels système sans finir")]
fn une_boucle_qui_ne_grossit_rien_mais_tourne_echoue_au_plafond_d_appels() {
    // Ni sondage, ni écriture enregistrée : la lecture d'un descripteur inconnu échoue indéfiniment. Aucune mémoire ne grossit, le
    // test ne finirait pourtant jamais : le compteur d'appels l'arrête.
    let faux = Faux::ouvert().avec_plafonds(Plafonds {
        appels: 100,
        ..Plafonds::default()
    });
    let mut tampon = [0u8; 8];
    for _ in 0..BORNE_TOURS {
        let _ = faux.lire(77, &mut tampon);
    }
}

#[test]
fn les_plafonds_par_defaut_laissent_passer_tout_ce_que_les_scenarios_demandent() {
    // Un travail réel de quelques ko : bien en deçà des plafonds, et le faux ne dit rien.
    let faux = Faux::ouvert();
    assert_eq!(faux.ecrire(SORTIE, &motif(4096)), Ok(4096));
    let mut fds = sondage_de(SORTIE);
    assert!(faux.sonder(&mut fds, 10).is_ok());
    assert_eq!(faux.ecritures().len(), 1);
    assert_eq!(faux.sondages().len(), 1);
}
