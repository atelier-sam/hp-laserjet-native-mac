//! Le codeur JBIG1 vu du cœur : le miroir de `m12w_jbig_encode` (`src/jbigw.c`).
//!
//! Ce module ne contient AUCUN `unsafe` et n'en a pas besoin : JBIG-KIT est compilé et appelé par `m12w-sys` (ratification D12), qui
//! n'expose que [`m12w_sys::jbig::encoder`], une fonction sûre. Ici ne reste que la traduction des erreurs du codeur en [`Erreur`],
//! avec la table du C : un bitmap ou des dimensions hors du domaine sont un [`Erreur::Arg`] (`xd` nul ou pas multiple de 128, `yd`
//! nul), tout le reste est un [`Erreur::Jbig`] (le C ne distingue pas non plus : un échec du rappel, un flux sans en-tête et un
//! refus de mémoire du flux rendent tous `M12W_E_JBIG`).
//!
//! Écarté : un trait « codeur JBIG » injecté dans `m12w-core` pour pouvoir le simuler. Le seul codeur est celui-ci, et le simuler
//! reviendrait à tester le simulacre ; les erreurs du codeur sont atteintes par les plafonds de [`crate::tampon::Tampon`] et par des
//! bitmaps de mauvaise taille.

use crate::erreurs::Erreur;
use m12w_sys::jbig::{self as sys, ErreurJbig};

pub use sys::{BIH_LEN, FluxJbig};

/// L'erreur du cœur pour une erreur du codeur. Chaque variante est nommée (pas de `_`) : en ajouter une dans `m12w-sys` oblige à
/// décider ici de son code.
#[must_use]
pub const fn erreur_du_codeur(e: ErreurJbig) -> Erreur {
    match e {
        ErreurJbig::Arg => Erreur::Arg,
        ErreurJbig::Plafond
        | ErreurJbig::SansEnTete
        | ErreurJbig::Memoire
        | ErreurJbig::BlocInvalide => Erreur::Jbig,
    }
}

/// Code `bitmap` (`yd` lignes de `xd / 8` octets, bit de poids fort = pixel de gauche) en flux JBIG1 réglé comme HP : BIH de 20
/// octets suivi du BID, dans un seul tampon. `xd` doit être un multiple de 128 et `yd >= 1`. Sortie bornée au bitmap plus 1 Mio.
///
/// # Errors
/// [`Erreur::Arg`] pour des dimensions hors du domaine ou un bitmap qui n'a pas `yd * xd / 8` octets ; [`Erreur::Jbig`] pour tout
/// échec du codeur ou du plafond.
pub fn encoder(bitmap: &[u8], xd: u32, yd: u32) -> Result<FluxJbig, Erreur> {
    sys::encoder(bitmap, xd, yd).map_err(erreur_du_codeur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arg_reste_arg_et_tout_le_reste_est_jbig() {
        assert_eq!(erreur_du_codeur(ErreurJbig::Arg), Erreur::Arg);
        for e in [
            ErreurJbig::Plafond,
            ErreurJbig::SansEnTete,
            ErreurJbig::Memoire,
            ErreurJbig::BlocInvalide,
        ] {
            assert_eq!(erreur_du_codeur(e), Erreur::Jbig, "{e:?}");
        }
    }

    #[test]
    fn un_bitmap_blanc_donne_l_en_tete_mesure_sur_hp() -> Result<(), Erreur> {
        // 128 x 12 : un octet de bande, tout blanc. BIH (docs/FORMAT-ZJS-M12W.md §4) : DL=0, D=0, P=1, XD, YD, L0=128, MX=MY=0,
        // ordre 0x03, options 0x5c.
        let flux = encoder(&[0; 16 * 12], 128, 12)?;
        let bih = flux.bih();
        assert_eq!(bih.first_chunk::<3>(), Some(&[0, 0, 1]));
        assert_eq!(bih.get(4..8), Some(&128_u32.to_be_bytes()[..]));
        assert_eq!(bih.get(8..12), Some(&12_u32.to_be_bytes()[..]));
        assert_eq!(bih.get(12..16), Some(&128_u32.to_be_bytes()[..]));
        assert_eq!(bih.get(16..20), Some(&[0, 0, 0x03, 0x5c][..]));
        assert!(!flux.bid().is_empty());
        assert_eq!(flux.len(), BIH_LEN + flux.bid().len());
        Ok(())
    }

    #[test]
    fn des_dimensions_hors_du_domaine_sont_un_arg() {
        assert_eq!(encoder(&[0; 16], 0, 1).err(), Some(Erreur::Arg));
        assert_eq!(encoder(&[0; 8], 64, 1).err(), Some(Erreur::Arg)); // pas un multiple de 128
        assert_eq!(encoder(&[], 128, 0).err(), Some(Erreur::Arg));
        assert_eq!(encoder(&[0; 15], 128, 1).err(), Some(Erreur::Arg)); // mauvaise longueur
    }
}
