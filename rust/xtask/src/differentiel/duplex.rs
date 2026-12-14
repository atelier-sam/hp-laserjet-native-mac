//! Différentiel `duplex` : `m12w_duplex_plan_len` et `m12w_duplex_plan` du vrai C (`src/duplex.c`), l'ordre d'émission du
//! recto-verso manuel, contre `m12w_core::duplex`.
//!
//! Entrée (`tests/diff/diff_duplex.c`) : `u32` op, `u32` haut + `u32` bas (le nombre de pages, 64 bits), puis pour PLAN : `u32` mode
//! du plafond (0 = juste assez, 1 = un de moins, 2 = nul, 3 = la valeur, 4 = plan + 3), `u32` valeur, `u32` drapeaux (bit 0 = `order`
//! nul, bit 1 = `count` nul).
//!
//! Sortie : PLAN_LEN : `u32` haut, `u32` bas. PLAN : `u32` code ; s'il vaut 0 : `u32` nombre d'entrées puis chacune sur 32 bits (la
//! PAUSE est `0xFFFFFFFF`).
//!
//! Les drapeaux de pointeur nul n'existent pas côté Rust (le plan est un vecteur) : l'aide les JOUE (le C rend `M12W_E_ARG`, avant
//! tout autre refus), ce module répond `ARG` sans appeler le Rust, et le différentiel dit si le C est bien de cet avis.
//!
//! Corpus réel : le nombre de pages de chaque travail du jeu d'or (lu dans son raster gelé), avec chaque mode de plafond.

