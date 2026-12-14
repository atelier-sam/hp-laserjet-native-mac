//! Une page, du raster aux chunks ZjStream : le miroir de `src/encode.c`.
//!
//! ```text
//! lignes de gris --tramage--> bitmap 1 bit --JBIG1--> START_PAGE, BIH, BID+, END_JBIG, END_PAGE
//! ```
//!
//! Rien n'est écrit sur une sortie : la page est construite ENTIÈRE dans un [`Tampon`], et c'est `emit` (P3.4) qui la livrera (émission
//! page-atomique, `docs/dev/RUST-ARCHITECTURE.md`). [`page_depuis_raster`] ne rend le tampon que si TOUTE la page a réussi : sur une erreur, rien ne
//! sort, ni un bitmap partiel ni une page à moitié écrite.
//!
//! DEUX NIVEAUX, parce que le différentiel compare l'état PARTIEL que le C laisse derrière une erreur :
//! - [`crate::bitmap::remplir_depuis_raster`] puis [`chunks_de_page`] sont les jumelles exactes de `m12w_encode_bitmap_from_raster` et
//!   de `m12w_encode_page_chunks`, chacune avec le tampon de l'appelant (bitmap partiel, chunks coupés par un plafond) ;
//! - [`page_depuis_raster`] est la façade que le programme appellera : raster, page, `econo` -> les octets de la page.
//!
//! L'ORDRE DU C. JBIG est exécuté AVANT la moindre écriture : un échec du codeur ne laisse donc aucun octet dans le tampon. Puis,
//! dans cet ordre : `START_PAGE` (13 items), le BIH en chunk à charge, le BID découpé, `END_JBIG`, `END_PAGE`. Le premier refus du
//! tampon arrête la suite, et ce qui a été écrit reste (le différentiel le compare).
//!
//! Différences voulues avec le C, toutes de type : `econo` est un booléen (le C reçoit un `int` et écrit `econo ? 1 : 0`) ; le bitmap est
//! une tranche dont la longueur doit être celle de la page (sinon [`Erreur::Arg`], là où le C lirait hors bloc) ; aucun argument
//! n'est nul (le `M12W_E_ARG` des pointeurs nuls n'existe pas ici).

use crate::bitmap;
use crate::erreurs::Erreur;
use crate::jbig;
use crate::page::{BITMAP_MAX, Page};
use crate::raster::{Raster, Source};
use crate::tampon::Tampon;
use crate::zjs::{self, Item, chunk, item};

/// Plafond d'un tampon de page encodée : le bitmap lui-même plus 1 Mio (`M12W_PAGE_BUF_MAX`). JBIG ne peut pas grossir au-delà (voir
/// [`jbig`]), donc ce plafond ne refuse jamais une page valide.
pub const PAGE_TAMPON_MAX: usize = BITMAP_MAX + (1 << 20);

/// Les 13 items de `START_PAGE`, dans l'ordre mesuré (`docs/FORMAT-ZJS-M12W.md` §4).
fn items_de_debut(page: &Page, econo: bool) -> [Item; 13] {
    let g = &page.geometrie;
    let i = |genre: u16, valeur: u32| Item { genre, valeur };
    [
        i(item::DMPAPER, page.dmpaper),
        i(item::DMCOPIES, page.copies),
        i(item::DMDEFAULTSOURCE, page.source),
        i(item::DMMEDIATYPE, page.type_media),
        i(item::NBIE, 1),
        i(item::RESOLUTION_X, page.res_x),
        i(item::RESOLUTION_Y, page.res_y),
        i(item::RASTER_X, g.raster_x),
        i(item::RASTER_Y, g.raster_y),
        i(item::VIDEO_BPP, 2),
        i(item::VIDEO_X, g.video_x),
        i(item::VIDEO_Y, g.video_y),
        i(item::ECONOMODE, u32::from(econo)),
    ]
}

