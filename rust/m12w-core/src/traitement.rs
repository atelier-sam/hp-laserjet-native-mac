//! La boucle de pages du filtre : `run()` et `despool_duplex()` de `src/main.c`, moins le transport (ratifications D16 et D18).
//!
//! [`traiter`] lit un flux raster, encode chaque page, la fait émettre (ou la garde, en recto-verso manuel) et clôt le flux ; il rend
//! un [`Bilan`] (le nombre de pages traitées et le succès). Il ne connaît ni descripteur, ni signal, ni horloge, ni imprimante : tout
//! ce que `main.c` demande à ce monde-là passe par [`Crochets`], dont chaque méthode a une implémentation VIDE par défaut (aucun arrêt
//! demandé, aucune attente, aucune explication) : sans crochets, c'est exactement le filtre que le jeu d'or exerce avec `3</dev/null`
//! sur une sortie qui avale tout. P3.5b ne réécrit rien ici : il branche des crochets et une [`Sortie`] sur un descripteur, et le
//! TRANSPORT réel (`crate::hote::Hote`) est les deux à la fois ([`traiter_hote`]).
//!
//! # Les crochets laissés à P3.5, et la ligne de `src/main.c` qu'ils remplacent
//!
//! | crochet | `main.c` | ce que le C fait là |
//! |---|---|---|
//! | [`Crochets::arret_demande`] | l.247 (`despool_duplex`), l.332 (boucle de pages) | `m12w_emit_stop_requested()` : le drapeau posé par SIGTERM, regardé entre deux pages et avant chaque entrée du plan |
//! | [`Crochets::frontiere`] | l.253 (k > 0 du plan), l.389 (page > 1) ; définition l.138 | `frontier()` : si l'imprimante attend une intervention (papier, porte, retourner la pile), attendre qu'elle soit faite ; vrai = le travail s'arrête |
//! | [`Crochets::ligne`] | tous les `m12w_log_*` | écrire une ligne complète sur stderr |
//! | [`Crochets::ecriture_expliquee`] | l.54 à 75 (`log_write_failure`), l.127 à 132 (`log_begin_failure`, porte refusée) | l'imprimante a DÉJÀ dit pourquoi l'écriture a échoué (panne fatale, échéance, porte refusée) : ne pas redire |
//! | [`Crochets::imprimante_bloquee`] | l.49 (`g_wedged`), l.175 (`close_stream`) | une échéance d'écriture a expiré : l'épilogue ne partirait pas non plus |
//! | [`Crochets::epilogue_ecrit`] | l.185 | `m12w_printer_epilogue_written` : l'attente du JOB END compte depuis là |
//! | [`Crochets::attendre_la_fin`] | l.415 à 416 (`await_job_end`, définition l.195) | attendre ce que l'imprimante dit du travail ; vrai = échec |
//!
//! Ne sont PAS des crochets, parce qu'ils vivent dans la [`Sortie`] ou dans la composition du flux (`flux`) : la porte entre les deux
//! écritures du préambule (l.100 à 122, installée l.311 ; le point de coupe est [`crate::flux::coupe_du_preambule`]), les bornes
//! d'écriture (l.304, l.315, l.316), le puits du canal retour (l.301, l.302), l'installation des signaux (l.426), le choix du descripteur
//! (l.300) et le drapeau d'arrêt que le lecteur de raster consulte pendant une lecture bloquée (l.293 : c'est une affaire de la
//! [`Source`], pas du travail).
//!
//! # Ce que cette tranche reproduit
//!
//! - La page est encodée EN ENTIER avant que le préambule parte (émission page-atomique) : une entrée qui échoue avant la fin de la
//!   1re page ne laisse aucun octet. Un flux commencé est clos (`END_DOC` + épilogue) quelle que soit la cause de l'arrêt, sauf s'il
//!   est coupé au milieu d'un chunk ([`crate::flux::Flux::coupe`]).
//! - Recto-verso manuel : les pages sont gardées ENCODÉES dans le [`Spool`] jusqu'à la fin de l'entrée, puis émises dans l'ordre de
//!   [`crate::duplex`] ; un nombre impair de pages est complété par une page blanche, construite comme `despool_duplex` : un bitmap
//!   à zéro de la géométrie de la DERNIÈRE page, encodée avec `econo` du travail, émise la PREMIÈRE, jamais comptée dans `PAGE:`.
//! - `PAGE: n 1` est écrit après chaque page émise (l'imprimante fait elle-même les copies, `DMCOPIES`), jamais pour la blanche.
//! - Les lignes de journal sont celles du C, octet pour octet (le différentiel `travail` ne compare que le flux, le succès et
//!   l'absence d'octet pour un refus ; stderr et le code de sortie exacts sont l'affaire de P3.5, qui les compare).
//!
//! Différence de forme avec le C : le bitmap d'une page est alloué par page ([`crate::encode::page_depuis_raster`]) là où le C garde
//! un tampon qui grandit ; la réutilisation est une question de performance (T10), pas de contrat.

