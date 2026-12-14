//! Différentiel `ustatus` : l'analyseur des trames d'état que l'imprimante renvoie sur le canal retour (`src/ustatus.c`), joué sur le vrai
//! C, contre `m12w_core::ustatus`.
//!
//! Entrée (`tests/diff/diff_ustatus.c`) : un FLUX d'octets déjà DÉCOUPÉ, `u32` nombre de morceaux puis chaque morceau (un champ, la
//! longueur peut être 0). Le découpage fait partie de l'entrée : « le résultat ne dépend pas du découpage » est une propriété à
//! prouver, le générateur le tire et le Rust le rejoue tel quel.
//!
//! Sortie : pour chaque morceau, `u32` nombre d'évènements émis PENDANT ce morceau puis chacun (`u32` genre, a-un-code, code, en-ligne,
//! phase, résultat, pages — `0xFFFFFFFF` pour « absent » —, puis le jeton en champ) ; puis les trois compteurs APRÈS ce morceau
//! (trames, mal formées, lignes jetées), chacun un `u64`.
//!
//! Corpus réel : les captures de `tests/unit/retour-reel/`, chacune d'un bloc, octet par octet, par tranches de trois octets, coupée en
//! deux à chaque position, et les chronologies avec leur découpage RÉEL (une arrivée = un morceau).

use super::{CorpusReel, Module, echapper, enreg, retour_reel};
use m12w_core::ustatus::{Analyseur, Evenement};
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "ustatus",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

/// Le `pages = -1` du C (« absent »), tel que l'aide l'écrit : l'`int` lu comme `u32`.
const PAGES_ABSENT: u32 = u32::MAX;

