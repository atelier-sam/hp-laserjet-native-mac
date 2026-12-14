//! Le contrôle de REPRODUCTIBILITÉ : `cargo xtask differentiel <module|tous> --reproductibilite`.
//!
//! POURQUOI : le différentiel compare le Rust à la sortie du C pour une entrée que le C lui-même a tirée. Si l'ENTRÉE d'un cas
//! n'est pas la même d'une exécution à l'autre (une aide C qui lit des octets de tas jamais écrits, une horloge, un pointeur
//! imprimé), le banc rejoue des cas différents à chaque fois sans que rien ne le dise : neuf cas de `raster` (4602 à 4607 et 4611
//! à 4613) étaient dans ce cas, jusqu'à la mission P3.4, et c'est le tirage de cette mission qui l'a fait voir, par hasard.
//!
//! Le contrôle joue l'aide DEUX FOIS sur le même tirage (mêmes cas, même graine) et compare les enregistrements un à un, ENTRÉE
//! comme SORTIE : un cas dont l'une ou l'autre diffère est instable, avec son numéro, la partie qui diffère et le décalage du
//! premier octet qui n'est pas le même. Les deux passes avancent de concert (un enregistrement de chacune à tour de rôle) : rien
//! n'est gardé en mémoire. Seul le TIRAGE est rejoué (mode `paires`) : le corpus réel est un jeu d'entrées fixes du dépôt, et un oracle
//! intermittent sur ces entrées se verrait comme un écart intermittent du différentiel lui-même.
//!
//! LA SECONDE PASSE TOURNE AVEC `MallocPreScribble=1 MallocScribble=1` (libmalloc de macOS : toute mémoire neuve est remplie de
//! 0xAA, toute mémoire rendue de 0x55). POURQUOI : deux passes identiques ne voient un octet de tas non écrit que s'il a la
//! mauvaise grâce de changer d'un processus à l'autre ; mesuré sur le défaut de `diff_raster` (d'avant P3.4), trois exécutions
//! nues donnent des tirages tantôt différents (1 contre 2), tantôt identiques (1 contre 3). Avec la seconde passe « grattée »,
//! l'octet non écrit vaut 0xAA d'un côté et ce que le tas contenait de l'autre : le défaut est vu à CHAQUE fois (mesuré : les neuf
//! cas exactement, sur les trois exécutions), et un code correct ne change pas d'un octet (mesuré : 0 cas sur 20 000 après le
//! correctif). Une lecture hors du tampon sur la pile ou en mémoire statique n'est pas couverte : elle reste du ressort de
//! l'assainisseur d'adresses (`make sanitize`).
//!
//! Avec `--controle`, le contrôle est lui-même éprouvé : un octet de l'ENTRÉE de la seconde passe est retourné à un cas connu, et le
//! contrôle DOIT rougir à ce cas, sur l'entrée, au bon décalage. (La preuve contre un vrai défaut d'aide, celui de `diff_raster`
//! d'avant P3.4, se rejoue à la main : voir `docs/dev/RUST-ARCHITECTURE.md`, D15.)

use super::{Defaut, Module, Source, enreg, localiser_aide, premier_ecart, terminer};
use std::io::BufReader;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// Cas instables décrits en entier avant de ne plus que les compter.
const DECRITS: usize = 8;

/// Un cas dont les deux passes ne rendent pas les mêmes octets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instable {
    pub source: Source,
    pub cas: u64,
    /// `entrée` ou `sortie` : la partie de l'enregistrement qui diffère (l'entrée d'abord).
    pub partie: &'static str,
    /// Le premier octet qui diffère (ou la longueur du plus court).
    pub decalage: usize,
    /// Les longueurs des deux passes.
    pub longueurs: (usize, usize),
}

impl Instable {
    /// Le texte d'un cas instable.
    pub fn rapport(&self, module: &str, graine: u64) -> String {
        let origine = match self.source {
            Source::Tirage => format!("tirage, graine {graine}"),
            Source::Reel => "corpus réel".to_string(),
        };
        format!(
            "INSTABLE {module} : cas {} ({origine}) : la partie « {} » diffère d'une passe à l'autre, premier octet différent au décalage {} (longueurs {} et {})",
            self.cas, self.partie, self.decalage, self.longueurs.0, self.longueurs.1
        )
    }
}

#[derive(Debug, Default)]
pub struct Bilan {
    pub cas_tirage: u64,
    pub instables: u64,
    pub premiers: Vec<Instable>,
}

impl Bilan {
    fn noter(&mut self, i: Instable) {
        self.instables = self.instables.saturating_add(1);
        if self.premiers.len() < DECRITS {
            self.premiers.push(i);
        }
    }
}

