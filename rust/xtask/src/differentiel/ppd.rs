//! Différentiel `ppd` : `m12w_core::ppd` contre `m12w_ppd_parse` / `m12w_ppd_load` / `m12w_ppd_find_choice` du vrai C (`src/ppdmin.c`).
//!
//! Entrée : `u32` op, puis 0 PARSE : champ texte (octets quelconques), `u32` nq, nq × (`u32` option, champ valeur) ; 1 LOAD :
//! champ chemin (relatif à la racine du dépôt, où l'aide et ce programme se placent tous deux).
//! Sortie : `u32` code (`m12w_err`) ; si 0 : `u32` npjl, par option champ nom, champ gabarit, champ défaut, `u32` nchoix, champs
//! choix ; puis (op PARSE seulement, et SEULEMENT si npjl > 0) une réponse par requête : `u32` trouvé, champ choix rendu. L'option
//! visée par une requête est `option % npjl`. Sur un refus, le contenu partiel du C n'est pas lu : `main.c` abandonne le travail.

use super::{CorpusReel, Module, enreg};
use m12w_core::ppd::{Ppd, analyser, charger};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "ppd",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

fn ecrire_ppd(e: &mut enreg::Ecrivain, ppd: &Ppd) -> Result<(), String> {
    e.u32(u32::try_from(ppd.pjl.len()).map_err(|_| "trop d'options")?);
    for o in &ppd.pjl {
        e.champ(o.nom.as_bytes())?
            .champ(&o.gabarit)?
            .champ(o.defaut.as_bytes())?;
        e.u32(u32::try_from(o.choix.len()).map_err(|_| "trop de choix")?);
        for c in &o.choix {
            e.champ(c.as_bytes())?;
        }
    }
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let op = l.u32()?;
    let mut e = enreg::Ecrivain::default();
    match op {
        0 => {
            let texte = l.champ()?;
            let nq = l.u32()?;
            let resultat = analyser(texte);
            match &resultat {
                Ok(ppd) => {
                    e.u32(0);
                    ecrire_ppd(&mut e, ppd)?;
                }
                Err(code) => {
                    e.u32(u32::from(code.code()));
                }
            }
            for _ in 0..nq {
                let which = l.u32()?;
                let valeur = l.champ()?;
                if let Ok(ppd) = &resultat
                    && !ppd.pjl.is_empty()
                {
                    let i = usize::try_from(which).map_err(|_| "option hors limites")?;
                    let i = i.checked_rem(ppd.pjl.len()).ok_or("modulo par zéro")?;
                    let option = ppd.pjl.get(i).ok_or("option introuvable")?;
                    match option.trouver_choix(valeur) {
                        Some(c) => e.u32(1).champ(c.as_bytes())?,
                        None => e.u32(0).champ(b"")?,
                    };
                }
            }
            l.fin()?;
        }
        1 => {
            let chemin = l.champ()?;
            l.fin()?;
            if chemin.contains(&0) {
                return Err("chemin avec un NUL : hors du domaine du C".into());
            }
            match charger(Path::new(OsStr::from_bytes(chemin))) {
                Ok(ppd) => {
                    e.u32(0);
                    ecrire_ppd(&mut e, &ppd)?;
                }
                Err(code) => {
                    e.u32(u32::from(code.code()));
                }
            }
        }
        _ => return Err(format!("op de ppd inconnue : {op}")),
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match l.u32() {
        Ok(0) => match l.champ() {
            Ok(t) => format!("PARSE {}", super::echapper(t)),
            Err(e) => format!("PARSE (illisible : {e})"),
        },
        Ok(1) => match l.champ() {
            Ok(t) => format!("LOAD {}", super::echapper(t)),
            Err(e) => format!("LOAD (illisible : {e})"),
        },
        _ => "(illisible)".into(),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(code) = l.u32() else {
        return "(illisible)".into();
    };
    if code != 0 {
        return format!("code {code}");
    }
    let Ok(n) = l.u32() else {
        return "code 0 (illisible)".into();
    };
    let mut texte = format!("code 0, {n} option(s) :");
    for _ in 0..n {
        let (Ok(nom), Ok(gab), Ok(def), Ok(nch)) = (l.champ(), l.champ(), l.champ(), l.u32())
        else {
            return format!("{texte} (illisible)");
        };
        texte.push_str(&format!(
            " [{} gabarit {} défaut {} choix",
            super::echapper(nom),
            super::echapper(gab),
            super::echapper(def)
        ));
        for _ in 0..nch {
            match l.champ() {
                Ok(c) => {
                    texte.push(' ');
                    texte.push_str(&super::echapper(c));
                }
                Err(_) => return format!("{texte} (illisible)"),
            }
        }
        texte.push(']');
    }
    texte
}

/// Les requêtes jouées sur chaque texte du corpus réel : le choix d'un défaut, d'une autre casse, d'un absent, du vide.
const REQUETES: [(u32, &str); 5] = [(0, "3"), (0, "6"), (1, "TRUE"), (1, "false"), (0, "")];

fn enregistrement_parse(texte: &[u8]) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(0).champ(texte)?;
    e.u32(u32::try_from(REQUETES.len()).map_err(|_| "trop de requêtes")?);
    for (option, valeur) in REQUETES {
        e.u32(option).champ(valeur.as_bytes())?;
    }
    Ok(e.octets())
}

/// Le corpus réel : les PPD du dépôt (`packaging/m12w-natif.ppd`, `tests/fixtures/m12w-min.ppd`) ET tous leurs préfixes à l'octet
/// (le fichier coupé n'importe où : un PPD tronqué par une copie interrompue), puis le PPD de la file HP de cette machine s'il y est.
/// Ce dernier est une source réelle par nature absente ailleurs : son absence est DITE, pas passée sous silence.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    for relatif in ["packaging/m12w-natif.ppd", "tests/fixtures/m12w-min.ppd"] {
        let octets = fs::read(racine.join(relatif)).map_err(|e| format!("{relatif} : {e}"))?;
        for n in 0..=octets.len() {
            let Some(prefixe) = octets.get(..n) else {
                continue;
            };
            sortie.push((
                format!("{relatif} (préfixe de {n} octets)"),
                enregistrement_parse(prefixe)?,
            ));
        }
    }
    let systeme = Path::new("/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd");
    match fs::read(systeme) {
        Ok(octets) => {
            // Le PPD de HP fait ~70 Ko : tous les octets feraient 2 Go de flux ; on coupe à chaque fin de ligne et un octet de part et d'autre.
            let mut coupes = vec![0_usize, octets.len()];
            for (i, &b) in octets.iter().enumerate() {
                if b == b'\n' || b == b'\r' {
                    coupes.extend([i, i.saturating_add(1), i.saturating_add(2)]);
                }
            }
            coupes.sort_unstable();
            coupes.dedup();
            for n in coupes {
                if let Some(prefixe) = octets.get(..n) {
                    sortie.push((
                        format!("PPD HP de la machine (préfixe de {n} octets)"),
                        enregistrement_parse(prefixe)?,
                    ));
                }
            }
        }
        Err(e) => eprintln!(
            "differentiel ppd : {} absent ou illisible ({e}) : ce corpus réel n'est pas joué sur cette machine",
            systeme.display()
        ),
    }
    Ok(sortie)
}
