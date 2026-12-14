//! Tramage de HP : le miroir de `src/halftone.c`.
//!
//! Pour un pixel gris `g` (0 = noir) en `(x, y)` et les trois seuils `s0 >= s1 >= s2` de la case `(y mod 12, x mod 12)` de la tuile :
//!
//! ```text
//! niveau = (g < s0) + (g < s1) + (g < s2)        0..=3, écrit sur 2 bits (VIDEO_BPP = 2)
//! ```
//!
//! La courbe de tonalité de HP est absorbée dans les seuils. Deux tuiles, une par valeur de `cupsCompression` ([`ModeTramage`]).
//!
//! LES TABLES. Elles ne sont écrites nulle part à la main : [`crate::tuiles`] est GÉNÉRÉ par `cargo xtask tuiles` depuis
//! `src/halftone_tables.c`, et `cargo xtask verifier` exige qu'il soit octet pour octet sa régénération (ratification D11). Ce
//! module en est le seul lecteur : une table n'a qu'une source à tout instant (R7, et D9 : la [`crate::page::Page`] ne porte que
//! l'identifiant du mode, c'est ICI qu'il devient une table).
//!
//! LE SAUT DE BLOC. Un pixel dont la valeur n'est inférieure à aucun seuil de sa case donne le niveau 0. Avec `limite` = le plus
//! grand seuil de TOUTE la rangée de tuile (12 cases), un bloc de 64 pixels dont le minimum atteint `limite` est tout à 0 et se
//! saute : exact par construction, pas une approximation. Une page de texte (marges, interlignes, vides entre caractères) en
//! profite. Un bloc de 64 pixels fait 16 octets de sortie : sauter un bloc ne coupe jamais un octet en deux.
//!
//! Différences voulues avec le C, toutes de type : la tuile est une référence, jamais nulle (`M12W_E_ARG` pour une tuile, un `gray`
//! ou un `out` nuls n'existe pas ; `tests/unit/test_halftone.c` le garde côté C), et la largeur est la longueur de la tranche de
//! gris, pas un `uint32_t` à part qui pourrait la contredire.

use crate::erreurs::Erreur;
use crate::page::ModeTramage;
use crate::tuiles::{CC1, CC401};

/// Côté d'une tuile (`M12W_TUILE` de `src/halftone_tables.h`).
pub const TUILE: usize = 12;
/// `TUILE` en `u32`, pour `y mod 12`.
const TUILE_U32: u32 = 12;
/// Pixels d'un bloc sauté d'un coup.
const BLOC: usize = 64;
/// Le décalage (en bits) du niveau d'un pixel dans son octet de sortie : le pixel de gauche en poids fort.
const DECALAGES: [u32; 4] = [6, 4, 2, 0];

/// Une tuile : `seuils[y][x][k]`.
pub type Tuile = [[[u8; 3]; TUILE]; TUILE];

/// La tuile du mode.
#[must_use]
pub const fn table(mode: ModeTramage) -> &'static Tuile {
    match mode {
        ModeTramage::Mode401 => &CC401,
        ModeTramage::Mode1 => &CC1,
    }
}

/// La tuile d'une valeur brute de `cupsCompression` (`m12w_halftone_table`) ; `None` pour toute autre valeur que 401 et 1 : le
/// filtre REFUSE un mode que HP n'a pas été mesuré en train de produire.
#[must_use]
pub fn table_du_mode(cups_compression: u32) -> Option<&'static Tuile> {
    ModeTramage::depuis_id(cups_compression).map(table)
}