/// Ajoute à `sortie` les chunks de la page pour ce `bitmap` (`m12w_encode_page_chunks`). `econo` = la valeur d'`ECONOMODE`.
///
/// # Errors
/// [`Erreur::Arg`] si `bitmap` n'a pas la taille de la page ou si les dimensions sont hors du domaine du codeur ; [`Erreur::Jbig`] si
/// le codeur échoue (alors RIEN n'est écrit) ; [`Erreur::NoMem`] au premier refus du tampon (ce qui a été écrit avant reste).
pub fn chunks_de_page(
    page: &Page,
    econo: bool,
    bitmap: &[u8],
    sortie: &mut Tampon,
) -> Result<(), Erreur> {
    let g = &page.geometrie;
    // JBIG d'abord : un échec du codeur ne laisse aucun octet dans `sortie`.
    let flux = jbig::encoder(bitmap, g.xd, g.yd)?;
    zjs::ecrire_chunk(sortie, chunk::START_PAGE, &items_de_debut(page, econo))?;
    zjs::ecrire_chunk_charge(sortie, chunk::JBIG_BIH, &flux.bih())?;
    zjs::ecrire_bid(sortie, flux.bid())?;
    zjs::ecrire_chunk(sortie, chunk::END_JBIG, &[])?;
    zjs::ecrire_chunk(sortie, chunk::END_PAGE, &[])
}

