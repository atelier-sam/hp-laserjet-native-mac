//! Sérialisation ZjStream : le miroir de `src/zjs.c` (`docs/FORMAT-ZJS-M12W.md` §3).
//!
//! Tout est écrit OCTET PAR OCTET en gros-boutiste dans un [`Tampon`], jamais par la recopie d'une structure : l'octet exact ne dépend
//! ni de l'architecture ni de l'éditeur de liens. Ces fonctions construisent dans un tampon et n'écrivent rien sur une sortie.
//!
//! LA FORME D'UN CHUNK. Un en-tête de 16 octets, puis les items ou la charge :
//!
//! ```text
//! u32 total    16 + 12 x nitems, ou 16 + longueur de la charge        u32 genre     u32 nitems
//! u16 octets   12 x nitems (0 pour un chunk à charge)                'Z' 'Z'
//! par item :   u32 12, u16 genre, u16 0x0100, u32 valeur
//! ```
//!
//! LES REFUS, dans l'ordre et avec les codes du C. [`ecrire_chunk`] : [`Erreur::Range`] au-delà de 64 items (un chunk réel en porte 13 ;
//! le champ « octets d'items » est un `u16`). [`ecrire_chunk_charge`] : [`Erreur::Arg`] si la longueur n'est pas un multiple de 4 ou
//! dépasse [`BID_MAX`]. Tout refus du tampon est un [`Erreur::NoMem`].
//!
//! UN ÉCHEC À MI-CHUNK LAISSE CE QUI A ÉTÉ ÉCRIT. Chaque champ est un ajout au tampon, refusé en entier ou accepté en entier
//! (voir [`Tampon::ajouter`]) : un plafond atteint au troisième champ de l'en-tête laisse les deux premiers dans le tampon, comme le
//! C. L'appelant qui veut une page ATOMIQUE jette le tampon sur un échec (c'est ce que fait [`crate::encode`]) ; le différentiel
//! compare l'état partiel octet pour octet, sous des plafonds posés sur chacun des premiers octets.
//!
//! Différences voulues avec le C, toutes de type : une tranche n'est jamais nulle, donc le `M12W_E_ARG` de `items == NULL` avec
//! `nitems > 0` (et celui de `data == NULL` avec `len > 0`) n'existe pas ici (`tests/unit/test_zjs.c` le garde côté C) ; le nombre
//! d'items est la longueur de la tranche, pas un `size_t` à part qui pourrait la contredire.

use crate::erreurs::Erreur;
use crate::tampon::Tampon;

/// Les types de chunk (`ZJS_START_DOC`…).
pub mod chunk {
    pub const START_DOC: u32 = 0;
    pub const END_DOC: u32 = 1;
    pub const START_PAGE: u32 = 2;
    pub const END_PAGE: u32 = 3;
    pub const JBIG_BIH: u32 = 4;
    pub const JBIG_BID: u32 = 5;
    pub const END_JBIG: u32 = 6;
    pub const PAUSE: u32 = 11;
}

/// Les types d'item que la M12w emploie (`ZJS_DMCOLLATE`…).
pub mod item {
    pub const DMCOLLATE: u16 = 1;
    pub const DMPAPER: u16 = 3;
    pub const DMCOPIES: u16 = 4;
    pub const DMDEFAULTSOURCE: u16 = 5;
    pub const DMMEDIATYPE: u16 = 6;
    pub const NBIE: u16 = 7;
    pub const RESOLUTION_X: u16 = 8;
    pub const RESOLUTION_Y: u16 = 9;
    pub const RASTER_X: u16 = 12;
    pub const RASTER_Y: u16 = 13;
    pub const VIDEO_BPP: u16 = 16;
    pub const VIDEO_X: u16 = 17;
    pub const VIDEO_Y: u16 = 18;
    pub const ECONOMODE: u16 = 23;
}

