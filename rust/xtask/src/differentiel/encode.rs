//! Différentiel `encode` : UNE page du raster aux chunks, par `m12w_core::{raster, page, bitmap, encode}` (et, derrière, le tramage,
//! JBIG et la sérialisation ZjStream) contre les deux fonctions du vrai C (`src/encode.c`) :
//! `m12w_encode_bitmap_from_raster` (lignes de gris, tramage, bitmap 1 bit) puis `m12w_encode_page_chunks` (bitmap, JBIG,
//! `START_PAGE`, `BIH`, `BID`+, `END_JBIG`, `END_PAGE`). C'est le niveau d'agrégation de la mission P3.3 ; jamais `job.c` (PJL,
//! copies, recto-verso : P3.4). L'aide est `tests/diff/diff_encode.c`, dont l'en-tête décrit le format ; en résumé :
//!
//! Entrée : champ flux, `u32` source (0 tampon d'un bloc, 1 par morceaux de `param` octets), `u32` param, `u32` nops, puis nops x
//! (`u32` genre, `u32` argument) : 0 NEXT, 1 BITMAP, 2 CHUNKS (argument : bit 0 = ECONOMODE ; bits 8 et au-delà = le plafond du
//! tampon de sortie, 0 = le plafond standard, 1 à 7 relatif à N, la taille que le C écrit avec le plafond standard, 8 et plus =
//! l'octet absolu `n - 8`).
//! Sortie : `u32` code de l'ouverture ; si 0, par appel : NEXT -> code, have, code de `page_from_hdr` (0xFFFFFFFF s'il n'y a pas de
//! page) ; BITMAP -> code (ou 0xFFFFFF01 sans page, 0xFFFFFF02 au-dessus de 16 Mio) puis le BLOB du bitmap, rendu MÊME sur un
//! échec ; CHUNKS -> code (ou 0xFFFFFF03 sans bitmap) puis le BLOB du tampon de sortie, rendu même sur un échec. Un BLOB est `u32`
//! longueur, `u32` FNV-1a 64 bits (poids faible puis fort), `u32` « octets inclus » (1 si la longueur ne dépasse pas 12 Mio), puis,
//! si inclus, les octets : le haché départage les grosses pages.
//!
//! LE MODE `flux` : `diff_encode flux <0|1>` lit un flux raster entier sur stdin et rend un enregistrement par page ; [`en_pages`] en
//! est la jumelle Rust, utilisée par le triple différentiel du jeu d'or (`triple.rs`).
//!
//! Le corpus réel : la tête (2 Mio) de chaque flux du jeu d'or dont l'en-tête de page est DISTINCT : la page, son bitmap (coupé : les
//! lignes lues sont tramées, le reste vaut 0, c'est « l'erreur au bon endroit »), puis les chunks. Les pages entières du jeu d'or sont
//! jouées par le triple.

use super::{CorpusReel, Module, enreg};
use m12w_core::bitmap::{remplir_depuis_raster, reserver_bitmap};
use m12w_core::encode::{PAGE_TAMPON_MAX, chunks_de_page};
use m12w_core::erreurs::Erreur;
use m12w_core::page::Page;
use m12w_core::raster::{Raster, Source, SourceMemoire};
use m12w_core::tampon::Tampon;
use std::collections::BTreeSet;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "encode",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const OP_NEXT: u32 = 0;
const OP_BITMAP: u32 = 1;
const OP_CHUNKS: u32 = 2;
const C_AUCUNE_PAGE: u32 = 0xFFFF_FF01;
const C_TROP_GROS: u32 = 0xFFFF_FF02;
const C_PAS_DE_BITMAP: u32 = 0xFFFF_FF03;
const AUCUNE: u32 = 0xFFFF_FFFF;
/// Au-delà, un blob ne porte que sa longueur et son haché (`BLOB_MAX`).
const BLOB_MAX: usize = 12 << 20;
/// Le plus gros bitmap que le mode par lots joue (`BITMAP_LOT_MAX`).
const BITMAP_LOT_MAX: usize = 16 << 20;
/// Plus long script (`NOPS_MAX`).
const NOPS_MAX: u32 = 1 << 16;
/// Octets de tête lus par flux du jeu d'or pour le corpus réel.
const TETE_JEU_D_OR: usize = 2 << 20;