use super::{CorpusReel, Module, enreg, hp_zjs, reel};
use m12w_core::duplex::{self, Etape};
use m12w_core::erreurs::Erreur;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "duplex",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const PAUSE: u32 = 0xFFFF_FFFF;

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let op = l.u32()?;
    let pages = usize::try_from(l.u64()?).map_err(|_| "pages hors limites")?;
    let mut e = enreg::Ecrivain::default();
    match op {
        0 => {
            l.fin()?;
            e.u64(u64::try_from(duplex::longueur_du_plan(pages)).map_err(|_| "longueur")?);
        }
        1 => {
            let (mode, valeur, drapeaux) = (l.u32()?, l.u32()?, l.u32()?);
            l.fin()?;
            let longueur = duplex::longueur_du_plan(pages);
            let plafond = match mode {
                0 => longueur,
                1 => longueur.saturating_sub(1),
                2 => 0,
                3 => usize::try_from(valeur).map_err(|_| "valeur")?,
                4 => longueur.wrapping_add(3),
                m => return Err(format!("mode de plafond inconnu : {m}")),
            };
            if drapeaux != 0 {
                // Un pointeur nul : le C rend ARG avant toute autre chose ; le Rust n'a pas de pointeur.
                e.u32(u32::from(Erreur::Arg.code()));
                return Ok(e.octets());
            }
            match duplex::plan(pages, plafond) {
                Ok(plan) => {
                    e.u32(0)
                        .u32(u32::try_from(plan.len()).map_err(|_| "plan démesuré")?);
                    for etape in &plan {
                        e.u32(match *etape {
                            Etape::Pause => PAUSE,
                            Etape::Page(i) => u32::try_from(i).map_err(|_| "indice démesuré")?,
                        });
                    }
                }
                Err(err) => {
                    e.u32(u32::from(err.code()));
                }
            }
        }
        _ => return Err(format!("op de duplex inconnue : {op}")),
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (Ok(op), Ok(pages)) = (l.u32(), l.u64()) else {
        return "(illisible)".into();
    };
    if op == 0 {
        return format!("PLAN_LEN pages {pages}");
    }
    match (l.u32(), l.u32(), l.u32()) {
        (Ok(mode), Ok(valeur), Ok(drapeaux)) => {
            let mode_txt = match mode {
                0 => "plafond = longueur du plan".to_string(),
                1 => "plafond = longueur - 1".to_string(),
                2 => "plafond nul".to_string(),
                3 => format!("plafond {valeur}"),
                4 => "plafond = longueur + 3".to_string(),
                m => format!("mode {m}"),
            };
            format!("PLAN pages {pages}, {mode_txt}, drapeaux {drapeaux:#x}")
        }
        _ => format!("PLAN pages {pages} (illisible)"),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    if sortie.len() == 8 {
        return match l.u64() {
            Ok(v) => format!("longueur du plan {v}"),
            Err(e) => format!("(illisible : {e})"),
        };
    }
    let Ok(code) = l.u32() else {
        return "(illisible)".into();
    };
    if code != 0 {
        return format!("refus, code {code}");
    }
    let Ok(n) = l.u32() else {
        return "(illisible)".into();
    };
    let mut t = format!("{n} étapes :");
    for _ in 0..n.min(24) {
        match l.u32() {
            Ok(PAUSE) => t.push_str(" PAUSE"),
            Ok(i) => t.push_str(&format!(" {i}")),
            Err(_) => break,
        }
    }
    if n > 24 {
        t.push_str(" …");
    }
    t
}

fn enregistrement(op: u32, pages: u64, plan: Option<(u32, u32, u32)>) -> Vec<u8> {
    let mut e = enreg::Ecrivain::default();
    e.u32(op);
    e.u64(pages);
    if let Some((mode, valeur, drapeaux)) = plan {
        e.u32(mode).u32(valeur).u32(drapeaux);
    }
    e.octets()
}

/// Le nombre de pages de chaque travail du jeu d'or, avec les modes de plafond qui comptent. Le nombre de pages est celui de la capture
/// gelée de HP (une page par `START_PAGE` … `END_PAGE`) : le lire coûte quelques Ko là où décompresser les 317 rasters coûte 25 s ; un
/// cas sans capture lisible (refus voulus) n'a pas de pages à ordonner et est sauté.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut vus: Vec<u64> = Vec::new();
    for c in reel::cas_or(racine)? {
        let Ok(octets) = std::fs::read(&c.hp) else {
            continue;
        };
        let Ok(pages) = hp_zjs::pages(&octets) else {
            continue;
        };
        let n = u64::try_from(pages.len()).map_err(|_| "pages hors limites")?;
        if !vus.contains(&n) {
            vus.push(n);
        }
    }
    vus.sort_unstable();
    let mut sortie = Vec::new();
    for pages in vus {
        sortie.push((
            format!("{pages} page(s) d'un travail du jeu d'or : longueur"),
            enregistrement(0, pages, None),
        ));
        for mode in 0..=2_u32 {
            sortie.push((
                format!("{pages} page(s) d'un travail du jeu d'or : plan, mode {mode}"),
                enregistrement(1, pages, Some((mode, 0, 0))),
            ));
        }
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jouer(op: u32, pages: u64, plan: Option<(u32, u32, u32)>) -> Result<Vec<u8>, String> {
        rust(&enregistrement(op, pages, plan))
    }

    fn entrees(sortie: &[u8]) -> Result<Vec<u32>, String> {
        let mut l = enreg::Lecteur::nouveau(sortie);
        assert_eq!(l.u32()?, 0);
        let n = l.u32()?;
        (0..n).map(|_| l.u32()).collect()
    }

    #[test]
    fn le_plan_de_trois_pages_a_la_blanche_en_tete() -> Result<(), String> {
        let s = jouer(1, 3, Some((0, 0, 0)))?;
        assert_eq!(entrees(&s)?, [3, 1, PAUSE, 0, 2]);
        Ok(())
    }

    #[test]
    fn la_longueur_est_sur_64_bits_et_nulle_au_debordement() -> Result<(), String> {
        let s = jouer(0, 3, None)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!((l.u32()?, l.u32()?), (0, 5));
        let s = jouer(0, u64::MAX, None)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!((l.u32()?, l.u32()?), (0, 0));
        Ok(())
    }

    #[test]
    fn les_refus_ont_le_code_du_c() -> Result<(), String> {
        let code = |pages, plan| -> Result<u32, String> {
            let s = jouer(1, pages, Some(plan))?;
            enreg::Lecteur::nouveau(&s).u32()
        };
        assert_eq!(code(0, (0, 0, 0))?, 1, "ARG pour zéro page");
        assert_eq!(code(4, (1, 0, 0))?, 2, "RANGE pour un plafond trop court");
        assert_eq!(code(4, (0, 0, 1))?, 1, "ARG pour un pointeur nul");
        assert_eq!(code(0, (0, 0, 2))?, 1);
        Ok(())
    }

    #[test]
    fn un_mode_inconnu_est_une_faute_du_flux() {
        assert!(jouer(1, 2, Some((9, 0, 0))).is_err());
        assert!(jouer(7, 2, None).is_err());
    }

    #[test]
    fn la_description_montre_le_plan() -> Result<(), String> {
        let s = jouer(1, 2, Some((0, 0, 0)))?;
        assert_eq!(decrire_sortie(&s), "3 étapes : 1 PAUSE 0");
        assert!(decrire_entree(&enregistrement(1, 2, Some((3, 7, 0)))).contains("plafond 7"));
        Ok(())
    }
}
