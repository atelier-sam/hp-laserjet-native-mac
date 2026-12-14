//! Réserve BORNÉE de pages déjà encodées (chunks `START_PAGE` … `END_PAGE`), pour le recto-verso manuel. Miroir de `src/spool.c`,
//! mêmes plafonds, mêmes refus dans le même ordre, même compte d'octets.
//!
//! POURQUOI : en recto-verso manuel la 1re page émise est la DERNIÈRE page paire (docs/FORMAT-ZJS-M12W.md §6) : rien ne peut partir
//! avant la fin de l'entrée, et il faut garder tout le travail. Les pages sont gardées ENCODÉES (un texte A4 pèse quelques Kio, une
//! page de bruit quelques Mio) plutôt que brutes (32 Mio). HP en fait autant, dans un fichier temporaire. Les deux plafonds
//! ([`PAGES_MAX`], [`OCTETS_MAX`]) sont la barrière contre une entrée qui ferait grossir la mémoire sans fin : au-delà, on refuse
//! ([`Erreur::Range`]) AVANT d'avoir écrit un octet, plutôt que de laisser le système tuer le filtre en pleine impression.
//!
//! L'ordre des refus est celui du C : [`Erreur::Arg`] pour une page vide, [`Erreur::Range`] si un plafond serait dépassé (rien n'est
//! alors stocké), [`Erreur::NoMem`] si la table des pages ne peut pas grandir. Le compte `octets` est la somme des LONGUEURS, comme
//! `bytes` du C ; la comparaison au plafond se fait sans débordement (`octets <= plafond` est un invariant).
//!
//! Différence voulue avec le C (ratification D17) : le spool PREND la page (un [`Tampon`] déplacé, aucune copie), là où
//! `m12w_spool_add` copiait `len` octets dans un `malloc` exact. La conséquence mesurable : la capacité d'un `Tampon` (au plus le
//! double de sa longueur, règle de croissance de `src/buf.c`) reste réservée avec lui ; le plafond d'octets compte la longueur, comme
//! le C, mais la mémoire résidente pire cas est au plus le double de ce plafond, plus 4 096 octets par page ([`Spool::capacite_tenue`]
//! ; une page encodée n'a jamais moins d'une centaine d'octets, la première réservation est de 4 096). La table des pages
//! grandit comme celle du C (16, puis doublements, arrêtée à `max_pages`) et jamais par la croissance automatique d'un `Vec`.
//!
//! # Ce que cela coûte, MESURÉ (mission 10, 09/11/2026)
//!
//! La somme des capacités tenues par le spool, pour un recto-verso manuel de 50 pages A4 600 dpi encodées (rasters de
//! `build/genras`, `4960x7016:pattern=<motif>,seed=<i>`, le C réel `build/rastertom12w` et `encode::page_depuis_raster`), contre
//! la somme des longueurs que le C a copiées (`malloc` exact, donc capacité = longueur) :
//!
//! | travail (50 pages) | C (octets) | Rust, capacités (octets) | rapport |
//! |---|---|---|---|
//! | varié : 27 « texte » (bars, sparse, checker), 20 « photo » (grad, rampx, blocks), 3 bruit | 85 624 016 | 109 137 920 | 1,275 |
//! | à parts égales (17 texte, 17 photo, 16 bruit) | 159 564 840 | 212 860 928 | 1,334 |
//! | 50 pages « texte » seulement | 10 400 056 | 18 010 112 | 1,732 |
//!
//! La plus mauvaise page seule vaut 1,954 (une longueur juste au-dessus d'une puissance de deux). Le critère posé était 1,5 sur un
//! travail VARIÉ : il est tenu (1,275 et 1,334), donc la page n'est PAS ajustée à sa longueur exacte à l'admission. Le travail de
//! texte seul dépasse 1,5 en rapport mais ne pèse que 17 Mio ; ce qui pèse, ce sont les pages de photo et de bruit, qui restent entre
//! 1,2 et 1,35. Le pire cas théorique reste 2 fois le plafond d'octets (512 Mio), plus la première réservation de chaque page, tenu
//! par un test ([`Tampon::capacite`]).
//!
//! Hors du champ du différentiel par construction : les pointeurs nuls du C (`s`, `data`) n'existent pas ici ; et une page de plus de
//! la moitié du plafond d'octets n'a pas à exister pour que son refus se joue : [`Spool::admettre`] décide sur la seule longueur, c'est
//! ce que le banc rejoue pour les longueurs démesurées.