use crate::bitmap;
use crate::duplex::{self, Etape};
use crate::encode::{self, PAGE_TAMPON_MAX};
use crate::erreurs::Erreur;
use crate::flux::{Ecrit, Flux, Segment, Sortie};
use crate::journal::{self, Niveau};
use crate::page::Page;
use crate::raster::{Raster, Source};
use crate::spool::{self, Spool};
use crate::tampon::Tampon;
use crate::travail::Travail;

/// Ce que `main.c` demande au monde extérieur pendant le travail. Toutes les méthodes ont une implémentation vide : voir l'en-tête du
/// module pour la ligne de `main.c` qui correspond à chacune.
pub trait Crochets {
    /// Cupsd a-t-il demandé l'arrêt (SIGTERM) ? Regardé avant chaque page et avant chaque entrée du plan du recto-verso manuel.
    fn arret_demande(&mut self) -> bool {
        false
    }

    /// Une frontière du travail (entre deux pages, après la PAUSE) : attendre que l'imprimante soit prête. Vrai = le travail s'arrête
    /// (le message est déjà parti ; le flux est clos proprement et le travail échoue).
    fn frontiere(&mut self) -> bool {
        false
    }

    /// Une ligne COMPLÈTE de journal (préfixe, texte assaini, `\n`), à écrire telle quelle sur stderr.
    fn ligne(&mut self, ligne: &[u8]) {
        let _ = ligne;
    }

    /// Une écriture vers le backend a échoué avec `erreur` ; `fermeture` = c'était l'épilogue. Vrai = l'imprimante a DÉJÀ expliqué
    /// pourquoi (panne fatale, échéance expirée, porte refusée) : le travail ne redit rien.
    fn ecriture_expliquee(&mut self, erreur: Erreur, fermeture: bool) -> bool {
        let _ = (erreur, fermeture);
        false
    }

    /// Une échéance d'écriture (hors épilogue) a expiré : l'imprimante n'avale plus rien, écrire la fin du travail ne servirait à rien.
    fn imprimante_bloquee(&mut self) -> bool {
        false
    }

    /// L'épilogue est ENTIÈREMENT parti.
    fn epilogue_ecrit(&mut self) {}

    /// Le travail est entièrement parti avec succès : attendre ce que l'imprimante en dit. Vrai = échec.
    fn attendre_la_fin(&mut self) -> bool {
        false
    }
}

/// Aucun crochet : tout est vide.
impl Crochets for () {}

/// Des crochets prêtés restent des crochets (comme pour [`Sortie`]) : l'appelant les garde et relit ce qu'ils ont vu.
impl<C: Crochets + ?Sized> Crochets for &mut C {
    fn arret_demande(&mut self) -> bool {
        (**self).arret_demande()
    }

    fn frontiere(&mut self) -> bool {
        (**self).frontiere()
    }

    fn ligne(&mut self, ligne: &[u8]) {
        (**self).ligne(ligne);
    }

    fn ecriture_expliquee(&mut self, erreur: Erreur, fermeture: bool) -> bool {
        (**self).ecriture_expliquee(erreur, fermeture)
    }

    fn imprimante_bloquee(&mut self) -> bool {
        (**self).imprimante_bloquee()
    }

    fn epilogue_ecrit(&mut self) {
        (**self).epilogue_ecrit();
    }

    fn attendre_la_fin(&mut self) -> bool {
        (**self).attendre_la_fin()
    }
}

/// L'issue d'un travail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bilan {
    /// Les pages lues et traitées (encodées, puis émises ou gardées pour le recto-verso manuel) : le `pages` de `run()`. Sert aux
    /// tests, `main.c` n'en fait rien.
    pub pages: u32,
    /// Vrai si le travail est entièrement parti (code de sortie 0 du filtre).
    pub reussi: bool,
}

/// Une [`Sortie`] et des [`Crochets`] qui sont deux objets différents, présentés comme UN seul : c'est la forme des tests et du banc,
/// où la sortie est un tampon et les crochets un espion.
///
/// POURQUOI un seul objet : le transport réel est les deux à la fois (la boucle d'écriture appelle l'imprimante, qui est aussi ce que
/// les crochets consultent). Si le travail tenait la sortie dans son [`Flux`] ET les crochets à côté, un `Hote` ne pourrait pas être
/// les deux sans `Rc` ni `RefCell` (D19) : deux `&mut` vers le même objet. Le travail ne tient donc que le flux, et atteint les
/// crochets PAR lui ([`Flux::sortie_mut`]).
struct Separes<'a, O: Sortie, C: Crochets> {
    sortie: O,
    crochets: &'a mut C,
}

impl<O: Sortie, C: Crochets> Sortie for Separes<'_, O, C> {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        self.sortie.ecrire(octets)
    }

    fn ecrire_tout(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        self.sortie.ecrire_tout(octets, segment)
    }
}

