//! Garde de DÉRIVE des tables de lints (ratification D14 de `docs/dev/RUST-ARCHITECTURE.md`), un contrôle de `cargo xtask verifier`.
//!
//! POURQUOI. `m12w-core`, `rastertom12w` (le binaire livré) et `xtask` reprennent la barre commune de l'espace de travail (`[lints] workspace = true`). `m12w-sys`
//! ne peut pas : il a besoin de `unsafe_code = "deny"` (au lieu de `forbid`, que rien ne lève) et d'un lint de plus,
//! `undocumented_unsafe_blocks`, et cargo ne sait pas combiner `workspace = true` avec un niveau changé. Il porte donc SA table,
//! copiée de l'espace de travail. Une copie dérive : le jour où l'espace de travail durcit un lint (`unwrap_used`…), `m12w-sys`
//! garderait l'ancien niveau sans que rien ne le dise, et c'est justement le crate qui a de l'`unsafe`.
//!
//! LA RÈGLE, lue dans les `Cargo.toml` comme du texte (aucune crate TOML : D5) :
//! - `m12w-core`, `rastertom12w` et `xtask` : `[lints]` contient `workspace = true` ;
//! - `m12w-sys` : PAS de `workspace = true` ; `[lints.rust]` est celui de l'espace de travail avec `unsafe_code = "deny"` ;
//!   `[lints.clippy]` est celui de l'espace de travail plus `undocumented_unsafe_blocks = "deny"`, rien d'autre ni de moins.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const WORKSPACE: &str = "rust/Cargo.toml";
const COEUR: &str = "rust/m12w-core/Cargo.toml";
const XTASK: &str = "rust/xtask/Cargo.toml";
const BINAIRE: &str = "rust/rastertom12w/Cargo.toml";
const SYS: &str = "rust/m12w-sys/Cargo.toml";

/// Le lint de plus et le lint changé de niveau de `m12w-sys` : les deux seules différences voulues.
const LINT_UNSAFE: &str = "unsafe_code";
const NIVEAU_SYS_UNSAFE: &str = "deny";
const LINT_AJOUTE: (&str, &str) = ("undocumented_unsafe_blocks", "deny");

/// Retire un commentaire de fin de ligne (`# …`) hors des guillemets.
fn sans_commentaire(ligne: &str) -> &str {
    let mut dans_chaine = false;
    for (i, c) in ligne.char_indices() {
        match c {
            '"' => dans_chaine = !dans_chaine,
            '#' if !dans_chaine => return ligne.get(..i).unwrap_or(ligne),
            _ => {}
        }
    }
    ligne
}

/// Les `clé = valeur` de la section `[nom]`, valeurs sans leurs guillemets. `None` si la section n'existe pas.
fn section(texte: &str, nom: &str) -> Option<BTreeMap<String, String>> {
    let mut courante = String::new();
    let mut trouvee = false;
    let mut table = BTreeMap::new();
    for brute in texte.lines() {
        let ligne = sans_commentaire(brute).trim();
        if ligne.is_empty() {
            continue;
        }
        if let Some(titre) = ligne.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            courante = titre.trim().to_string();
            if courante == nom {
                trouvee = true;
            }
        } else if courante == nom
            && let Some((cle, valeur)) = ligne.split_once('=')
        {
            table.insert(
                cle.trim().to_string(),
                valeur.trim().trim_matches('"').to_string(),
            );
        }
    }
    trouvee.then_some(table)
}

fn utilise_la_table_commune(texte: &str) -> bool {
    section(texte, "lints").is_some_and(|t| t.get("workspace").map(String::as_str) == Some("true"))
}

/// Les écarts entre la table `attendue` et la table `trouvee` de `[nom]` dans `fichier`.
fn comparer(
    fichier: &str,
    nom: &str,
    attendue: &BTreeMap<String, String>,
    trouvee: Option<&BTreeMap<String, String>>,
    constats: &mut Vec<String>,
) {
    let Some(trouvee) = trouvee else {
        constats.push(format!(
            "{fichier} : la section [{nom}] manque (m12w-sys porte sa propre table, D14)"
        ));
        return;
    };
    for (lint, niveau) in attendue {
        match trouvee.get(lint) {
            None => constats.push(format!(
                "{fichier} [{nom}] : `{lint}` manque (attendu : \"{niveau}\")"
            )),
            Some(v) if v != niveau => constats.push(format!(
                "{fichier} [{nom}] : `{lint}` = \"{v}\", attendu \"{niveau}\""
            )),
            Some(_) => {}
        }
    }
    for lint in trouvee.keys().filter(|l| !attendue.contains_key(*l)) {
        constats.push(format!(
            "{fichier} [{nom}] : `{lint}` n'est pas dans la table de l'espace de travail (les seules différences voulues : {LINT_UNSAFE} = \"{NIVEAU_SYS_UNSAFE}\" et {} = \"{}\")",
            LINT_AJOUTE.0, LINT_AJOUTE.1
        ));
    }
}