fn evenement(e: &mut enreg::Ecrivain, ev: &Evenement) -> Result<(), String> {
    e.u32(ev.genre.numero())
        .u32(u32::from(ev.code.is_some()))
        .u32(ev.code.unwrap_or(0))
        .u32(ev.en_ligne.numero())
        .u32(ev.phase.numero())
        .u32(ev.resultat.numero())
        .u32(ev.pages.unwrap_or(PAGES_ABSENT))
        .champ(ev.jeton())?;
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let n = l.u32()?;
    let mut analyseur = Analyseur::new();
    let mut sortie = enreg::Ecrivain::default();
    for _ in 0..n {
        let morceau = l.champ()?;
        let mut evenements = enreg::Ecrivain::default();
        let mut nombre = 0_u32;
        let mut faute: Option<String> = None;
        analyseur.nourrir(morceau, &mut |ev| {
            nombre = nombre.saturating_add(1);
            if let Err(e) = evenement(&mut evenements, ev) {
                faute.get_or_insert(e);
            }
        });
        if let Some(f) = faute {
            return Err(f);
        }
        let c = analyseur.compteurs();
        sortie.u32(nombre).brut(&evenements.octets());
        sortie.u64(c.trames).u64(c.mal_formees).u64(c.lignes_jetees);
    }
    l.fin()?;
    Ok(sortie.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(n) = l.u32() else {
        return "(illisible)".into();
    };
    let mut t = format!("{n} morceau(x) :");
    let mut total = 0_usize;
    for k in 0..n.min(24) {
        match l.champ() {
            Ok(m) => {
                total = total.saturating_add(m.len());
                t.push_str(&format!(" #{k} {}", echapper(m)));
            }
            Err(e) => return format!("{t} (illisible : {e})"),
        }
    }
    if n > 24 {
        t.push_str(&format!(" … ({} autres)", n.saturating_sub(24)));
    }
    t
}

/// Lit une sortie en `decrire_sortie` : un résumé par morceau (évènements, compteurs), pas les octets.
fn decrire_sortie(sortie: &[u8]) -> String {
    fn lire(sortie: &[u8]) -> Result<String, String> {
        let mut l = enreg::Lecteur::nouveau(sortie);
        let mut t = String::new();
        let mut k = 0_u32;
        while l.fin().is_err() {
            let n = l.u32()?;
            t.push_str(&format!("[#{k}"));
            for _ in 0..n {
                let c: Vec<u32> = (0..7).map(|_| l.u32()).collect::<Result<_, _>>()?;
                let jeton = l.champ()?;
                t.push_str(&format!(
                    " ev(genre/code?/code/ligne/phase/résultat/pages {c:x?} jeton {})",
                    echapper(jeton)
                ));
            }
            t.push_str(&format!(
                " trames {} mal {} jetées {}]",
                l.u64()?,
                l.u64()?,
                l.u64()?
            ));
            k = k.saturating_add(1);
        }
        Ok(t)
    }
    lire(sortie).unwrap_or_else(|e| format!("(illisible : {e})"))
}

/// Des morceaux de `n` octets (le dernier peut être plus court).
fn par_tranches(octets: &[u8], n: usize) -> Vec<&[u8]> {
    octets.chunks(n.max(1)).collect()
}

fn flux(morceaux: &[&[u8]]) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(u32::try_from(morceaux.len()).map_err(|_| "trop de morceaux")?);
    for m in morceaux {
        e.champ(m)?;
    }
    Ok(e.octets())
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie: CorpusReel = Vec::new();
    for b in retour_reel::brutes(racine)? {
        let octets = b.octets.as_slice();
        sortie.push((format!("{} d'un bloc", b.nom), flux(&[octets])?));
        sortie.push((
            format!("{} octet par octet", b.nom),
            flux(&par_tranches(octets, 1))?,
        ));
        sortie.push((
            format!("{} par trois octets", b.nom),
            flux(&par_tranches(octets, 3))?,
        ));
        // Coupée en deux à CHAQUE position : une frontière de morceau n'est jamais dans une position privilégiée.
        for coupe in 1..octets.len() {
            let (a, c) = octets.split_at(coupe);
            sortie.push((format!("{} coupée à {coupe}", b.nom), flux(&[a, c])?));
        }
    }
    for c in retour_reel::chronologies(racine)? {
        let morceaux: Vec<&[u8]> = c.arrivees.iter().map(|(_, o)| o.as_slice()).collect();
        sortie.push((format!("{} (arrivées réelles)", c.nom), flux(&morceaux)?));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn racine() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn une_trame_d_etat_donne_un_evenement_et_ses_compteurs() -> Result<(), String> {
        let trame = b"@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c";
        let sortie = rust(&flux(&[trame])?)?;
        let mut l = enreg::Lecteur::nouveau(&sortie);
        assert_eq!(l.u32()?, 1); // un évènement
        let champs: Vec<u32> = (0..7).map(|_| l.u32()).collect::<Result<_, _>>()?;
        // genre InfoStatus (2), a un code, 41102, ligne FAUX (1), phase aucune, résultat aucun, pages absent
        assert_eq!(champs.first(), Some(&2));
        assert_eq!(champs.get(1), Some(&1));
        assert_eq!(champs.get(2), Some(&41102));
        assert_eq!(champs.get(3), Some(&1));
        assert_eq!(champs.get(6), Some(&PAGES_ABSENT));
        assert_eq!(l.champ()?, b"");
        assert_eq!((l.u64()?, l.u64()?, l.u64()?), (1, 0, 0));
        l.fin()
    }

    #[test]
    fn le_decoupage_ne_change_pas_les_octets_finaux() -> Result<(), String> {
        // Le compteur après le DERNIER morceau ne dépend pas de la façon dont le flux est coupé.
        let trame =
            b"@PJL USTATUS DEVICE\r\nCODE=10209\r\nONLINE=TRUE\r\n\x0c@PJL ECHO abc\r\n\x0c";
        let fin = |sortie: Vec<u8>| {
            sortie
                .get(sortie.len().saturating_sub(24)..)
                .map(<[u8]>::to_vec)
        };
        let entier = fin(rust(&flux(&[trame])?)?);
        let octets = fin(rust(&flux(&par_tranches(trame, 1))?)?);
        assert!(entier.is_some());
        assert_eq!(entier, octets);
        Ok(())
    }

    #[test]
    fn un_flux_mal_forme_est_une_faute_pas_un_ecart() {
        assert!(rust(&[1, 0, 0, 0, 5, 0, 0, 0, 1]).is_err()); // champ tronqué
        assert!(rust(&[0, 0, 0, 0, 9]).is_err()); // octet en trop
    }

    #[test]
    fn le_corpus_reel_couvre_chaque_position_de_coupe() -> Result<(), String> {
        let corpus = corpus_reel(&racine())?;
        let brutes = retour_reel::brutes(&racine())?;
        let attendu: usize = brutes
            .iter()
            .map(|b| b.octets.len().saturating_add(2)) // une coupe par position intérieure (n - 1) + 3 découpages
            .sum::<usize>()
            .saturating_add(3);
        assert_eq!(corpus.len(), attendu);
        assert!(corpus.iter().any(|(e, _)| e.contains("arrivées réelles")));
        Ok(())
    }

    #[test]
    fn la_description_ne_panique_pas_sur_n_importe_quoi() {
        for octets in [
            &b""[..],
            b"\x01",
            b"\xff\xff\xff\xff",
            &[2, 0, 0, 0, 3, 0, 0, 0, 1],
        ] {
            let _ = decrire_entree(octets);
            let _ = decrire_sortie(octets);
        }
    }
}
