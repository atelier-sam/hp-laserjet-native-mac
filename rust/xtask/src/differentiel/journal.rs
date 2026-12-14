//! Différentiel `journal` : les lignes que `src/log.c` écrit sur `stderr`, capturées octet pour octet, contre `m12w_core::journal`.
//!
//! Entrée : `u32` op, puis selon l'op
//! - 0 ERROR, 1 WARNING, 2 INFO, 3 DEBUG : champ message (jamais de NUL : une chaîne C n'en a pas) ;
//! - 4 INFO vide : rien ; 5 PAGE : `u32` numéro, `u32` copies ;
//! - 6 STATE +, 7 STATE -, 8 `raison_valide` : champ raison (jamais de NUL).
//!
//! Sortie : `u32` retour (0 ; pour 6 et 7 : 0 ou 0xFFFFFFFF = -1 ; pour 8 : 0 ou 1), champ (les octets écrits sur `stderr`).

use super::{CorpusReel, Module, enreg};
use m12w_core::journal::{
    Niveau, ligne, ligne_etat_pose, ligne_etat_retire, ligne_info_vide, ligne_page, raison_valide,
};
use std::fs;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "journal",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const NOMS_OP: [&str; 9] = [
    "ERROR",
    "WARNING",
    "INFO",
    "DEBUG",
    "INFO vide",
    "PAGE",
    "STATE +",
    "STATE -",
    "raison_valide",
];

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let op = l.u32()?;
    let (retour, octets): (u32, Vec<u8>) = match op {
        0..=3 => {
            let m = l.champ()?;
            l.fin()?;
            refuser_nul(m)?;
            let niveau = match op {
                0 => Niveau::Erreur,
                1 => Niveau::Avertissement,
                2 => Niveau::Info,
                _ => Niveau::Debug,
            };
            (0, ligne(niveau, m))
        }
        4 => {
            l.fin()?;
            (0, ligne_info_vide())
        }
        5 => {
            let (numero, copies) = (l.u32()?, l.u32()?);
            l.fin()?;
            (0, ligne_page(numero, copies))
        }
        6 | 7 => {
            let r = l.champ()?;
            l.fin()?;
            refuser_nul(r)?;
            let l = if op == 6 {
                ligne_etat_pose(r)
            } else {
                ligne_etat_retire(r)
            };
            match l {
                Some(octets) => (0, octets),
                None => (u32::MAX, Vec::new()), // -1 : rien n'est écrit
            }
        }
        8 => {
            let r = l.champ()?;
            l.fin()?;
            refuser_nul(r)?;
            (u32::from(raison_valide(r)), Vec::new())
        }
        _ => return Err(format!("op de journal inconnue : {op}")),
    };
    let mut e = enreg::Ecrivain::default();
    e.u32(retour).champ(&octets)?;
    Ok(e.octets())
}

/// Un NUL dans un message ou une raison est hors du domaine du C : le Rust le remplace par `?`, le C coupe la chaîne. Le
/// générateur n'en tire jamais ; en voir un ici est une faute du flux, pas un écart (docs/dev/RUST-ARCHITECTURE.md, « Différences voulues »).
fn refuser_nul(b: &[u8]) -> Result<(), String> {
    if b.contains(&0) {
        Err("le champ contient un NUL : hors du domaine du C (une chaîne s'arrête au NUL)".into())
    } else {
        Ok(())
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
    match op {
        0..=3 | 6..=8 => match l.champ() {
            Ok(t) => format!("{nom} {}", super::echapper(t)),
            Err(e) => format!("{nom} (illisible : {e})"),
        },
        5 => match (l.u32(), l.u32()) {
            (Ok(n), Ok(c)) => format!("{nom} numéro {n}, copies {c}"),
            _ => format!("{nom} (illisible)"),
        },
        _ => nom.to_string(),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    match (l.u32(), l.champ()) {
        (Ok(r), Ok(t)) => format!("retour {r:#x}, écrit {}", super::echapper(t)),
        _ => "(illisible)".into(),
    }
}

/// Le corpus réel : les textes de messages que le filtre C écrit VRAIMENT, extraits des appels `m12w_log_error/warn/info/debug("…")`
/// de `src/*.c` (le gabarit tel quel, ses `%s` compris : l'aide le passe par « %s », c'est l'assainissement qui est testé), et
/// les raisons des appels `m12w_log_state_set/clear("…")`.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let dossier = racine.join("src");
    let mut chemins: Vec<_> = fs::read_dir(&dossier)
        .map_err(|e| format!("{} illisible : {e}", dossier.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "c"))
        .collect();
    chemins.sort();
    let mut sortie = Vec::new();
    for chemin in chemins {
        let texte =
            fs::read(&chemin).map_err(|e| format!("{} illisible : {e}", chemin.display()))?;
        let fichier = chemin
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        for (op, message) in super::c_litteraux::appels_journal(&texte) {
            let mut e = enreg::Ecrivain::default();
            e.u32(op);
            e.champ(&message)?;
            sortie.push((format!("{fichier} (op {op})"), e.octets()));
        }
    }
    if sortie.is_empty() {
        return Err(
            "aucun appel m12w_log_* trouvé dans src/*.c : l'extraction du corpus réel est cassée"
                .into(),
        );
    }
    Ok(sortie)
}
