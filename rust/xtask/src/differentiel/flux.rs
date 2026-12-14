//! Différentiel `flux` : la COMPOSITION du flux ZjStream par `m12w_emit_begin/page/pause/finish` du vrai C (`src/emit.c`, joué sur un
//! fichier dont la taille est bornée par `RLIMIT_FSIZE`), contre `m12w_core::flux::Flux` sur `SortieBornee` (D16 : la moitié
//! « composition » de l'émission ; le transport est P3.5).
//!
//! Entrée (`tests/diff/diff_flux.c`) : `u32` limite (`0xFFFFFFFF` = aucune), champ titre (déjà assaini : ni NUL ni plus de 255 octets),
//! champ réglages PJL (passés tels quels), `u32` nombre d'appels (24 au plus), puis chaque appel : `u32` genre (0 BEGIN, 1 PAGE,
//! 2 PAUSE, 3 FINISH), `u32` a, `u32` b. BEGIN : a = `DMCOLLATE` de la première page ; PAGE : a = longueur (1 à 100 000), b = graine,
//! octet `i` = graine + 7 i + (i >> 8) sur 8 bits.
//!
//! Sortie : `u32` nombre d'appels, puis pour chacun `u32` code, `u32` `started`, `u32` `torn`, `u32` taille du fichier APRÈS l'appel ;
//! puis un champ : tous les octets écrits.
//!
//! Corpus réel : pour chaque cas non refusé du jeu d'or, son titre et ses réglages PJL TELS QUE `travail::creer` les rend sur chaque
//! PPD réel, avec le nombre et les longueurs des pages encodées de HP (la capture gelée), sans limite puis avec une limite posée un
//! octet avant la fin du flux.

use super::{CorpusReel, Module, echapper, enreg, hp_zjs, reel};
use m12w_core::erreurs::Erreur;
use m12w_core::flux::{Flux, SortieBornee};
use m12w_core::ppd;
use m12w_core::travail::{self, Travail};
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "flux",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const SANS_LIMITE: u32 = u32::MAX;
const BEGIN: u32 = 0;
const PAGE: u32 = 1;
const PAUSE: u32 = 2;
const FINISH: u32 = 3;
/// Les bornes de l'aide C : au-delà, elle refuse le scénario (une faute du flux, pas un écart).
const APPELS_MAX: u32 = 24;
const PAGE_MAX: u32 = 100_000;
const REGLAGES_MAX: usize = 20_000;
const TITRE_MAX: usize = 255;
const NOMS: [&str; 4] = ["BEGIN", "PAGE", "PAUSE", "FINISH"];

/// L'octet `i` d'une page de graine `graine` : `graine + 7 i + (i >> 8)`, sur 8 bits.
fn page_du_motif(longueur: u32, graine: u32) -> Vec<u8> {
    (0..longueur)
        .map(|i| {
            let somme = graine.wrapping_add(i.wrapping_mul(7)).wrapping_add(i >> 8);
            u8::try_from(somme & 0xFF).unwrap_or(0)
        })
        .collect()
}

fn code(r: &Result<(), Erreur>) -> u32 {
    r.as_ref().map_or_else(|e| u32::from(e.code()), |()| 0)
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let limite = l.u32()?;
    let titre = l.champ()?;
    let reglages = l.champ()?;
    if titre.len() > TITRE_MAX || titre.contains(&0) {
        return Err("titre : au plus 255 octets et aucun NUL".into());
    }
    if reglages.len() > REGLAGES_MAX {
        return Err("réglages PJL : trop longs pour l'aide".into());
    }
    let n = l.u32()?;
    if n > APPELS_MAX {
        return Err("trop d'appels dans un scénario".into());
    }
    let travail = Travail {
        titre: titre.to_vec(),
        reglages_pjl: reglages.to_vec(),
        econo: false,
        duplex_manuel: false,
    };
    let limite = if limite == SANS_LIMITE {
        None
    } else {
        Some(usize::try_from(limite).map_err(|_| "limite hors limites")?)
    };
    let mut flux = Flux::new(SortieBornee::new(limite));
    let mut e = enreg::Ecrivain::default();
    e.u32(n);
    for _ in 0..n {
        let (genre, a, b) = (l.u32()?, l.u32()?, l.u32()?);
        let r = match genre {
            BEGIN => flux.debuter(&travail, a),
            PAGE => {
                if a == 0 || a > PAGE_MAX {
                    return Err("page : longueur hors de 1..100000".into());
                }
                flux.page(&page_du_motif(a, b))
            }
            PAUSE => flux.pause(),
            FINISH => flux.terminer(),
            g => return Err(format!("genre d'appel inconnu : {g}")),
        };
        e.u32(code(&r))
            .u32(u32::from(flux.commence()))
            .u32(u32::from(flux.coupe()))
            .u32(u32::try_from(flux.sortie().len()).map_err(|_| "taille démesurée")?);
    }
    l.fin()?;
    e.champ(flux.sortie().octets())?;
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (Ok(limite), Ok(titre), Ok(reglages), Ok(n)) = (l.u32(), l.champ(), l.champ(), l.u32())
    else {
        return "(illisible)".into();
    };
    let mut t = format!(
        "{}, titre {}, réglages {}, {n} appel(s) :",
        if limite == SANS_LIMITE {
            "sans limite de fichier".to_string()
        } else {
            format!("fichier limité à {limite} octet(s)")
        },
        echapper(titre),
        echapper(reglages)
    );
    for k in 0..n.min(APPELS_MAX) {
        let (Ok(genre), Ok(a), Ok(b)) = (l.u32(), l.u32(), l.u32()) else {
            break;
        };
        let nom = usize::try_from(genre)
            .ok()
            .and_then(|i| NOMS.get(i))
            .copied()
            .unwrap_or("?");
        t.push_str(&match genre {
            BEGIN => format!(" #{k} BEGIN collate {a};"),
            PAGE => format!(" #{k} PAGE {a} octets graine {b};"),
            _ => format!(" #{k} {nom};"),
        });
    }
    t
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(n) = l.u32() else {
        return "(illisible)".into();
    };
    let mut t = format!("{n} appel(s) :");
    for k in 0..n.min(APPELS_MAX) {
        let (Ok(c), Ok(started), Ok(torn), Ok(taille)) = (l.u32(), l.u32(), l.u32(), l.u32())
        else {
            return format!("{t} (illisible)");
        };
        t.push_str(&format!(
            " #{k} code {c} started {started} torn {torn} taille {taille};"
        ));
    }
    match l.champ() {
        Ok(octets) => format!("{t} fichier {}", echapper(octets)),
        Err(_) => format!("{t} (fichier illisible)"),
    }
}