impl<O: Sortie, C: Crochets> Crochets for Separes<'_, O, C> {
    fn arret_demande(&mut self) -> bool {
        self.crochets.arret_demande()
    }

    fn frontiere(&mut self) -> bool {
        self.crochets.frontiere()
    }

    fn ligne(&mut self, ligne: &[u8]) {
        self.crochets.ligne(ligne);
    }

    fn ecriture_expliquee(&mut self, erreur: Erreur, fermeture: bool) -> bool {
        self.crochets.ecriture_expliquee(erreur, fermeture)
    }

    fn imprimante_bloquee(&mut self) -> bool {
        self.crochets.imprimante_bloquee()
    }

    fn epilogue_ecrit(&mut self) {
        self.crochets.epilogue_ecrit();
    }

    fn attendre_la_fin(&mut self) -> bool {
        self.crochets.attendre_la_fin()
    }
}

/// Le travail `travail` sur le raster `source`, vers `sortie`, avec les plafonds de production du spool.
pub fn traiter<S: Source, O: Sortie, C: Crochets>(
    source: S,
    travail: &Travail,
    sortie: O,
    crochets: &mut C,
) -> Bilan {
    traiter_avec(source, travail, sortie, crochets, Spool::production())
}

/// Comme [`traiter`], avec le `spool` donné : ce sont les plafonds que les tests et le banc réduisent pour atteindre les refus du
/// recto-verso manuel sans dix mille pages.
pub fn traiter_avec<S: Source, O: Sortie, C: Crochets>(
    source: S,
    travail: &Travail,
    sortie: O,
    crochets: &mut C,
    spool: Spool,
) -> Bilan {
    traiter_hote(source, travail, Separes { sortie, crochets }, spool)
}

/// Le travail sur un objet qui est À LA FOIS la sortie et les crochets : le transport réel (`crate::hote::Hote`). Les autres
/// formes passent par ici.
pub fn traiter_hote<S: Source, M: Sortie + Crochets>(
    source: S,
    travail: &Travail,
    hote: M,
    spool: Spool,
) -> Bilan {
    let mut t = Traitement {
        flux: Flux::new(hote),
        travail,
    };
    t.executer(source, spool)
}

/// L'état d'un travail en cours : le flux (qui tient la sortie ET les crochets, voir [`Separes`]) et le travail.
struct Traitement<'a, M: Sortie + Crochets> {
    flux: Flux<M>,
    travail: &'a Travail,
}

