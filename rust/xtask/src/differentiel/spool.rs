//! Différentiel `spool` : la réserve bornée de pages encodées du recto-verso manuel (`src/spool.c`), jouée par un SCRIPT d'appels sur le
//! vrai C, contre `m12w_core::spool`.
//!
//! Entrée (`tests/diff/diff_spool.c`) : `u32` plafond de pages, `u32` haut + `u32` bas du plafond d'octets, `u32` nombre d'appels, puis
//! chaque appel : 0 ADD (`u32` haut + `u32` bas de la longueur, `u32` graine, `u32` mode : 0 = de vraies données, 1 = un pointeur
//! interdit avec une longueur SUPÉRIEURE au plafond d'octets, 2 = un pointeur nul) ; 1 GET (`u32` haut + `u32` bas de l'indice). Les
//! données d'une page : octet `i` = graine + 131 i + (i >> 8) (8 bits).
//!
//! Sortie : après chaque appel, `u32` code (ADD : le code d'erreur ; GET : 0 = page rendue, 1 = rien) puis, pour un GET réussi, la
//! longueur et le hachage FNV-1a 64 bits de la page ; puis toujours `u32` `count`, `u64` `bytes`. À la fin : longueur et hachage de
//! chaque page stockée.
//!
//! Côté Rust : le mode 0 construit un vrai [`Tampon`] et le donne au spool (propriété prise, D17) ; le mode 1 ne PEUT pas construire
//! la page (elle dépasse le plafond) : `Spool::admettre`, qui est exactement les deux premiers refus d'`ajouter`, répond ; le mode 2
//! (pointeur nul) n'existe pas côté Rust et répond `ARG`, ce que le C confirme.
//!
//! Corpus réel : les longueurs des pages encodées de HP (de `START_PAGE` à `END_PAGE` dans chaque capture du jeu d'or), ajoutées
//! dans l'ordre à un spool de production.

use super::{CorpusReel, Module, enreg, hp_zjs, reel};
use m12w_core::erreurs::Erreur;
use m12w_core::spool::{self, Spool};
use m12w_core::tampon::Tampon;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "spool",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const ADD: u32 = 0;
const GET: u32 = 1;
const REEL: u32 = 0;
const INTERDIT: u32 = 1;
const NUL: u32 = 2;
/// Au-delà, l'aide ne fabrique pas la page (`PAGE_REEL_MAX` de l'aide C).
const PAGE_REELLE_MAX: u64 = 136 << 20;

