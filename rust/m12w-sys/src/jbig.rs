//! L'interface SÛRE du codeur JBIG1 : un bitmap 1 bit -> le train JBIG1 tel que HP le produit (miroir de `src/jbigw.c`).
//!
//! Aucun `unsafe` dans ce fichier : il valide, fixe les réglages mesurés sur le filtre HP, et délègue à [`crate::liaison_jbig`] le
//! seul fichier du dépôt qui touche JBIG-KIT (ratification D12 : la liaison vit ici, dans `m12w-sys` ; `m12w-core` ne voit que cette
//! interface et reste `forbid(unsafe_code)`).
//!
//! Les réglages (BIH de toutes les captures, `docs/FORMAT-ZJS-M12W.md` §4) : une couche, un plan, ordre `0x03`
//! (`JBG_ILEAVE | JBG_SMID`), options `0x5c` (`JBG_LRLTWO | JBG_TPDON | JBG_TPBON | JBG_DPON`), bandes de 128 lignes, `mx = my = 0`.
//! Les valeurs numériques des six drapeaux sont recoupées avec `jbig.h` par la sonde C (`tests/diff/probe_sys.c`).
//!
//! UN RISQUE NON COUVERT. JBIG-KIT alloue par `checked_malloc`, qui APPELLE `abort()` quand le système refuse la mémoire : ce refus-là
//! n'est pas rattrapable (le C a le même, le filtre mourrait de la même façon). Ce que ce module borne, c'est SON flux de sortie :
//! plafond = le bitmap lui-même plus 1 Mio, comme `jbigw.c`.
//!
//! Différences voulues avec le C, toutes de type : la tranche porte sa longueur, donc un bitmap de la mauvaise taille est un
//! [`ErreurJbig::Arg`] au lieu d'une lecture hors bloc impossible à voir côté C ; le flux n'est pas coupé en `bih` / `bid` par un
//! `memmove` de plusieurs Mo (le C décale tout le flux de 20 octets) : [`FluxJbig::bih`] et [`FluxJbig::bid`] sont deux vues du même
//! tampon.

use crate::liaison_jbig::{self, EtatEncodeur};
use std::ffi::c_int;
use std::fmt;
use std::mem::{align_of, size_of};

/// Longueur de l'en-tête JBIG1 (BIH), `M12W_JBIG_BIH_LEN` du C.
pub const BIH_LEN: usize = 20;
/// Hauteur d'une bande en lignes, `M12W_JBIG_BAND` du C.
pub const BANDE: u32 = 128;
/// Ce que le flux peut dépasser le bitmap lui-même (1 Mio), comme `jbigw.c`.
pub const SURPLUS_PLAFOND: usize = 1 << 20;

/// `JBG_SMID`, `JBG_ILEAVE` : l'ordre des SDE.
pub const JBG_SMID: c_int = 0x01;
pub const JBG_ILEAVE: c_int = 0x02;
/// `JBG_DPON`, `JBG_TPBON`, `JBG_TPDON`, `JBG_LRLTWO` : les options de codage.
pub const JBG_DPON: c_int = 0x04;
pub const JBG_TPBON: c_int = 0x08;
pub const JBG_TPDON: c_int = 0x10;
pub const JBG_LRLTWO: c_int = 0x40;

/// L'ordre mesuré sur HP : `0x03`.
const ORDRE_HP: c_int = JBG_ILEAVE | JBG_SMID;
/// Les options mesurées sur HP : `0x5c`.
const OPTIONS_HP: c_int = JBG_LRLTWO | JBG_TPDON | JBG_TPBON | JBG_DPON;

/// Taille et alignement du stockage de `struct jbg_enc_state`, que la sonde C recoupe (`tests/disposition.rs`).
pub const ETAT_TAILLE: usize = size_of::<EtatEncodeur>();
pub const ETAT_ALIGNEMENT: usize = align_of::<EtatEncodeur>();

/// Pourquoi le codage n'a pas rendu de flux. `m12w-core` en fait [`Arg`](ErreurJbig::Arg) -> `M12W_E_ARG` et tout le reste ->
/// `M12W_E_JBIG`, comme `jbigw.c`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErreurJbig {
    /// `xd` nul ou pas multiple de 128, `yd` nul, ou bitmap qui n'a pas `yd * xd / 8` octets.
    Arg,
    /// Le flux dépasserait le bitmap plus 1 Mio : refusé plutôt qu'une mémoire sans fin.
    Plafond,
    /// Le codeur n'a pas rendu même l'en-tête de 20 octets.
    SansEnTete,
    /// L'allocateur a refusé la mémoire du flux.
    Memoire,
    /// JBIG-KIT a rappelé avec un bloc inutilisable (pointeur nul, longueur démesurée) : ne devrait jamais arriver.
    BlocInvalide,
}

