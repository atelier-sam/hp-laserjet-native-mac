//! Le bitmap 1 bit d'une page : le miroir de `m12w_encode_bitmap_from_raster` (`src/encode.c`).
//!
//! Lit les `hauteur` lignes de gris de la page courante, trame chacune ([`crate::tramage`]) dans sa ligne du bitmap, et laisse à 0
//! tout le reste : le remplissage à droite et en bas vaut 0, comme chez HP (`docs/FORMAT-ZJS-M12W.md` §7). La hauteur du bitmap
//! (`yd`) est arrondie au multiple de 12 : les lignes qui dépassent `hauteur` ne sont jamais écrites.
//!
//! L'ORDRE DU C, repris tel quel parce que le différentiel compare l'état PARTIEL du bitmap quand une ligne manque : le bitmap est mis
//! à 0 d'abord, le tampon d'une ligne est réservé ensuite ([`Erreur::NoMem`] plutôt qu'un abandon), puis chaque ligne est lue et
//! tramée à son rang. Une erreur de lecture à la ligne `y` laisse les lignes `0..y` tramées et tout le reste à 0 : c'est « l'erreur au
//! bon endroit ». [`remplir_depuis_raster`] en est la jumelle exacte ; [`depuis_raster`] y ajoute la réservation du bitmap.
//!
//! LA RÉSERVATION. Un bitmap pèse jusqu'à 256 Mio ([`crate::page::BITMAP_MAX`]) : il est demandé à l'allocateur par
//! `try_reserve_exact` (voir [`crate::raster::reserver`]), qui refuse proprement ([`Erreur::NoMem`]) là où `vec![0; n]` abandonnerait
//! le processus (R13). Le C fait un `malloc` dans `job.c`, hors de `encode.c` ; la réservation est donc ici une addition de type, pas
//! une différence de comportement.
//!
//! Différences voulues avec le C, toutes de type : le bitmap est une tranche qui porte sa longueur, donc une tranche qui n'a pas
//! `octets_bitmap` octets est un [`Erreur::Arg`] au lieu d'une écriture hors bloc que le C ne peut pas voir ; ni le raster, ni la page,
//! ni le bitmap ne sont nuls (le `M12W_E_ARG` des trois pointeurs nuls n'existe pas ici ; `tests/unit/test_encode.c` le garde côté C).

use crate::erreurs::Erreur;
use crate::page::Page;
use crate::raster::{Raster, Source, reserver};
use crate::tramage;

/// Un bitmap neuf (à 0) de la taille de la page.
///
/// # Errors
/// [`Erreur::NoMem`] si l'allocateur refuse la réservation.
pub fn reserver_bitmap(page: &Page) -> Result<Vec<u8>, Erreur> {
    let mut bitmap = Vec::new();
    reserver(&mut bitmap, page.geometrie.octets_bitmap)?;
    Ok(bitmap)
}

/// Remplit `bitmap` (exactement `octets_bitmap` octets, mis à 0 d'abord) avec les `hauteur` lignes de la page courante de `raster`.
///
/// # Errors
/// [`Erreur::Arg`] si `bitmap` n'a pas la taille de la page, ou si `raster` n'est pas à une page de cette largeur ;
/// [`Erreur::NoMem`] si le tampon d'une ligne est refusé ; [`Erreur::Trunc`] si le flux s'arrête avant la dernière ligne ; toutes les
/// erreurs de [`Raster::ligne`]. Sur toute erreur, le bitmap garde les lignes déjà tramées et vaut 0 partout ailleurs.
pub fn remplir_depuis_raster<S: Source>(
    raster: &mut Raster<S>,
    page: &Page,
    bitmap: &mut [u8],
) -> Result<(), Erreur> {
    let g = &page.geometrie;
    let octets_ligne = usize::try_from(g.octets_ligne_bitmap).map_err(|_| Erreur::Arg)?;
    // Une page fabriquée à la main peut contredire sa propre géométrie ; `chunks_mut(0)` paniquerait.
    if bitmap.len() != g.octets_bitmap || octets_ligne == 0 {
        return Err(Erreur::Arg);
    }
    bitmap.fill(0);
    let mut gris = Vec::new();
    reserver(
        &mut gris,
        usize::try_from(g.largeur).map_err(|_| Erreur::Arg)?,
    )?;
    let tuile = tramage::table(page.mode);
    // `zip` s'arrête à `hauteur` lignes : les lignes de bourrage (jusqu'à `yd`) restent à 0.
    for (y, sortie) in (0..g.hauteur).zip(bitmap.chunks_mut(octets_ligne)) {
        raster.ligne(&mut gris)?;
        tramage::ligne(tuile, y, &gris, sortie)?;
    }
    Ok(())
}