/// La page courante de `raster` en chunks ZjStream : le bitmap ([`bitmap::depuis_raster`]) puis [`chunks_de_page`] dans un tampon
/// plafonné à [`PAGE_TAMPON_MAX`].
///
/// # Errors
/// Celles de [`bitmap::depuis_raster`] (dont [`Erreur::Trunc`] si le flux s'arrête avant la dernière ligne) et de
/// [`chunks_de_page`]. Sur une erreur rien n'est rendu.
pub fn page_depuis_raster<S: Source>(
    raster: &mut Raster<S>,
    page: &Page,
    econo: bool,
) -> Result<Tampon, Erreur> {
    let bitmap = bitmap::depuis_raster(raster, page)?;
    let mut sortie = Tampon::new(PAGE_TAMPON_MAX);
    chunks_de_page(page, econo, &bitmap, &mut sortie)?;
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::SourceMemoire;
    use crate::raster::tests::{entete, page_brute};

    type R = Result<(), Erreur>;

    fn page_de(largeur: u32, hauteur: u32) -> Result<Page, Erreur> {
        Page::depuis_en_tete(&entete(largeur, hauteur, largeur)).map_err(|r| r.erreur)
    }

    /// Les `n` octets à `pos`, ou une erreur.
    fn tranche(o: &[u8], pos: usize, n: usize) -> Result<&[u8], Erreur> {
        o.get(pos..pos.saturating_add(n)).ok_or(Erreur::Arg)
    }

    fn mot(o: &[u8], pos: usize) -> Result<u32, Erreur> {
        let b: [u8; 4] = tranche(o, pos, 4)?.try_into().map_err(|_| Erreur::Arg)?;
        Ok(u32::from_be_bytes(b))
    }

    #[test]
    fn la_constante_du_plafond_est_celle_du_c() {
        assert_eq!(PAGE_TAMPON_MAX, 268_435_456 + 1_048_576);
    }

    #[test]
    fn une_page_est_start_page_bih_bid_end_jbig_end_page() -> R {
        let h = entete(40, 30, 40);
        let flux = page_brute(&h, 30, false, false, true)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 30)?;
        let t = page_depuis_raster(&mut r, &page, true)?;
        let o = t.octets();

        // START_PAGE : total 16 + 13 x 12 = 172, genre 2, 13 items, 156 octets d'items
        assert_eq!(mot(o, 0)?, 172);
        assert_eq!(mot(o, 4)?, 2);
        assert_eq!(mot(o, 8)?, 13);
        assert_eq!(tranche(o, 12, 4)?, [0, 156, b'Z', b'Z']);
        // les items : (genre, valeur) dans l'ordre mesuré
        let attendus: [(u16, u32); 13] = [
            (3, page.dmpaper),
            (4, page.copies),
            (5, page.source),
            (6, page.type_media),
            (7, 1),
            (8, page.res_x),
            (9, page.res_y),
            (12, 80),
            (13, 36),
            (16, 2),
            (17, 40),
            (18, 36),
            (23, 1),
        ];
        for (k, (genre, valeur)) in attendus.iter().enumerate() {
            let pos = 16 + k * 12;
            assert_eq!(mot(o, pos)?, 12, "item {k}");
            assert_eq!(
                tranche(o, pos + 4, 4)?,
                [genre.to_be_bytes()[0], genre.to_be_bytes()[1], 1, 0]
            );
            assert_eq!(mot(o, pos + 8)?, *valeur, "item {k}");
        }
        // BIH : chunk à charge de 20 octets (genre 4), total 36
        let bih = 172;
        assert_eq!(mot(o, bih)?, 36);
        assert_eq!(mot(o, bih + 4)?, 4);
        // BID : au moins un chunk de genre 5
        let bid = bih + 36;
        assert_eq!(mot(o, bid + 4)?, 5);
        // les deux derniers chunks : END_JBIG (6) puis END_PAGE (3), 16 octets chacun
        let fin = o.len() - 32;
        assert_eq!(mot(o, fin)?, 16);
        assert_eq!(mot(o, fin + 4)?, 6);
        assert_eq!(mot(o, fin + 16)?, 16);
        assert_eq!(mot(o, fin + 20)?, 3);
        assert!(o.len().is_multiple_of(4));
        Ok(())
    }

    #[test]
    fn economode_n_ecrit_que_le_dernier_item() -> R {
        let h = entete(40, 12, 40);
        let flux = page_brute(&h, 12, false, false, true)?;
        let mut r0 = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r0.suivante()?;
        let mut r1 = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r1.suivante()?;
        let page = page_de(40, 12)?;
        let a = page_depuis_raster(&mut r0, &page, false)?;
        let b = page_depuis_raster(&mut r1, &page, true)?;
        assert_eq!(a.len(), b.len());
        let diff: Vec<usize> = a
            .octets()
            .iter()
            .zip(b.octets())
            .enumerate()
            .filter(|(_, (x, y))| x != y)
            .map(|(i, _)| i)
            .collect();
        // l'item ECONOMODE est le 13e : sa valeur est les 4 derniers octets des 172 de START_PAGE
        assert_eq!(diff, [171]);
        Ok(())
    }

    #[test]
    fn un_flux_coupe_ne_rend_rien() -> R {
        let h = entete(40, 30, 40);
        let flux = page_brute(&h, 10, false, false, true)?;
        let mut r = Raster::ouvrir(SourceMemoire::new(&flux))?;
        r.suivante()?;
        let page = page_de(40, 30)?;
        assert_eq!(
            page_depuis_raster(&mut r, &page, false).err(),
            Some(Erreur::Trunc)
        );
        Ok(())
    }

    #[test]
    fn un_plafond_qui_refuse_laisse_les_chunks_deja_ecrits() -> R {
        let page = page_de(40, 12)?;
        let bitmap = vec![0_u8; page.geometrie.octets_bitmap];
        let mut complet = Tampon::new(PAGE_TAMPON_MAX);
        chunks_de_page(&page, false, &bitmap, &mut complet)?;
        // un plafond d'un octet de moins que la page : le dernier chunk (END_PAGE, 16 octets) est refusé champ par champ
        let n = complet.len();
        let mut coupe = Tampon::new(n - 1);
        assert_eq!(
            chunks_de_page(&page, false, &bitmap, &mut coupe),
            Err(Erreur::NoMem)
        );
        // END_PAGE : 4 + 4 + 4 + 2 octets acceptés, « ZZ » refusé (il restait 1 octet) -> 14 octets de ce chunk
        assert_eq!(coupe.len(), n - 16 + 14);
        assert_eq!(
            coupe.octets(),
            complet.octets().get(..n - 2).ok_or(Erreur::Arg)?
        );
        Ok(())
    }

    #[test]
    fn un_bitmap_de_la_mauvaise_taille_n_ecrit_rien() -> R {
        let page = page_de(40, 12)?;
        let mut sortie = Tampon::new(PAGE_TAMPON_MAX);
        assert_eq!(
            chunks_de_page(&page, false, &[0; 3], &mut sortie),
            Err(Erreur::Arg)
        );
        assert!(sortie.is_empty());
        Ok(())
    }
}
