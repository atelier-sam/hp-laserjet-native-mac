//! Tampon d'octets extensible et PLAFONNÉ : le miroir de `src/buf.c`.
//!
//! Le plafond est la barrière contre une entrée qui ferait grossir la mémoire sans fin : on refuse ([`Erreur::NoMem`]) plutôt que
//! de laisser le système tuer le filtre en pleine page. Trois règles, toutes tenues par le différentiel
//! (`cargo xtask differentiel zjs`, qui joue le tampon seul sous des plafonds posés sur chaque octet) :
//! - un ajout qui dépasserait le plafond est refusé EN ENTIER : rien n'est écrit, la longueur ne bouge pas (un chunk ZjStream
//!   coupé en deux par un plafond serait une page jamais livrée) ;
//! - un ajout de zéro octet réussit toujours, quel que soit l'état du tampon ;
//! - la capacité grandit comme celle du C (4 096 octets, puis doublements, arrêtée pile au besoin quand doubler dépasserait
//!   le plafond) et JAMAIS par la croissance automatique d'un `Vec`, qui peut aller jusqu'au double du plafond : pour une page de
//!   250 Mo, c'est 250 Mo de mémoire gaspillée. La réservation passe par `try_reserve_exact` : un refus de l'allocateur est un
//!   [`Erreur::NoMem`], jamais l'abandon du processus (R13).
//!
//! Différences voulues avec le C, toutes de type : `m12w_buf_append(b, NULL, n)` avec `n > 0` rendait `M12W_E_ARG` ; une tranche
//! n'est jamais nulle ici, ce cas n'existe pas (`tests/unit/test_buf.c` le garde côté C). `m12w_buf_free` n'a pas d'équivalent :
//! le tampon libère sa mémoire en sortant de portée.

use crate::erreurs::Erreur;
use std::fmt;

/// Capacité de départ du C (`m12w_buf_append`, premier ajout non vide).
const CAPACITE_INITIALE: usize = 4096;

/// Un tampon d'octets dont la longueur ne dépasse jamais `max`.
pub struct Tampon {
    octets: Vec<u8>,
    max: usize,
}

impl Tampon {
    /// Un tampon vide, sans allocation, plafonné à `max` octets.
    #[must_use]
    pub const fn new(max: usize) -> Self {
        Self {
            octets: Vec::new(),
            max,
        }
    }

    /// Les octets écrits jusqu'ici.
    #[must_use]
    pub fn octets(&self) -> &[u8] {
        &self.octets
    }

    /// Le nombre d'octets écrits.
    #[must_use]
    pub fn len(&self) -> usize {
        self.octets.len()
    }

    /// Vrai tant que rien n'a été écrit.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.octets.is_empty()
    }

    /// La mémoire réservée par le tampon, en octets : au moins [`Tampon::len`], et au plus le plus grand de 4 096 et du double de la
    /// longueur (règle de croissance de `src/buf.c`). Le spool la compte ([`crate::spool::Spool::capacite_tenue`]) : c'est elle qui
    /// pèse, pas la longueur.
    #[must_use]
    pub fn capacite(&self) -> usize {
        self.octets.capacity()
    }

    /// Le plafond de la longueur, fixé à la création.
    #[must_use]
    pub const fn max(&self) -> usize {
        self.max
    }

    /// Rend les octets écrits (la page terminée), sans les copier.
    #[must_use]
    pub fn into_octets(self) -> Vec<u8> {
        self.octets
    }

    /// Ajoute `p` à la fin.
    ///
    /// # Errors
    /// [`Erreur::NoMem`] si l'ajout porterait la longueur au-delà du plafond, ou si l'allocateur refuse la réservation ; dans les
    /// deux cas le tampon est inchangé.
    pub fn ajouter(&mut self, p: &[u8]) -> Result<(), Erreur> {
        let n = p.len();
        if n == 0 {
            return Ok(());
        }
        // Invariant : len <= max, donc la soustraction ne descend jamais sous zéro.
        if n > self.max.saturating_sub(self.octets.len()) {
            return Err(Erreur::NoMem);
        }
        let besoin = self.octets.len().checked_add(n).ok_or(Erreur::NoMem)?;
        if besoin > self.octets.capacity() {
            self.agrandir(besoin)?;
        }
        self.octets.extend_from_slice(p);
        Ok(())
    }

    /// Écrit `v` en gros-boutiste sur 2 octets. Le format est défini octet par octet, jamais par la disposition d'une structure.
    ///
    /// # Errors
    /// Comme [`Tampon::ajouter`].
    pub fn ecrire_u16be(&mut self, v: u16) -> Result<(), Erreur> {
        self.ajouter(&v.to_be_bytes())
    }

    /// Écrit `v` en gros-boutiste sur 4 octets.
    ///
    /// # Errors
    /// Comme [`Tampon::ajouter`].
    pub fn ecrire_u32be(&mut self, v: u32) -> Result<(), Erreur> {
        self.ajouter(&v.to_be_bytes())
    }

    /// La croissance du C : départ à 4 096, doublements, et pile au besoin dès que doubler dépasserait le plafond.
    fn agrandir(&mut self, besoin: usize) -> Result<(), Erreur> {
        let mut cap = match self.octets.capacity() {
            0 => CAPACITE_INITIALE,
            c => c,
        };
        while cap < besoin {
            if cap > self.max / 2 {
                cap = besoin;
                break;
            }
            cap = cap.saturating_mul(2);
        }
        self.octets
            .try_reserve_exact(cap.saturating_sub(self.octets.len()))
            .map_err(|_| Erreur::NoMem)
    }
}