impl fmt::Display for ErreurJbig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Arg => "arguments JBIG hors du domaine",
            Self::Plafond => "le flux JBIG dépasserait le bitmap plus 1 Mio",
            Self::SansEnTete => "le codeur JBIG n'a pas rendu l'en-tête",
            Self::Memoire => "mémoire refusée pour le flux JBIG",
            Self::BlocInvalide => "bloc invalide rendu par JBIG-KIT",
        })
    }
}

impl std::error::Error for ErreurJbig {}

impl From<liaison_jbig::Echec> for ErreurJbig {
    fn from(e: liaison_jbig::Echec) -> Self {
        match e {
            liaison_jbig::Echec::Arguments => Self::Arg,
            liaison_jbig::Echec::Plafond => Self::Plafond,
            liaison_jbig::Echec::SansEnTete => Self::SansEnTete,
            liaison_jbig::Echec::Memoire => Self::Memoire,
            liaison_jbig::Echec::BlocInvalide => Self::BlocInvalide,
        }
    }
}

/// Le flux JBIG1 d'une page : les 20 octets du BIH suivis du BID, dans UN seul tampon.
pub struct FluxJbig {
    octets: Vec<u8>,
}

impl FluxJbig {
    /// L'en-tête (BIH), 20 octets.
    #[must_use]
    pub fn bih(&self) -> [u8; BIH_LEN] {
        // Invariant (posé par `coder`) : le flux a au moins `BIH_LEN` octets.
        self.octets
            .first_chunk::<BIH_LEN>()
            .copied()
            .unwrap_or([0; BIH_LEN])
    }

    /// Tout le reste du flux (BID), sans copie.
    #[must_use]
    pub fn bid(&self) -> &[u8] {
        self.octets.get(BIH_LEN..).unwrap_or_default()
    }

    /// La longueur totale, en-tête compris.
    #[must_use]
    pub fn len(&self) -> usize {
        self.octets.len()
    }

    /// Jamais vrai : un flux porte toujours son en-tête. Présent pour `len`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.octets.is_empty()
    }
}

impl fmt::Debug for FluxJbig {
    /// Jamais le contenu : un flux de page pèse des Mo.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FluxJbig")
            .field("len", &self.octets.len())
            .finish()
    }
}

/// `yd * xd / 8`, ou `None` si ça ne tient pas dans un `usize`.
pub(crate) fn taille_bitmap(xd: u32, yd: u32) -> Option<usize> {
    let ligne = usize::try_from(xd / 8).ok()?;
    ligne.checked_mul(usize::try_from(yd).ok()?)
}

