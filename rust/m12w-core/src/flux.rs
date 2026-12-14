//! La COMPOSITION du flux ZjStream : ce qui est écrit, dans quel ordre, et dans quel état le flux reste quand une écriture est coupée.
//! La moitié « composition » de `src/emit.c` (ratification D16) ; la moitié « transport » (poll, canal retour, porte, échéances,
//! signaux, horloge) est P3.5 et vit derrière le trait [`Sortie`].
//!
//! Les règles, toutes tenues par le différentiel contre le vrai C (`cargo xtask differentiel flux`, qui joue `m12w_emit_*` sur un
//! fichier dont la taille est bornée par `RLIMIT_FSIZE`) :
//! - le préambule PJL part avec la 1re page COMPLÈTE, jamais avant : une entrée qui échoue avant la fin de la 1re page ne laisse
//!   AUCUN octet sur la sortie (HP, lui, écrit au fil de la lecture et laisse un travail PJL à moitié envoyé) ;
//! - une page n'est écrite qu'entière ; une erreur ensuite se clôt proprement (`END_DOC` + épilogue PJL) ;
//! - sauf si l'écriture elle-même a été coupée au milieu d'un élément : le flux est alors `coupé` (`torn` du C) et plus RIEN n'y est
//!   ajouté, car l'imprimante lirait `END_DOC` et l'épilogue comme la suite des données de la page coupée (chaque chunk annonce sa
//!   taille). Un flux dont aucun octet n'est parti n'est pas `commencé` (`started`), donc rien ne le clôt : un travail sans page
//!   n'écrit pas un octet, et un `END_DOC` seul, sans préambule, serait lui-même un flux fautif ;
//! - le préambule part en UNE écriture. La coupe en deux de la porte (P2) est du transport ; son point de coupe est déjà une
//!   fonction PURE d'ici ([`coupe_du_preambule`]), pour que le transport n'ait rien à connaître du PJL.
//!
//! Le trait [`Sortie`] est « écris ce que tu peux de cette tranche, rends combien ou une erreur » : une écriture partielle est
//! NORMALE (un tuyau presque plein, une limite de fichier), et c'est elle qui rend un flux coupé. [`Flux::ecrire`] boucle jusqu'au
//! bout et note, si l'erreur arrive après qu'une partie est partie, que le flux est coupé. Deux sorties ici : `Vec<u8>` (le flux
//! en mémoire) et [`SortieBornee`] (le modèle d'un fichier dont la taille est limitée, la façon exacte et reproductible de couper
//! une écriture au milieu d'un élément sur le vrai C : un tuyau plein bloquerait, un tuyau fermé rendrait `EPIPE` sans rien écrire).
//!
//! Différence voulue avec le C (D16) : écrire dans un flux COUPÉ est refusé ici ([`Erreur::Io`]) sans appeler la sortie. Le C ne le
//! refuse pas lui-même (l'appelant ne le fait jamais, `main.c` clôt d'abord), il écrirait ; sous le modèle du différentiel (fichier
//! limité, déjà plein) l'écriture échoue de toute façon (`EFBIG`) : les deux sont indiscernables à l'octet. Une page VIDE est
//! acceptée même sur un flux coupé (rien à écrire, le C rend `M12W_OK`).
//!
//! Hors du champ par construction : les pointeurs nuls du C n'existent pas ici.

use crate::erreurs::Erreur;
use crate::pjl;
use crate::tampon::Tampon;
use crate::travail::Travail;
use crate::zjs::{self, Item, chunk, item};

/// Octets du préambule PJL + signature + `START_DOC` (`PREAMBLE_MAX` de `src/emit.c`) : au-delà, le travail est refusé avant le premier
/// octet ([`Erreur::NoMem`]). C'est le plafond du tampon de composition, pas celui des réglages (4 096).
pub const PREAMBULE_MAX: usize = 16_384;

/// À quel segment du flux appartient une écriture. Une sortie simple l'ignore ; le TRANSPORT en a besoin parce que les bornes de durée
/// et la porte ne sont pas les mêmes d'un segment à l'autre (`src/emit.c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment {
    /// Le préambule PJL + signature + `START_DOC` : le transport peut le couper en deux autour de la porte (P2), s'il y en a une.
    Preambule,
    /// Une page, une `PAUSE`, la page blanche : borné par l'absence de progrès (`stall_ms`) seulement.
    Corps,
    /// `END_DOC` + l'épilogue : borné aussi, en tout (`close_ms`).
    Fin,
}