/// Octets de données d'un chunk BID, au plus (`ZJS_BID_MAX`) ; aussi la charge maximale d'un chunk à charge brute.
pub const BID_MAX: usize = 65_536;
/// Items d'un chunk, au plus : le champ « octets d'items » est un `u16` (64 x 12 = 768).
pub const ITEMS_MAX: usize = 64;

/// L'en-tête d'un chunk (`CHUNK_HEADER`).
const ENTETE: u32 = 16;
/// Un item (`ITEM_SIZE`).
const TAILLE_ITEM: u32 = 12;
/// Le drapeau de chaque item (`ITEM_FLAG`).
const DRAPEAU_ITEM: u16 = 0x0100;
/// « JZJZ », après le PJL `ENTER LANGUAGE=ZJS`.
const SIGNATURE: &[u8; 4] = b"JZJZ";

/// Un item de chunk : un type (`ZJS_RESOLUTION_X`…) et sa valeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// Le type de l'item (voir [`item`]).
    pub genre: u16,
    /// Sa valeur.
    pub valeur: u32,
}

/// L'en-tête de 16 octets : `total`, `genre`, `nitems`, octets d'items sur 16 bits, puis « ZZ ». Cinq ajouts, dans cet ordre.
fn ecrire_entete(b: &mut Tampon, total: u32, genre: u32, nitems: u32) -> Result<(), Erreur> {
    // Au plus 64 x 12 = 768 : tient dans un `u16` (garanti par ITEMS_MAX, vérifié par l'appelant).
    let octets_items =
        u16::try_from(nitems.saturating_mul(TAILLE_ITEM)).map_err(|_| Erreur::Range)?;
    b.ecrire_u32be(total)?;
    b.ecrire_u32be(genre)?;
    b.ecrire_u32be(nitems)?;
    b.ecrire_u16be(octets_items)?;
    b.ajouter(b"ZZ")
}

/// Ajoute la signature « JZJZ » (`zjs_put_signature`).
///
/// # Errors
/// [`Erreur::NoMem`] si le tampon la refuse.
pub fn ecrire_signature(b: &mut Tampon) -> Result<(), Erreur> {
    b.ajouter(SIGNATURE)
}

/// Ajoute un chunk fait uniquement d'items (`zjs_put_chunk`) ; `items` peut être vide (END_PAGE, END_DOC…).
///
/// # Errors
/// [`Erreur::Range`] au-delà de [`ITEMS_MAX`] items (rien n'est écrit) ; [`Erreur::NoMem`] si le tampon refuse un champ (ce qui a
/// été écrit avant reste).
pub fn ecrire_chunk(b: &mut Tampon, genre: u32, items: &[Item]) -> Result<(), Erreur> {
    if items.len() > ITEMS_MAX {
        return Err(Erreur::Range);
    }
    let n = u32::try_from(items.len()).map_err(|_| Erreur::Range)?;
    let total = ENTETE.saturating_add(n.saturating_mul(TAILLE_ITEM));
    ecrire_entete(b, total, genre, n)?;
    for it in items {
        b.ecrire_u32be(TAILLE_ITEM)?;
        b.ecrire_u16be(it.genre)?;
        b.ecrire_u16be(DRAPEAU_ITEM)?;
        b.ecrire_u32be(it.valeur)?;
    }
    Ok(())
}

/// Ajoute un chunk à charge brute (le BIH) : 0 item, `charge.len()` octets de charge, multiple de 4 (`zjs_put_payload_chunk`).
///
/// # Errors
/// [`Erreur::Arg`] si la longueur n'est pas un multiple de 4 ou dépasse [`BID_MAX`] (rien n'est écrit) ; [`Erreur::NoMem`] si le
/// tampon refuse l'en-tête ou la charge.
pub fn ecrire_chunk_charge(b: &mut Tampon, genre: u32, charge: &[u8]) -> Result<(), Erreur> {
    if !charge.len().is_multiple_of(4) || charge.len() > BID_MAX {
        return Err(Erreur::Arg);
    }
    let n = u32::try_from(charge.len()).map_err(|_| Erreur::Arg)?;
    ecrire_entete(b, ENTETE.saturating_add(n), genre, 0)?;
    b.ajouter(charge)
}