/// Compare une partie (entrée ou sortie) des deux passes ; enregistre l'instabilité s'il y en a une. Vrai si elles diffèrent.
fn comparer_partie(
    bilan: &mut Bilan,
    source: Source,
    cas: u64,
    partie: &'static str,
    a: &[u8],
    b: &[u8],
) -> bool {
    let Some(decalage) = premier_ecart(a, b) else {
        return false;
    };
    bilan.noter(Instable {
        source,
        cas,
        partie,
        decalage,
        longueurs: (a.len(), b.len()),
    });
    true
}

/// Compare un enregistrement (entrée, sortie) des deux passes. Un cas n'est compté qu'UNE fois : si l'entrée diffère, la sortie
/// n'est pas regardée (elle diffère forcément pour une raison de plus, et le rapport dirait deux fois la même chose).
fn comparer_paire(
    bilan: &mut Bilan,
    source: Source,
    cas: u64,
    a: (&[u8], &[u8]),
    b: (&[u8], &[u8]),
) {
    if !comparer_partie(bilan, source, cas, "entrée", a.0, b.0) {
        comparer_partie(bilan, source, cas, "sortie", a.1, b.1);
    }
}

/// Lance l'aide ; `gratte` : avec la mémoire neuve et rendue remplie d'un motif (la seconde passe).
fn lancer(
    racine: &Path,
    aide: &Path,
    args: &[&str],
    gratte: bool,
    entree: Stdio,
) -> Result<Child, String> {
    let mut commande = Command::new(aide);
    commande.args(args).current_dir(racine);
    if gratte {
        commande
            .env("MallocPreScribble", "1")
            .env("MallocScribble", "1");
    }
    commande
        .stdin(entree)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))
}

fn lancer_paires(
    racine: &Path,
    aide: &Path,
    cas: u64,
    graine: u64,
    gratte: bool,
) -> Result<Child, String> {
    lancer(
        racine,
        aide,
        &["paires", &cas.to_string(), &graine.to_string(), "0"],
        gratte,
        Stdio::null(),
    )
}

/// Joue l'aide du module deux fois sur le même tirage (la seconde « grattée », voir l'en-tête du module) et compare. `injection` : un défaut posé sur l'ENTRÉE de la seconde passe au
/// cas donné (le contrôle positif du contrôle).
pub fn jouer(
    racine: &Path,
    m: &Module,
    cas: u64,
    graine: u64,
    injection: Option<(u64, Defaut)>,
) -> Result<Bilan, String> {
    let aide = localiser_aide(racine, m)?;
    let mut bilan = Bilan::default();
    let mut a = lancer_paires(racine, &aide, cas, graine, false)?;
    let mut b = match lancer_paires(racine, &aide, cas, graine, true) {
        Ok(b) => b,
        Err(e) => {
            let _ = terminer(a, true, m.nom);
            return Err(e);
        }
    };
    let (Some(sa), Some(sb)) = (a.stdout.take(), b.stdout.take()) else {
        let _ = terminer(a, true, m.nom);
        let _ = terminer(b, true, m.nom);
        return Err("sortie de l'aide introuvable".into());
    };
    let mut fa = BufReader::with_capacity(1 << 20, sa);
    let mut fb = BufReader::with_capacity(1 << 20, sb);
    let resultat = (|| {
        for k in 0..cas {
            let manque = |passe: &str| {
                format!(
                    "{} : le flux de la passe {passe} s'arrête au cas {k} sur {cas}",
                    m.nom
                )
            };
            let ea = enreg::lire(&mut fa)?.ok_or_else(|| manque("A"))?;
            let sa = enreg::lire(&mut fa)?.ok_or_else(|| manque("A"))?;
            let mut eb = enreg::lire(&mut fb)?.ok_or_else(|| manque("B"))?;
            let sb = enreg::lire(&mut fb)?.ok_or_else(|| manque("B"))?;
            if let Some((cible, defaut)) = injection
                && cible == k
            {
                defaut.appliquer(&mut eb);
            }
            comparer_paire(&mut bilan, Source::Tirage, k, (&ea, &sa), (&eb, &sb));
            bilan.cas_tirage = bilan.cas_tirage.saturating_add(1);
        }
        if enreg::lire(&mut fa)?.is_some() || enreg::lire(&mut fb)?.is_some() {
            return Err(format!("{} : une passe a écrit plus de {cas} cas", m.nom));
        }
        Ok(())
    })();
    let fin_a = terminer(a, resultat.is_err(), m.nom);
    let fin_b = terminer(b, resultat.is_err(), m.nom);
    resultat?;
    fin_a?;
    fin_b?;

    Ok(bilan)
}

