//! Différentiel `pjl` : les cinq fonctions de `src/pjl.c` (titre assaini, développement d'un gabarit `*cupsPJL`, contrôle des
//! réglages, préambule, épilogue), contre `m12w_core::pjl`.
//!
//! Entrée (`tests/diff/diff_pjl.c`) : `u32` op, puis
//! - 0 TITLE : champ titre ; 1 EXPAND : `u32` plafond, champ gabarit, champ choix ; 2 CHECK : champ réglages ;
//! - 3 PREAMBLE : `u32` plafond, champ titre, champ réglages ; 4 EPILOGUE : `u32` plafond.
//!
//! Sortie : TITLE : champ (le titre assaini) ; EXPAND, PREAMBLE, EPILOGUE : `u32` code, champ (le tampon APRÈS l'appel : ce qui a été
//! écrit avant un refus) ; CHECK : `u32` code. Le plafond `0xFFFFFFFF` est « aucun plafond ».
//!
//! Corpus réel : les titres des 309 cas du jeu d'or, et chaque gabarit `*cupsPJL` des PPD du dépôt (et de la file HP) avec chacun
//! de ses choix, développé puis contrôlé puis mis dans un préambule.

use super::{CorpusReel, Module, echapper, enreg, reel};
use m12w_core::erreurs::Erreur;
use m12w_core::pjl;
use m12w_core::ppd;
use m12w_core::tampon::Tampon;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "pjl",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const SANS_PLAFOND: u32 = u32::MAX;
const NOMS_OP: [&str; 5] = ["TITLE", "EXPAND", "CHECK", "PREAMBLE", "EPILOGUE"];

fn code<T>(r: &Result<T, Erreur>) -> u32 {
    r.as_ref().map_or_else(|e| u32::from(e.code()), |_| 0)
}

fn tampon(plafond: u32) -> Result<Tampon, String> {
    let max = usize::try_from(plafond).map_err(|_| "plafond hors limites".to_string())?;
    Ok(Tampon::new(max))
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let mut e = enreg::Ecrivain::default();
    match l.u32()? {
        0 => {
            let titre = l.champ()?;
            l.fin()?;
            e.champ(&pjl::assainir_titre(titre))?;
        }
        1 => {
            let max = l.u32()?;
            let (gabarit, choix) = (l.champ()?, l.champ()?);
            l.fin()?;
            let mut b = tampon(max)?;
            let r = pjl::developper(gabarit, choix, &mut b);
            e.u32(code(&r)).champ(b.octets())?;
        }
        2 => {
            let reglages = l.champ()?;
            l.fin()?;
            e.u32(code(&pjl::verifier_reglages(reglages)));
        }
        3 => {
            let max = l.u32()?;
            let (titre, reglages) = (l.champ()?, l.champ()?);
            l.fin()?;
            let mut b = tampon(max)?;
            let r = pjl::preambule(&mut b, titre, reglages);
            e.u32(code(&r)).champ(b.octets())?;
        }
        4 => {
            let max = l.u32()?;
            l.fin()?;
            let mut b = tampon(max)?;
            let r = pjl::epilogue(&mut b);
            e.u32(code(&r)).champ(b.octets())?;
        }
        op => return Err(format!("op de pjl inconnue : {op}")),
    }
    Ok(e.octets())
}

fn plafond_texte(p: u32) -> String {
    if p == SANS_PLAFOND {
        "sans plafond".to_string()
    } else {
        format!("plafond {p}")
    }
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(op) = l.u32() else {
        return "(illisible)".into();
    };
    let nom = usize::try_from(op)
        .ok()
        .and_then(|i| NOMS_OP.get(i))
        .copied()
        .unwrap_or("op inconnue");
    let champs = || -> Result<String, String> {
        let mut l = enreg::Lecteur::nouveau(entree);
        l.u32()?;
        Ok(match op {
            0 | 2 => echapper(l.champ()?),
            1 => {
                let max = l.u32()?;
                format!(
                    "{}, gabarit {}, choix {}",
                    plafond_texte(max),
                    echapper(l.champ()?),
                    echapper(l.champ()?)
                )
            }
            3 => {
                let max = l.u32()?;
                format!(
                    "{}, titre {}, réglages {}",
                    plafond_texte(max),
                    echapper(l.champ()?),
                    echapper(l.champ()?)
                )
            }
            _ => plafond_texte(l.u32()?),
        })
    };
    match champs() {
        Ok(t) => format!("{nom} {t}"),
        Err(e) => format!("{nom} (illisible : {e})"),
    }
}

