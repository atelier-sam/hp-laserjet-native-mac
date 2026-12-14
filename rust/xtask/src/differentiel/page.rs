//! Différentiel `page` : `m12w_core::page` contre `m12w_geom_make` / `m12w_dmpaper` / `m12w_page_from_hdr` du vrai C
//! (`src/page.c`). L'aide est `tests/diff/diff_page.c`, dont l'en-tête décrit le format ; en résumé :
//!
//! Entrée : `u32` op, puis 0 GEOM : largeur, hauteur ; 1 DMPAPER : `PageSize[0]`, `PageSize[1]` ; 2 HDR : les 16 champs de
//! `m12w_hdr`, un `u32` chacun, dans l'ordre de la structure du C.
//! Sortie : `u32` code. GEOM : si 0, la géométrie (neuf `u32`, puis le bitmap en deux `u32` : poids faible, poids fort). DMPAPER :
//! le code DMPAPER. HDR : `u32` « raison présente », champ raison, et si 0 la géométrie, le mode de tramage (401 ou 1, ratification
//! D9 : le C compare l'identité du pointeur de table, le Rust porte l'identifiant du mode), DMPAPER, copies, source, type de
//! média, assemblage, résolutions X et Y.

use super::{CorpusReel, Module, enreg};
use m12w_core::erreurs::Erreur;
use m12w_core::page::{Geometrie, Page, dmpaper};
use m12w_core::raster::EnTete;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "page",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

/// Nombre de champs de `m12w_hdr`.
const NF: usize = 16;

fn ecrire_geometrie(e: &mut enreg::Ecrivain, g: &Geometrie) -> Result<(), String> {
    e.u32(g.largeur)
        .u32(g.hauteur)
        .u32(g.video_x)
        .u32(g.video_y)
        .u32(g.raster_x)
        .u32(g.raster_y)
        .u32(g.xd)
        .u32(g.yd)
        .u32(g.octets_ligne_bitmap);
    let b = u64::try_from(g.octets_bitmap).map_err(|_| "bitmap hors limites")?;
    // Poids faible, puis poids fort : `size_t` fait 64 bits dans le C.
    e.u32(u32::try_from(b & 0xFFFF_FFFF).map_err(|_| "poids faible")?);
    e.u32(u32::try_from(b >> 32).map_err(|_| "poids fort")?);
    Ok(())
}

/// Les 16 champs lus dans l'ordre de `m12w_hdr`, rangés dans l'en-tête du lecteur Rust.
fn lire_en_tete(l: &mut enreg::Lecteur<'_>) -> Result<EnTete, String> {
    let mut v = [0_u32; NF];
    for x in &mut v {
        *x = l.u32()?;
    }
    let [
        largeur,
        hauteur,
        bits_couleur,
        bits_pixel,
        octets_par_ligne,
        ordre_couleur,
        espace_couleur,
        compression,
        res_x,
        res_y,
        page_l,
        page_h,
        copies,
        position_media,
        type_media,
        assemblage,
    ] = v;
    Ok(EnTete {
        largeur,
        hauteur,
        bits_couleur,
        bits_pixel,
        octets_par_ligne,
        ordre_couleur,
        espace_couleur,
        compression,
        res_x,
        res_y,
        page_l,
        page_h,
        copies,
        position_media,
        type_media,
        assemblage,
    })
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let op = l.u32()?;
    let mut e = enreg::Ecrivain::default();
    match op {
        0 => {
            let (largeur, hauteur) = (l.u32()?, l.u32()?);
            l.fin()?;
            match Geometrie::calculer(largeur, hauteur) {
                Ok(g) => {
                    e.u32(0);
                    ecrire_geometrie(&mut e, &g)?;
                }
                Err(code) => {
                    e.u32(u32::from(code.code()));
                }
            }
        }
        1 => {
            let (l_pts, h_pts) = (l.u32()?, l.u32()?);
            l.fin()?;
            e.u32(0).u32(dmpaper(l_pts, h_pts));
        }
        2 => {
            let h = lire_en_tete(&mut l)?;
            l.fin()?;
            match Page::depuis_en_tete(&h) {
                Ok(p) => {
                    e.u32(0).u32(0).champ(b"")?;
                    ecrire_geometrie(&mut e, &p.geometrie)?;
                    e.u32(p.mode.id())
                        .u32(p.dmpaper)
                        .u32(p.copies)
                        .u32(p.source)
                        .u32(p.type_media)
                        .u32(p.assemblage)
                        .u32(p.res_x)
                        .u32(p.res_y);
                }
                Err(refus) => {
                    e.u32(u32::from(refus.erreur.code()))
                        .u32(1)
                        .champ(refus.pourquoi.as_bytes())?;
                }
            }
        }
        _ => return Err(format!("op de page inconnue : {op}")),
    }
    Ok(e.octets())
}