/// Ce qu'une écriture complète a laissé : réussie, ou non, et si le flux est resté au milieu d'un élément.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ecrit {
    /// `Ok(())` si TOUT est parti.
    pub resultat: Result<(), Erreur>,
    /// Vrai si l'écriture a échoué APRÈS qu'une partie est partie : le flux est coupé au milieu d'un élément (`torn` du C).
    ///
    /// POURQUOI le transport le dit lui-même au lieu que [`Flux`] le déduise des octets partis : le préambule en deux écritures
    /// (porte entre les deux) a pu faire partir sa 1re moitié ENTIÈRE avant que la porte refuse ou que la 2e écriture échoue sans un
    /// octet. La 1re moitié est alors un élément complet, le flux n'est pas coupé et n'est pas non plus commencé (`started` du C) :
    /// `finish` n'écrit rien. Déduire « coupé » de « quelque chose est parti » donnerait ici le contraire du C.
    pub coupe: bool,
}

/// Là où le flux est écrit.
pub trait Sortie {
    /// Écrit au début de `octets` (jamais vide) au plus `octets.len()` octets et rend leur nombre. Accepter moins que demandé est
    /// normal ; accepter zéro octet sans erreur est une PANNE (la boucle d'écriture ne pourrait plus progresser) et le flux la
    /// traite en [`Erreur::Io`]. Une sortie qui annonce plus d'octets qu'on ne lui en a donné est fautive, et traitée de même.
    ///
    /// # Errors
    /// [`Erreur::Io`] (sortie fermée, pleine ou en erreur), et pour un transport [`Erreur::Stop`] (arrêt demandé) ou
    /// [`Erreur::Timeout`] (aucun octet accepté pendant le délai).
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur>;

    /// Écrit TOUTE la tranche (jamais vide), au segment `segment` du flux, et rend ce qui en est resté. L'implémentation par défaut boucle
    /// sur [`Sortie::ecrire`] et ignore le segment : c'est tout ce qu'il faut à un tampon ou à un fichier.
    ///
    /// Un TRANSPORT la remplace : le `write_all` du C garde son état (début, dernier progrès, bornes) pour la durée d'UN tampon, ce
    /// qu'une suite d'appels de `ecrire` ne peut pas porter.
    fn ecrire_tout(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        let _ = segment;
        ecrire_en_boucle(self, octets)
    }
}

/// La boucle d'écriture par défaut : appelle `sortie.ecrire` jusqu'au bout, et note que le flux est coupé si l'erreur arrive après
/// qu'une partie est partie.
pub fn ecrire_en_boucle<S: Sortie + ?Sized>(sortie: &mut S, octets: &[u8]) -> Ecrit {
    let mut reste = octets;
    let mut resultat = Ok(());
    while !reste.is_empty() {
        match sortie.ecrire(reste) {
            Ok(n) if n > 0 => match reste.get(n..) {
                Some(suite) => reste = suite,
                None => {
                    resultat = Err(Erreur::Io);
                    break;
                }
            },
            Ok(_) => {
                resultat = Err(Erreur::Io);
                break;
            }
            Err(e) => {
                resultat = Err(e);
                break;
            }
        }
    }
    Ecrit {
        resultat,
        coupe: resultat.is_err() && reste.len() < octets.len(),
    }
}

/// Une sortie prêtée reste une sortie : l'appelant la garde et relit ce qu'elle a reçu, y compris quand le travail échoue.
impl<S: Sortie + ?Sized> Sortie for &mut S {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        (**self).ecrire(octets)
    }

    fn ecrire_tout(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        (**self).ecrire_tout(octets, segment)
    }
}

/// Le flux en mémoire : accepte tout. [`Erreur::NoMem`] si l'allocateur refuse la réservation (jamais l'abandon du processus).
impl Sortie for Vec<u8> {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        self.try_reserve(octets.len()).map_err(|_| Erreur::NoMem)?;
        self.extend_from_slice(octets);
        Ok(octets.len())
    }
}