/// FNV-1a 64 bits, comme l'aide C.
fn fnv64(p: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &o in p {
        h = (h ^ u64::from(o)).wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// Un BLOB : longueur, haché, drapeau « inclus », octets si inclus (`put_blob` de l'aide C).
fn blob(e: &mut enreg::Ecrivain, p: &[u8], avec_octets: bool) -> Result<(), String> {
    let h = fnv64(p);
    let inclus = avec_octets && p.len() <= BLOB_MAX;
    e.u32(u32::try_from(p.len()).map_err(|_| "blob de plus de 4 Gio")?)
        // poids faible puis fort : la troncature à 32 bits est voulue
        .u32(u32::try_from(h & 0xFFFF_FFFF).map_err(|_| "haché")?)
        .u32(u32::try_from(h >> 32).map_err(|_| "haché")?)
        .u32(u32::from(inclus));
    if inclus {
        e.brut(p);
    }
    Ok(())
}

fn code_de(r: &Result<(), Erreur>) -> u32 {
    r.as_ref().map_or_else(|e| u32::from(e.code()), |()| 0)
}

/// Ce que rend un NEXT.
struct Suivante {
    code: u32,
    have: bool,
    /// Le code de `page_from_hdr` ; `None` quand aucune page n'a été annoncée.
    code_page: Option<u32>,
}

/// L'état de l'aide C (`etat`) : un lecteur, la page courante si elle est acceptée, le dernier bitmap rempli.
struct Session<S: Source> {
    raster: Raster<S>,
    page: Option<Page>,
    bitmap: Option<Vec<u8>>,
}

impl<S: Source> Session<S> {
    const fn nouvelle(raster: Raster<S>) -> Self {
        Self {
            raster,
            page: None,
            bitmap: None,
        }
    }

    /// `m12w_raster_next` puis `m12w_page_from_hdr`. Vide la page et le bitmap d'abord, comme `etat_vider`.
    fn suivante(&mut self) -> Suivante {
        self.page = None;
        self.bitmap = None;
        match self.raster.suivante() {
            Err(c) => Suivante {
                code: u32::from(c.code()),
                have: false,
                code_page: None,
            },
            Ok(None) => Suivante {
                code: 0,
                have: false,
                code_page: None,
            },
            Ok(Some(h)) => match Page::depuis_en_tete(&h) {
                Ok(p) => {
                    self.page = Some(p);
                    Suivante {
                        code: 0,
                        have: true,
                        code_page: Some(0),
                    }
                }
                Err(refus) => Suivante {
                    code: 0,
                    have: true,
                    code_page: Some(u32::from(refus.erreur.code())),
                },
            },
        }
    }

    fn ecrire_suivante(&mut self, e: &mut enreg::Ecrivain) {
        let s = self.suivante();
        e.u32(s.code)
            .u32(u32::from(s.have))
            .u32(s.code_page.unwrap_or(AUCUNE));
    }

    /// `m12w_encode_bitmap_from_raster` sur la page courante. `lot` : mode par lots (plafond de 16 Mio, octets inclus).
    fn bitmap(&mut self, e: &mut enreg::Ecrivain, lot: bool) -> Result<(), String> {
        let Some(page) = self.page.as_ref() else {
            e.u32(C_AUCUNE_PAGE);
            return Ok(());
        };
        if lot && page.geometrie.octets_bitmap > BITMAP_LOT_MAX {
            e.u32(C_TROP_GROS);
            return Ok(());
        }
        let mut bm = reserver_bitmap(page).map_err(|_| "mémoire insuffisante pour le bitmap")?;
        let r = remplir_depuis_raster(&mut self.raster, page, &mut bm);
        e.u32(code_de(&r));
        blob(e, &bm, lot)?;
        self.bitmap = Some(bm);
        Ok(())
    }

    /// `m12w_encode_page_chunks` sur la page courante et le dernier bitmap rempli, même incomplet.
    fn chunks(&self, arg: u32, e: &mut enreg::Ecrivain) -> Result<(), String> {
        let (Some(page), Some(bm)) = (self.page.as_ref(), self.bitmap.as_ref()) else {
            e.u32(C_PAS_DE_BITMAP);
            return Ok(());
        };
        let econo = arg & 1 == 1;
        let max = match arg >> 8 {
            0 => PAGE_TAMPON_MAX,
            sel @ 1..=7 => {
                let n = taille_standard(page, econo, bm);
                match sel {
                    1 => n.saturating_sub(1),
                    2 => n,
                    3 => n.saturating_add(1),
                    4 => n / 2,
                    5 => n.saturating_sub(16),
                    6 => n.saturating_sub(20),
                    _ => n.saturating_sub(36),
                }
            }
            sel => usize::try_from(sel.saturating_sub(8)).map_err(|_| "plafond hors limites")?,
        };
        let mut t = Tampon::new(max);
        let r = chunks_de_page(page, econo, bm, &mut t);
        e.u32(code_de(&r));
        blob(e, t.octets(), true)
    }
}

/// La taille que le C écrit avec le plafond standard (le résultat de la fonction est ignoré, seule compte la longueur écrite).
fn taille_standard(page: &Page, econo: bool, bitmap: &[u8]) -> usize {
    let mut t = Tampon::new(PAGE_TAMPON_MAX);
    let _ = chunks_de_page(page, econo, bitmap, &mut t);
    t.len()
}

fn jouer<S: Source>(source: S, ops: &[(u32, u32)], e: &mut enreg::Ecrivain) -> Result<(), String> {
    match Raster::ouvrir(source) {
        Err(c) => {
            e.u32(u32::from(c.code()));
        }
        Ok(r) => {
            e.u32(0);
            let mut s = Session::nouvelle(r);
            for &(genre, arg) in ops {
                match genre {
                    OP_NEXT => s.ecrire_suivante(e),
                    OP_BITMAP => s.bitmap(e, true)?,
                    OP_CHUNKS => s.chunks(arg, e)?,
                    _ => return Err("genre d'appel inconnu".into()),
                }
            }
        }
    }
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let flux = l.champ()?;
    let (mode, param, nops) = (l.u32()?, l.u32()?, l.u32()?);
    if nops > NOPS_MAX {
        return Err("trop d'appels dans un script".into());
    }
    let mut ops = Vec::new();
    for _ in 0..nops {
        ops.push((l.u32()?, l.u32()?));
    }
    l.fin()?;
    let mut e = enreg::Ecrivain::default();
    match mode {
        0 => jouer(SourceMemoire::new(flux), &ops, &mut e)?,
        1 => {
            let morceau = usize::try_from(param).map_err(|_| "morceau hors limites")?;
            jouer(SourceMemoire::par_morceaux(flux, morceau), &ops, &mut e)?;
        }
        _ => return Err(format!("source de raster inconnue : {mode}")),
    }
    Ok(e.octets())
}

/// La jumelle du mode `flux` de l'aide C : un enregistrement par page d'un flux raster ENTIER, chunks écrits avec ECONOMODE =
/// `econo` et le plafond standard.
///   page jouée : `u32` 0, code du bitmap, BLOB du bitmap SANS ses octets, code des chunks, BLOB des chunks AVEC ses octets ;
///   page refusée par `page_from_hdr` : `u32` 2, code ;
///   fin : `u32` 1, code de `raster_next` (0 à la fin propre du flux).
///
/// # Errors
/// Une faute de l'outil (blob démesuré, mémoire refusée pour un bitmap), jamais un refus du Rust : ceux-là sont des octets.
pub fn en_pages(flux: &[u8], econo: bool) -> Result<Vec<Vec<u8>>, String> {
    let mut sortie = Vec::new();
    let mut fin = enreg::Ecrivain::default();
    let r = match Raster::ouvrir(SourceMemoire::new(flux)) {
        Err(c) => {
            fin.u32(1).u32(u32::from(c.code()));
            return Ok(vec![fin.octets()]);
        }
        Ok(r) => r,
    };
    let mut s = Session::nouvelle(r);
    loop {
        let n = s.suivante();
        let mut rec = enreg::Ecrivain::default();
        if n.code != 0 || !n.have {
            rec.u32(1).u32(n.code);
            sortie.push(rec.octets());
            return Ok(sortie);
        }
        match n.code_page {
            Some(0) => {}
            Some(refus) => {
                rec.u32(2).u32(refus);
                sortie.push(rec.octets());
                continue;
            }
            None => return Err("page annoncée sans code de page_from_hdr".into()),
        }
        rec.u32(0);
        s.bitmap(&mut rec, false)?;
        s.chunks(u32::from(econo), &mut rec)?;
        sortie.push(rec.octets());
    }
}

fn nom_appel(genre: u32, arg: u32) -> String {
    match genre {
        OP_NEXT => "NEXT".into(),
        OP_BITMAP => "BITMAP".into(),
        OP_CHUNKS => {
            let econo = if arg & 1 == 1 { "econo" } else { "normal" };
            match arg >> 8 {
                0 => format!("CHUNKS({econo}, plafond standard)"),
                s @ 1..=7 => format!(
                    "CHUNKS({econo}, plafond N{})",
                    ["", "-1", "", "+1", "/2", "-16", "-20", "-36"]
                        .get(usize::try_from(s).unwrap_or(0))
                        .copied()
                        .unwrap_or("?")
                ),
                s => format!("CHUNKS({econo}, plafond absolu {})", s.saturating_sub(8)),
            }
        }
        g => format!("?{g}({arg})"),
    }
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(flux) = l.champ() else {
        return "(illisible)".into();
    };
    let (Ok(mode), Ok(param), Ok(nops)) = (l.u32(), l.u32(), l.u32()) else {
        return "(illisible)".into();
    };
    let source = if mode == 0 {
        "tampon d'un bloc".to_string()
    } else {
        format!("tampon par morceaux de {param} octets")
    };
    let mut t = format!(
        "flux de {} octets {}, source : {source}, {nops} appel(s) :",
        flux.len(),
        super::hexa(flux.get(..16).unwrap_or(flux))
    );
    const MAX: u32 = 12;
    for _ in 0..nops.min(MAX) {
        match (l.u32(), l.u32()) {
            (Ok(g), Ok(a)) => {
                t.push(' ');
                t.push_str(&nom_appel(g, a));
            }
            _ => {
                t.push_str(" (illisible)");
                return t;
            }
        }
    }
    if nops > MAX {
        t.push_str(" …");
    }
    t
}

fn decrire_sortie(sortie: &[u8]) -> String {
    // La structure d'une sortie dépend du script (NEXT, BITMAP et CHUNKS n'ont pas la même forme) : seule l'entrée la décode. Ici ce
    // qui se lit sans elle : le code de l'ouverture, la taille, le début.
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(ouverture) = l.u32() else {
        return "(illisible)".into();
    };
    let code = Erreur::depuis_code(ouverture).map_or_else(
        || format!("code {ouverture}"),
        |e| format!("{} ({ouverture})", e.nom_c()),
    );
    format!(
        "{} octets, ouverture {code}, début [{}]",
        sortie.len(),
        super::hexa(sortie.get(..48).unwrap_or(sortie))
    )
}

fn enregistrement(
    flux: &[u8],
    mode: u32,
    param: u32,
    ops: &[(u32, u32)],
) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.champ(flux)?.u32(mode).u32(param);
    e.u32(u32::try_from(ops.len()).map_err(|_| "trop d'appels")?);
    for &(g, a) in ops {
        e.u32(g).u32(a);
    }
    Ok(e.octets())
}

/// Le corpus réel : la tête de chaque flux du jeu d'or dont l'en-tête de page n'a pas déjà été vu, lue d'un seul bloc ou par morceaux
/// de 64 Kio (un sur deux). Le script : la page, son bitmap (coupé par la fin de la tête), les chunks de cette page coupée, puis la
/// page suivante (qui échoue : le flux est tronqué).
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut vus = BTreeSet::new();
    let mut sortie = Vec::new();
    for (k, (etiquette, octets)) in super::jeu_d_or::flux_tronques(racine, TETE_JEU_D_OR)?
        .into_iter()
        .enumerate()
    {
        let mut r = Raster::ouvrir(SourceMemoire::new(&octets))
            .map_err(|e| format!("{etiquette} : ouverture refusée ({e:?})"))?;
        let Some(h) = r
            .suivante()
            .map_err(|e| format!("{etiquette} : en-tête refusé ({e:?})"))?
        else {
            return Err(format!("{etiquette} : aucune page dans le flux"));
        };
        if !vus.insert(super::jeu_d_or::champs(&h)) {
            continue;
        }
        let econo = u32::try_from(k % 2).map_err(|_| "indice hors limites")?;
        let script = [
            (OP_NEXT, 0),
            (OP_BITMAP, 0),
            (OP_CHUNKS, econo),
            (OP_NEXT, 0),
        ];
        let (mode, param, nom) = if k % 4 < 2 {
            (0, 0, "un bloc")
        } else {
            (1, 65_536, "morceaux de 64 Kio")
        };
        sortie.push((
            format!("jeu d'or {etiquette}, {nom}, econo {econo}"),
            enregistrement(&octets, mode, param, &script)?,
        ));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), String>;

    /// Un flux raster v3 (signature `RaS3` dans l'ordre natif, en-tête de 1796 octets) : gris 8 bits `largeur` x `hauteur`,
    /// `lignes` lignes présentes, mode 401. Les décalages sont ceux de `cups_page_header2_t`.
    fn flux(largeur: u32, hauteur: u32, lignes: u32) -> Vec<u8> {
        let mut v = 0x5261_5333_u32.to_ne_bytes().to_vec();
        let mut entete = vec![0_u8; 1796];
        for (decalage, valeur) in [
            (276_usize, 600_u32), // HWResolution[0]
            (280, 400),
            (340, 1),   // NumCopies
            (352, 595), // PageSize
            (356, 842),
            (372, largeur),
            (376, hauteur),
            (384, 8), // bits par couleur
            (388, 8), // bits par pixel
            (392, largeur),
            (404, 401), // cupsCompression
        ] {
            if let Some(champ) = entete.get_mut(decalage..decalage.saturating_add(4)) {
                champ.copy_from_slice(&valeur.to_ne_bytes());
            }
        }
        v.extend(entete);
        for y in 0..lignes {
            v.extend(
                (0..largeur)
                    .map(|x| u8::try_from(x.wrapping_add(y.wrapping_mul(3)) & 0xFF).unwrap_or(0)),
            );
        }
        v
    }

    fn script(flux: &[u8], ops: &[(u32, u32)]) -> Result<Vec<u8>, String> {
        enregistrement(flux, 0, 0, ops)
    }

    #[test]
    fn le_fnv_est_celui_de_l_aide_c() {
        // valeurs de référence de FNV-1a 64 bits
        assert_eq!(fnv64(b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv64(b"a"), 0xAF63_DC4C_8601_EC8C);
        assert_eq!(fnv64(b"foobar"), 0x8594_4171_F739_67E8);
    }

    #[test]
    fn un_blob_porte_longueur_hache_et_drapeau() -> R {
        let mut e = enreg::Ecrivain::default();
        blob(&mut e, b"a", true)?;
        let o = e.octets();
        assert_eq!(o.get(..4), Some(&1_u32.to_le_bytes()[..]));
        assert_eq!(o.get(4..8), Some(&0x8601_EC8C_u32.to_le_bytes()[..]));
        assert_eq!(o.get(8..12), Some(&0xAF63_DC4C_u32.to_le_bytes()[..]));
        assert_eq!(o.get(12..), Some(&[1, 0, 0, 0, b'a'][..]));
        let mut e = enreg::Ecrivain::default();
        blob(&mut e, b"a", false)?;
        assert_eq!(e.octets().get(12..), Some(&[0, 0, 0, 0][..]));
        Ok(())
    }

    #[test]
    fn une_page_entiere_donne_bitmap_puis_chunks() -> R {
        let f = flux(40, 30, 30);
        let sortie = rust(&script(
            &f,
            &[(OP_NEXT, 0), (OP_BITMAP, 0), (OP_CHUNKS, 0)],
        )?)?;
        let mut l = enreg::Lecteur::nouveau(&sortie);
        assert_eq!(l.u32()?, 0, "ouverture");
        assert_eq!(
            (l.u32()?, l.u32()?, l.u32()?),
            (0, 1, 0),
            "NEXT : page acceptée"
        );
        assert_eq!(l.u32()?, 0, "BITMAP");
        // 40 x 30 : video_y 36, xd 128, 16 octets par ligne : bitmap de 576 octets, inclus
        assert_eq!(l.u32()?, 576);
        l.u32()?;
        l.u32()?;
        assert_eq!(l.u32()?, 1, "octets inclus");
        Ok(())
    }

    #[test]
    fn sans_page_ni_bitmap_les_codes_de_garde_sont_ceux_de_l_aide() -> R {
        let f = flux(40, 12, 12);
        let sortie = rust(&script(&f, &[(OP_BITMAP, 0), (OP_CHUNKS, 0)])?)?;
        let mut l = enreg::Lecteur::nouveau(&sortie);
        assert_eq!(
            (l.u32()?, l.u32()?, l.u32()?),
            (0, C_AUCUNE_PAGE, C_PAS_DE_BITMAP)
        );
        l.fin()
    }

    /// Le code des chunks et la longueur de leur BLOB, dans la sortie d'un script NEXT, BITMAP, CHUNKS d'une page 40 x 30 (bitmap de
    /// 576 octets, inclus).
    fn chunks_d_une_page_40_x_30(sortie: &[u8]) -> Result<(u32, u32), String> {
        // ouverture (4) + NEXT (12) + code du bitmap (4) + BLOB du bitmap (16 + 576)
        let debut = 4 + 12 + 4 + 16 + 576;
        let mut l = enreg::Lecteur::nouveau(sortie.get(debut..).ok_or("sortie trop courte")?);
        Ok((l.u32()?, l.u32()?))
    }

    #[test]
    fn un_plafond_absolu_trop_bas_rend_nomem_et_un_tampon_partiel() -> R {
        let f = flux(40, 30, 30);
        // plafond absolu de 20 octets : (8 + 20) << 8
        let sortie = rust(&script(
            &f,
            &[(OP_NEXT, 0), (OP_BITMAP, 0), (OP_CHUNKS, (8 + 20) << 8)],
        )?)?;
        let (code, ecrits) = chunks_d_une_page_40_x_30(&sortie)?;
        assert_eq!(code, 3, "M12W_E_NOMEM");
        assert!(
            ecrits > 0 && ecrits <= 20,
            "ce qui a été écrit avant le refus reste : {ecrits} octets"
        );
        Ok(())
    }

    #[test]
    fn le_plafond_relatif_n_est_calcule_sur_la_taille_standard() -> R {
        let f = flux(40, 30, 30);
        let page = |sel: u32| -> Result<(u32, u32), String> {
            let sortie = rust(&script(
                &f,
                &[(OP_NEXT, 0), (OP_BITMAP, 0), (OP_CHUNKS, sel << 8)],
            )?)?;
            chunks_d_une_page_40_x_30(&sortie)
        };
        // sel 2 = N pile : réussit ; sel 3 = N + 1 : réussit ; sel 1 = N - 1 : refusé
        let (code_n, taille_n) = page(2)?;
        assert_eq!(code_n, 0);
        assert_eq!(page(3)?, (0, taille_n));
        // N - 1 : le dernier ajout, le « ZZ » de 2 octets de l'en-tête d'END_PAGE, est refusé d'un bloc : 14 octets du chunk restent
        assert_eq!(page(1)?, (3, taille_n.saturating_sub(2)));
        Ok(())
    }

    #[test]
    fn le_mode_flux_rend_une_page_puis_la_fin() -> R {
        let f = flux(40, 30, 30);
        let recs = en_pages(&f, true)?;
        assert_eq!(recs.len(), 2);
        let mut fin = enreg::Lecteur::nouveau(recs.last().ok_or("aucun enregistrement")?);
        assert_eq!((fin.u32()?, fin.u32()?), (1, 0));
        let page = recs.first().ok_or("aucune page")?;
        let mut l = enreg::Lecteur::nouveau(page);
        assert_eq!((l.u32()?, l.u32()?), (0, 0), "page jouée, bitmap OK");
        Ok(())
    }

    #[test]
    fn le_mode_flux_dit_une_page_refusee_et_un_flux_coupe() -> R {
        // 12 px de large : sous les 13 pixels du périmètre mesuré, `page` refuse (puis le flux continue)
        let recs = en_pages(&flux(12, 12, 12), false)?;
        let mut l = enreg::Lecteur::nouveau(recs.first().ok_or("aucun enregistrement")?);
        assert_eq!(l.u32()?, 2, "page refusée");
        // un flux coupé au milieu des lignes : la page est jouée, le bitmap en erreur (TRUNC = 8)
        let coupe = en_pages(&flux(40, 30, 5), false)?;
        let mut l = enreg::Lecteur::nouveau(coupe.first().ok_or("aucune page")?);
        assert_eq!((l.u32()?, l.u32()?), (0, 8), "bitmap : Trunc");
        Ok(())
    }

    #[test]
    fn une_source_inconnue_ou_un_script_mal_forme_est_une_faute() -> R {
        assert!(rust(&enregistrement(b"", 7, 0, &[])?).is_err());
        let f = flux(40, 12, 12);
        assert!(rust(&script(&f, &[(9, 0)])?).is_err());
        // un flux qui n'est pas du raster : l'ouverture est refusée, le script ne joue pas
        let sortie = rust(&enregistrement(b"pas du raster", 0, 0, &[(OP_NEXT, 0)])?)?;
        assert_eq!(sortie.len(), 4);
        Ok(())
    }
}