fn nom_op(op: u32) -> &'static str {
    match op {
        0 => "GEOM",
        1 => "DMPAPER",
        2 => "HDR",
        _ => "?",
    }
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(op) = l.u32() else {
        return "(illisible)".into();
    };
    let mut t = String::from(nom_op(op));
    match op {
        0 | 1 => match (l.u32(), l.u32()) {
            (Ok(a), Ok(b)) => t.push_str(&format!(" {a} x {b}")),
            _ => t.push_str(" (illisible)"),
        },
        2 => match lire_en_tete(&mut l) {
            Ok(h) => t.push_str(&format!(
                " largeur {} hauteur {} bits {}/{} bpl {} ordre {} espace {} mode {} res {}x{} papier {}x{} copies {} position {} type {} assemblage {}",
                h.largeur,
                h.hauteur,
                h.bits_couleur,
                h.bits_pixel,
                h.octets_par_ligne,
                h.ordre_couleur,
                h.espace_couleur,
                h.compression,
                h.res_x,
                h.res_y,
                h.page_l,
                h.page_h,
                h.copies,
                h.position_media,
                h.type_media,
                h.assemblage
            )),
            Err(e) => t.push_str(&format!(" (illisible : {e})")),
        },
        _ => {}
    }
    t
}

fn nom_code(code: u32) -> String {
    Erreur::depuis_code(code).map_or_else(
        || format!("code {code}"),
        |e| format!("{} ({code})", e.nom_c()),
    )
}

/// Les `n` entiers suivants, séparés par des espaces (ou « (illisible) » si la sortie s'arrête avant).
fn entiers(l: &mut enreg::Lecteur<'_>, n: usize) -> String {
    let mut t = String::new();
    for i in 0..n {
        match l.u32() {
            Ok(v) => {
                if i > 0 {
                    t.push(' ');
                }
                t.push_str(&v.to_string());
            }
            Err(_) => {
                t.push_str(" (illisible)");
                break;
            }
        }
    }
    t
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(code) = l.u32() else {
        return "(illisible)".into();
    };
    // Les trois formes se distinguent par la longueur : GEOM refusée = 4 octets ; DMPAPER = 8 ; GEOM acceptée = 48 ; HDR
    // refusée = code, présent, champ ; HDR acceptée = beaucoup plus.
    let mut t = nom_code(code);
    match sortie.len() {
        4 => {}
        8 => {
            t.push_str(&format!(" dmpaper {}", entiers(&mut l, 1)));
        }
        48 => {
            t.push_str(&format!(
                " géométrie [largeur hauteur video_x video_y raster_x raster_y xd yd octets_ligne bitmap_bas bitmap_haut] {}",
                entiers(&mut l, 11)
            ));
        }
        _ => {
            let (Ok(present), Ok(pourquoi)) = (l.u32(), l.champ()) else {
                t.push_str(" (illisible)");
                return t;
            };
            if present != 0 {
                t.push_str(&format!(" raison {}", super::echapper(pourquoi)));
            }
            if code == 0 {
                t.push_str(&format!(
                    " géométrie [largeur hauteur video_x video_y raster_x raster_y xd yd octets_ligne bitmap_bas bitmap_haut] {} ; [mode dmpaper copies source type assemblage res_x res_y] ",
                    entiers(&mut l, 11)
                ));
                t.push_str(&entiers(&mut l, 8));
            }
        }
    }
    t
}

fn enregistrement_en_tete(v: [u32; NF]) -> Vec<u8> {
    let mut e = enreg::Ecrivain::default();
    e.u32(2);
    for x in v {
        e.u32(x);
    }
    e.octets()
}

/// Le corpus réel : les en-têtes de page du JEU D'OR (`tests/golden/*.ras.gz`), tels que `rastertohp` les lirait. Les flux font
/// 3,4 Go en tout : on n'en lit que la tête (signature, en-tête de 1796 octets) de chacun, puis on arrête `gzip`.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    for (nom, h) in super::jeu_d_or::en_tetes(racine)? {
        sortie.push((format!("jeu d'or {nom}"), enregistrement_en_tete(h)));
    }
    Ok(sortie)
}