/// Le modèle d'un fichier dont la taille est limitée (`RLIMIT_FSIZE`), mesuré sur macOS : une écriture qui franchit la limite est
/// ACCEPTÉE JUSQU'À la limite (retour partiel), l'écriture suivante rend `EFBIG`, une écriture exactement à la limite rend `EFBIG`.
/// La limite se juge sur le décalage d'écriture. `cargo xtask differentiel flux` est ce qui prouve que le modèle est celui du C.
#[derive(Debug, Clone, Default)]
pub struct SortieBornee {
    octets: Vec<u8>,
    limite: Option<usize>,
}

impl SortieBornee {
    /// Une sortie vide ; `limite` = taille au plus du fichier, `None` = aucune.
    #[must_use]
    pub const fn new(limite: Option<usize>) -> Self {
        Self {
            octets: Vec::new(),
            limite,
        }
    }

    /// Ce qui a été écrit.
    #[must_use]
    pub fn octets(&self) -> &[u8] {
        &self.octets
    }

    /// La taille du fichier.
    #[must_use]
    pub fn len(&self) -> usize {
        self.octets.len()
    }

    /// Vrai tant que rien n'a été écrit.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.octets.is_empty()
    }
}

impl Sortie for SortieBornee {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        let place = match self.limite {
            None => octets.len(),
            Some(l) => {
                let reste = l.saturating_sub(self.octets.len());
                if reste == 0 && !octets.is_empty() {
                    return Err(Erreur::Io); // EFBIG
                }
                reste.min(octets.len())
            }
        };
        let accepte = octets.get(..place).ok_or(Erreur::Io)?;
        self.octets.try_reserve(place).map_err(|_| Erreur::NoMem)?;
        self.octets.extend_from_slice(accepte);
        Ok(place)
    }
}

/// Où couper le préambule en deux pour la porte : juste après la ligne `@PJL INFO STATUS` (la dernière écrite par HP avant le titre
/// du travail), c'est-à-dire l'indice qui suit son `\r\n`. `None` si elle n'y est pas (le préambule a changé : on n'invente pas de
/// coupure, il part d'un bloc comme avant ; `preamble_split` du C rend 0). Le titre est assaini (aucun CR ni LF) et vient après : la
/// première occurrence est la bonne.
#[must_use]
pub fn coupe_du_preambule(preambule: &[u8]) -> Option<usize> {
    const REPERE: &[u8] = b"@PJL INFO STATUS\r\n";
    preambule
        .windows(REPERE.len())
        .position(|w| w == REPERE)
        .and_then(|i| i.checked_add(REPERE.len()))
}

/// Un flux ZjStream en train de s'écrire sur `S`.
#[derive(Debug)]
pub struct Flux<S: Sortie> {
    sortie: S,
    commence: bool,
    coupe: bool,
}

impl<S: Sortie> Flux<S> {
    /// Un flux neuf : rien n'est parti, rien n'est coupé.
    pub const fn new(sortie: S) -> Self {
        Self {
            sortie,
            commence: false,
            coupe: false,
        }
    }

    /// Vrai dès qu'au moins un octet du préambule est parti (ou qu'une écriture du préambule a été coupée), tant que le flux n'est pas
    /// clos : c'est ce qu'il y a à clore (`started` du C).
    #[must_use]
    pub const fn commence(&self) -> bool {
        self.commence
    }

    /// Vrai si une écriture a été coupée après avoir fait partir une partie de son tampon : le flux est au milieu d'un élément et plus
    /// rien ne doit y être ajouté (`torn` du C). Ne retombe jamais.
    #[must_use]
    pub const fn coupe(&self) -> bool {
        self.coupe
    }

    /// La sortie, pour lire ce qu'elle a reçu.
    #[must_use]
    pub const fn sortie(&self) -> &S {
        &self.sortie
    }

    /// La sortie, pour la lire ET lui parler : c'est par elle que le travail atteint les crochets quand la sortie est le transport
    /// lui-même (`crate::traitement::Traitement`), sans que deux `&mut` visent le même objet.
    pub const fn sortie_mut(&mut self) -> &mut S {
        &mut self.sortie
    }

    /// Rend la sortie, flux abandonné.
    #[must_use]
    pub fn into_sortie(self) -> S {
        self.sortie
    }

    /// Abandonne le flux SANS rien écrire : plus rien à clore (`started = 0` posé à la main par `close_stream` quand le flux est coupé
    /// ou que l'imprimante n'accepte plus rien). `coupe` ne bouge pas.
    pub const fn abandonner(&mut self) {
        self.commence = false;
    }