impl<M: Sortie + Crochets> Traitement<'_, M> {
    /// Les crochets, par le flux.
    fn crochets(&mut self) -> &mut M {
        self.flux.sortie_mut()
    }

    fn dire(&mut self, niveau: Niveau, message: &str) {
        self.crochets()
            .ligne(&journal::ligne(niveau, message.as_bytes()));
    }

    fn page_comptee(&mut self, numero: u32) {
        self.crochets().ligne(&journal::ligne_page(numero, 1));
    }

    /// `log_failure` : un arrêt demandé n'est pas une faute du travail (un INFO), tout le reste est une ERROR.
    fn echec(&mut self, e: Erreur, quoi: &str) {
        if e == Erreur::Stop {
            self.dire(Niveau::Info, &format!("arrêt demandé : {quoi} interrompu"));
        } else {
            self.dire(Niveau::Erreur, &format!("{quoi} : {}", e.message()));
        }
    }

    /// `log_write_failure` et `log_begin_failure` : le message dépend de POURQUOI l'écriture a échoué ; l'imprimante, si elle l'a déjà
    /// dit, est seule à parler.
    fn echec_ecriture(&mut self, e: Erreur, fermeture: bool, quoi: &str) {
        if !self.crochets().ecriture_expliquee(e, fermeture) {
            self.echec(e, quoi);
        }
    }

    /// Clôt un flux dont au moins un octet est parti (`END_DOC` + épilogue PJL), QUELLE QUE SOIT la cause de l'arrêt et le nombre de
    /// pages complètes : un travail PJL ouvert ne doit pas rester ouvert dans l'imprimante. Sans effet si rien n'est parti. Rien n'est
    /// ajouté (et on rend vrai) quand le flux est coupé au milieu d'un chunk ou que l'imprimante n'a rien accepté pendant tout le
    /// délai. Rend vrai si l'épilogue n'a pas pu partir : l'appelant en fait un échec du travail, car la sortie 0 promet que tout a
    /// été transmis.
    fn fermer(&mut self) -> bool {
        if !self.flux.commence() {
            return false;
        }
        if self.flux.coupe() {
            // Au milieu d'un chunk : END_DOC et l'épilogue seraient lus comme la fin de la page coupée. On n'ajoute rien.
            self.dire(
                Niveau::Avertissement,
                "le flux est coupé au milieu d'une page : l'épilogue n'est pas écrit",
            );
            self.flux.abandonner();
            return true;
        }
        if self.crochets().imprimante_bloquee() {
            self.dire(
                Niveau::Debug,
                "l'épilogue n'est pas écrit : l'imprimante n'accepte plus de données",
            );
            self.flux.abandonner();
            return true;
        }
        match self.flux.terminer() {
            Ok(()) => {
                self.crochets().epilogue_ecrit();
                false
            }
            Err(e) => {
                self.echec_ecriture(e, true, "écriture de l'épilogue du flux");
                true
            }
        }
    }

    /// `run()` : de l'ouverture du raster à l'attente de la fin du travail.
    fn executer<S: Source>(&mut self, source: S, mut spool: Spool) -> Bilan {
        let mut raster = match Raster::ouvrir(source) {
            Ok(r) => r,
            Err(e) => {
                self.echec(e, "lecture du raster");
                return Bilan {
                    pages: 0,
                    reussi: false,
                };
            }
        };
        let mut pages: u32 = 0;
        let mut reussi = false;
        let mut premiere: Option<Page> = None;
        let mut derniere: Option<Page> = None;
        loop {
            let numero = pages.saturating_add(1);
            if self.crochets().arret_demande() {
                self.dire(
                    Niveau::Info,
                    "arrêt demandé : le travail est interrompu entre deux pages",
                );
                break;
            }
            let entete = match raster.suivante() {
                Err(e) => {
                    self.echec(e, &format!("en-tête de la page {numero}"));
                    break;
                }
                Ok(None) => {
                    if pages == 0 {
                        self.dire(Niveau::Erreur, "le flux raster ne contient aucune page");
                    } else {
                        reussi = true;
                    }
                    break;
                }
                Ok(Some(h)) => h,
            };
            let page = match Page::depuis_en_tete(&entete) {
                Ok(p) => p,
                Err(refus) => {
                    self.dire(
                        Niveau::Erreur,
                        &format!("page {numero} refusée : {}", refus.pourquoi),
                    );
                    break;
                }
            };
            let chunks = match encode::page_depuis_raster(&mut raster, &page, self.travail.econo) {
                Ok(c) => c,
                Err(e) => {
                    self.echec(e, &format!("page {numero}"));
                    break;
                }
            };
            if self.travail.duplex_manuel {
                // Rien ne peut partir avant la fin de l'entrée : la 1re page émise sera la dernière lue. Une erreur d'ici là (page
                // refusée, flux coupé, SIGTERM, plafond du spool) ne laisse donc AUCUN octet sur la sortie. Le spool PREND la page.
                if let Err(e) = spool.ajouter(chunks) {
                    if e == Erreur::Range {
                        self.dire(
                            Niveau::Erreur,
                            &format!(
                                "recto-verso manuel : au plus {} pages et {} Mio de pages encodées gardées avant impression ; \
                                 imprimez le travail en plusieurs fois",
                                spool::PAGES_MAX,
                                spool::OCTETS_MAX / 1_048_576
                            ),
                        );
                    } else {
                        self.echec(e, &format!("page {numero}"));
                    }
                    break;
                }
            } else {
                // La page est complète en mémoire : seulement maintenant le préambule part (émission page-atomique).
                if !self.flux.commence()
                    && let Err(e) = self.flux.debuter(self.travail, page.assemblage)
                {
                    self.echec_ecriture(e, false, "écriture du préambule");
                    break;
                }
                // Frontière entre deux pages (la 1re est gardée par la porte, avant l'envoi).
                if pages > 0 && self.crochets().frontiere() {
                    break;
                }
                if let Err(e) = self.flux.page(chunks.octets()) {
                    self.echec_ecriture(e, false, &format!("écriture de la page {numero}"));
                    break;
                }
            }
            if pages == 0 {
                premiere = Some(page);
            }
            derniere = Some(page);
            pages = numero;
            if !self.travail.duplex_manuel {
                // L'imprimante fait elle-même les copies (DMCOPIES) : on n'en compte pas deux fois.
                self.page_comptee(pages);
            }
        }
        if reussi && self.travail.duplex_manuel {
            reussi = self.despooler(&spool, premiere, derniere);
        }
        if self.fermer() {
            reussi = false;
        }
        drop(spool);
        // Le travail est entièrement parti : on ne sort pas avant que l'imprimante ait dit ce qu'elle en a fait.
        if reussi && self.crochets().attendre_la_fin() {
            reussi = false;
        }
        Bilan { pages, reussi }
    }

    /// Recto-verso manuel, à la fin de l'entrée : émet les pages gardées dans l'ordre de [`crate::duplex`] (paires à rebours, PAUSE,
    /// impaires), précédées de la page blanche qui complète un nombre impair. Rien n'est parti avant cet appel (aucune page ne peut
    /// l'être : la première émise est la dernière lue) ; une erreur ici laisse donc un flux commencé, que l'appelant clôt. Rend vrai
    /// si tout est parti.
    fn despooler(&mut self, spool: &Spool, premiere: Option<Page>, derniere: Option<Page>) -> bool {
        let n = spool.nombre();
        let (Some(premiere), Some(derniere)) = (premiere, derniere) else {
            // Inatteignable : on ne despoole qu'après une page lue. Un travail sans page n'écrit rien.
            self.echec(Erreur::Arg, "recto-verso manuel");
            return false;
        };
        let mut blanche = Tampon::new(PAGE_TAMPON_MAX);
        if n & 1 != 0 {
            // Une page tout en blanc = un bitmap tout à zéro (niveau 0 partout), à la géométrie de la dernière page : la même feuille,
            // son verso. Un raster blanc de la même page donne exactement ces octets (tests/e2e/test_duplex.py).
            let fait = bitmap::reserver_bitmap(&derniere).and_then(|zero| {
                encode::chunks_de_page(&derniere, self.travail.econo, &zero, &mut blanche)
            });
            if let Err(e) = fait {
                self.dire(
                    Niveau::Erreur,
                    &format!("page blanche du recto-verso manuel : {}", e.message()),
                );
                return false;
            }
            self.dire(
                Niveau::Info,
                &format!(
                    "recto-verso manuel : nombre impair de pages ({n}), une page blanche complète la dernière feuille"
                ),
            );
        }
        let plan = match duplex::plan(n, duplex::longueur_du_plan(n)) {
            Ok(p) => p,
            Err(e) => {
                self.dire(
                    Niveau::Erreur,
                    &format!("plan du recto-verso manuel : {}", e.message()),
                );
                return false;
            }
        };
        if let Err(e) = self.flux.debuter(self.travail, premiere.assemblage) {
            self.echec_ecriture(e, false, "écriture du préambule");
            return false;
        }
        let mut envoyees: u32 = 0;
        for (k, etape) in plan.iter().enumerate() {
            if self.crochets().arret_demande() {
                self.dire(
                    Niveau::Info,
                    "arrêt demandé : le travail est interrompu pendant l'impression",
                );
                return false;
            }
            // Frontière avant chaque élément du plan sauf le premier (la porte a déjà attendu avant l'envoi) : la page suivante, et
            // surtout ce qui vient APRÈS la PAUSE, quand l'imprimante attend qu'on retourne la pile.
            if k > 0 && self.crochets().frontiere() {
                return false;
            }
            let ecrit = match *etape {
                Etape::Pause => self.flux.pause(),
                // La page blanche : jamais comptée dans PAGE:.
                Etape::Page(i) if i == n => self.flux.ecrire(blanche.octets()),
                Etape::Page(i) => match spool.page(i) {
                    Some(octets) => {
                        let r = self.flux.ecrire(octets);
                        if r.is_ok() {
                            envoyees = envoyees.saturating_add(1);
                            self.page_comptee(envoyees);
                        }
                        r
                    }
                    None => Err(Erreur::Arg),
                },
            };
            if let Err(e) = ecrit {
                self.echec_ecriture(
                    e,
                    false,
                    &format!(
                        "écriture du recto-verso manuel (entrée {} du plan)",
                        k.saturating_add(1)
                    ),
                );
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flux::SortieBornee;
    use crate::pjl;
    use crate::raster::SourceMemoire;
    use crate::raster::tests::{entete, page_brute};
    use crate::zjs::{self, chunk};

    /// Un flux raster de pages `largeur` x `hauteur` (`n` pages), signature une seule fois.
    fn raster(n: u32, largeur: u32, hauteur: u32) -> Result<Vec<u8>, Erreur> {
        let h = entete(largeur, hauteur, largeur);
        let mut flux = Vec::new();
        for i in 0..n {
            flux.extend(page_brute(&h, hauteur, false, false, i == 0)?);
        }
        Ok(flux)
    }

    /// Les chunks que `encode` donne de la page `i` (à partir de 0) d'un flux fabriqué par `raster`.
    fn chunks_de(
        n: u32,
        i: u32,
        largeur: u32,
        hauteur: u32,
        econo: bool,
    ) -> Result<Vec<u8>, Erreur> {
        let h = entete(largeur, hauteur, largeur);
        let seule = page_brute(&h, hauteur, false, false, true)?;
        let _ = (n, i); // les pages sont toutes identiques : le contenu de la page ne depend pas de son rang
        let mut r = Raster::ouvrir(SourceMemoire::new(&seule))?;
        let e = r.suivante()?.ok_or(Erreur::Trunc)?;
        let page = Page::depuis_en_tete(&e).map_err(|x| x.erreur)?;
        Ok(encode::page_depuis_raster(&mut r, &page, econo)?.into_octets())
    }

    fn travail(econo: bool, duplex: bool) -> Travail {
        Travail {
            titre: b"essai".to_vec(),
            reglages_pjl: b"@PJL SET DENSITY = 3\r\n".to_vec(),
            econo,
            duplex_manuel: duplex,
        }
    }

    fn debut(t: &Travail) -> Result<Vec<u8>, Erreur> {
        let mut b = Tampon::new(crate::flux::PREAMBULE_MAX);
        pjl::preambule(&mut b, &t.titre, &t.reglages_pjl)?;
        zjs::ecrire_signature(&mut b)?;
        zjs::ecrire_chunk(
            &mut b,
            chunk::START_DOC,
            &[zjs::Item {
                genre: zjs::item::DMCOLLATE,
                valeur: 0,
            }],
        )?;
        Ok(b.into_octets())
    }

    fn fin() -> Result<Vec<u8>, Erreur> {
        let mut b = Tampon::new(crate::flux::PREAMBULE_MAX);
        zjs::ecrire_chunk(&mut b, chunk::END_DOC, &[])?;
        pjl::epilogue(&mut b)?;
        Ok(b.into_octets())
    }

    fn pause() -> Result<Vec<u8>, Erreur> {
        let mut b = Tampon::new(16);
        zjs::ecrire_chunk(&mut b, chunk::PAUSE, &[])?;
        Ok(b.into_octets())
    }

    /// Des crochets qui notent ce qu'ils ont vu et refusent ce qu'on leur dit de refuser.
    #[derive(Default)]
    struct Espion {
        lignes: Vec<Vec<u8>>,
        arret_apres: Option<usize>,
        arret_vus: usize,
        frontieres: usize,
        frontiere_refuse_a: Option<usize>,
        epilogue: usize,
        fin_attendue: usize,
    }

    impl Crochets for Espion {
        fn arret_demande(&mut self) -> bool {
            let vu = self.arret_vus;
            self.arret_vus = self.arret_vus.saturating_add(1);
            self.arret_apres.is_some_and(|n| vu >= n)
        }
        fn frontiere(&mut self) -> bool {
            self.frontieres = self.frontieres.saturating_add(1);
            self.frontiere_refuse_a == Some(self.frontieres)
        }
        fn ligne(&mut self, ligne: &[u8]) {
            self.lignes.push(ligne.to_vec());
        }
        fn epilogue_ecrit(&mut self) {
            self.epilogue = self.epilogue.saturating_add(1);
        }
        fn attendre_la_fin(&mut self) -> bool {
            self.fin_attendue = self.fin_attendue.saturating_add(1);
            false
        }
    }

    impl Espion {
        fn a_ligne(&self, s: &str) -> bool {
            self.lignes.iter().any(|l| l == s.as_bytes())
        }
    }

    type R = Result<(), Erreur>;

    #[test]
    fn un_travail_de_deux_pages_est_le_flux_complet() -> R {
        let t = travail(false, false);
        let flux = raster(2, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert_eq!(
            b,
            Bilan {
                pages: 2,
                reussi: true
            }
        );
        let page = chunks_de(2, 0, 40, 30, false)?;
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(&page);
        attendu.extend_from_slice(&page);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        assert_eq!(
            espion.lignes,
            [b"PAGE: 1 1\n".to_vec(), b"PAGE: 2 1\n".to_vec()]
        );
        assert_eq!(
            (espion.epilogue, espion.fin_attendue, espion.frontieres),
            (1, 1, 1)
        );
        Ok(())
    }

    #[test]
    fn econo_change_les_chunks_de_chaque_page() -> R {
        let flux = raster(1, 40, 30)?;
        let mut a = Vec::new();
        let mut b = Vec::new();
        assert!(
            traiter(
                SourceMemoire::new(&flux),
                &travail(false, false),
                &mut a,
                &mut ()
            )
            .reussi
        );
        assert!(
            traiter(
                SourceMemoire::new(&flux),
                &travail(true, false),
                &mut b,
                &mut ()
            )
            .reussi
        );
        assert_ne!(a, b);
        let mut attendu = debut(&travail(true, false))?;
        attendu.extend_from_slice(&chunks_de(1, 0, 40, 30, true)?);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(b, attendu);
        Ok(())
    }

    #[test]
    fn un_flux_sans_page_n_ecrit_pas_un_octet() {
        for flux in [&b""[..], b"RaS3"] {
            let mut sortie = Vec::new();
            let mut espion = Espion::default();
            let b = traiter(
                SourceMemoire::new(flux),
                &travail(false, false),
                &mut sortie,
                &mut espion,
            );
            assert!(!b.reussi && sortie.is_empty());
            assert!(espion.a_ligne("ERROR: le flux raster ne contient aucune page\n"));
        }
    }

    #[test]
    fn un_flux_illisible_ne_laisse_aucun_octet() {
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(
            SourceMemoire::new(b"pas un raster du tout"),
            &travail(false, false),
            &mut sortie,
            &mut espion,
        );
        assert!(!b.reussi && sortie.is_empty());
        assert_eq!(espion.lignes.len(), 1);
        assert!(
            espion
                .lignes
                .iter()
                .all(|l| l.starts_with(b"ERROR: lecture du raster : "))
        );
    }

    #[test]
    fn une_premiere_page_tronquee_ne_laisse_aucun_octet() -> R {
        let mut flux = raster(1, 40, 30)?;
        flux.truncate(flux.len().saturating_sub(50));
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(
            SourceMemoire::new(&flux),
            &travail(false, false),
            &mut sortie,
            &mut espion,
        );
        assert!(!b.reussi && b.pages == 0);
        assert!(
            sortie.is_empty(),
            "page-atomique : le preambule attend la page complete"
        );
        assert!(espion.a_ligne("ERROR: page 1 : flux raster tronqué\n"));
        Ok(())
    }

    #[test]
    fn une_deuxieme_page_tronquee_clot_le_flux_apres_la_premiere() -> R {
        let t = travail(false, false);
        let mut flux = raster(2, 40, 30)?;
        flux.truncate(flux.len().saturating_sub(50));
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert_eq!(
            b,
            Bilan {
                pages: 1,
                reussi: false
            }
        );
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(&chunks_de(2, 0, 40, 30, false)?);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu, "un travail PJL ouvert ne reste pas ouvert");
        assert!(espion.a_ligne("ERROR: page 2 : flux raster tronqué\n"));
        assert_eq!(
            espion.fin_attendue, 0,
            "un travail en echec n'attend pas la fin"
        );
        Ok(())
    }

    #[test]
    fn un_arret_demande_entre_deux_pages_clot_proprement() -> R {
        let t = travail(false, false);
        let flux = raster(3, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion {
            arret_apres: Some(1),
            ..Espion::default()
        };
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert_eq!(b.pages, 1);
        assert!(!b.reussi);
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(&chunks_de(3, 0, 40, 30, false)?);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        assert!(
            espion.a_ligne("INFO: arrêt demandé : le travail est interrompu entre deux pages\n")
        );
        // Arret avant la premiere page : rien du tout.
        let mut sortie = Vec::new();
        let mut espion = Espion {
            arret_apres: Some(0),
            ..Espion::default()
        };
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(!b.reussi && sortie.is_empty());
        Ok(())
    }

    #[test]
    fn une_frontiere_refusee_arrete_le_travail_et_clot_le_flux() -> R {
        let t = travail(false, false);
        let flux = raster(3, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion {
            frontiere_refuse_a: Some(2),
            ..Espion::default()
        };
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        // Frontiere 1 (avant la page 2) passe, frontiere 2 (avant la page 3) refuse : deux pages parties.
        assert_eq!(b.pages, 2);
        assert!(!b.reussi);
        let page = chunks_de(3, 0, 40, 30, false)?;
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(&page);
        attendu.extend_from_slice(&page);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        Ok(())
    }

    #[test]
    fn un_flux_coupe_n_a_pas_d_epilogue() -> R {
        let t = travail(false, false);
        let flux = raster(2, 40, 30)?;
        let page = chunks_de(2, 0, 40, 30, false)?;
        let debut = debut(&t)?;
        // Le fichier est plein au milieu de la 2e page.
        let limite = debut
            .len()
            .checked_add(page.len())
            .and_then(|n| n.checked_add(100))
            .ok_or(Erreur::Arg)?;
        let mut sortie = SortieBornee::new(Some(limite));
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert_eq!(b.pages, 1);
        assert!(!b.reussi);
        assert_eq!(sortie.len(), limite);
        assert!(espion.a_ligne(
            "WARNING: le flux est coupé au milieu d'une page : l'épilogue n'est pas écrit\n"
        ));
        assert!(espion.a_ligne("ERROR: écriture de la page 2 : erreur d'entrée-sortie\n"));
        assert_eq!(espion.epilogue, 0);
        Ok(())
    }

    #[test]
    fn un_preambule_qui_ne_part_pas_ne_laisse_rien_a_clore() -> R {
        let flux = raster(1, 40, 30)?;
        let mut sortie = SortieBornee::new(Some(0));
        let mut espion = Espion::default();
        let b = traiter(
            SourceMemoire::new(&flux),
            &travail(false, false),
            &mut sortie,
            &mut espion,
        );
        assert!(!b.reussi && sortie.is_empty());
        assert!(espion.a_ligne("ERROR: écriture du préambule : erreur d'entrée-sortie\n"));
        assert_eq!(espion.epilogue, 0);
        Ok(())
    }

    #[test]
    fn le_recto_verso_manuel_emet_paires_a_rebours_pause_impaires() -> R {
        let t = travail(false, true);
        let flux = raster(4, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(b.reussi);
        assert_eq!(b.pages, 4);
        let page = chunks_de(4, 0, 40, 30, false)?;
        let mut attendu = debut(&t)?;
        // Quatre pages identiques : 3, 1, PAUSE, 0, 2.
        for _ in 0..2 {
            attendu.extend_from_slice(&page);
        }
        attendu.extend_from_slice(&pause()?);
        for _ in 0..2 {
            attendu.extend_from_slice(&page);
        }
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        // PAGE: compte les pages emises, une fois chacune, dans l'ordre d'emission.
        assert_eq!(
            espion.lignes,
            (1..=4)
                .map(|n| format!("PAGE: {n} 1\n").into_bytes())
                .collect::<Vec<_>>()
        );
        // Une frontiere avant chaque entree du plan sauf la premiere : 4 pages + PAUSE = 5 entrees, 4 frontieres.
        assert_eq!(espion.frontieres, 4);
        Ok(())
    }

    #[test]
    fn un_nombre_impair_de_pages_ajoute_la_blanche_en_tete_sans_la_compter() -> R {
        let t = travail(true, true);
        // Pages de largeurs differentes dans la geometrie ? Non : la blanche prend la geometrie de la DERNIERE page.
        let flux = raster(3, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(b.reussi);
        let page = chunks_de(3, 0, 40, 30, true)?;
        // La blanche : un bitmap a zero, la geometrie de la derniere page, econo du travail.
        let derniere = {
            let h = entete(40, 30, 40);
            Page::depuis_en_tete(&h).map_err(|x| x.erreur)?
        };
        let zero = bitmap::reserver_bitmap(&derniere)?;
        let mut blanche = Tampon::new(PAGE_TAMPON_MAX);
        encode::chunks_de_page(&derniere, true, &zero, &mut blanche)?;
        assert_ne!(
            blanche.octets(),
            page.as_slice(),
            "la blanche n'est pas une page de gris"
        );
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(blanche.octets()); // indice 3 : la blanche, PREMIERE
        attendu.extend_from_slice(&page); // indice 1
        attendu.extend_from_slice(&pause()?);
        attendu.extend_from_slice(&page); // indice 0
        attendu.extend_from_slice(&page); // indice 2
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        // Trois lignes PAGE:, jamais quatre ; l'info dit pourquoi.
        let pages: Vec<_> = espion
            .lignes
            .iter()
            .filter(|l| l.starts_with(b"PAGE: "))
            .collect();
        assert_eq!(pages.len(), 3);
        assert!(espion.a_ligne(
            "INFO: recto-verso manuel : nombre impair de pages (3), une page blanche complète la dernière feuille\n"
        ));
        Ok(())
    }

    #[test]
    fn en_recto_verso_manuel_une_erreur_avant_la_fin_de_l_entree_ne_laisse_aucun_octet() -> R {
        let t = travail(false, true);
        let mut flux = raster(3, 40, 30)?;
        flux.truncate(flux.len().saturating_sub(50));
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(!b.reussi);
        assert!(sortie.is_empty(), "rien ne part avant la fin de l'entree");
        assert!(espion.a_ligne("ERROR: page 3 : flux raster tronqué\n"));
        Ok(())
    }

    #[test]
    fn le_plafond_du_spool_refuse_avant_tout_octet() -> R {
        let t = travail(false, true);
        let flux = raster(3, 40, 30)?;
        let mut sortie = Vec::new();
        let mut espion = Espion::default();
        let b = traiter_avec(
            SourceMemoire::new(&flux),
            &t,
            &mut sortie,
            &mut espion,
            Spool::new(2, spool::OCTETS_MAX),
        );
        assert!(!b.reussi && sortie.is_empty());
        assert!(espion.a_ligne(
            "ERROR: recto-verso manuel : au plus 10000 pages et 256 Mio de pages encodées gardées avant impression ; \
             imprimez le travail en plusieurs fois\n"
        ));
        Ok(())
    }

    #[test]
    fn un_arret_pendant_l_impression_du_plan_clot_proprement() -> R {
        let t = travail(false, true);
        let flux = raster(2, 40, 30)?;
        let mut sortie = Vec::new();
        // Trois lectures du drapeau par page lue (une avant chaque page, plus la fin d'entree) : 2 pages + la fin = 3, puis le plan.
        let mut espion = Espion {
            arret_apres: Some(4),
            ..Espion::default()
        };
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(!b.reussi);
        // Le plan de 2 pages : [1, PAUSE, 0] ; l'arret tombe avant la deuxieme entree : preambule + page 1, puis END_DOC.
        let page = chunks_de(2, 0, 40, 30, false)?;
        let mut attendu = debut(&t)?;
        attendu.extend_from_slice(&page);
        attendu.extend_from_slice(&fin()?);
        assert_eq!(sortie, attendu);
        assert!(
            espion
                .a_ligne("INFO: arrêt demandé : le travail est interrompu pendant l'impression\n")
        );
        Ok(())
    }

    #[test]
    fn un_flux_coupe_en_recto_verso_nomme_l_entree_du_plan() -> R {
        let t = travail(false, true);
        let flux = raster(2, 40, 30)?;
        let page = chunks_de(2, 0, 40, 30, false)?;
        let pause = pause()?;
        let limite = debut(&t)?
            .len()
            .checked_add(page.len())
            .and_then(|n| n.checked_add(pause.len()))
            .and_then(|n| n.checked_add(10))
            .ok_or(Erreur::Arg)?;
        let mut sortie = SortieBornee::new(Some(limite));
        let mut espion = Espion::default();
        let b = traiter(SourceMemoire::new(&flux), &t, &mut sortie, &mut espion);
        assert!(!b.reussi);
        // Le plan [1, PAUSE, 0] : la coupure tombe dans la 3e entree.
        assert!(espion.a_ligne(
            "ERROR: écriture du recto-verso manuel (entrée 3 du plan) : erreur d'entrée-sortie\n"
        ));
        assert!(espion.a_ligne(
            "WARNING: le flux est coupé au milieu d'une page : l'épilogue n'est pas écrit\n"
        ));
        Ok(())
    }

    #[test]
    fn les_crochets_vides_laissent_passer_le_travail() -> R {
        let flux = raster(1, 40, 30)?;
        let mut sortie = Vec::new();
        assert!(
            traiter(
                SourceMemoire::new(&flux),
                &travail(false, false),
                &mut sortie,
                &mut ()
            )
            .reussi
        );
        assert!(!sortie.is_empty());
        Ok(())
    }
}