/// La sortie dépend de l'op, qu'elle ne porte pas : on montre ce qu'on y lit, avec les trois formes possibles.
fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    match (l.u32(), l.champ()) {
        (Ok(c), Ok(t)) if l.fin().is_ok() => {
            format!("code {c}, tampon {}", echapper(t))
        }
        _ => {
            let mut l = enreg::Lecteur::nouveau(sortie);
            match (l.u32(), l.fin()) {
                (Ok(c), Ok(())) => format!("code {c}"),
                _ => {
                    let mut l = enreg::Lecteur::nouveau(sortie);
                    l.champ().map_or_else(
                        |_| "(illisible)".into(),
                        |t| format!("titre {}", echapper(t)),
                    )
                }
            }
        }
    }
}

fn enregistrement(op: u32, plafond: Option<u32>, champs: &[&[u8]]) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(op);
    if let Some(p) = plafond {
        e.u32(p);
    }
    for c in champs {
        e.champ(c)?;
    }
    Ok(e.octets())
}

/// Le corpus réel : voir l'en-tête du module.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie: CorpusReel = Vec::new();
    for c in reel::cas_or(racine)? {
        let e = c.etiquette();
        sortie.push((
            format!("titre de {e}"),
            enregistrement(0, None, &[&c.titre])?,
        ));
        sortie.push((
            format!("préambule du titre de {e}"),
            enregistrement(
                3,
                Some(SANS_PLAFOND),
                &[&c.titre, b"@PJL SET DENSITY = 3\r\n"],
            )?,
        ));
    }
    for (etiquette, texte) in reel::ppds(racine, "pjl")? {
        let Ok(p) = ppd::analyser(&texte) else {
            continue;
        };
        let mut defauts: Vec<u8> = Vec::new();
        for o in &p.pjl {
            for choix in &o.choix {
                sortie.push((
                    format!("{etiquette} : {} = {choix}", o.nom),
                    enregistrement(1, Some(SANS_PLAFOND), &[&o.gabarit, choix.as_bytes()])?,
                ));
            }
            let mut b = Tampon::new(1 << 16);
            if pjl::developper(&o.gabarit, o.defaut.as_bytes(), &mut b).is_ok() {
                defauts.extend_from_slice(b.octets());
            }
        }
        sortie.push((
            format!("{etiquette} : réglages par défaut"),
            enregistrement(2, None, &[&defauts])?,
        ));
        sortie.push((
            format!("{etiquette} : préambule par défaut"),
            enregistrement(3, Some(SANS_PLAFOND), &[b"essai", &defauts])?,
        ));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jouer(op: u32, plafond: Option<u32>, champs: &[&[u8]]) -> Result<Vec<u8>, String> {
        rust(&enregistrement(op, plafond, champs)?)
    }

    #[test]
    fn le_titre_est_assaini_et_la_sortie_est_un_champ() -> Result<(), String> {
        let s = jouer(0, None, &[b"a\r\nb"])?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.champ()?, b"a  b");
        l.fin()
    }

    #[test]
    fn un_plafond_pose_pile_sur_un_octet_laisse_ce_qui_precede() -> Result<(), String> {
        // "ab" sur un plafond de 1 : le premier octet est parti, le second est refusé en entier (NoMem = 3).
        let s = jouer(1, Some(1), &[b"ab", b""])?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.u32()?, 3);
        assert_eq!(l.champ()?, b"a");
        l.fin()
    }

    #[test]
    fn un_enregistrement_mal_forme_est_une_faute_du_flux() {
        assert!(rust(&[9, 0, 0, 0]).is_err());
        assert!(jouer(4, Some(5), &[b"x"]).is_err(), "octets en trop");
    }

    #[test]
    fn l_epilogue_sans_plafond_fait_28_octets() -> Result<(), String> {
        let s = jouer(4, Some(SANS_PLAFOND), &[])?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.u32()?, 0);
        assert_eq!(l.champ()?.len(), 28);
        Ok(())
    }

    #[test]
    fn les_descriptions_ne_paniquent_pas_sur_n_importe_quoi() {
        for i in 0..64_usize {
            let octets: Vec<u8> = (0..i)
                .map(|k| u8::try_from(k.wrapping_mul(37) & 0xFF).unwrap_or(0))
                .collect();
            let _ = decrire_entree(&octets);
            let _ = decrire_sortie(&octets);
        }
    }
}