    /// Écrit toute la tranche (segment [`Segment::Corps`]). Une erreur APRÈS qu'une partie est partie marque le flux coupé. Une tranche vide
    /// réussit toujours.
    ///
    /// # Errors
    /// [`Erreur::Io`] si le flux est déjà coupé (la sortie n'est pas appelée), si la sortie accepte zéro octet ou plus qu'on ne lui en
    /// a donné ; sinon l'erreur de la sortie.
    pub fn ecrire(&mut self, octets: &[u8]) -> Result<(), Erreur> {
        self.ecrire_a(octets, Segment::Corps)
    }

    /// [`Flux::ecrire`] au segment donné : c'est elle que le transport lit pour choisir ses bornes.
    fn ecrire_a(&mut self, octets: &[u8], segment: Segment) -> Result<(), Erreur> {
        if octets.is_empty() {
            return Ok(());
        }
        if self.coupe {
            return Err(Erreur::Io);
        }
        let ecrit = self.sortie.ecrire_tout(octets, segment);
        if ecrit.coupe {
            self.coupe = true;
        }
        ecrit.resultat
    }

    /// Le préambule PJL, la signature et `START_DOC` (`DMCOLLATE` = `assemblage` de la 1re page), à appeler avec la 1re page déjà
    /// complète, en UNE écriture. Le flux est `commencé` dès que `ecrire` a réussi, ou que l'écriture a été coupée : un flux dont
    /// aucun octet n'est parti n'a rien à clore. Un deuxième appel écrit un deuxième préambule (comme le C : l'appelant garde).
    ///
    /// # Errors
    /// [`Erreur::NoMem`] si le préambule dépasse [`PREAMBULE_MAX`], AVANT le premier octet ; [`Erreur::Io`], [`Erreur::Stop`] ou
    /// [`Erreur::Timeout`] de l'écriture.
    pub fn debuter(&mut self, travail: &Travail, assemblage: u32) -> Result<(), Erreur> {
        let mut b = Tampon::new(PREAMBULE_MAX);
        pjl::preambule(&mut b, &travail.titre, &travail.reglages_pjl)?;
        zjs::ecrire_signature(&mut b)?;
        zjs::ecrire_chunk(
            &mut b,
            chunk::START_DOC,
            &[Item {
                genre: item::DMCOLLATE,
                valeur: assemblage,
            }],
        )?;
        let resultat = self.ecrire_a(b.octets(), Segment::Preambule);
        // Le flux existe dès qu'un octet a été accepté (une écriture coupée laisse un flux commencé) ; si rien n'est parti, il n'y a
        // rien à clore.
        if resultat.is_ok() || self.coupe {
            self.commence = true;
        }
        resultat
    }

    /// Une page déjà encodée (chunks `START_PAGE` … `END_PAGE`).
    ///
    /// # Errors
    /// [`Erreur::Arg`] si le flux n'est pas commencé ; sinon celles de [`Flux::ecrire`].
    pub fn page(&mut self, chunks: &[u8]) -> Result<(), Erreur> {
        if !self.commence {
            return Err(Erreur::Arg);
        }
        self.ecrire(chunks)
    }

    /// Le chunk `PAUSE` : l'imprimante s'arrête et attend que l'utilisateur retourne la pile (recto-verso manuel).
    ///
    /// # Errors
    /// [`Erreur::Arg`] si le flux n'est pas commencé ; sinon celles de [`Flux::ecrire`].
    pub fn pause(&mut self) -> Result<(), Erreur> {
        if !self.commence {
            return Err(Erreur::Arg);
        }
        let mut b = Tampon::new(PREAMBULE_MAX);
        zjs::ecrire_chunk(&mut b, chunk::PAUSE, &[])?;
        self.ecrire(b.octets())
    }