/// Trame UNE ligne : `gris` (la ligne `y` de la page, un octet par pixel) -> `sortie` (octets du bitmap, 4 pixels par octet, le
/// pixel de gauche en bits de poids fort). `sortie` est d'abord mise à 0 sur toute sa longueur : le remplissage à droite du bitmap
/// vaut donc 0, comme chez HP.
///
/// # Errors
/// [`Erreur::Range`] si `sortie` est plus courte que `ceil(gris.len() / 4)` ; `sortie` est alors intacte.
pub fn ligne(tuile: &Tuile, y: u32, gris: &[u8], sortie: &mut [u8]) -> Result<(), Erreur> {
    if gris.len().div_ceil(4) > sortie.len() {
        return Err(Erreur::Range);
    }
    sortie.fill(0);
    let rangee = usize::try_from(y % TUILE_U32)
        .ok()
        .and_then(|r| tuile.get(r))
        .ok_or(Erreur::Arg)?; // inatteignable : y % 12 < 12
    let limite = rangee.iter().flatten().copied().max().unwrap_or(0);
    // `tx` : x mod 12, tenu à la main pour ne pas diviser dans la boucle chaude.
    let mut tx = 0_usize;
    for (bloc, octets) in gris.chunks(BLOC).zip(sortie.chunks_mut(BLOC / 4)) {
        if bloc.iter().copied().min().unwrap_or(u8::MAX) >= limite {
            tx = tx.wrapping_add(bloc.len()) % TUILE;
            continue;
        }
        // Les cases de la rangée à partir de x mod 12, en boucle : une case consommée par pixel, jamais plus.
        let mut cases = rangee.iter().cycle().skip(tx);
        for (quatre, octet) in bloc.chunks(4).zip(octets.iter_mut()) {
            let mut acc = 0_u8;
            for ((&g, &decalage), seuils) in quatre.iter().zip(&DECALAGES).zip(cases.by_ref()) {
                let [s0, s1, s2] = *seuils;
                let niveau = u8::from(g < s0)
                    .saturating_add(u8::from(g < s1))
                    .saturating_add(u8::from(g < s2));
                acc |= niveau.wrapping_shl(decalage);
            }
            *octet = acc;
        }
        tx = tx.wrapping_add(bloc.len()) % TUILE;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le niveau d'un pixel, écrit comme la définition de l'en-tête de ce module, sans saut de bloc ni octets : la référence
    /// lente contre laquelle la boucle rapide est comparée.
    fn niveau_lent(tuile: &Tuile, x: usize, y: u32, g: u8) -> u8 {
        let cases = usize::try_from(y % 12)
            .ok()
            .and_then(|r| tuile.get(r))
            .and_then(|r| r.get(x % 12))
            .copied()
            .unwrap_or_default();
        cases.iter().map(|&s| u8::from(g < s)).sum()
    }

    fn ligne_lente(tuile: &Tuile, y: u32, gris: &[u8], taille: usize) -> Vec<u8> {
        let mut out = vec![0_u8; taille];
        for (x, &g) in gris.iter().enumerate() {
            let niveau = niveau_lent(tuile, x, y, g);
            let decalage = DECALAGES.get(x % 4).copied().unwrap_or(0);
            if let Some(o) = out.get_mut(x / 4) {
                *o |= niveau << decalage;
            }
        }
        out
    }

    fn graine(n: usize, mut etat: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                etat = etat
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                u8::try_from(etat >> 56).unwrap_or(0)
            })
            .collect()
    }

    #[test]
    fn les_deux_modes_ont_une_table_et_les_autres_non() {
        assert!(table_du_mode(401).is_some());
        assert!(table_du_mode(1).is_some());
        for autre in [0, 2, 400, 402, 600, u32::MAX] {
            assert!(table_du_mode(autre).is_none(), "{autre}");
        }
        assert_ne!(table(ModeTramage::Mode401), table(ModeTramage::Mode1));
        assert!(std::ptr::eq(
            table_du_mode(401).unwrap_or(&[[[0; 3]; 12]; 12]),
            table(ModeTramage::Mode401)
        ));
    }

    #[test]
    fn le_blanc_pur_ne_donne_que_des_zeros() -> Result<(), Erreur> {
        for mode in [ModeTramage::Mode401, ModeTramage::Mode1] {
            let mut out = [0xA5_u8; 40];
            ligne(table(mode), 5, &[255; 150], &mut out)?;
            assert!(out.iter().all(|&o| o == 0), "{mode:?}");
        }
        Ok(())
    }

    #[test]
    fn le_noir_pur_donne_le_niveau_trois_la_ou_les_trois_seuils_sont_depasses() -> Result<(), Erreur>
    {
        // g = 0 : le niveau est le nombre de seuils STRICTEMENT positifs de la case (le seuil 0 ne l'est pas).
        let tuile = table(ModeTramage::Mode1);
        let mut out = [0_u8; 3];
        ligne(tuile, 0, &[0; 12], &mut out)?;
        for (x, case) in tuile.first().ok_or(Erreur::Arg)?.iter().enumerate() {
            let attendu =
                u8::try_from(case.iter().filter(|&&s| s > 0).count()).map_err(|_| Erreur::Arg)?;
            let octet = out.get(x / 4).copied().ok_or(Erreur::Arg)?;
            let decalage = DECALAGES.get(x % 4).copied().ok_or(Erreur::Arg)?;
            assert_eq!((octet >> decalage) & 3, attendu, "x = {x}");
        }
        Ok(())
    }

    #[test]
    fn un_seuil_moins_un_egal_plus_un_change_le_niveau_comme_la_definition() -> Result<(), Erreur> {
        // Pour CHAQUE case de CHAQUE rangée de CHAQUE tuile et chacun des trois seuils : seuil - 1, seuil, seuil + 1.
        for mode in [ModeTramage::Mode401, ModeTramage::Mode1] {
            let tuile = table(mode);
            for y in 0..12_u32 {
                for k in 0..3_usize {
                    for delta in [-1_i16, 0, 1] {
                        let gris: Vec<u8> = (0..12_usize)
                            .map(|x| {
                                let s = tuile
                                    .get(usize::try_from(y).unwrap_or(0))
                                    .and_then(|r| r.get(x))
                                    .and_then(|c| c.get(k))
                                    .copied()
                                    .unwrap_or(0);
                                u8::try_from((i16::from(s) + delta).clamp(0, 255)).unwrap_or(0)
                            })
                            .collect();
                        let mut out = [0_u8; 3];
                        ligne(tuile, y, &gris, &mut out)?;
                        assert_eq!(
                            out.to_vec(),
                            ligne_lente(tuile, y, &gris, 3),
                            "{mode:?} y={y} k={k} d={delta}"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn la_boucle_rapide_egale_la_definition_sur_du_bruit_toutes_largeurs() -> Result<(), Erreur> {
        let tuile = table(ModeTramage::Mode401);
        for largeur in (0..200).chain([255, 256, 257, 4758]) {
            let gris = graine(largeur, 0x5EED ^ u64::try_from(largeur).unwrap_or(0));
            let taille = largeur.div_ceil(4);
            for y in [0_u32, 1, 11, 12, 13, 4095] {
                let mut out = vec![0xFF_u8; taille];
                ligne(tuile, y, &gris, &mut out)?;
                assert_eq!(
                    out,
                    ligne_lente(tuile, y, &gris, taille),
                    "largeur {largeur} y {y}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn le_saut_de_bloc_est_exact_au_pixel_pres() -> Result<(), Erreur> {
        // Une ligne tout à `limite` est sautée en entier (zéros) ; UN pixel à limite - 1, à chaque position autour des frontières de
        // bloc (63, 64, 65, 127, 128, 129), ne l'est pas, et la sortie reste celle de la définition.
        for mode in [ModeTramage::Mode401, ModeTramage::Mode1] {
            let tuile = table(mode);
            for y in 0..12_u32 {
                let limite = tuile
                    .get(usize::try_from(y).unwrap_or(0))
                    .map_or(0, |r| r.iter().flatten().copied().max().unwrap_or(0));
                for pos in [0_usize, 1, 62, 63, 64, 65, 126, 127, 128, 129, 190] {
                    let mut gris = vec![limite; 192];
                    let mut out = vec![0_u8; 48];
                    ligne(tuile, y, &gris, &mut out)?;
                    assert!(
                        out.iter().all(|&o| o == 0),
                        "tout à limite doit être sauté ({mode:?}, y {y})"
                    );
                    if let Some(g) = gris.get_mut(pos) {
                        *g = limite.saturating_sub(1);
                    }
                    ligne(tuile, y, &gris, &mut out)?;
                    assert_eq!(
                        out,
                        ligne_lente(tuile, y, &gris, 48),
                        "{mode:?} y {y} pos {pos}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn la_phase_de_la_tuile_traverse_les_blocs_sautes() -> Result<(), Erreur> {
        // Un bloc sauté de 64 pixels décale la phase de 64 mod 12 = 4 : un pixel sombre juste après doit tomber sur la bonne case.
        let tuile = table(ModeTramage::Mode1);
        let mut gris = vec![255_u8; 130];
        for g in gris.iter_mut().skip(64) {
            *g = 0;
        }
        let mut out = vec![0_u8; 33];
        ligne(tuile, 3, &gris, &mut out)?;
        assert_eq!(out, ligne_lente(tuile, 3, &gris, 33));
        Ok(())
    }

    #[test]
    fn la_sortie_trop_courte_est_refusee_et_laissee_intacte() {
        let mut out = [0xA5_u8; 10];
        let tuile = table(ModeTramage::Mode1);
        // 41 pixels demandent 11 octets
        assert_eq!(ligne(tuile, 0, &[0; 41], &mut out), Err(Erreur::Range));
        assert!(out.iter().all(|&o| o == 0xA5));
        // 40 pixels demandent 10 octets : exact
        assert_eq!(ligne(tuile, 0, &[255; 40], &mut out), Ok(()));
        assert!(out.iter().all(|&o| o == 0));
    }

    #[test]
    fn une_sortie_plus_longue_que_la_ligne_est_mise_a_zero_en_entier() -> Result<(), Erreur> {
        let mut out = [0xA5_u8; 20];
        ligne(table(ModeTramage::Mode401), 7, &[0; 13], &mut out)?;
        assert!(out.iter().skip(4).all(|&o| o == 0), "{out:?}");
        // les 13 pixels remplissent 4 octets, le 4e n'en porte qu'un pixel
        assert_eq!(out.get(3).map(|o| o & 0x3F), Some(0));
        Ok(())
    }

    #[test]
    fn une_ligne_vide_met_la_sortie_a_zero() -> Result<(), Erreur> {
        let mut out = [0xA5_u8; 4];
        ligne(table(ModeTramage::Mode1), 0, &[], &mut out)?;
        assert_eq!(out, [0; 4]);
        let mut rien: [u8; 0] = [];
        ligne(table(ModeTramage::Mode1), 0, &[], &mut rien)?;
        Ok(())
    }

    #[test]
    fn y_se_replie_modulo_douze_meme_pour_les_tres_grandes_valeurs() -> Result<(), Erreur> {
        let tuile = table(ModeTramage::Mode401);
        let gris = graine(100, 9);
        for (grand, petit) in [
            (12_u32, 0_u32),
            (4095, 3),
            (u32::MAX, u32::MAX % 12),
            (1 << 31, (1 << 31) % 12),
        ] {
            let (mut a, mut b) = ([0_u8; 25], [0_u8; 25]);
            ligne(tuile, grand, &gris, &mut a)?;
            ligne(tuile, petit, &gris, &mut b)?;
            assert_eq!(a, b, "{grand}");
        }
        Ok(())
    }
}
