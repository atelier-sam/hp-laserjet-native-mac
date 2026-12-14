//! Différentiel `options` : `m12w_core::options` contre la VRAIE libcups du système (`cupsParseOptions` / `cupsGetOption`), jouée
//! par `tests/diff/diff_options` (ratification D6 de `docs/dev/RUST-ARCHITECTURE.md`).
//!
//! Entrée : champ chaîne (les octets d'`argv[5]`, NUL compris : la chaîne C s'arrête au premier), `u32` nq, nq champs nom (les
//! options consultées). Sortie : `u32` n, n × (champ nom, champ valeur) dans l'ORDRE du tableau de libcups, puis nq × (`u32`
//! trouvé, champ valeur).

use super::{CorpusReel, Module, enreg};
use m12w_core::options::Options;
use std::fs;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "options",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let chaine = l.champ()?;
    let nq = l.u32()?;
    let options =
        Options::analyser(chaine).map_err(|e| format!("Options::analyser a refusé : {e:?}"))?;
    let mut e = enreg::Ecrivain::default();
    let n = u32::try_from(options.entrees().len()).map_err(|_| "trop d'options")?;
    e.u32(n);
    for entree in options.entrees() {
        e.champ(&entree.nom)?.champ(&entree.valeur)?;
    }
    for _ in 0..nq {
        let nom = l.champ()?;
        match options.valeur(nom) {
            Some(v) => e.u32(1).champ(v)?,
            None => e.u32(0).champ(b"")?,
        };
    }
    l.fin()?;
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(chaine) = l.champ() else {
        return "(illisible)".into();
    };
    let mut texte = format!("chaîne {}", super::echapper(chaine));
    if let Ok(nq) = l.u32() {
        texte.push_str(", consulte");
        for _ in 0..nq {
            match l.champ() {
                Ok(n) => {
                    texte.push(' ');
                    texte.push_str(&super::echapper(n));
                }
                Err(_) => break,
            }
        }
    }
    texte
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(n) = l.u32() else {
        return "(illisible)".into();
    };
    let mut texte = format!("{n} option(s) :");
    for _ in 0..n {
        match (l.champ(), l.champ()) {
            (Ok(nom), Ok(v)) => {
                texte.push_str(&format!(
                    " [{}={}]",
                    super::echapper(nom),
                    super::echapper(v)
                ));
            }
            _ => return format!("{texte} (illisible)"),
        }
    }
    texte.push_str(" ; consultées :");
    while let (Ok(trouve), Ok(v)) = (l.u32(), l.champ()) {
        if trouve == 1 {
            texte.push_str(&format!(" {}", super::echapper(v)));
        } else {
            texte.push_str(" (absente)");
        }
    }
    texte
}

/// Les options que le filtre consulte (`job.c`) et leurs voisines : toujours demandées sur le corpus réel.
const CONSULTEES: [&str; 8] = [
    "pjlDensity",
    "pjlJamRecovery",
    "EconoMode",
    "sides",
    "PageSize",
    "Resolution",
    "print-quality",
    "cupsPrintQuality",
];

/// Le corpus réel : les chaînes d'options du jeu d'or (`tests/golden/entrees/*/*.cmd`, deuxième champ), celles que cupsd a passées
/// au filtre HP pendant les mesures. Pour chacune : les options consultées par le filtre, plus les noms qu'elle contient.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let entrees = racine.join("tests/golden/entrees");
    let mut fichiers = Vec::new();
    for famille in
        fs::read_dir(&entrees).map_err(|e| format!("{} illisible : {e}", entrees.display()))?
    {
        let famille = famille.map_err(|e| format!("lecture de {} : {e}", entrees.display()))?;
        if !famille.path().is_dir() {
            continue;
        }
        let dossier = famille.path();
        for f in fs::read_dir(&dossier).map_err(|e| format!("{} : {e}", dossier.display()))? {
            let chemin = f
                .map_err(|e| format!("{} : {e}", dossier.display()))?
                .path();
            if chemin.extension().is_some_and(|x| x == "cmd") {
                fichiers.push(chemin);
            }
        }
    }
    fichiers.sort();
    if fichiers.is_empty() {
        return Err(format!(
            "aucun .cmd sous {} : le corpus réel des options est introuvable",
            entrees.display()
        ));
    }
    let mut vus = std::collections::BTreeSet::new();
    let mut sortie = Vec::new();
    for chemin in fichiers {
        let brut = fs::read(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
        let champs: Vec<&[u8]> = brut
            .strip_suffix(b"\n")
            .unwrap_or(&brut)
            .split(|&b| b == b'\t')
            .collect();
        let Some(options) = champs.get(1) else {
            return Err(format!("{} : pas de champ d'options", chemin.display()));
        };
        if !vus.insert(options.to_vec()) {
            continue;
        }
        let mut noms: Vec<Vec<u8>> = CONSULTEES.iter().map(|n| n.as_bytes().to_vec()).collect();
        for mot in options.split(|&b| b == b' ') {
            let nom = mot.split(|&b| b == b'=').next().unwrap_or_default();
            if !nom.is_empty() {
                noms.push(nom.to_vec());
            }
        }
        let mut e = enreg::Ecrivain::default();
        e.champ(options)?;
        e.u32(u32::try_from(noms.len()).map_err(|_| "trop de noms")?);
        for n in &noms {
            e.champ(n)?;
        }
        let etiquette = chemin
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        sortie.push((format!("jeu d'or {etiquette}"), e.octets()));
    }
    Ok(sortie)
}