/// Tous les contrôles sur des textes déjà lus. Vide = conforme.
pub fn controler_textes(
    workspace: &str,
    coeur: &str,
    xtask: &str,
    binaire: &str,
    sys: &str,
) -> Vec<String> {
    let mut constats = Vec::new();
    for (fichier, texte) in [(COEUR, coeur), (XTASK, xtask), (BINAIRE, binaire)] {
        if !utilise_la_table_commune(texte) {
            constats.push(format!(
                "{fichier} : `[lints] workspace = true` manque : la barre commune ne s'applique plus à ce crate"
            ));
        }
    }
    let (Some(w_rust), Some(w_clippy)) = (
        section(workspace, "workspace.lints.rust"),
        section(workspace, "workspace.lints.clippy"),
    ) else {
        constats.push(format!(
            "{WORKSPACE} : [workspace.lints.rust] ou [workspace.lints.clippy] manque"
        ));
        return constats;
    };
    if utilise_la_table_commune(sys) {
        constats.push(format!(
            "{SYS} : `[lints] workspace = true` est interdit : m12w-sys porte sa propre table (unsafe_code = \"deny\", D14)"
        ));
    }
    // [lints.rust] = celui de l'espace de travail, `unsafe_code` à deny.
    let mut attendu_rust = w_rust;
    attendu_rust.insert(LINT_UNSAFE.to_string(), NIVEAU_SYS_UNSAFE.to_string());
    comparer(
        SYS,
        "lints.rust",
        &attendu_rust,
        section(sys, "lints.rust").as_ref(),
        &mut constats,
    );
    // [lints.clippy] = celui de l'espace de travail, plus `undocumented_unsafe_blocks`.
    let mut attendu_clippy = w_clippy;
    attendu_clippy.insert(LINT_AJOUTE.0.to_string(), LINT_AJOUTE.1.to_string());
    comparer(
        SYS,
        "lints.clippy",
        &attendu_clippy,
        section(sys, "lints.clippy").as_ref(),
        &mut constats,
    );
    constats
}