/// Le bitmap de la page courante de `raster`, réservé puis rempli par [`remplir_depuis_raster`]. Sur une erreur, le bitmap partiel
/// est jeté : une page n'est livrée qu'entière.
///
/// # Errors
/// Celles de [`reserver_bitmap`] et de [`remplir_depuis_raster`].
pub fn depuis_raster<S: Source>(raster: &mut Raster<S>, page: &Page) -> Result<Vec<u8>, Erreur> {
    let mut bitmap = reserver_bitmap(page)?;
    remplir_depuis_raster(raster, page, &mut bitmap)?;
    Ok(bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::SourceMemoire;
    use crate::raster::tests::{entete, ligne_attendue, page_brute};

    type R = Result<(), Erreur>;

    /// Ouvre un flux d'une page de gris `largeur` x `hauteur` (dégradé de `page_brute`), `lignes_ecrites` lignes présentes.
    fn ouvrir_page(
        largeur: u32,
        hauteur: u32,
        lignes_ecrites: u32,
        flux: &mut Vec<u8>,
    ) -> Result<(), Erreur> {
        let h = entete(largeur, hauteur, largeur);
        *flux = page_brute(&h, lignes_ecrites, false, false, true)?;
        Ok(())
    }

    fn page_de(largeur: u32, hauteur: u32) -> Result<Page, Erreur> {
        Page::depuis_en_tete(&entete(largeur, hauteur, largeur)).map_err(|r| r.erreur)
    }

    #[test]
    fn chaque_ligne_est_tramee_a_son_rang_et_le_bourrage_reste_a_zero() -> R {
        // 40 x 30 : video_y = 36, xd = 128 (16 octets par ligne), bitmap de 576 octets ; 6 lignes de bourrage.
        let mut flux = Vec::new();
        ouvrir_page(40, 30, 30, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 30)?;
        let bitmap = depuis_raster(&mut r, &page)?;
        assert_eq!(bitmap.len(), 576);
        let tuile = tramage::table(page.mode);
        for y in 0..36_u32 {
            let rang = usize::try_from(y).map_err(|_| Erreur::Arg)? * 16;
            let ligne = bitmap.get(rang..rang + 16).ok_or(Erreur::Arg)?;
            if y < 30 {
                let mut attendu = [0_u8; 16];
                tramage::ligne(tuile, y, &ligne_attendue(40, y), &mut attendu)?;
                assert_eq!(ligne, attendu, "ligne {y}");
            } else {
                assert!(ligne.iter().all(|&o| o == 0), "bourrage, ligne {y}");
            }
        }
        // 40 pixels = 10 octets de bitmap ; les 6 octets de droite de chaque ligne sont du bourrage
        for y in 0..30_usize {
            let droite = bitmap.get(y * 16 + 10..y * 16 + 16).ok_or(Erreur::Arg)?;
            assert!(droite.iter().all(|&o| o == 0), "droite, ligne {y}");
        }
        Ok(())
    }

    #[test]
    fn un_flux_coupe_laisse_les_lignes_lues_trameees_et_le_reste_a_zero() -> R {
        // 5 lignes sur 30 présentes : l'erreur est Trunc à la ligne 5, le bitmap garde les lignes 0 à 4.
        let mut flux = Vec::new();
        ouvrir_page(40, 30, 5, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 30)?;
        let mut bitmap = reserver_bitmap(&page)?;
        // du bruit préalable : la fonction doit mettre le bitmap à 0 d'abord
        bitmap.fill(0xEE);
        assert_eq!(
            remplir_depuis_raster(&mut r, &page, &mut bitmap),
            Err(Erreur::Trunc)
        );
        let tuile = tramage::table(page.mode);
        let mut attendu = [0_u8; 16];
        for y in 0..5_u32 {
            tramage::ligne(tuile, y, &ligne_attendue(40, y), &mut attendu)?;
            let rang = usize::try_from(y).map_err(|_| Erreur::Arg)? * 16;
            assert_eq!(bitmap.get(rang..rang + 16), Some(&attendu[..]), "ligne {y}");
        }
        assert!(
            bitmap
                .get(5 * 16..)
                .ok_or(Erreur::Arg)?
                .iter()
                .all(|&o| o == 0),
            "tout après la ligne 4 vaut 0"
        );
        Ok(())
    }

    #[test]
    fn un_bitmap_de_la_mauvaise_taille_est_un_arg_et_rien_n_est_lu() -> R {
        let mut flux = Vec::new();
        ouvrir_page(40, 30, 30, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 30)?;
        let mut trop_court = vec![0xAA_u8; 575];
        assert_eq!(
            remplir_depuis_raster(&mut r, &page, &mut trop_court),
            Err(Erreur::Arg)
        );
        assert!(trop_court.iter().all(|&o| o == 0xAA), "bitmap non touché");
        // aucune ligne consommée : un bitmap juste réussit ensuite
        let bitmap = depuis_raster(&mut r, &page)?;
        assert_eq!(bitmap.len(), 576);
        Ok(())
    }

    #[test]
    fn une_seconde_lecture_ne_trouve_plus_de_ligne() -> R {
        let mut flux = Vec::new();
        ouvrir_page(40, 12, 12, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 12)?;
        depuis_raster(&mut r, &page)?;
        assert_eq!(depuis_raster(&mut r, &page), Err(Erreur::Trunc));
        Ok(())
    }

    #[test]
    fn sans_page_ouverte_c_est_trunc() -> R {
        let mut flux = Vec::new();
        ouvrir_page(40, 12, 12, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        // pas de `suivante` : aucune page courante
        let page = page_de(40, 12)?;
        assert_eq!(depuis_raster(&mut r, &page), Err(Erreur::Trunc));
        Ok(())
    }

    #[test]
    fn une_page_qui_contredit_la_largeur_du_flux_est_un_arg() -> R {
        let mut flux = Vec::new();
        ouvrir_page(40, 12, 12, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(41, 12)?;
        assert_eq!(depuis_raster(&mut r, &page), Err(Erreur::Arg));
        Ok(())
    }

    #[test]
    fn une_geometrie_incoherente_est_refusee_sans_panique() -> R {
        let mut flux = Vec::new();
        ouvrir_page(40, 12, 12, &mut flux)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let mut page = page_de(40, 12)?;
        page.geometrie.octets_ligne_bitmap = 0;
        page.geometrie.octets_bitmap = 0;
        assert_eq!(
            remplir_depuis_raster(&mut r, &page, &mut []),
            Err(Erreur::Arg)
        );
        Ok(())
    }
}