/// Un scénario `BEGIN`, des pages, `FINISH` (ou rien de plus si `finir` est faux), posé sur la limite donnée.
fn scenario(
    limite: u32,
    titre: &[u8],
    reglages: &[u8],
    collate: u32,
    pages: &[u32],
    pause_apres: Option<usize>,
) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(limite).champ(titre)?.champ(reglages)?;
    let pause = usize::from(pause_apres.is_some());
    let appels = pages.len().saturating_add(2).saturating_add(pause);
    e.u32(u32::try_from(appels).map_err(|_| "trop d'appels")?);
    e.u32(BEGIN).u32(collate).u32(0);
    for (k, &longueur) in pages.iter().enumerate() {
        e.u32(PAGE)
            .u32(longueur)
            .u32(u32::try_from(k).map_err(|_| "rang")?);
        if pause_apres == Some(k) {
            e.u32(PAUSE).u32(0).u32(0);
        }
    }
    e.u32(FINISH).u32(0).u32(0);
    Ok(e.octets())
}

/// Voir l'en-tête du module.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie: CorpusReel = Vec::new();
    for (etiquette_ppd, texte) in reel::ppds(racine, "flux")? {
        let Ok(p) = ppd::analyser(&texte) else {
            continue;
        };
        for c in reel::cas_or(racine)? {
            if c.refuse {
                continue;
            }
            let Ok(t) = travail::creer(&c.titre, &c.options, &p, &mut |_| {}) else {
                continue;
            };
            if t.titre.len() > TITRE_MAX
                || t.titre.contains(&0)
                || t.reglages_pjl.len() > REGLAGES_MAX
            {
                continue;
            }
            // Les longueurs des pages encodées de HP : la capture gelée, une page par `START_PAGE`…`END_PAGE`. Sans capture lisible,
            // une page de taille courante.
            let mut pages: Vec<u32> = std::fs::read(&c.hp)
                .ok()
                .and_then(|o| {
                    hp_zjs::pages(&o).ok().map(|ps| {
                        ps.iter()
                            .map(|p| u32::try_from(p.len().clamp(1, 100_000)).unwrap_or(1))
                            .collect()
                    })
                })
                .unwrap_or_default();
            if pages.is_empty() {
                pages.push(600);
            }
            pages.truncate(20);
            let pause = if t.duplex_manuel && pages.len() > 1 {
                Some((pages.len() / 2).saturating_sub(1))
            } else {
                None
            };
            let sans = scenario(SANS_LIMITE, &t.titre, &t.reglages_pjl, 1, &pages, pause)?;
            // Le flux complet, pour poser la limite un octet avant sa fin : le dernier élément (l'épilogue) est coupé.
            let complet = rust(&sans)?;
            let mut l = enreg::Lecteur::nouveau(&complet);
            let n = l.u32()?;
            let mut taille = 0_u32;
            for _ in 0..n {
                let (_, _, _, z) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?);
                taille = z;
            }
            let nom = format!("{} avec {etiquette_ppd}", c.etiquette());
            sortie.push((format!("{nom}, sans limite"), sans));
            sortie.push((
                format!("{nom}, limite à la taille - 1"),
                scenario(
                    taille.saturating_sub(1),
                    &t.titre,
                    &t.reglages_pjl,
                    1,
                    &pages,
                    pause,
                )?,
            ));
        }
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Appel {
        code: u32,
        started: u32,
        torn: u32,
        taille: u32,
    }

    fn jouer(entree: &[u8]) -> Result<(Vec<Appel>, Vec<u8>), String> {
        let s = rust(entree)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        let n = l.u32()?;
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(Appel {
                code: l.u32()?,
                started: l.u32()?,
                torn: l.u32()?,
                taille: l.u32()?,
            });
        }
        let octets = l.champ()?.to_vec();
        l.fin()?;
        Ok((v, octets))
    }

    fn le(v: &[Appel], i: usize) -> Result<&Appel, String> {
        v.get(i).ok_or_else(|| format!("pas d'appel {i}"))
    }

    #[test]
    fn le_motif_est_celui_de_l_aide_c() {
        // octet i = graine + 7 i + (i >> 8), sur 8 bits
        assert_eq!(page_du_motif(3, 10), [10, 17, 24]);
        assert_eq!(page_du_motif(257, 0).last().copied(), Some(1));
    }

    #[test]
    fn un_travail_normal_ecrit_le_preambule_la_page_et_la_fin() -> Result<(), String> {
        let (v, octets) = jouer(&scenario(SANS_LIMITE, b"Doc", b"", 1, &[100], None)?)?;
        assert_eq!(v.len(), 3);
        let (b, p, f) = (le(&v, 0)?, le(&v, 1)?, le(&v, 2)?);
        assert_eq!((b.code, b.started, b.torn), (0, 1, 0));
        assert_eq!((p.code, p.taille.saturating_sub(b.taille)), (0, 100));
        assert_eq!((f.code, f.started, f.torn), (0, 0, 0));
        assert_eq!(usize::try_from(f.taille), Ok(octets.len()));
        assert!(octets.starts_with(b"\x1b%-12345X@PJL"));
        Ok(())
    }

    #[test]
    fn un_travail_sans_page_n_ecrit_pas_un_octet_a_la_fin() -> Result<(), String> {
        // Aucun BEGIN : une page puis FINISH sur un flux jamais commencé.
        let mut e = enreg::Ecrivain::default();
        e.u32(SANS_LIMITE).champ(b"t")?.champ(b"")?.u32(2);
        e.u32(PAGE).u32(10).u32(1).u32(FINISH).u32(0).u32(0);
        let (v, octets) = jouer(&e.octets())?;
        assert_eq!(le(&v, 0)?.code, 1, "ARG : la page vient avant BEGIN");
        assert_eq!(le(&v, 1)?.code, 0);
        assert!(octets.is_empty());
        Ok(())
    }

    #[test]
    fn une_ecriture_coupee_marque_le_flux_et_refuse_la_suite() -> Result<(), String> {
        // Limite à 5 octets : le préambule part en entier jusqu'à la limite, puis tout échoue.
        let (v, octets) = jouer(&scenario(5, b"Doc", b"", 1, &[100], None)?)?;
        let b = le(&v, 0)?;
        assert_eq!((b.code, b.started, b.torn, b.taille), (4, 1, 1, 5));
        assert_eq!(le(&v, 1)?.code, 4, "la page est refusée sur un flux coupé");
        assert_eq!(le(&v, 2)?.code, 4, "END_DOC ne part pas non plus");
        assert_eq!(octets.len(), 5);
        Ok(())
    }

    #[test]
    fn une_limite_nulle_ne_laisse_aucun_octet_et_aucun_flux_commence() -> Result<(), String> {
        let (v, octets) = jouer(&scenario(0, b"Doc", b"", 1, &[100], None)?)?;
        let b = le(&v, 0)?;
        assert_eq!((b.code, b.started, b.torn, b.taille), (4, 0, 0, 0));
        assert!(octets.is_empty());
        Ok(())
    }

    #[test]
    fn un_scenario_hors_des_bornes_de_l_aide_est_une_faute_du_flux() -> Result<(), String> {
        let mut e = enreg::Ecrivain::default();
        e.u32(SANS_LIMITE).champ(b"t\0")?.champ(b"")?.u32(0);
        assert!(rust(&e.octets()).is_err(), "NUL dans le titre");
        let mut e = enreg::Ecrivain::default();
        e.u32(SANS_LIMITE).champ(b"t")?.champ(b"")?.u32(1);
        e.u32(PAGE).u32(0).u32(0);
        assert!(rust(&e.octets()).is_err(), "page vide");
        let mut e = enreg::Ecrivain::default();
        e.u32(SANS_LIMITE).champ(b"t")?.champ(b"")?.u32(1);
        e.u32(9).u32(0).u32(0);
        assert!(rust(&e.octets()).is_err(), "genre inconnu");
        Ok(())
    }

    #[test]
    fn les_descriptions_nomment_les_appels() -> Result<(), String> {
        let entree = scenario(7, b"T", b"", 1, &[3], Some(0))?;
        let d = decrire_entree(&entree);
        assert!(d.contains("limité à 7"), "{d}");
        assert!(d.contains("#0 BEGIN collate 1"), "{d}");
        assert!(d.contains("#2 PAUSE"), "{d}");
        let s = decrire_sortie(&rust(&entree)?);
        assert!(s.contains("#0 code"), "{s}");
        Ok(())
    }
}
