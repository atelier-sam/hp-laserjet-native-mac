//! Différentiel `job` : `m12w_job_make` du vrai C (`src/job.c`, avec le vrai lecteur de PPD et la vraie libcups pour les options),
//! contre `m12w_core::travail::creer` et `m12w_core::ppd::analyser`.
//!
//! Entrée (`tests/diff/diff_job.c`) : champ texte du PPD, champ titre, champ options (le titre et les options sont des chaînes C : le
//! premier NUL les termine). Le PPD est un PARAMÈTRE du cas.
//!
//! Sortie : `u32` code du lecteur de PPD ; s'il vaut 0 : `u32` code du travail, champ journal (les lignes `WARNING:` et `ERROR:` exactes
//! que le filtre aurait écrites sur stderr) et, si le travail est accepté : champ titre assaini, champ des réglages PJL, `u32` econo,
//! `u32` duplex manuel.
//!
//! Corpus réel : chaque cas du jeu d'or (son titre et ses options, `sides=`, `EconoMode`, `pjl*`) contre chaque PPD du dépôt et celui
//! de la file HP de la machine.

use super::{CorpusReel, Module, echapper, enreg, reel};
use m12w_core::erreurs::Erreur;
use m12w_core::ppd;
use m12w_core::travail;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "job",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

fn code<T>(r: &Result<T, Erreur>) -> u32 {
    r.as_ref().map_or_else(|e| u32::from(e.code()), |_| 0)
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (texte, titre, options) = (l.champ()?, l.champ()?, l.champ()?);
    l.fin()?;
    let mut e = enreg::Ecrivain::default();
    let p = match ppd::analyser(texte) {
        Ok(p) => p,
        Err(err) => {
            e.u32(u32::from(err.code()));
            return Ok(e.octets());
        }
    };
    e.u32(0);
    let mut journal: Vec<u8> = Vec::new();
    let r = travail::creer(titre, options, &p, &mut |ligne| {
        journal.extend_from_slice(ligne);
    });
    e.u32(code(&r)).champ(&journal)?;
    if let Ok(t) = r {
        e.champ(&t.titre)?
            .champ(&t.reglages_pjl)?
            .u32(u32::from(t.econo))
            .u32(u32::from(t.duplex_manuel));
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match (l.champ(), l.champ(), l.champ()) {
        (Ok(ppd), Ok(titre), Ok(options)) => format!(
            "PPD de {} octets, titre {}, options {}",
            ppd.len(),
            echapper(titre),
            echapper(options)
        ),
        _ => "(illisible)".into(),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(ppd) = l.u32() else {
        return "(illisible)".into();
    };
    if ppd != 0 {
        return format!("PPD refusé (code {ppd})");
    }
    let (Ok(travail), Ok(journal)) = (l.u32(), l.champ()) else {
        return "(illisible)".into();
    };
    let mut t = format!("travail code {travail}, journal {}", echapper(journal));
    if travail == 0 {
        match (l.champ(), l.champ(), l.u32(), l.u32()) {
            (Ok(titre), Ok(pjl), Ok(econo), Ok(duplex)) => {
                t.push_str(&format!(
                    ", titre {}, réglages {}, econo {econo}, duplex manuel {duplex}",
                    echapper(titre),
                    echapper(pjl)
                ));
            }
            _ => t.push_str(", (corps illisible)"),
        }
    }
    t
}

/// Chaque cas du jeu d'or contre chaque PPD réel.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let ppds = reel::ppds(racine, "job")?;
    let mut sortie = Vec::new();
    for c in reel::cas_or(racine)? {
        for (etiquette_ppd, texte) in &ppds {
            let mut e = enreg::Ecrivain::default();
            e.champ(texte)?.champ(&c.titre)?.champ(&c.options)?;
            sortie.push((
                format!("{} avec {etiquette_ppd}", c.etiquette()),
                e.octets(),
            ));
        }
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PPD: &[u8] = b"*PPD-Adobe: \"4.3\"\n\
*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n\
*DefaultpjlDensity: 3\n*pjlDensity 1/1: \"\"\n*pjlDensity 3/3: \"\"\n";

    fn entree(ppd: &[u8], titre: &[u8], options: &[u8]) -> Result<Vec<u8>, String> {
        let mut e = enreg::Ecrivain::default();
        e.champ(ppd)?.champ(titre)?.champ(options)?;
        Ok(e.octets())
    }

    #[test]
    fn un_travail_accepte_porte_titre_reglages_et_drapeaux() -> Result<(), String> {
        let s = rust(&entree(
            PPD,
            b"t\r\nx",
            b"pjlDensity=1 EconoMode sides=two-sided-long-edge",
        )?)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!((l.u32()?, l.u32()?), (0, 0));
        assert_eq!(l.champ()?, b"");
        assert_eq!(l.champ()?, b"t  x");
        assert_eq!(l.champ()?, b"@PJL SET DENSITY = 1\r\n");
        assert_eq!((l.u32()?, l.u32()?), (1, 1));
        l.fin()
    }

    #[test]
    fn un_ppd_refuse_s_arrete_au_premier_code() -> Result<(), String> {
        // Deux gabarits pour la même option : le lecteur refuse (`Ppd`), et son code est le SEUL champ de la sortie (ni travail ni
        // journal : le C ne crée pas de travail sur un PPD qu'il a refusé).
        let s = rust(&entree(
            b"*cupsPJL a: \"x\"\n*cupsPJL a: \"y\"\n",
            b"t",
            b"",
        )?)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.u32()?, u32::from(Erreur::Ppd.code()));
        l.fin()?;
        assert_eq!(decrire_sortie(&s), "PPD refusé (code 6)");
        Ok(())
    }

    #[test]
    fn une_valeur_inconnue_est_un_avertissement_dans_le_journal() -> Result<(), String> {
        let s = rust(&entree(PPD, b"", b"pjlDensity=9")?)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!((l.u32()?, l.u32()?), (0, 0));
        assert_eq!(
            l.champ()?,
            "WARNING: pjlDensity: valeur « 9 » inconnue du PPD, choix par défaut « 3 »\n"
                .as_bytes()
        );
        Ok(())
    }

    #[test]
    fn la_description_de_la_sortie_nomme_les_champs() -> Result<(), String> {
        let s = rust(&entree(PPD, b"t", b"")?)?;
        let d = decrire_sortie(&s);
        assert!(d.contains("travail code 0"), "{d}");
        assert!(d.contains("duplex manuel 0"), "{d}");
        assert!(decrire_entree(&entree(PPD, b"t", b"o")?).contains("options \"o\""));
        Ok(())
    }
}