use crate::erreurs::Erreur;
use crate::tampon::Tampon;

/// Pages au plus (`M12W_SPOOL_PAGES_MAX`).
pub const PAGES_MAX: usize = 10_000;
/// Octets au plus, 256 Mio (`M12W_SPOOL_BYTES_MAX`).
pub const OCTETS_MAX: usize = 268_435_456;

/// Capacité de la table au premier ajout (`SPOOL_FIRST_CAP` du C).
const PREMIERE_CAPACITE: usize = 16;

/// Les pages encodées d'un travail, dans l'ordre où elles ont été lues.
#[derive(Debug)]
pub struct Spool {
    pages: Vec<Tampon>,
    octets: usize,
    max_pages: usize,
    max_octets: usize,
}

impl Spool {
    /// Un spool vide, sans allocation, aux plafonds donnés.
    #[must_use]
    pub const fn new(max_pages: usize, max_octets: usize) -> Self {
        Self {
            pages: Vec::new(),
            octets: 0,
            max_pages,
            max_octets,
        }
    }

    /// Un spool vide aux plafonds de production ([`PAGES_MAX`], [`OCTETS_MAX`]).
    #[must_use]
    pub const fn production() -> Self {
        Self::new(PAGES_MAX, OCTETS_MAX)
    }

    /// Le nombre de pages stockées.
    #[must_use]
    pub fn nombre(&self) -> usize {
        self.pages.len()
    }

    /// Le total des octets stockés (la somme des longueurs).
    #[must_use]
    pub const fn octets(&self) -> usize {
        self.octets
    }

    /// La mémoire RÉSERVÉE par les pages stockées : la somme de leurs capacités, jamais moins que [`Spool::octets`]. C'est ce que
    /// le C ne distingue pas (son `malloc` exact rend capacité et longueur égales) et que la mesure de l'en-tête compare.
    #[must_use]
    pub fn capacite_tenue(&self) -> usize {
        self.pages
            .iter()
            .fold(0_usize, |somme, t| somme.saturating_add(t.capacite()))
    }

    /// Vrai tant qu'aucune page n'est stockée.
    #[must_use]
    pub fn est_vide(&self) -> bool {
        self.pages.is_empty()
    }

    /// La page d'indice `i` (0 = la première ajoutée), ou `None` hors de `[0, nombre())`.
    #[must_use]
    pub fn page(&self, i: usize) -> Option<&[u8]> {
        self.pages.get(i).map(Tampon::octets)
    }

    /// Dit si une page de `longueur` octets serait admise, SANS la stocker : les deux premiers refus de [`Spool::ajouter`], dans leur
    /// ordre. C'est ce qui permet de refuser une page avant de l'avoir construite, et au banc de jouer des longueurs qu'aucune
    /// mémoire ne tiendrait.
    ///
    /// # Errors
    /// [`Erreur::Arg`] si `longueur` vaut 0 (une page encodée n'est jamais vide) ; [`Erreur::Range`] si le plafond de pages est
    /// atteint ou si `longueur` dépasse ce qu'il reste du plafond d'octets.
    pub const fn admettre(&self, longueur: usize) -> Result<(), Erreur> {
        if longueur == 0 {
            return Err(Erreur::Arg);
        }
        // Invariant : `octets <= max_octets`, donc la soustraction ne descend jamais sous zéro (saturante par principe).
        if self.pages.len() >= self.max_pages
            || longueur > self.max_octets.saturating_sub(self.octets)
        {
            return Err(Erreur::Range);
        }
        Ok(())
    }