/// Les constats qui manquent pour que `bilan` soit exactement la trace de l'injection (vide = le contrôle sait rougir).
pub fn verifier_controle(
    m: &Module,
    cas_injecte: u64,
    defaut: Defaut,
    bilan: &Bilan,
) -> Vec<String> {
    let mut manques = Vec::new();
    if bilan.instables != 1 {
        manques.push(format!(
            "{} : 1 altération injectée, {} cas instable(s) vu(s)",
            m.nom, bilan.instables
        ));
    }
    match bilan
        .premiers
        .iter()
        .find(|i| i.source == Source::Tirage && i.cas == cas_injecte)
    {
        None => manques.push(format!(
            "{} : l'altération au cas {cas_injecte} n'a PAS été vue",
            m.nom
        )),
        Some(i) => {
            if i.partie != "entrée" {
                manques.push(format!(
                    "{} : cas {cas_injecte} : la partie annoncée est {:?}, attendu \"entrée\"",
                    m.nom, i.partie
                ));
            }
            let attendu = defaut.decalage_attendu(i.longueurs.0);
            if i.decalage != attendu {
                manques.push(format!(
                    "{} : cas {cas_injecte} : écart annoncé au décalage {}, attendu {attendu}",
                    m.nom, i.decalage
                ));
            }
        }
    }
    manques
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deux_passes_identiques_ne_font_aucun_instable() {
        let mut b = Bilan::default();
        comparer_paire(&mut b, Source::Tirage, 0, (b"abc", b"x"), (b"abc", b"x"));
        assert_eq!(b.instables, 0);
    }

    #[test]
    fn une_entree_qui_change_est_vue_au_bon_decalage_et_une_seule_fois() {
        let mut b = Bilan::default();
        // l'entrée ET la sortie diffèrent : un seul constat, sur l'entrée
        comparer_paire(
            &mut b,
            Source::Tirage,
            7,
            (b"abcd", b"xy"),
            (b"abXd", b"xz"),
        );
        assert_eq!(b.instables, 1);
        assert_eq!(
            b.premiers.first(),
            Some(&Instable {
                source: Source::Tirage,
                cas: 7,
                partie: "entrée",
                decalage: 2,
                longueurs: (4, 4)
            })
        );
    }

    #[test]
    fn une_sortie_qui_change_est_vue_et_une_longueur_differente_aussi() {
        let mut b = Bilan::default();
        comparer_paire(&mut b, Source::Tirage, 1, (b"a", b"xyz"), (b"a", b"xy"));
        assert_eq!(
            b.premiers
                .first()
                .map(|i| (i.partie, i.decalage, i.longueurs)),
            Some(("sortie", 2, (3, 2)))
        );
    }

    #[test]
    fn le_rapport_dit_le_cas_la_partie_et_le_decalage() {
        let i = Instable {
            source: Source::Tirage,
            cas: 4602,
            partie: "entrée",
            decalage: 3913,
            longueurs: (3913, 3913),
        };
        let r = i.rapport("raster", 1);
        for morceau in [
            "INSTABLE raster",
            "cas 4602",
            "graine 1",
            "entrée",
            "décalage 3913",
        ] {
            assert!(r.contains(morceau), "{morceau:?} absent de {r}");
        }
    }

    #[test]
    fn le_controle_exige_le_bon_cas_la_bonne_partie_et_le_bon_decalage() {
        let m = Module {
            nom: "essai",
            rust: |e| Ok(e.to_vec()),
            decrire_entree: |e| super::super::echapper(e),
            decrire_sortie: |e| super::super::echapper(e),
            corpus_reel: |_| Ok(Vec::new()),
        };
        // un banc qui a vu l'altération injectée (octet du milieu d'une entrée de 6 octets)
        let mut ok = Bilan::default();
        comparer_paire(
            &mut ok,
            Source::Tirage,
            5,
            (b"abcdef", b"x"),
            (b"abcXef", b"x"),
        );
        assert!(verifier_controle(&m, 5, Defaut::Octet, &ok).is_empty());
        // un banc aveugle
        let aveugle = Bilan::default();
        let manques = verifier_controle(&m, 5, Defaut::Octet, &aveugle);
        assert!(
            manques.iter().any(|x| x.contains("PAS été vue")),
            "{manques:?}"
        );
        // un banc qui voit un autre cas, ou une autre partie
        let mut faux = Bilan::default();
        comparer_paire(
            &mut faux,
            Source::Tirage,
            6,
            (b"abcdef", b"x"),
            (b"abcXef", b"x"),
        );
        assert!(!verifier_controle(&m, 5, Defaut::Octet, &faux).is_empty());
        let mut sortie = Bilan::default();
        comparer_paire(
            &mut sortie,
            Source::Tirage,
            5,
            (b"abcdef", b"x"),
            (b"abcdef", b"y"),
        );
        assert!(
            verifier_controle(&m, 5, Defaut::Octet, &sortie)
                .iter()
                .any(|x| x.contains("la partie annoncée")),
            "{:?}",
            verifier_controle(&m, 5, Defaut::Octet, &sortie)
        );
    }
}