/// Code un bitmap 1 bit (`yd` lignes de `xd / 8` octets, bit de poids fort = pixel de gauche) en flux JBIG1 réglé comme HP.
///
/// `xd` doit être un multiple de 128 et `yd >= 1`. Sortie bornée à la taille du bitmap plus 1 Mio.
///
/// # Errors
/// [`ErreurJbig`] : voir ses variantes.
pub fn encoder(bitmap: &[u8], xd: u32, yd: u32) -> Result<FluxJbig, ErreurJbig> {
    if xd == 0 || yd == 0 || !xd.is_multiple_of(BANDE) {
        return Err(ErreurJbig::Arg);
    }
    let taille = taille_bitmap(xd, yd).ok_or(ErreurJbig::Arg)?;
    if bitmap.len() != taille {
        return Err(ErreurJbig::Arg);
    }
    let plafond = taille.checked_add(SURPLUS_PLAFOND).ok_or(ErreurJbig::Arg)?;
    let octets = liaison_jbig::coder(bitmap, xd, yd, ORDRE_HP, OPTIONS_HP, BANDE, plafond)?;
    Ok(FluxJbig { octets })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CONSTANTES;

    fn bruit(n: usize, graine: u64) -> Result<Vec<u8>, String> {
        let mut etat = graine;
        (0..n)
            .map(|_| {
                etat = etat
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                u8::try_from(etat >> 56).map_err(|e| e.to_string())
            })
            .collect()
    }

    #[test]
    fn les_drapeaux_de_jbig_h_sont_ceux_de_la_table_de_constantes() -> Result<(), String> {
        // Les valeurs de `CONSTANTES` sont recoupées avec le compilateur C par `tests/disposition.rs` ; celles d'ici doivent leur
        // être égales, sinon le réglage HP (0x03, 0x5c) ne serait plus celui qu'on a mesuré.
        for (nom, valeur) in [
            ("JBG_SMID", JBG_SMID),
            ("JBG_ILEAVE", JBG_ILEAVE),
            ("JBG_DPON", JBG_DPON),
            ("JBG_TPBON", JBG_TPBON),
            ("JBG_TPDON", JBG_TPDON),
            ("JBG_LRLTWO", JBG_LRLTWO),
        ] {
            let (_, c) = CONSTANTES
                .iter()
                .find(|(n, _)| *n == nom)
                .ok_or(format!("{nom} absent de CONSTANTES"))?;
            assert_eq!(i64::from(valeur), *c, "{nom}");
        }
        assert_eq!(ORDRE_HP, 0x03);
        assert_eq!(OPTIONS_HP, 0x5c);
        Ok(())
    }

    #[test]
    fn la_page_blanche_donne_le_bih_mesure_sur_hp() -> Result<(), String> {
        // 128 x 12 : DL=0 D=0 P=1, XD=128, YD=12, L0=128, MX=0 MY=0, ordre 0x03, options 0x5c.
        let f = encoder(&[0; 16 * 12], 128, 12).map_err(|e| e.to_string())?;
        assert_eq!(
            f.bih(),
            [
                0, 0, 1, 0, 0, 0, 0, 128, 0, 0, 0, 12, 0, 0, 0, 128, 0, 0, 0x03, 0x5c
            ]
        );
        assert_eq!(f.len(), BIH_LEN.saturating_add(f.bid().len()));
        assert!(!f.is_empty());
        Ok(())
    }

    #[test]
    fn l_encodage_est_deterministe_et_ne_touche_pas_au_bitmap() -> Result<(), String> {
        let b = bruit(16 * 256, 7)?;
        let avant = b.clone();
        let a = encoder(&b, 128, 256).map_err(|e| e.to_string())?;
        let c = encoder(&b, 128, 256).map_err(|e| e.to_string())?;
        assert_eq!(a.bih(), c.bih());
        assert_eq!(a.bid(), c.bid());
        assert_eq!(b, avant, "le bitmap d'entrée est en lecture seule");
        Ok(())
    }

    #[test]
    fn les_arguments_hors_domaine_sont_arg() {
        let b = vec![0_u8; 16 * 12];
        for (xd, yd) in [(0, 12), (128, 0), (130, 12), (64, 12), (255, 12)] {
            assert_eq!(
                encoder(&b, xd, yd).map(|_| ()),
                Err(ErreurJbig::Arg),
                "{xd}x{yd}"
            );
        }
        // un bitmap trop court ou trop long pour sa géométrie
        assert_eq!(encoder(&b, 128, 13).map(|_| ()), Err(ErreurJbig::Arg));
        assert_eq!(encoder(&b, 128, 11).map(|_| ()), Err(ErreurJbig::Arg));
        assert_eq!(encoder(&[], 128, 12).map(|_| ()), Err(ErreurJbig::Arg));
    }

    #[test]
    fn le_bruit_grossit_un_peu_mais_reste_sous_le_plafond() -> Result<(), String> {
        // JBIG1 sur du bruit pur GROSSIT d'environ 4 % (mesuré : 4,3 %) : bien sous le surplus de 1 Mio du plafond.
        let b = bruit(320 * 2048, 3)?;
        let f = encoder(&b, 2560, 2048).map_err(|e| e.to_string())?;
        assert!(f.len() > b.len(), "{} contre {}", f.len(), b.len());
        assert!(f.len() <= b.len().saturating_add(SURPLUS_PLAFOND));
        assert_eq!(f.bih().first(), Some(&0));
        Ok(())
    }

    #[test]
    fn la_taille_du_stockage_de_l_etat_est_un_multiple_de_son_alignement() {
        assert_eq!(ETAT_TAILLE % ETAT_ALIGNEMENT, 0);
        assert_eq!((ETAT_TAILLE, ETAT_ALIGNEMENT), (192, 8));
    }

    #[test]
    fn le_debug_ne_montre_pas_le_flux() -> Result<(), String> {
        let f = encoder(&[0; 16 * 12], 128, 12).map_err(|e| e.to_string())?;
        let t = format!("{f:?}");
        assert!(t.contains("len"), "{t}");
        assert!(t.len() < 60, "{t}");
        Ok(())
    }
}
