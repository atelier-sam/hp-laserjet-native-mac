//! Différentiel `tramage` : `m12w_core::tramage` contre `m12w_halftone_row` / `m12w_halftone_table` du vrai C (`src/halftone.c`).
//! L'aide est `tests/diff/diff_tramage.c`, dont l'en-tête décrit le format ; en résumé :
//!
//! Entrée : `u32` op, puis 0 ROW : mode (`cupsCompression`, 401, 1 ou toute autre valeur), `y`, `out_bytes`, champ gris (la largeur
//! de la ligne est la LONGUEUR du champ) ; 1 TABLE : mode.
//! Sortie : ROW : `u32` code, champ : les `out_bytes` octets de sortie APRÈS l'appel (préremplis de 0xA5 : un refus doit les laisser
//! intacts, un succès les mettre à zéro d'abord). TABLE : `u32` « présente », champ : les 432 octets de la tuile (vide si absente).
//!
//! Un mode sans table donne `M12W_E_ARG` : c'est ce que le C rend quand on passe le `NULL` de `m12w_halftone_table` à
//! `m12w_halftone_row`. Le Rust n'a pas de tuile nulle : le mode inconnu est traité ICI, avant l'appel, et rend le même code.
//!
//! Le corpus réel : des lignes de gris DÉCODÉES des flux du jeu d'or par le lecteur Rust (que le différentiel `raster` valide contre
//! le C), celles qui portent du contenu (pas du papier blanc), avec le mode et le `y` de leur page.

use super::{CorpusReel, Module, enreg};
use m12w_core::erreurs::Erreur;
use m12w_core::page::Page;
use m12w_core::raster::{Raster, SourceMemoire};
use m12w_core::tramage;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "tramage",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const OP_ROW: u32 = 0;
const OP_TABLE: u32 = 1;
/// Plafonds de l'aide (`OUT_MAX`, `WIDTH_MAX`) : au-delà, l'entrée est mal formée, pas un cas.
const OUT_MAX: u32 = 1 << 22;
const LARGEUR_MAX: usize = 1 << 22;
/// L'octet dont l'aide préremplit la sortie (`GARDE`).
const GARDE: u8 = 0xA5;
/// Octets de tête lus par flux du jeu d'or pour en tirer des lignes.
const TETE_JEU_D_OR: usize = 2 << 20;
/// Lignes retenues par flux du jeu d'or.
const LIGNES_PAR_FLUX: usize = 3;

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let op = l.u32()?;
    let mut e = enreg::Ecrivain::default();
    match op {
        OP_TABLE => {
            let mode = l.u32()?;
            l.fin()?;
            match tramage::table_du_mode(mode) {
                None => {
                    e.u32(0).champ(b"")?;
                }
                Some(t) => {
                    let plat: Vec<u8> = t.iter().flatten().flatten().copied().collect();
                    e.u32(1).champ(&plat)?;
                }
            }
        }
        OP_ROW => {
            let (mode, y, out_bytes) = (l.u32()?, l.u32()?, l.u32()?);
            let gris = l.champ()?;
            l.fin()?;
            if out_bytes > OUT_MAX || gris.len() > LARGEUR_MAX {
                return Err("ligne ou sortie démesurée".into());
            }
            let taille = usize::try_from(out_bytes).map_err(|_| "out_bytes hors limites")?;
            let mut sortie = vec![GARDE; taille];
            let code = match tramage::table_du_mode(mode) {
                None => Err(Erreur::Arg),
                Some(t) => tramage::ligne(t, y, gris, &mut sortie),
            };
            e.u32(code.map_or_else(|refus| u32::from(refus.code()), |()| 0))
                .champ(&sortie)?;
        }
        _ => return Err(format!("op de tramage inconnue : {op}")),
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match l.u32() {
        Ok(OP_TABLE) => match l.u32() {
            Ok(mode) => format!("TABLE mode {mode}"),
            Err(_) => "TABLE (illisible)".into(),
        },
        Ok(OP_ROW) => match (l.u32(), l.u32(), l.u32(), l.champ()) {
            (Ok(mode), Ok(y), Ok(out), Ok(gris)) => format!(
                "ROW mode {mode} y {y} (y mod 12 = {}) largeur {} out_bytes {out} gris {}",
                y % 12,
                gris.len(),
                super::hexa(gris)
            ),
            _ => "ROW (illisible)".into(),
        },
        _ => "(illisible)".into(),
    }
}

fn nom_code(code: u32) -> String {
    Erreur::depuis_code(code).map_or_else(
        || format!("code {code}"),
        |e| format!("{} ({code})", e.nom_c()),
    )
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let (Ok(premier), Ok(octets)) = (l.u32(), l.champ()) else {
        return "(illisible)".into();
    };
    // Une sortie TABLE a pour premier entier 0 ou 1 et un champ de 0 ou 432 octets ; une sortie ROW, un code d'erreur.
    if octets.len() == 432 || (octets.is_empty() && premier == 0 && sortie.len() == 8) {
        return format!("{} octets de tuile : {}", octets.len(), super::hexa(octets));
    }
    format!("{} sortie {}", nom_code(premier), super::hexa(octets))
}

/// Une ligne de gris du jeu d'or, au format de l'aide (ROW).
fn enregistrement(mode: u32, y: u32, out_bytes: u32, gris: &[u8]) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(OP_ROW).u32(mode).u32(y).u32(out_bytes).champ(gris)?;
    Ok(e.octets())
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    for (etiquette, octets) in super::jeu_d_or::flux_tronques(racine, TETE_JEU_D_OR)? {
        let mut r = Raster::ouvrir(SourceMemoire::new(&octets))
            .map_err(|e| format!("{etiquette} : ouverture refusée ({e:?})"))?;
        let Some(h) = r
            .suivante()
            .map_err(|e| format!("{etiquette} : en-tête refusé ({e:?})"))?
        else {
            return Err(format!("{etiquette} : aucune page dans le flux"));
        };
        let Ok(page) = Page::depuis_en_tete(&h) else {
            continue; // un en-tête que `page` refuse n'a pas de lignes à tramer
        };
        let largeur = usize::try_from(h.octets_par_ligne).map_err(|_| "largeur hors limites")?;
        let mut ligne = vec![0_u8; largeur];
        let mut retenues = 0_usize;
        for y in 0..h.hauteur {
            // Le flux est tronqué : la fin de la tête (`Trunc`) arrête la lecture, sans faute.
            if r.ligne(&mut ligne).is_err() {
                break;
            }
            // Seules les lignes qui portent du contenu comptent : le papier blanc se tramerait en zéros sans rien prouver.
            if ligne.iter().all(|&g| g == u8::MAX) {
                continue;
            }
            sortie.push((
                format!("jeu d'or {etiquette} ligne {y}"),
                enregistrement(
                    page.mode.id(),
                    y,
                    page.geometrie.octets_ligne_bitmap,
                    &ligne,
                )?,
            ));
            retenues = retenues.saturating_add(1);
            if retenues >= LIGNES_PAR_FLUX {
                break;
            }
        }
    }
    Ok(sortie)
}