/// Découpe `donnees` en chunks BID de [`BID_MAX`] octets au plus ; le dernier est complété par des 0 à un multiple de 4
/// (`zjs_put_bid`). Seul le dernier chunk peut ne pas être un multiple de 4 : 65 536 en est un.
///
/// # Errors
/// [`Erreur::NoMem`] si le tampon refuse un champ ; les chunks déjà écrits restent.
pub fn ecrire_bid(b: &mut Tampon, donnees: &[u8]) -> Result<(), Erreur> {
    const ZEROS: [u8; 4] = [0; 4];
    for morceau in donnees.chunks(BID_MAX) {
        let n = morceau.len();
        // (4 - n % 4) % 4 : 0 si n est déjà un multiple de 4.
        let remplissage = 4_usize.saturating_sub(n % 4) % 4;
        let total = u32::try_from(n.saturating_add(remplissage))
            .map_err(|_| Erreur::Range)?
            .saturating_add(ENTETE);
        ecrire_entete(b, total, chunk::JBIG_BID, 0)?;
        b.ajouter(morceau)?;
        b.ajouter(ZEROS.get(..remplissage).unwrap_or_default())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Erreur>;

    #[test]
    fn la_signature_est_jzjz() -> R {
        let mut b = Tampon::new(16);
        ecrire_signature(&mut b)?;
        assert_eq!(b.octets(), b"JZJZ");
        Ok(())
    }

    #[test]
    fn un_chunk_sans_item_est_son_en_tete() -> R {
        let mut b = Tampon::new(64);
        ecrire_chunk(&mut b, chunk::END_PAGE, &[])?;
        // total 16, genre 3, 0 item, 0 octet d'items, « ZZ »
        assert_eq!(
            b.octets(),
            [0, 0, 0, 16, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, b'Z', b'Z']
        );
        Ok(())
    }

    #[test]
    fn un_item_fait_douze_octets_avec_le_drapeau_0100() -> R {
        let mut b = Tampon::new(64);
        let it = Item {
            genre: item::RESOLUTION_X,
            valeur: 0x0102_0304,
        };
        ecrire_chunk(&mut b, chunk::START_PAGE, &[it])?;
        assert_eq!(
            b.octets(),
            [
                0, 0, 0, 28, 0, 0, 0, 2, 0, 0, 0, 1, 0, 12, b'Z',
                b'Z', // en-tête : total 28, 1 item, 12 octets d'items
                0, 0, 0, 12, 0, 8, 1, 0, 1, 2, 3,
                4, // l'item : 12, genre 8, drapeau 0x0100, valeur
            ]
        );
        Ok(())
    }

    #[test]
    fn soixante_quatre_items_passent_soixante_cinq_sont_refuses_sans_rien_ecrire() -> R {
        let items = vec![
            Item {
                genre: 1,
                valeur: 2,
            };
            65
        ];
        let mut b = Tampon::new(10_000);
        ecrire_chunk(&mut b, 2, items.get(..64).unwrap_or_default())?;
        assert_eq!(b.len(), 16 + 64 * 12);
        let avant = b.len();
        assert_eq!(ecrire_chunk(&mut b, 2, &items), Err(Erreur::Range));
        assert_eq!(b.len(), avant);
        Ok(())
    }

    #[test]
    fn le_chunk_a_charge_porte_la_charge_apres_l_en_tete() -> R {
        let mut b = Tampon::new(64);
        ecrire_chunk_charge(&mut b, chunk::JBIG_BIH, &[9, 8, 7, 6, 5, 4, 3, 2])?;
        assert_eq!(
            b.octets(),
            [
                0, 0, 0, 24, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, b'Z', b'Z', 9, 8, 7, 6, 5, 4, 3, 2
            ]
        );
        Ok(())
    }

    #[test]
    fn la_charge_refuse_un_non_multiple_de_quatre_et_le_trop_long() -> R {
        let mut b = Tampon::new(1 << 20);
        assert_eq!(ecrire_chunk_charge(&mut b, 4, &[1, 2, 3]), Err(Erreur::Arg));
        assert_eq!(
            ecrire_chunk_charge(&mut b, 4, &vec![0; BID_MAX + 4]),
            Err(Erreur::Arg)
        );
        assert!(b.is_empty());
        // 65 536 exactement passe, une charge vide aussi
        ecrire_chunk_charge(&mut b, 4, &vec![0; BID_MAX])?;
        ecrire_chunk_charge(&mut b, 4, &[])?;
        assert_eq!(b.len(), 16 + BID_MAX + 16);
        Ok(())
    }

    #[test]
    fn le_bid_est_complete_a_un_multiple_de_quatre() -> R {
        let mut b = Tampon::new(64);
        ecrire_bid(&mut b, &[1, 2, 3, 4, 5])?;
        // un chunk BID (genre 5) de total 16 + 8, charge « 1 2 3 4 5 » + 3 zéros
        assert_eq!(
            b.octets(),
            [
                0, 0, 0, 24, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, b'Z', b'Z', 1, 2, 3, 4, 5, 0, 0, 0
            ]
        );
        Ok(())
    }

    #[test]
    fn un_bid_vide_n_ecrit_rien() -> R {
        let mut b = Tampon::new(8);
        ecrire_bid(&mut b, &[])?;
        assert!(b.is_empty());
        Ok(())
    }

    #[test]
    fn un_bid_se_decoupe_a_65536_et_seul_le_dernier_est_complete() -> R {
        let donnees = vec![0xAB_u8; BID_MAX * 2 + 6];
        let mut b = Tampon::new(1 << 20);
        ecrire_bid(&mut b, &donnees)?;
        // deux chunks pleins (16 + 65 536) et un de 6 octets complété à 8 (16 + 8)
        assert_eq!(b.len(), 2 * (16 + BID_MAX) + 16 + 8);
        let o = b.octets();
        // le champ « total » de chaque chunk, et les deux derniers octets (le remplissage)
        let total = |pos: usize| o.get(pos..pos.saturating_add(4));
        assert_eq!(total(0), Some(&[0, 1, 0, 16][..])); // 65 552
        assert_eq!(total(16 + BID_MAX), Some(&[0, 1, 0, 16][..]));
        assert_eq!(total(2 * (16 + BID_MAX)), Some(&[0, 0, 0, 24][..]));
        assert_eq!(o.get(o.len().saturating_sub(2)..), Some(&[0, 0][..]));
        Ok(())
    }

    #[test]
    fn un_plafond_atteint_a_mi_en_tete_laisse_les_champs_deja_ecrits() -> R {
        // Plafond 10 : l'en-tête du chunk écrit total (4), genre (4) puis refuse nitems (4 octets pour 2 de place).
        let mut b = Tampon::new(10);
        assert_eq!(
            ecrire_chunk(&mut b, chunk::END_PAGE, &[]),
            Err(Erreur::NoMem)
        );
        assert_eq!(b.octets(), [0, 0, 0, 16, 0, 0, 0, 3]);
        Ok(())
    }

    #[test]
    fn un_plafond_atteint_au_milieu_d_un_bid_laisse_l_en_tete_et_pas_les_donnees() -> R {
        // En-tête de 16 octets accepté (plafond 18), puis les 5 octets de données refusés en entier.
        let mut b = Tampon::new(18);
        assert_eq!(ecrire_bid(&mut b, &[1, 2, 3, 4, 5]), Err(Erreur::NoMem));
        assert_eq!(b.len(), 16);
        Ok(())
    }
}