/// Les contrôles sur le dépôt de `racine`.
pub fn controler(racine: &Path) -> Vec<String> {
    let mut manques = Vec::new();
    let mut lire = |relatif: &str| -> String {
        fs::read_to_string(racine.join(relatif)).unwrap_or_else(|e| {
            manques.push(format!("{relatif} illisible : {e}"));
            String::new()
        })
    };
    let (w, c, x, b, s) = (
        lire(WORKSPACE),
        lire(COEUR),
        lire(XTASK),
        lire(BINAIRE),
        lire(SYS),
    );
    if manques.is_empty() {
        controler_textes(&w, &c, &x, &b, &s)
    } else {
        manques
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKSPACE_TXT: &str = include_str!("../../Cargo.toml");
    const COEUR_TXT: &str = include_str!("../../m12w-core/Cargo.toml");
    const XTASK_TXT: &str = include_str!("../../xtask/Cargo.toml");
    const SYS_TXT: &str = include_str!("../../m12w-sys/Cargo.toml");
    const BINAIRE_TXT: &str = include_str!("../../rastertom12w/Cargo.toml");

    fn constats_avec_sys(sys: &str) -> Vec<String> {
        controler_textes(WORKSPACE_TXT, COEUR_TXT, XTASK_TXT, BINAIRE_TXT, sys)
    }

    #[test]
    fn le_depot_tel_quel_est_conforme() {
        assert_eq!(
            controler_textes(WORKSPACE_TXT, COEUR_TXT, XTASK_TXT, BINAIRE_TXT, SYS_TXT),
            Vec::<String>::new()
        );
    }

    #[test]
    fn la_section_se_lit_sans_commentaires_ni_guillemets() {
        let t = "[a]\nx = \"1\" # note\n# y = \"2\"\n[b]\nz = \"3\"\n[a.c]\nw = 4\n";
        let a = section(t, "a");
        assert_eq!(a.as_ref().map(BTreeMap::len), Some(1));
        assert_eq!(a.and_then(|m| m.get("x").cloned()).as_deref(), Some("1"));
        assert_eq!(
            section(t, "a.c")
                .and_then(|m| m.get("w").cloned())
                .as_deref(),
            Some("4")
        );
        assert!(section(t, "absente").is_none());
        // un `#` dans une chaîne n'est pas un commentaire
        let u = "[s]\nk = \"a#b\"\n";
        assert_eq!(
            section(u, "s").and_then(|m| m.get("k").cloned()).as_deref(),
            Some("a#b")
        );
    }

    #[test]
    fn un_lint_retire_de_la_table_de_sys_est_nomme() {
        let mutant = SYS_TXT.replace("unwrap_used = \"deny\"\n", "");
        assert_ne!(mutant, SYS_TXT);
        let c = constats_avec_sys(&mutant);
        assert_eq!(c.len(), 1, "{c:?}");
        assert!(
            c.iter().any(|l| l.contains("`unwrap_used` manque")),
            "{c:?}"
        );
    }

    #[test]
    fn un_niveau_assoupli_est_nomme() {
        let mutant = SYS_TXT.replace("indexing_slicing = \"deny\"", "indexing_slicing = \"warn\"");
        let c = constats_avec_sys(&mutant);
        assert!(
            c.iter()
                .any(|l| l.contains("`indexing_slicing` = \"warn\", attendu \"deny\"")),
            "{c:?}"
        );
    }

    #[test]
    fn unsafe_code_forbid_ou_allow_dans_la_table_de_sys_est_refuse() {
        for niveau in ["forbid", "warn", "allow"] {
            let mutant = SYS_TXT.replace(
                "unsafe_code = \"deny\"",
                &format!("unsafe_code = \"{niveau}\""),
            );
            let c = constats_avec_sys(&mutant);
            assert!(
                c.iter()
                    .any(|l| l.contains(&format!("`unsafe_code` = \"{niveau}\""))),
                "{niveau} : {c:?}"
            );
        }
    }

    #[test]
    fn le_lint_sur_les_blocs_unsafe_ne_peut_pas_manquer() {
        let mutant = SYS_TXT.replace("undocumented_unsafe_blocks = \"deny\"\n", "");
        let c = constats_avec_sys(&mutant);
        assert!(
            c.iter()
                .any(|l| l.contains("`undocumented_unsafe_blocks` manque")),
            "{c:?}"
        );
    }

    #[test]
    fn un_lint_en_trop_dans_sys_ou_un_lint_de_plus_dans_l_espace_de_travail_est_vu() {
        let en_trop = SYS_TXT.replace(
            "as_conversions = \"deny\"\n",
            "as_conversions = \"deny\"\ndbg_macro = \"deny\"\n",
        );
        assert!(
            constats_avec_sys(&en_trop)
                .iter()
                .any(|l| l.contains("`dbg_macro` n'est pas dans la table")),
        );
        // L'espace de travail durcit un lint : sys doit suivre.
        let w = WORKSPACE_TXT.replace(
            "as_conversions = \"deny\"\n",
            "as_conversions = \"deny\"\ndbg_macro = \"deny\"\n",
        );
        let c = controler_textes(&w, COEUR_TXT, XTASK_TXT, BINAIRE_TXT, SYS_TXT);
        assert!(c.iter().any(|l| l.contains("`dbg_macro` manque")), "{c:?}");
    }

    #[test]
    fn sys_ne_peut_pas_reprendre_la_table_commune_et_core_doit_la_reprendre() {
        let commun = SYS_TXT.replace("[lints.rust]", "[lints]\nworkspace = true\n\n[lints.rust]");
        assert!(
            constats_avec_sys(&commun)
                .iter()
                .any(|l| l.contains("`[lints] workspace = true` est interdit")),
        );
        let sans = COEUR_TXT.replace("workspace = true", "");
        let c = controler_textes(WORKSPACE_TXT, &sans, XTASK_TXT, BINAIRE_TXT, SYS_TXT);
        assert!(
            c.iter()
                .any(|l| l.contains("m12w-core/Cargo.toml : `[lints] workspace = true` manque")),
            "{c:?}"
        );
    }
    /// Le binaire livré reprend la barre commune : sans `workspace = true`, il perdrait `forbid(unsafe_code)` et les lints d'arithmétique.
    #[test]
    fn le_binaire_livre_doit_reprendre_la_table_commune() {
        let sans = BINAIRE_TXT.replace("workspace = true", "");
        let c = controler_textes(WORKSPACE_TXT, COEUR_TXT, XTASK_TXT, &sans, SYS_TXT);
        assert!(
            c.iter()
                .any(|l| l.contains("rastertom12w/Cargo.toml : `[lints] workspace = true` manque")),
            "{c:?}"
        );
    }
}