    /// Prend la page à la suite des autres.
    ///
    /// # Errors
    /// Comme [`Spool::admettre`], puis [`Erreur::NoMem`] si la table des pages ne peut pas grandir. Dans tous les cas rien n'est
    /// stocké, et la page refusée est libérée avec l'erreur (l'appelant arrête le travail, il n'en a plus l'usage).
    pub fn ajouter(&mut self, page: Tampon) -> Result<(), Erreur> {
        let longueur = page.len();
        self.admettre(longueur)?;
        if self.pages.len() == self.pages.capacity() {
            // La croissance du C : 16 au premier ajout, puis doublements, arrêtée au plafond de pages.
            let voulue = match self.pages.capacity() {
                0 => PREMIERE_CAPACITE,
                c => c.saturating_mul(2),
            }
            .min(self.max_pages);
            self.pages
                .try_reserve_exact(voulue.saturating_sub(self.pages.len()))
                .map_err(|_| Erreur::NoMem)?;
        }
        // `admettre` a vérifié que la somme tient sous le plafond : l'addition ne déborde pas, mais on ne le suppose pas.
        let octets = self.octets.checked_add(longueur).ok_or(Erreur::Range)?;
        self.pages.push(page);
        self.octets = octets;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une page de `n` octets valant `valeur`.
    fn page(n: usize, valeur: u8) -> Result<Tampon, Erreur> {
        let mut t = Tampon::new(n);
        t.ajouter(&vec![valeur; n])?;
        Ok(t)
    }

    #[test]
    fn le_contenu_est_rendu_dans_l_ordre() -> Result<(), Erreur> {
        let mut s = Spool::new(100, 1000);
        assert_eq!(s.nombre(), 0);
        assert!(s.est_vide());
        assert!(s.page(0).is_none());
        s.ajouter(page(8, 0xAA)?)?;
        s.ajouter(page(3, 0xBB)?)?;
        assert_eq!((s.nombre(), s.octets()), (2, 11));
        assert_eq!(s.page(0), Some(&[0xAA; 8][..]));
        assert_eq!(s.page(1), Some(&[0xBB; 3][..]));
        assert!(s.page(2).is_none());
        assert!(s.page(usize::MAX).is_none());
        Ok(())
    }

    #[test]
    fn la_page_est_prise_sans_copie() -> Result<(), Erreur> {
        // D17 : le Tampon est deplace, le stockage garde la meme allocation.
        let mut s = Spool::new(10, 1000);
        let p = page(64, 7)?;
        let adresse = p.octets().as_ptr();
        s.ajouter(p)?;
        assert_eq!(s.page(0).map(<[u8]>::as_ptr), Some(adresse));
        Ok(())
    }

    #[test]
    fn une_page_vide_est_un_appel_invalide() -> Result<(), Erreur> {
        let mut s = Spool::new(100, 1000);
        s.ajouter(page(8, 1)?)?;
        assert_eq!(s.ajouter(Tampon::new(0)), Err(Erreur::Arg));
        assert_eq!(s.admettre(0), Err(Erreur::Arg));
        assert_eq!((s.nombre(), s.octets()), (1, 8));
        Ok(())
    }

    #[test]
    fn le_plafond_d_octets_est_exact_et_un_refus_ne_change_rien() -> Result<(), Erreur> {
        let mut s = Spool::new(100, 1000);
        s.ajouter(page(8, 1)?)?;
        s.ajouter(page(3, 2)?)?;
        // 11 + 990 = 1001 : refuse, rien ne bouge.
        assert_eq!(s.ajouter(page(990, 3)?), Err(Erreur::Range));
        assert_eq!((s.nombre(), s.octets()), (2, 11));
        // 11 + 989 = 1000 : pile.
        s.ajouter(page(989, 3)?)?;
        assert_eq!(s.octets(), 1000);
        assert_eq!(s.ajouter(page(1, 4)?), Err(Erreur::Range));
        // Pas de debordement dans la somme.
        assert_eq!(s.admettre(usize::MAX), Err(Erreur::Range));
        assert_eq!(s.nombre(), 3);
        Ok(())
    }

    #[test]
    fn le_plafond_de_pages_est_exact() -> Result<(), Erreur> {
        let mut s = Spool::new(100, 1 << 20);
        for i in 0..100u8 {
            s.ajouter(page(1, i)?)?;
        }
        assert_eq!(s.nombre(), 100);
        assert_eq!(s.ajouter(page(1, 0)?), Err(Erreur::Range));
        assert_eq!(s.nombre(), 100);
        for i in 0..100u8 {
            assert_eq!(s.page(usize::from(i)), Some(&[i][..]));
        }
        Ok(())
    }

    #[test]
    fn des_plafonds_nuls_refusent_tout() -> Result<(), Erreur> {
        assert_eq!(Spool::new(0, 100).ajouter(page(1, 0)?), Err(Erreur::Range));
        assert_eq!(Spool::new(10, 0).ajouter(page(1, 0)?), Err(Erreur::Range));
        Ok(())
    }

    #[test]
    fn les_plafonds_de_production() -> Result<(), Erreur> {
        let mut s = Spool::production();
        assert_eq!(PAGES_MAX, 10_000);
        assert_eq!(OCTETS_MAX, 256 << 20);
        s.ajouter(page(1000, 5)?)?;
        // Une seule page absurde ne passe pas : le plafond tient pour la somme, pas page par page.
        assert_eq!(s.admettre(OCTETS_MAX), Err(Erreur::Range));
        assert_eq!(s.admettre(OCTETS_MAX - 1000), Ok(()));
        assert_eq!(s.admettre(OCTETS_MAX - 999), Err(Erreur::Range));
        Ok(())
    }

    #[test]
    fn l_ordre_des_refus_est_celui_du_c() -> Result<(), Erreur> {
        // Plafond de pages atteint ET longueur nulle : la longueur nulle est vue la premiere (ARG avant RANGE).
        let mut s = Spool::new(1, 10);
        s.ajouter(page(1, 0)?)?;
        assert_eq!(s.admettre(0), Err(Erreur::Arg));
        assert_eq!(s.admettre(1), Err(Erreur::Range));
        Ok(())
    }

    #[test]
    fn la_memoire_tenue_ne_depasse_jamais_le_double_des_longueurs() -> Result<(), Erreur> {
        // La borne écrite dans l'en-tête du module : la capacité d'une page est au plus le plus grand de 4 096 et du double de sa
        // longueur (règle de croissance de `src/buf.c`). Tirage fixe de longueurs de 1 octet à 300 Kio, dont les tailles juste
        // au-dessus d'une puissance de deux, là où le rapport est le pire.
        let mut s = Spool::new(100, 1 << 28);
        let mut graine: u32 = 12_345;
        let mut pire = 0.0_f64;
        for i in 0..50_usize {
            graine = graine.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = match i % 5 {
                0 => 4097_usize,
                1 => 8193,
                _ => usize::try_from((graine >> 12) % 300_000)
                    .map_err(|_| Erreur::Range)?
                    .saturating_add(1),
            };
            // Le plafond de production d'un tampon de page : la capacité grandit par doublements, comme dans le filtre.
            let mut p = Tampon::new(crate::encode::PAGE_TAMPON_MAX);
            p.ajouter(&vec![3; n])?;
            let (c, l) = (p.capacite(), p.len());
            assert!(c >= l && c <= l.saturating_mul(2).max(4096), "{c} pour {l}");
            if l >= 4096 {
                let rapport = f64::from(u32::try_from(c).map_err(|_| Erreur::Range)?)
                    / f64::from(u32::try_from(l).map_err(|_| Erreur::Range)?);
                pire = pire.max(rapport);
            }
            s.ajouter(p)?;
        }
        assert!(s.capacite_tenue() >= s.octets());
        assert!(
            s.capacite_tenue()
                <= s.octets()
                    .saturating_mul(2)
                    .saturating_add(4096_usize.saturating_mul(s.nombre()))
        );
        assert!(pire > 1.9, "le tirage doit atteindre le pire cas : {pire}");
        Ok(())
    }

    #[test]
    fn la_table_grandit_par_paliers_sans_jamais_depasser_le_plafond() -> Result<(), Erreur> {
        let mut s = Spool::new(40, 1 << 20);
        let mut capacites = Vec::new();
        for _ in 0..40 {
            s.ajouter(page(1, 0)?)?;
            if capacites.last() != Some(&s.pages.capacity()) {
                capacites.push(s.pages.capacity());
            }
        }
        // 16, 32, puis 40 (le plafond) : la table n'est jamais plus grande que le nombre de pages permis.
        assert_eq!(capacites, [16, 32, 40]);
        Ok(())
    }
}