impl fmt::Debug for Tampon {
    /// Jamais le contenu : un tampon de page pèse des dizaines de Mo, et un `assert_eq!` qui échoue l'imprimerait en entier.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tampon")
            .field("len", &self.octets.len())
            .field("max", &self.max)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_ajout_vide_reussit_toujours() -> Result<(), Erreur> {
        let mut b = Tampon::new(0);
        b.ajouter(&[])?;
        assert!(b.is_empty());
        assert_eq!(b.octets(), b"");
        Ok(())
    }

    #[test]
    fn les_ecritures_gros_boutistes_sont_octet_par_octet() -> Result<(), Erreur> {
        let mut b = Tampon::new(100);
        b.ajouter(b"abc")?;
        b.ecrire_u32be(0x0102_0304)?;
        b.ecrire_u16be(0xA1B2)?;
        assert_eq!(b.octets(), b"abc\x01\x02\x03\x04\xA1\xB2");
        assert_eq!(b.len(), 9);
        Ok(())
    }

    #[test]
    fn le_plafond_est_atteint_pile_puis_refuse_sans_rien_changer() -> Result<(), Erreur> {
        let mut b = Tampon::new(100);
        b.ajouter(&[7; 100])?;
        assert_eq!(b.len(), 100);
        assert_eq!(b.ajouter(b"x"), Err(Erreur::NoMem));
        assert_eq!(b.ecrire_u16be(1), Err(Erreur::NoMem));
        assert_eq!(b.len(), 100);
        assert!(b.octets().iter().all(|&o| o == 7));
        // un ajout vide passe même plein
        b.ajouter(&[])?;
        Ok(())
    }

    #[test]
    fn un_ajout_qui_depasse_est_refuse_en_entier() -> Result<(), Erreur> {
        // 3 octets d'un seul coup avec 2 de place : rien n'est écrit (pas un « ab » tronqué).
        let mut b = Tampon::new(2);
        assert_eq!(b.ajouter(b"abc"), Err(Erreur::NoMem));
        assert!(b.is_empty());
        b.ajouter(b"ab")?;
        assert_eq!(b.octets(), b"ab");
        // un u32 avec 1 octet de place : aucun octet du u32 n'est écrit
        let mut c = Tampon::new(5);
        c.ajouter(b"a")?;
        assert_eq!(c.ecrire_u32be(0x0102_0304), Ok(()));
        assert_eq!(c.ecrire_u16be(0x0506), Err(Erreur::NoMem));
        assert_eq!(c.octets(), b"a\x01\x02\x03\x04");
        Ok(())
    }

    #[test]
    fn la_croissance_par_doublement_garde_le_contenu() -> Result<(), Erreur> {
        let mut b = Tampon::new(1 << 24);
        for i in 0..100_000_u32 {
            b.ecrire_u32be(i)?;
        }
        assert_eq!(b.len(), 400_000);
        let (quatre_octets, reste) = b.octets().as_chunks::<4>();
        assert!(reste.is_empty());
        for (i, quatre) in (0..100_000_u32).zip(quatre_octets) {
            assert_eq!(*quatre, i.to_be_bytes());
        }
        // un ajout qui dépasserait d'un coup le plafond ne touche pas à l'existant
        let enorme = vec![0_u8; (1 << 24) - 399_999];
        assert_eq!(b.ajouter(&enorme), Err(Erreur::NoMem));
        assert_eq!(b.len(), 400_000);
        Ok(())
    }

    #[test]
    fn la_capacite_s_arrete_au_besoin_quand_doubler_depasserait_le_plafond() -> Result<(), Erreur> {
        // Plafond 10 000 : 4 096, puis 8 192 (4 096 <= 10 000 / 2 : on double), puis, 8 192 dépassant la moitié du plafond, le
        // besoin exact à chaque fois (8 197, puis 9 000), jamais 16 384.
        let mut b = Tampon::new(10_000);
        b.ajouter(&[1; 4096])?;
        assert_eq!(b.octets.capacity(), 4096);
        b.ajouter(&[2; 1])?;
        assert_eq!(b.octets.capacity(), 8192);
        b.ajouter(&[3; 4100])?;
        assert_eq!(b.octets.capacity(), 8197);
        b.ajouter(&[4; 803])?;
        assert_eq!(b.len(), 9000);
        assert_eq!(b.octets.capacity(), 9000);
        Ok(())
    }

    #[test]
    fn le_debug_ne_montre_pas_le_contenu() -> Result<(), Erreur> {
        let mut b = Tampon::new(50);
        b.ajouter(b"secret")?;
        let texte = format!("{b:?}");
        assert!(
            texte.contains("len: 6") && texte.contains("max: 50"),
            "{texte}"
        );
        assert!(!texte.contains("secret"));
        Ok(())
    }

    #[test]
    fn into_octets_rend_ce_qui_a_ete_ecrit() -> Result<(), Erreur> {
        let mut b = Tampon::new(8);
        b.ajouter(b"zjs")?;
        assert_eq!(b.into_octets(), b"zjs");
        Ok(())
    }
}