    /// `END_DOC` + l'épilogue PJL. Sans effet si rien n'est parti (aucun octet pour un travail sans page) ; refusé ([`Erreur::Io`],
    /// rien n'est écrit) si le flux est coupé. Dans tous les cas le flux est clos ensuite (`commence` retombe).
    ///
    /// # Errors
    /// [`Erreur::Io`] si le flux est coupé ; sinon celles de [`Flux::ecrire`].
    pub fn terminer(&mut self) -> Result<(), Erreur> {
        if !self.commence {
            return Ok(());
        }
        self.commence = false;
        if self.coupe {
            // Au milieu d'un chunk : END_DOC et l'épilogue partiraient comme des données de la page coupée.
            return Err(Erreur::Io);
        }
        let mut b = Tampon::new(PREAMBULE_MAX);
        zjs::ecrire_chunk(&mut b, chunk::END_DOC, &[])?;
        pjl::epilogue(&mut b)?;
        self.ecrire_a(b.octets(), Segment::Fin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn travail(titre: &[u8], reglages: &[u8]) -> Travail {
        Travail {
            titre: titre.to_vec(),
            reglages_pjl: reglages.to_vec(),
            econo: false,
            duplex_manuel: false,
        }
    }

    /// Le préambule complet attendu : PJL, signature, `START_DOC` (collate 1).
    fn preambule_attendu(t: &Travail, collate: u32) -> Result<Vec<u8>, Erreur> {
        let mut b = Tampon::new(PREAMBULE_MAX);
        pjl::preambule(&mut b, &t.titre, &t.reglages_pjl)?;
        zjs::ecrire_signature(&mut b)?;
        zjs::ecrire_chunk(
            &mut b,
            chunk::START_DOC,
            &[Item {
                genre: item::DMCOLLATE,
                valeur: collate,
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

    fn pause_attendue() -> Result<Vec<u8>, Erreur> {
        let mut b = Tampon::new(PREAMBULE_MAX);
        zjs::ecrire_chunk(&mut b, chunk::PAUSE, &[])?;
        Ok(b.into_octets())
    }

    #[test]
    fn un_travail_normal_est_preambule_pages_pause_fin() -> Result<(), Erreur> {
        let t = travail(b"essai", b"@PJL SET DENSITY = 3\r\n");
        let mut f = Flux::new(Vec::new());
        assert!(!f.commence() && !f.coupe());
        f.debuter(&t, 1)?;
        assert!(f.commence());
        f.page(b"PAGE-UN")?;
        f.pause()?;
        f.page(b"PAGE-DEUX")?;
        f.terminer()?;
        assert!(!f.commence() && !f.coupe());
        let mut attendu = preambule_attendu(&t, 1)?;
        attendu.extend_from_slice(b"PAGE-UN");
        attendu.extend_from_slice(&pause_attendue()?);
        attendu.extend_from_slice(b"PAGE-DEUX");
        attendu.extend_from_slice(&fin_attendue()?);
        assert_eq!(f.sortie(), &attendu);
        Ok(())
    }

    #[test]
    fn un_travail_sans_page_n_ecrit_pas_un_octet() -> Result<(), Erreur> {
        let mut f = Flux::new(Vec::new());
        f.terminer()?;
        assert!(f.sortie().is_empty());
        assert!(!f.commence());
        Ok(())
    }

    #[test]
    fn page_et_pause_exigent_un_flux_commence() {
        let mut f = Flux::new(Vec::new());
        assert_eq!(f.page(b"x"), Err(Erreur::Arg));
        assert_eq!(f.pause(), Err(Erreur::Arg));
        assert!(f.sortie().is_empty());
    }

    #[test]
    fn deux_debuts_de_suite_ecrivent_deux_preambules() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let mut f = Flux::new(Vec::new());
        f.debuter(&t, 0)?;
        f.debuter(&t, 0)?;
        let p = preambule_attendu(&t, 0)?;
        assert_eq!(f.sortie().len(), p.len() * 2);
        Ok(())
    }

    #[test]
    fn la_collation_de_la_premiere_page_est_dans_start_doc() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let mut a = Flux::new(Vec::new());
        a.debuter(&t, 0)?;
        let mut b = Flux::new(Vec::new());
        b.debuter(&t, 1)?;
        assert_ne!(a.sortie(), b.sortie());
        assert_eq!(b.sortie(), &preambule_attendu(&t, 1)?);
        Ok(())
    }

    #[test]
    fn un_preambule_trop_gros_est_refuse_avant_le_premier_octet() -> Result<(), Erreur> {
        // Le preambule fixe fait ~190 octets + titre + reglages + signature + START_DOC : ajuster les reglages pour viser 16 384.
        let base = preambule_attendu(&travail(b"", b""), 0)?.len();
        let a_remplir = PREAMBULE_MAX.checked_sub(base).ok_or(Erreur::Arg)?;
        // Des lignes de reglage n'ont pas a etre valides ici (la verification est celle du travail) : seule la longueur compte.
        for (reste, attendu) in [(0usize, Ok(())), (1, Err(Erreur::NoMem))] {
            let longueur = a_remplir.checked_add(reste).ok_or(Erreur::Arg)?;
            let t = travail(b"", &vec![b'x'; longueur]);
            let mut f = Flux::new(Vec::new());
            assert_eq!(f.debuter(&t, 0), attendu, "{longueur} octets de reglages");
            if attendu.is_err() {
                assert!(f.sortie().is_empty() && !f.commence() && !f.coupe());
            } else {
                assert_eq!(f.sortie().len(), PREAMBULE_MAX);
            }
        }
        Ok(())
    }

    #[test]
    fn la_coupe_du_preambule_suit_info_status() -> Result<(), Erreur> {
        let t = travail(b"essai", b"@PJL SET DENSITY = 3\r\n");
        let p = preambule_attendu(&t, 1)?;
        let c = coupe_du_preambule(&p).ok_or(Erreur::Arg)?;
        assert!(
            p.get(..c)
                .is_some_and(|d| d.ends_with(b"@PJL INFO STATUS\r\n"))
        );
        assert!(
            p.get(c..)
                .is_some_and(|d| d.starts_with(b"@PJL JOB NAME=essai\r\n"))
        );
        // Un tampon sans le repere, ou plus court que lui : pas de coupure.
        assert_eq!(coupe_du_preambule(b""), None);
        assert_eq!(coupe_du_preambule(b"@PJL INFO STATUS"), None);
        assert_eq!(coupe_du_preambule(b"@PJL INFO STATUS\r"), None);
        assert_eq!(coupe_du_preambule(b"@PJL INFO STATUS\r\n"), Some(18));
        // La PREMIERE occurrence est la bonne.
        assert_eq!(
            coupe_du_preambule(b"x@PJL INFO STATUS\r\n@PJL INFO STATUS\r\n"),
            Some(19)
        );
        Ok(())
    }

    #[test]
    fn une_ecriture_coupee_au_milieu_laisse_un_flux_coupe_et_sans_epilogue() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let complet = preambule_attendu(&t, 0)?;
        let place = complet.len().checked_add(5).ok_or(Erreur::Arg)?;
        let mut f = Flux::new(SortieBornee::new(Some(place)));
        f.debuter(&t, 0)?;
        // La page franchit la limite : 5 octets partent, l'ecriture echoue, le flux est coupe.
        assert_eq!(f.page(b"0123456789"), Err(Erreur::Io));
        assert!(f.coupe() && f.commence());
        assert_eq!(f.sortie().len(), place);
        let avant = f.sortie().octets().to_vec();
        // Plus rien n'y est ajoute, la sortie n'est meme pas appelee.
        assert_eq!(f.page(b"x"), Err(Erreur::Io));
        assert_eq!(f.pause(), Err(Erreur::Io));
        assert_eq!(f.terminer(), Err(Erreur::Io));
        assert_eq!(f.sortie().octets(), avant);
        // `terminer` a clos le flux ; `coupe` ne retombe jamais.
        assert!(!f.commence() && f.coupe());
        Ok(())
    }

    #[test]
    fn une_ecriture_qui_n_a_rien_fait_partir_ne_coupe_pas_le_flux() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let complet = preambule_attendu(&t, 0)?;
        let mut f = Flux::new(SortieBornee::new(Some(complet.len())));
        f.debuter(&t, 0)?;
        // Le fichier est plein pile : la page echoue sans rien faire partir, le flux reste sain et se clot... en echouant aussi.
        assert_eq!(f.page(b"x"), Err(Erreur::Io));
        assert!(!f.coupe() && f.commence());
        // La clôture échoue elle aussi sans rien faire partir : le flux n'est pas coupé pour autant, il est clos.
        assert_eq!(f.terminer(), Err(Erreur::Io));
        assert!(!f.coupe() && !f.commence());
        Ok(())
    }

    #[test]
    fn un_debut_coupe_laisse_quand_meme_un_flux_commence() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let mut f = Flux::new(SortieBornee::new(Some(10)));
        assert_eq!(f.debuter(&t, 0), Err(Erreur::Io));
        assert!(
            f.coupe() && f.commence(),
            "dix octets du preambule sont partis"
        );
        assert_eq!(f.sortie().len(), 10);
        // Rien n'est parti du tout : pas commence.
        let mut f = Flux::new(SortieBornee::new(Some(0)));
        assert_eq!(f.debuter(&t, 0), Err(Erreur::Io));
        assert!(!f.coupe() && !f.commence());
        assert!(f.sortie().is_empty());
        Ok(())
    }

    #[test]
    fn une_page_vide_reussit_meme_sur_un_flux_coupe() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        let mut f = Flux::new(SortieBornee::new(Some(10)));
        let _ = f.debuter(&t, 0);
        assert!(f.coupe());
        assert_eq!(f.ecrire(b""), Ok(()));
        assert_eq!(f.page(b""), Ok(()));
        Ok(())
    }