fn fnv1a(octets: &[u8]) -> u64 {
    octets.iter().fold(0xCBF2_9CE4_8422_2325_u64, |h, &o| {
        (h ^ u64::from(o)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// L'octet `i` d'une page de graine `graine` : `graine + 131 i + (i >> 8)`, sur 8 bits. Le calcul se fait modulo 2^64 : seuls les 8
/// bits bas comptent, et ils ne dépendent que des 8 bits bas de chaque terme.
fn octet_du_motif(graine: u32, i: u64) -> u8 {
    let somme = u64::from(graine)
        .wrapping_add(131_u64.wrapping_mul(i))
        .wrapping_add(i >> 8);
    u8::try_from(somme & 0xFF).unwrap_or(0)
}

/// Une page de `longueur` octets du motif, dans un tampon dont le plafond est sa longueur.
fn page_du_motif(longueur: u64, graine: u32) -> Result<Tampon, String> {
    let n = usize::try_from(longueur).map_err(|_| "longueur hors limites")?;
    let mut t = Tampon::new(n);
    let mut morceau = Vec::new();
    let mut debut = 0_u64;
    while debut < longueur {
        let fin = longueur.min(debut.saturating_add(1 << 20));
        morceau.clear();
        morceau.extend((debut..fin).map(|i| octet_du_motif(graine, i)));
        t.ajouter(&morceau)
            .map_err(|e| format!("tampon de la page : {}", e.message()))?;
        debut = fin;
    }
    Ok(t)
}

fn etat(e: &mut enreg::Ecrivain, s: &Spool) -> Result<(), String> {
    e.u32(u32::try_from(s.nombre()).map_err(|_| "compteur")?);
    e.u64(u64::try_from(s.octets()).map_err(|_| "octets")?);
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let max_pages = usize::try_from(l.u32()?).map_err(|_| "plafond de pages")?;
    let max_octets = usize::try_from(l.u64()?).map_err(|_| "plafond d'octets")?;
    let n_appels = l.u32()?;
    let mut spool = Spool::new(max_pages, max_octets);
    let mut e = enreg::Ecrivain::default();
    for _ in 0..n_appels {
        match l.u32()? {
            ADD => {
                let longueur = l.u64()?;
                let (graine, mode) = (l.u32()?, l.u32()?);
                let code = match mode {
                    REEL => {
                        if longueur > PAGE_REELLE_MAX {
                            return Err("page réelle démesurée : l'aide ne la fabrique pas".into());
                        }
                        let page = page_du_motif(longueur, graine)?;
                        spool.ajouter(page).err()
                    }
                    INTERDIT => {
                        if longueur <= u64::try_from(max_octets).map_err(|_| "plafond")? {
                            return Err("pointeur interdit donné avec une longueur lisible".into());
                        }
                        let n = usize::try_from(longueur).map_err(|_| "longueur")?;
                        spool.admettre(n).err()
                    }
                    NUL => Some(Erreur::Arg),
                    m => return Err(format!("mode d'ajout inconnu : {m}")),
                };
                e.u32(code.map_or(0, |c| u32::from(c.code())));
            }
            GET => {
                let indice = l.u64()?;
                let page = usize::try_from(indice).ok().and_then(|i| spool.page(i));
                match page {
                    Some(octets) => {
                        e.u32(0);
                        e.u64(u64::try_from(octets.len()).map_err(|_| "longueur")?);
                        e.u64(fnv1a(octets));
                    }
                    None => {
                        e.u32(1);
                    }
                }
            }
            k => return Err(format!("appel de spool inconnu : {k}")),
        }
        etat(&mut e, &spool)?;
    }
    l.fin()?;
    for i in 0..spool.nombre() {
        let octets = spool.page(i).ok_or("page stockée introuvable")?;
        e.u64(u64::try_from(octets.len()).map_err(|_| "longueur")?);
        e.u64(fnv1a(octets));
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (Ok(max_pages), Ok(max_octets), Ok(n)) = (l.u32(), l.u64(), l.u32()) else {
        return "(illisible)".into();
    };
    let mut t =
        format!("spool {max_pages} page(s) / {max_octets} octet(s) au plus, {n} appel(s) :");
    for k in 0..n.min(12) {
        let Ok(genre) = l.u32() else {
            break;
        };
        if genre == ADD {
            match (l.u64(), l.u32(), l.u32()) {
                (Ok(longueur), Ok(graine), Ok(mode)) => {
                    let m = match mode {
                        REEL => "",
                        INTERDIT => " (pointeur interdit)",
                        _ => " (pointeur nul)",
                    };
                    t.push_str(&format!(" #{k} ADD {longueur} octets graine {graine}{m};"));
                }
                _ => break,
            }
        } else {
            match l.u64() {
                Ok(i) => t.push_str(&format!(" #{k} GET {i};")),
                Err(_) => break,
            }
        }
    }
    if n > 12 {
        t.push_str(" …");
    }
    t
}

fn decrire_sortie(sortie: &[u8]) -> String {
    format!(
        "{} octets de sortie, début {}",
        sortie.len(),
        super::echapper(sortie.get(..sortie.len().min(28)).unwrap_or_default())
    )
}

/// Un script de longueurs ajoutées à un spool de production, puis relues.
fn script(max_pages: u32, max_octets: u64, longueurs: &[u64]) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(max_pages);
    e.u64(max_octets);
    let appels = longueurs.len().saturating_mul(2);
    e.u32(u32::try_from(appels).map_err(|_| "trop d'appels")?);
    for (k, &longueur) in longueurs.iter().enumerate() {
        e.u32(ADD);
        e.u64(longueur);
        e.u32(u32::try_from(k).map_err(|_| "rang")?).u32(REEL);
        e.u32(GET);
        e.u64(u64::try_from(k).map_err(|_| "rang")?);
    }
    Ok(e.octets())
}

/// Les longueurs des pages de HP, par capture : `START_PAGE` à `END_PAGE` compris. Une capture illisible n'est pas une page : elle est
/// sautée (le corpus de `zjs` dit déjà ce que valent les captures).
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    for c in reel::cas_or(racine)? {
        let Ok(octets) = std::fs::read(&c.hp) else {
            continue;
        };
        let Ok(pages) = hp_zjs::pages(&octets) else {
            continue;
        };
        let longueurs: Vec<u64> = pages
            .iter()
            .map(|p| u64::try_from(p.len()).unwrap_or(u64::MAX))
            .collect();
        if longueurs.is_empty() || longueurs.len() > 100 {
            continue;
        }
        let plafond_octets = u64::try_from(spool::OCTETS_MAX).map_err(|_| "plafond")?;
        sortie.push((
            format!("pages de HP de {} (production)", c.etiquette()),
            script(
                u32::try_from(spool::PAGES_MAX).map_err(|_| "plafond")?,
                plafond_octets,
                &longueurs,
            )?,
        ));
        // Le même travail dans un spool qui ne tient qu'une page sur deux : les refus tombent au milieu du travail.
        let moitie = u32::try_from(longueurs.len() / 2).map_err(|_| "moitié")?;
        sortie.push((
            format!("pages de HP de {} (la moitié des pages)", c.etiquette()),
            script(moitie, plafond_octets, &longueurs)?,
        ));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Relit la sortie d'un script de `script()` : pour chaque paire (ADD, GET), le code de l'ADD, le code du GET, et les états.
    struct Relu {
        add: u32,
        get: u32,
        longueur: u64,
        hachage: u64,
        compte: u32,
        octets: u64,
    }

    fn relire(sortie: &[u8], paires: usize) -> Result<Vec<Relu>, String> {
        let mut l = enreg::Lecteur::nouveau(sortie);
        let mut v = Vec::new();
        for _ in 0..paires {
            let add = l.u32()?;
            let (_, _) = (l.u32()?, l.u64()?); // état après l'ADD
            let get = l.u32()?;
            let (longueur, hachage) = if get == 0 {
                (l.u64()?, l.u64()?)
            } else {
                (0, 0)
            };
            let (compte, octets) = (l.u32()?, l.u64()?);
            v.push(Relu {
                add,
                get,
                longueur,
                hachage,
                compte,
                octets,
            });
        }
        Ok(v)
    }

    fn le(r: &[Relu], i: usize) -> Result<&Relu, String> {
        r.get(i).ok_or_else(|| format!("pas de paire {i}"))
    }

    #[test]
    fn le_motif_est_celui_de_l_aide_c() {
        // octet i = graine + 131 i + (i >> 8), sur 8 bits.
        assert_eq!(octet_du_motif(5, 0), 5);
        assert_eq!(octet_du_motif(5, 1), 136);
        // i = 256 : 131 * 256 est multiple de 256, il reste graine + 1.
        assert_eq!(octet_du_motif(7, 256), 8);
        // Un grand indice : 131 * 70000 = 9 170 000 = 35 820 * 256 + 80 ; 70000 >> 8 = 273 = 256 + 17 ; 3 + 80 + 17 = 100.
        assert_eq!(octet_du_motif(3, 70_000), 100);
    }

    #[test]
    fn le_hachage_fnv_est_celui_de_la_reference() {
        assert_eq!(fnv1a(b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xAF63_DC4C_8601_EC8C);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_F739_67E8);
    }

    #[test]
    fn un_script_rend_les_codes_les_pages_et_l_etat() -> Result<(), String> {
        let s = rust(&script(10, 1000, &[8, 3])?)?;
        let r = relire(&s, 2)?;
        let (a, b) = (le(&r, 0)?, le(&r, 1)?);
        assert_eq!((a.add, a.get, a.longueur), (0, 0, 8));
        assert_eq!((b.add, b.get, b.longueur), (0, 0, 3));
        assert_eq!((b.compte, b.octets), (2, 11));
        let page = page_du_motif(8, 0)?;
        assert_eq!(a.hachage, fnv1a(page.octets()));
        Ok(())
    }

    #[test]
    fn un_ajout_au_dela_du_plafond_d_octets_est_refuse_sans_rien_stocker() -> Result<(), String> {
        let s = rust(&script(10, 10, &[8, 3])?)?;
        let r = relire(&s, 2)?;
        let b = le(&r, 1)?;
        assert_eq!(b.add, 2, "RANGE : 8 + 3 > 10");
        assert_eq!(b.get, 1, "la 2e page n'existe pas");
        assert_eq!((b.compte, b.octets), (1, 8));
        Ok(())
    }

    #[test]
    fn un_ajout_au_dela_du_plafond_de_pages_est_refuse() -> Result<(), String> {
        let s = rust(&script(1, 1000, &[1, 1])?)?;
        let r = relire(&s, 2)?;
        assert_eq!((le(&r, 0)?.add, le(&r, 1)?.add), (0, 2));
        Ok(())
    }

    #[test]
    fn les_modes_interdit_et_nul_ne_construisent_pas_de_page() -> Result<(), String> {
        let mut e = enreg::Ecrivain::default();
        e.u32(5);
        e.u64(100);
        e.u32(2);
        e.u32(ADD);
        e.u64(101);
        e.u32(0).u32(INTERDIT);
        e.u32(ADD);
        e.u64(4);
        e.u32(0).u32(NUL);
        let s = rust(&e.octets())?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.u32()?, 2, "RANGE : 101 > 100");
        l.u32()?;
        l.u64()?;
        assert_eq!(l.u32()?, 1, "ARG : pointeur nul");
        Ok(())
    }

    #[test]
    fn un_pointeur_interdit_donne_avec_une_longueur_lisible_est_une_faute() {
        let mut e = enreg::Ecrivain::default();
        e.u32(5);
        e.u64(100);
        e.u32(1);
        e.u32(ADD);
        e.u64(100);
        e.u32(0).u32(INTERDIT);
        assert!(rust(&e.octets()).is_err());
    }

    #[test]
    fn un_appel_inconnu_est_une_faute_du_flux() {
        let mut e = enreg::Ecrivain::default();
        e.u32(5);
        e.u64(100);
        e.u32(1);
        e.u32(9);
        assert!(rust(&e.octets()).is_err());
    }
}