    /// Une sortie qui accepte TOUT sauf une panne programmée : si le flux la rappelait après la coupure, elle accepterait de quoi
    /// recoller un `END_DOC` et un épilogue à un chunk à moitié écrit. La [`SortieBornee`] ne peut pas le montrer (un fichier plein
    /// refuse de lui-même), cette sortie-ci le peut : c'est le seul témoin de « la sortie n'est même pas appelée ».
    struct Capricieuse {
        recu: Vec<u8>,
        appels: usize,
        /// Au `n`-ième appel (à partir de 1), n'accepter que `partiel` octets puis, à l'appel d'après, tout accepter.
        coupe_a: usize,
        partiel: usize,
    }

    impl Sortie for Capricieuse {
        fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
            self.appels = self.appels.saturating_add(1);
            if self.appels == self.coupe_a {
                let n = self.partiel.min(octets.len());
                self.recu.extend_from_slice(octets.get(..n).unwrap_or(&[]));
                // Une panne APRÈS `n` octets partis : on rend `n`, puis la boucle de `ecrire` rappellera pour le reste et recevra l'erreur.
                return Ok(n);
            }
            if self.appels == self.coupe_a.saturating_add(1) {
                return Err(Erreur::Io);
            }
            self.recu.extend_from_slice(octets);
            Ok(octets.len())
        }
    }

    #[test]
    fn un_flux_coupe_ne_rappelle_jamais_la_sortie() -> Result<(), Erreur> {
        let t = travail(b"t", b"");
        // Appel 1 = le préambule (entier), appel 2 = la page : 3 octets partent, l'appel 3 échoue : le flux est coupé.
        let mut f = Flux::new(Capricieuse {
            recu: Vec::new(),
            appels: 0,
            coupe_a: 2,
            partiel: 3,
        });
        f.debuter(&t, 0)?;
        assert_eq!(f.page(b"0123456789"), Err(Erreur::Io));
        assert!(f.coupe() && f.commence());
        let (appels, recu) = (f.sortie().appels, f.sortie().recu.clone());
        // Dès lors la sortie accepterait tout, et ne doit plus rien recevoir : ni page, ni pause, ni fin.
        assert_eq!(f.page(b"x"), Err(Erreur::Io));
        assert_eq!(f.pause(), Err(Erreur::Io));
        assert_eq!(f.ecrire(b"y"), Err(Erreur::Io));
        assert_eq!(f.terminer(), Err(Erreur::Io));
        assert_eq!(f.sortie().appels, appels, "la sortie n'est pas rappelée");
        assert_eq!(
            f.sortie().recu,
            recu,
            "aucun octet ne s'ajoute à un flux coupé"
        );
        Ok(())
    }

    #[test]
    fn un_titre_hostile_reste_un_nom() -> Result<(), Erreur> {
        // Comme `hostile_title_stays_a_name` de `test_emit.c` : un titre qui tente de fermer la ligne, d'ajouter un réglage et de sortir
        // du PJL (UEL puis EOJ), avec un réglage légitime dans le travail.
        let reglage: &[u8] = b"@PJL SET DENSITY = 3\r\n";
        let titre = pjl::assainir_titre(b"x\r\n@PJL SET DENSITY = 5\r\n\x1b%-12345X@PJL EOJ");
        let mut f = Flux::new(Vec::new());
        f.debuter(&travail(&titre, reglage), 0)?;
        let sortie = f.into_sortie();
        let fins = |o: &[u8]| o.iter().filter(|&&c| c == b'\n').count();
        let uel = |o: &[u8]| o.iter().filter(|&&c| c == 0x1b).count();
        // 3 USTATUS + INFO + JOB + le réglage + ENTER : le titre n'a ajouté aucune ligne ; un seul UEL, celui du début.
        assert_eq!(fins(&sortie), 7);
        assert_eq!(uel(&sortie), 1);
        // Et c'est exactement ce que fait un titre sage.
        let sage = preambule_attendu(&travail(b"x", reglage), 0)?;
        assert_eq!(fins(&sortie), fins(&sage));
        assert_eq!(uel(&sortie), uel(&sage));
        Ok(())
    }

    #[test]
    fn la_coupe_du_preambule_ne_bouge_pas_avec_un_titre_hostile() -> Result<(), Erreur> {
        // Le titre répète la ligne de repère : la coupe de la porte reste APRÈS LA VRAIE, celle de HP, écrite avant le titre.
        let t = travail(b"x @PJL INFO STATUS", b"");
        let p = preambule_attendu(&t, 0)?;
        let c = coupe_du_preambule(&p).ok_or(Erreur::Arg)?;
        assert!(
            c < 200,
            "la coupe est dans l'en-tête de HP, pas dans le titre"
        );
        assert!(
            p.get(..c)
                .is_some_and(|d| d.ends_with(b"@PJL INFO STATUS\r\n"))
        );
        assert!(
            p.get(c..)
                .is_some_and(|d| d.starts_with(b"@PJL JOB NAME=x @PJL INFO STATUS\r\n"))
        );
        Ok(())
    }

    #[test]
    fn une_sortie_fautive_est_une_panne_pas_une_boucle() {
        struct Zero;
        impl Sortie for Zero {
            fn ecrire(&mut self, _: &[u8]) -> Result<usize, Erreur> {
                Ok(0)
            }
        }
        struct Trop;
        impl Sortie for Trop {
            fn ecrire(&mut self, o: &[u8]) -> Result<usize, Erreur> {
                Ok(o.len().saturating_add(1))
            }
        }
        let mut f = Flux::new(Zero);
        assert_eq!(f.ecrire(b"abc"), Err(Erreur::Io));
        assert!(!f.coupe(), "rien n'est parti");
        let mut f = Flux::new(Trop);
        assert_eq!(f.ecrire(b"abc"), Err(Erreur::Io));
    }

    /// Un travail complet joue sur un flux de n'importe quelle sortie.
    fn joue<S: Sortie>(f: &mut Flux<S>, t: &Travail) -> Result<(), Erreur> {
        f.debuter(t, 1)?;
        f.page(&[7; 1000])?;
        f.pause()?;
        f.page(&[9; 33])?;
        f.terminer()
    }

    #[test]
    fn une_sortie_qui_accepte_par_petits_morceaux_donne_le_meme_flux() -> Result<(), Erreur> {
        // Un transport avale par PIPE_BUF : le flux ne depend pas du decoupage.
        struct Goutte(Vec<u8>);
        impl Sortie for Goutte {
            fn ecrire(&mut self, o: &[u8]) -> Result<usize, Erreur> {
                let n = o.len().min(7);
                self.0.extend_from_slice(o.get(..n).ok_or(Erreur::Io)?);
                Ok(n)
            }
        }
        let t = travail(b"essai", b"@PJL SET DENSITY = 3\r\n");
        let mut a = Flux::new(Vec::new());
        let mut b = Flux::new(Goutte(Vec::new()));
        joue(&mut a, &t)?;
        joue(&mut b, &t)?;
        assert_eq!(a.sortie(), &b.sortie().0);
        Ok(())
    }

    #[test]
    fn le_modele_de_fichier_borne_est_celui_mesure() -> Result<(), Erreur> {
        let mut s = SortieBornee::new(Some(10));
        assert_eq!(s.ecrire(b"abcdef"), Ok(6));
        // Franchit la limite : accepte jusqu'a la limite.
        assert_eq!(s.ecrire(b"ghijkl"), Ok(4));
        // A la limite : EFBIG.
        assert_eq!(s.ecrire(b"m"), Err(Erreur::Io));
        assert_eq!(s.octets(), b"abcdefghij");
        // Sans limite, tout passe.
        let mut s = SortieBornee::new(None);
        assert_eq!(s.ecrire(&[0; 5000]), Ok(5000));
        assert_eq!(s.len(), 5000);
        // Une limite nulle refuse tout, sans rien ecrire.
        let mut s = SortieBornee::new(Some(0));
        assert_eq!(s.ecrire(b"a"), Err(Erreur::Io));
        assert!(s.is_empty());
        Ok(())
    }
}
