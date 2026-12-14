//! Le contrôle MÉCANIQUE « pas de `unsafe` hors de la liaison de `m12w-sys` » de `cargo xtask verifier` (ratifications D10 et D14).
//!
//! POURQUOI en plus du lint. `unsafe_code = "forbid"` (espace de travail) et `"deny"` (`m12w-sys`) sont la défense principale : le
//! compilateur refuse. Mais un contrôle qui ne vit que dans la configuration s'enlève avec la configuration, par une ligne dans un
//! `Cargo.toml` ou un `#![allow]` : on ne le verrait qu'en relisant. Ce contrôle-ci lit les SOURCES et ne dépend d'aucun réglage.
//! L'ancien « `grep -r unsafe rust/` ne trouve rien » ne tient plus : les commentaires qui EXPLIQUENT l'interdit contiennent le mot
//! (« sans `unsafe` »), et `forbid(unsafe_code)` aussi. On ne cherche donc le mot-clé que dans le CODE : hors commentaires (`//`,
//! `///`, `//!`, `/* */` imbriqués), hors chaînes (`"…"`, `r#"…"#`, `b"…"`, `c"…"`) et hors littéraux de caractère. `unsafe_code`,
//! `unsafe_op_in_unsafe_fn`, `unsafely` sont d'autres identifiants : seul le mot entier compte.
//!
//! PÉRIMÈTRE, de la règle la plus dure à la plus souple :
//! - `rust/m12w-core/**`, `rust/rastertom12w/**` (le binaire livré) et `rust/xtask/**` : le mot-clé est interdit PARTOUT, sans exception ;
//! - `rust/m12w-sys/**` : le mot-clé n'est permis que dans les fichiers de [`LIAISONS`] (aujourd'hui quatre : JBIG-KIT, les
//!   descripteurs `read`/`write`/`poll`/`fcntl`, les signaux `sigaction`, l'horloge `clock_gettime`). Il est interdit dans le reste
//!   du crate, `build.rs` et `tests/` compris. Un nouveau fichier de liaison s'ajoute à cette liste EXPRÈS, dans un commit qui le
//!   dit ;
//! - AUCUN attribut ne peut baisser le lint `unsafe_code` (`allow`, `warn`, `expect`, y compris dans un `cfg_attr`) ailleurs que par
//!   l'unique `allow` de tête de chaque fichier de liaison : un deuxième `allow` dans le même fichier est refusé aussi ;
//! - `rust/m12w-sys/src/lib.rs` doit garder `deny(unsafe_code)` (ou `forbid`) DANS LE CODE : sans lui, un `allow` posé dans un
//!   module ne serait plus l'exception à rien.
//!
//! Limite assumée : l'identifiant brut `r#unsafe` est lu comme le mot-clé (faux positif, jamais un faux négatif).

use std::fs;
use std::path::{Path, PathBuf};

/// Les crates dont les sources ne doivent jamais contenir le mot-clé, quoi qu'en dise leur configuration.
const INTERDITS: [&str; 3] = ["rust/m12w-core", "rust/rastertom12w", "rust/xtask"];
/// Le crate de la frontière : le mot-clé n'y est permis que dans [`LIAISONS`].
const FRONTIERE: &str = "rust/m12w-sys";
/// Les fichiers qui ont le droit de contenir `unsafe` (et un `#![allow(unsafe_code)]` chacun).
pub const LIAISONS: [&str; 4] = [
    "rust/m12w-sys/src/liaison_jbig.rs",
    "rust/m12w-sys/src/liaison_descripteurs.rs",
    "rust/m12w-sys/src/liaison_signaux.rs",
    "rust/m12w-sys/src/liaison_horloge.rs",
];

fn debut_d_identifiant(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn suite_d_identifiant(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Le texte de `source` où tout commentaire, toute chaîne et tout littéral de caractère est remplacé par des espaces (les sauts
/// de ligne sont gardés : les numéros de ligne restent ceux du fichier). Ne reste que du code.
pub fn code_seul(source: &str) -> String {
    let c: Vec<char> = source.chars().collect();
    let mut sortie = String::with_capacity(source.len());
    let mut i = 0_usize;
    // Écrit c[i..j] en espaces (sauts de ligne conservés) et avance.
    let blanchir = |sortie: &mut String, de: usize, a: usize| {
        for x in c.get(de..a.min(c.len())).unwrap_or_default() {
            sortie.push(if *x == '\n' { '\n' } else { ' ' });
        }
    };
    while let Some(&x) = c.get(i) {
        let suivant = c.get(i.saturating_add(1)).copied();
        match x {
            '/' if suivant == Some('/') => {
                let fin = c
                    .get(i..)
                    .unwrap_or_default()
                    .iter()
                    .position(|&y| y == '\n')
                    .map_or(c.len(), |p| i.saturating_add(p));
                blanchir(&mut sortie, i, fin);
                i = fin;
            }
            '/' if suivant == Some('*') => {
                // Les commentaires de bloc s'imbriquent en Rust.
                let mut profondeur = 1_u32;
                let mut j = i.saturating_add(2);
                while profondeur > 0 && j < c.len() {
                    match (c.get(j), c.get(j.saturating_add(1))) {
                        (Some('/'), Some('*')) => {
                            profondeur = profondeur.saturating_add(1);
                            j = j.saturating_add(2);
                        }
                        (Some('*'), Some('/')) => {
                            profondeur = profondeur.saturating_sub(1);
                            j = j.saturating_add(2);
                        }
                        _ => j = j.saturating_add(1),
                    }
                }
                blanchir(&mut sortie, i, j);
                i = j;
            }
            '"' => {
                let fin = fin_de_chaine(&c, i.saturating_add(1));
                blanchir(&mut sortie, i, fin);
                i = fin;
            }
            '\'' => {
                let fin = fin_de_litteral_caractere(&c, i);
                if fin == i.saturating_add(1) {
                    // Une durée de vie ou une étiquette (`'a`, `'static`) : l'apostrophe seule, le nom se lira comme un identifiant.
                    sortie.push(' ');
                } else {
                    blanchir(&mut sortie, i, fin);
                }
                i = fin;
            }
            x if debut_d_identifiant(x) => {
                let mut j = i;
                while c.get(j).copied().is_some_and(suite_d_identifiant) {
                    j = j.saturating_add(1);
                }
                let mot: String = c.get(i..j).unwrap_or_default().iter().collect();
                // Un préfixe de chaîne : `r"…"`, `r#"…"#`, `br"…"`, `cr"…"` (brutes), `b"…"` et `c"…"` (à échappements).
                let apres = c.get(j).copied();
                if matches!(mot.as_str(), "r" | "br" | "cr") && matches!(apres, Some('"' | '#')) {
                    if let Some(fin) = fin_de_chaine_brute(&c, j) {
                        blanchir(&mut sortie, i, fin);
                        i = fin;
                        continue;
                    }
                } else if matches!(mot.as_str(), "b" | "c") && apres == Some('"') {
                    let fin = fin_de_chaine(&c, j.saturating_add(1));
                    blanchir(&mut sortie, i, fin);
                    i = fin;
                    continue;
                } else if mot == "b" && apres == Some('\'') {
                    let fin = fin_de_litteral_caractere(&c, j);
                    blanchir(&mut sortie, i, fin);
                    i = fin;
                    continue;
                }
                sortie.push_str(&mot);
                i = j;
            }
            _ => {
                sortie.push(x);
                i = i.saturating_add(1);
            }
        }
    }
    sortie
}

/// Position juste après le guillemet fermant d'une chaîne dont le contenu commence en `debut` (les `\x` sont sautés).
fn fin_de_chaine(c: &[char], debut: usize) -> usize {
    let mut j = debut;
    while let Some(&x) = c.get(j) {
        match x {
            '\\' => j = j.saturating_add(2),
            '"' => return j.saturating_add(1),
            _ => j = j.saturating_add(1),
        }
    }
    c.len()
}

/// Chaîne brute dont les `#` (éventuels) et le guillemet commencent en `debut` : position après le `"` + autant de `#`.
/// `None` si ce n'est pas une chaîne brute (`r#ident`).
fn fin_de_chaine_brute(c: &[char], debut: usize) -> Option<usize> {
    let mut j = debut;
    let mut dieses = 0_usize;
    while c.get(j) == Some(&'#') {
        dieses = dieses.saturating_add(1);
        j = j.saturating_add(1);
    }
    if c.get(j) != Some(&'"') {
        return None;
    }
    j = j.saturating_add(1);
    while j < c.len() {
        if c.get(j) == Some(&'"')
            && (0..dieses).all(|k| c.get(j.saturating_add(1).saturating_add(k)) == Some(&'#'))
        {
            return Some(j.saturating_add(1).saturating_add(dieses));
        }
        j = j.saturating_add(1);
    }
    Some(c.len())
}

/// `c[debut]` est une apostrophe : position après le littéral de caractère qu'elle ouvre, ou `debut + 1` si c'est une durée de vie.
fn fin_de_litteral_caractere(c: &[char], debut: usize) -> usize {
    let premier = c.get(debut.saturating_add(1)).copied();
    let second = c.get(debut.saturating_add(2)).copied();
    if premier == Some('\\') {
        // `'\n'`, `'\''`, `'\u{1F600}'` : on saute le caractère échappé puis on cherche l'apostrophe fermante.
        let mut j = debut.saturating_add(3);
        while let Some(&x) = c.get(j) {
            if x == '\'' {
                return j.saturating_add(1);
            }
            j = j.saturating_add(1);
        }
        return c.len();
    }
    if second == Some('\'') && premier.is_some() {
        return debut.saturating_add(3); // `'x'`, y compris `'"'`
    }
    debut.saturating_add(1)
}

/// Les numéros de ligne (à partir de 1) où le mot-clé `unsafe` apparaît dans le CODE de `source`.
pub fn lignes_avec_unsafe(source: &str) -> Vec<usize> {
    let mut trouvees = Vec::new();
    for (n, ligne) in code_seul(source).lines().enumerate() {
        let c: Vec<char> = ligne.chars().collect();
        let mut i = 0_usize;
        while let Some(&x) = c.get(i) {
            if debut_d_identifiant(x) {
                let mut j = i;
                while c.get(j).copied().is_some_and(suite_d_identifiant) {
                    j = j.saturating_add(1);
                }
                if c.get(i..j)
                    .is_some_and(|m| m.iter().copied().eq("unsafe".chars()))
                {
                    trouvees.push(n.saturating_add(1));
                }
                i = j;
            } else {
                i = i.saturating_add(1);
            }
        }
    }
    trouvees
}

/// Le `lib.rs` pose-t-il `deny(unsafe_code)` ou `forbid(unsafe_code)` DANS LE CODE (pas dans un commentaire ni une chaîne) ?
fn lib_interdit_unsafe(lib_rs: &str) -> bool {
    let compact: String = code_seul(lib_rs).split_whitespace().collect();
    compact.contains("forbid(unsafe_code)") || compact.contains("deny(unsafe_code)")
}

/// Combien d'attributs du CODE de `source` BAISSENT le lint `unsafe_code` : `allow(…)`, `warn(…)` ou `expect(…)` dont la liste
/// nomme `unsafe_code`, seuls ou dans un `cfg_attr`. `deny` et `forbid` ne le baissent pas.
pub fn attributs_baissant_unsafe_code(source: &str) -> usize {
    let c: Vec<char> = code_seul(source)
        .chars()
        .filter(|x| !x.is_whitespace())
        .collect();
    let mut compte = 0_usize;
    for mot in ["allow(", "warn(", "expect("] {
        let m: Vec<char> = mot.chars().collect();
        let mut i = 0_usize;
        while i < c.len() {
            let est_ici = c.get(i..i.saturating_add(m.len())) == Some(m.as_slice());
            // Précédé de `[` (attribut) ou `,` (dans un `cfg_attr`) : ni un identifiant plus long, ni un appel de méthode.
            let precede = i
                .checked_sub(1)
                .and_then(|p| c.get(p))
                .is_some_and(|&p| p == '[' || p == ',');
            if est_ici && precede {
                let mut profondeur = 1_u32;
                let mut j = i.saturating_add(m.len());
                let debut = j;
                while profondeur > 0 && j < c.len() {
                    match c.get(j) {
                        Some('(') => profondeur = profondeur.saturating_add(1),
                        Some(')') => profondeur = profondeur.saturating_sub(1),
                        _ => {}
                    }
                    j = j.saturating_add(1);
                }
                let liste: String = c.get(debut..j).unwrap_or_default().iter().collect();
                if liste.split([',', ')']).any(|nom| nom == "unsafe_code") {
                    compte = compte.saturating_add(1);
                }
                i = j;
            } else {
                i = i.saturating_add(1);
            }
        }
    }
    compte
}

/// Tous les `.rs` sous `dossier` (récursif), triés ; `target/` et les dossiers cachés sont ignorés.
fn fichiers_rs(dossier: &Path, sortie: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entrees: Vec<PathBuf> = fs::read_dir(dossier)
        .map_err(|e| format!("{} illisible : {e}", dossier.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{} : {e}", dossier.display()))?;
    entrees.sort();
    for chemin in entrees {
        let nom = chemin
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if chemin.is_dir() {
            if nom != "target" && !nom.starts_with('.') {
                fichiers_rs(&chemin, sortie)?;
            }
        } else if chemin.extension().is_some_and(|x| x == "rs") {
            sortie.push(chemin);
        }
    }
    Ok(())
}

/// Les constats d'un fichier où le mot-clé est interdit : une ligne par occurrence, et un par attribut qui baisse le lint.
fn constats_fichier_interdit(
    racine: &Path,
    f: &Path,
    texte: &str,
    regle: &str,
    sortie: &mut Vec<String>,
) {
    let chemin = f.strip_prefix(racine).unwrap_or(f);
    let lignes: Vec<&str> = texte.lines().collect();
    for n in lignes_avec_unsafe(texte) {
        let extrait = lignes.get(n.saturating_sub(1)).map_or("", |l| l.trim());
        sortie.push(format!(
            "{}:{n} : le mot-clé `unsafe` est interdit ici ({regle}) : « {extrait} »",
            chemin.display()
        ));
    }
    let baisses = attributs_baissant_unsafe_code(texte);
    if baisses > 0 {
        sortie.push(format!(
            "{} : {baisses} attribut(s) baissent le lint `unsafe_code` ({regle}) : seule la tête d'un fichier de liaison de m12w-sys peut le faire",
            chemin.display()
        ));
    }
}

fn lire(f: &Path, constats: &mut Vec<String>) -> Option<String> {
    match fs::read_to_string(f) {
        Ok(t) => Some(t),
        Err(e) => {
            constats.push(format!("{} illisible : {e}", f.display()));
            None
        }
    }
}

/// Les constats : un par occurrence du mot-clé (ou de l'attribut qui baisse le lint) là où il est interdit, plus les manques
/// (liaison introuvable, `lib.rs` sans `deny`, `allow` absent ou en double). Vide = conforme.
pub fn controler(racine: &Path) -> Vec<String> {
    let mut constats = Vec::new();

    // 1. Core et xtask : jamais.
    for relatif in INTERDITS {
        let mut fichiers = Vec::new();
        if let Err(e) = fichiers_rs(&racine.join(relatif), &mut fichiers) {
            constats.push(e);
            continue;
        }
        if fichiers.is_empty() {
            constats.push(format!(
                "{relatif} : aucun fichier .rs trouvé (chemin changé ?)"
            ));
        }
        let regle =
            format!("D10 : aucun `unsafe` dans {relatif}, seule la liaison de m12w-sys en a");
        for f in fichiers {
            if let Some(texte) = lire(&f, &mut constats) {
                constats_fichier_interdit(racine, &f, &texte, &regle, &mut constats);
            }
        }
    }

    // 2. m12w-sys : seulement dans les fichiers de liaison, et un seul `allow` par fichier de liaison.
    let mut fichiers = Vec::new();
    if let Err(e) = fichiers_rs(&racine.join(FRONTIERE), &mut fichiers) {
        constats.push(e);
        return constats;
    }
    let regle = "D14 : dans m12w-sys, `unsafe` n'est permis que dans les fichiers de liaison listés par unsafe_interdit::LIAISONS";
    let mut liaisons_vues = 0_usize;
    for f in &fichiers {
        let Some(texte) = lire(f, &mut constats) else {
            continue;
        };
        let relatif = f.strip_prefix(racine).unwrap_or(f);
        if LIAISONS.iter().any(|l| relatif == Path::new(l)) {
            liaisons_vues = liaisons_vues.saturating_add(1);
            let baisses = attributs_baissant_unsafe_code(&texte);
            if baisses != 1 {
                constats.push(format!(
                    "{} : {baisses} attribut(s) baissent le lint `unsafe_code`, il en faut EXACTEMENT un (le `#![allow(unsafe_code)]` de tête, D14)",
                    relatif.display()
                ));
            }
        } else {
            constats_fichier_interdit(racine, f, &texte, regle, &mut constats);
        }
    }
    if liaisons_vues != LIAISONS.len() {
        constats.push(format!(
            "{FRONTIERE} : {liaisons_vues} fichier(s) de liaison trouvé(s) sur {} attendu(s) ({}) : renommé ? retiré de la liste exprès ?",
            LIAISONS.len(),
            LIAISONS.join(", ")
        ));
    }
    let lib = racine.join(FRONTIERE).join("src/lib.rs");
    if let Some(texte) = lire(&lib, &mut constats)
        && !lib_interdit_unsafe(&texte)
    {
        constats.push(format!(
            "{FRONTIERE}/src/lib.rs : `deny(unsafe_code)` (ou `forbid`) manque dans le code : sans lui, l'`allow` de la liaison n'est l'exception à rien (D14)"
        ));
    }
    constats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_mot_cle_est_vu_dans_le_code() {
        assert_eq!(lignes_avec_unsafe("fn f() {\n    unsafe { g() }\n}\n"), [2]);
        assert_eq!(lignes_avec_unsafe("unsafe fn f() {}"), [1]);
        assert_eq!(lignes_avec_unsafe("unsafe impl Send for X {}"), [1]);
        assert_eq!(
            lignes_avec_unsafe("extern \"C\" {\n    pub unsafe fn poll();\n}"),
            [2]
        );
        assert_eq!(lignes_avec_unsafe("let f = unsafe{ 1 };"), [1]);
    }

    #[test]
    fn un_commentaire_ou_une_chaine_n_est_pas_du_code() {
        let source = r##"
// unsafe dans un commentaire
/// unsafe dans une doc
//! unsafe dans une doc de module
/* unsafe
   sur plusieurs lignes /* et imbriqué unsafe */ encore unsafe */
let a = "unsafe dans une chaîne \" avec un guillemet échappé unsafe";
let b = r#"unsafe dans une chaîne brute avec un " guillemet"#;
let c = r"unsafe brute sans dièse";
let d = b"unsafe en octets";
let e = br#"unsafe brute en octets"#;
let f = c"unsafe en chaîne C";
let g = 'u'; let h = '\''; let i = b'u';
"##;
        assert_eq!(lignes_avec_unsafe(source), Vec::<usize>::new());
    }

    #[test]
    fn un_autre_identifiant_n_est_pas_le_mot_cle() {
        let source = "#![forbid(unsafe_code)]\n#![deny(unsafe_op_in_unsafe_fn)]\nlet unsafely = 1; let my_unsafe = 2; let unsafe2 = 3;";
        assert_eq!(lignes_avec_unsafe(source), Vec::<usize>::new());
    }

    #[test]
    fn un_litteral_de_caractere_ne_masque_pas_le_code_qui_suit() {
        // `'"'` n'ouvre pas une chaîne : le `unsafe` qui suit est du code.
        assert_eq!(lignes_avec_unsafe("let q = '\"'; unsafe { f() }"), [1]);
        assert_eq!(lignes_avec_unsafe("let q = '\\\\'; unsafe { f() }"), [1]);
        assert_eq!(
            lignes_avec_unsafe("let q = '\\u{1F600}'; unsafe { f() }"),
            [1]
        );
    }

    #[test]
    fn une_duree_de_vie_ne_masque_pas_le_code_qui_suit() {
        assert_eq!(
            lignes_avec_unsafe("fn f<'a>(x: &'a str) -> &'a str { unsafe { x } }"),
            [1]
        );
        assert_eq!(lignes_avec_unsafe("let x: &'a u8; unsafe { }"), [1]);
        assert_eq!(
            lignes_avec_unsafe("'etiquette: loop { unsafe { break 'etiquette; } }"),
            [1]
        );
    }

    #[test]
    fn les_numeros_de_ligne_traversent_commentaires_et_chaines() {
        let source = "/* a\nb\nc */\nlet s = \"x\ny\";\nunsafe { }\n";
        assert_eq!(lignes_avec_unsafe(source), [6]);
        let brute = "let s = r#\"\n\n\"#;\nunsafe fn f() {}\n";
        assert_eq!(lignes_avec_unsafe(brute), [4]);
    }

    #[test]
    fn un_lib_rs_qui_interdit_unsafe_se_reconnait_dans_le_code_seulement() {
        assert!(lib_interdit_unsafe("#![forbid(unsafe_code)]\n"));
        assert!(lib_interdit_unsafe("#![deny(unsafe_code)]\n"));
        assert!(lib_interdit_unsafe("#![ deny ( unsafe_code ) ]\n"));
        // Dans un commentaire ou une chaîne, ce n'est pas une interdiction.
        assert!(!lib_interdit_unsafe("// #![forbid(unsafe_code)]\n"));
        assert!(!lib_interdit_unsafe(
            "//! `#![deny(unsafe_code)]` viendra\n"
        ));
        assert!(!lib_interdit_unsafe("let s = \"deny(unsafe_code)\";\n"));
        assert!(!lib_interdit_unsafe("#![warn(unsafe_code)]\n"));
    }

    #[test]
    fn les_attributs_qui_baissent_le_lint_se_comptent_dans_le_code() {
        assert_eq!(attributs_baissant_unsafe_code("#![allow(unsafe_code)]"), 1);
        assert_eq!(
            attributs_baissant_unsafe_code("#[allow(unsafe_code)]\nmod m {}"),
            1
        );
        assert_eq!(attributs_baissant_unsafe_code("#![warn(unsafe_code)]"), 1);
        assert_eq!(
            attributs_baissant_unsafe_code("#[expect(unsafe_code)] fn f() {}"),
            1
        );
        assert_eq!(
            attributs_baissant_unsafe_code("#[allow(dead_code, unsafe_code)] fn f() {}"),
            1
        );
        assert_eq!(
            attributs_baissant_unsafe_code("#[cfg_attr(test, allow(unsafe_code))] fn f() {}"),
            1
        );
        assert_eq!(
            attributs_baissant_unsafe_code("#![allow(unsafe_code)]\n#![allow(unsafe_code)]"),
            2
        );
        // Ne comptent pas : l'interdiction, un autre lint, un autre nom proche, un commentaire, une chaîne, un appel de méthode.
        for neutre in [
            "#![deny(unsafe_code)]",
            "#![forbid(unsafe_code)]",
            "#![allow(dead_code)]",
            "#![allow(unsafe_op_in_unsafe_fn)]",
            "#![allow(unsafe_code_extra)]",
            "// #![allow(unsafe_code)]",
            "let s = \"#![allow(unsafe_code)]\";",
            "x.allow(unsafe_code);",
        ] {
            assert_eq!(attributs_baissant_unsafe_code(neutre), 0, "{neutre}");
        }
    }

    // --- Le contrôle sur des arbres de fichiers ---

    /// Un dossier temporaire à soi, vidé à la fin.
    struct Arbre(PathBuf);

    impl Arbre {
        fn nouveau(nom: &str) -> Result<Self, String> {
            let d = std::env::temp_dir().join(format!("xtask-unsafe-{}-{nom}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).map_err(|e| e.to_string())?;
            Ok(Self(d))
        }

        fn ecrire(&self, relatif: &str, contenu: &str) -> Result<(), String> {
            let f = self.0.join(relatif);
            if let Some(p) = f.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            fs::write(&f, contenu).map_err(|e| e.to_string())
        }
    }

    impl Drop for Arbre {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn arbre_sain(nom: &str) -> Result<Arbre, String> {
        let a = Arbre::nouveau(nom)?;
        a.ecrire(
            "rust/m12w-core/src/lib.rs",
            "//! Sans `unsafe`.\n#![forbid(unsafe_code)]\npub fn f() {}\n",
        )?;
        a.ecrire(
            "rust/xtask/src/main.rs",
            "#![forbid(unsafe_code)]\nfn main() {}\n",
        )?;
        a.ecrire(
            "rust/rastertom12w/src/main.rs",
            "#![forbid(unsafe_code)]\nfn main() {}\n",
        )?;
        a.ecrire(
            "rust/m12w-sys/src/lib.rs",
            "//! La frontière.\n#![deny(unsafe_code)]\nmod liaison_jbig;\n",
        )?;
        for liaison in LIAISONS {
            a.ecrire(
                liaison,
                "//! La liaison.\n#![allow(unsafe_code)]\n// SAFETY: sans objet\npub fn f() { unsafe { } }\n",
            )?;
        }
        Ok(a)
    }

    #[test]
    fn un_arbre_conforme_avec_unsafe_dans_la_liaison_ne_donne_rien() -> Result<(), String> {
        let a = arbre_sain("sain")?;
        assert_eq!(controler(&a.0), Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn un_unsafe_dans_le_coeur_est_nomme_avec_son_fichier_et_sa_ligne() -> Result<(), String> {
        let a = arbre_sain("coeur")?;
        a.ecrire(
            "rust/m12w-core/src/page.rs",
            "pub fn f() {}\n\npub fn g(p: *const u8) -> u8 {\n    unsafe { *p }\n}\n",
        )?;
        let constats = controler(&a.0);
        assert_eq!(constats.len(), 1, "{constats:?}");
        let c = constats.first().ok_or("aucun constat")?;
        assert!(c.contains("rust/m12w-core/src/page.rs:4"), "{c}");
        assert!(c.contains("unsafe { *p }"), "{c}");
        Ok(())
    }

    /// Le binaire livré est `forbid(unsafe_code)` comme le cœur : un `unsafe` dans `main.rs`, dans un module ou dans ses tests de processus
    /// est nommé, avec son fichier et sa ligne.
    #[test]
    fn un_unsafe_dans_le_binaire_livre_est_nomme() -> Result<(), String> {
        let a = arbre_sain("binaire")?;
        a.ecrire(
            "rust/rastertom12w/src/garde.rs",
            "pub fn f() {}\nfn g() { unsafe { } }\n",
        )?;
        a.ecrire(
            "rust/rastertom12w/tests/processus.rs",
            "unsafe fn dangereuse() {}\n",
        )?;
        let constats = controler(&a.0);
        assert_eq!(constats.len(), 2, "{constats:?}");
        assert!(
            constats
                .iter()
                .any(|c| c.contains("rust/rastertom12w/src/garde.rs:2"))
        );
        assert!(
            constats
                .iter()
                .any(|c| c.contains("rust/rastertom12w/tests/processus.rs:1"))
        );
        Ok(())
    }

    #[test]
    fn un_unsafe_dans_les_tests_ou_xtask_est_nomme() -> Result<(), String> {
        let a = arbre_sain("tests")?;
        a.ecrire(
            "rust/m12w-core/tests/dessous/essai.rs",
            "unsafe fn dangereuse() {}\n",
        )?;
        a.ecrire("rust/xtask/src/ppd.rs", "fn f() { unsafe { } }\n")?;
        let constats = controler(&a.0);
        assert_eq!(constats.len(), 2, "{constats:?}");
        assert!(
            constats
                .iter()
                .any(|c| c.contains("m12w-core/tests/dessous/essai.rs:1"))
        );
        assert!(constats.iter().any(|c| c.contains("xtask/src/ppd.rs:1")));
        Ok(())
    }

    #[test]
    fn un_unsafe_de_m12w_sys_hors_de_la_liaison_est_nomme_build_et_tests_compris()
    -> Result<(), String> {
        for relatif in [
            "rust/m12w-sys/src/poll.rs",
            "rust/m12w-sys/build.rs",
            "rust/m12w-sys/tests/essai.rs",
        ] {
            let a = arbre_sain("sys-hors-liaison")?;
            a.ecrire(relatif, "pub fn f() { unsafe { } }\n")?;
            let constats = controler(&a.0);
            assert_eq!(constats.len(), 1, "{relatif} : {constats:?}");
            assert!(
                constats.iter().any(|c| c.contains(&format!("{relatif}:1"))),
                "{constats:?}"
            );
        }
        // Même dans son `lib.rs`.
        let a = arbre_sain("sys-lib")?;
        a.ecrire(
            "rust/m12w-sys/src/lib.rs",
            "#![deny(unsafe_code)]\nmod liaison_jbig;\nfn g() { unsafe { } }\n",
        )?;
        assert_eq!(controler(&a.0).len(), 1);
        Ok(())
    }

    #[test]
    fn un_attribut_qui_baisse_le_lint_est_refuse_partout_sauf_en_tete_de_la_liaison()
    -> Result<(), String> {
        for (relatif, attribut) in [
            ("rust/m12w-core/src/lib.rs", "#![allow(unsafe_code)]"),
            ("rust/xtask/src/main.rs", "#![warn(unsafe_code)]"),
            ("rust/m12w-sys/src/poll.rs", "#[allow(unsafe_code)]"),
            (
                "rust/m12w-sys/src/poll.rs",
                "#[cfg_attr(test, expect(unsafe_code))]",
            ),
        ] {
            let a = arbre_sain("allow-ailleurs")?;
            a.ecrire(relatif, &format!("{attribut}\nfn g() {{}}\n"))?;
            let constats = controler(&a.0);
            assert_eq!(constats.len(), 1, "{relatif} {attribut} : {constats:?}");
            assert!(
                constats.iter().any(|c| c.contains("baissent le lint")),
                "{constats:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn la_liaison_doit_avoir_exactement_un_allow() -> Result<(), String> {
        let a = arbre_sain("deux-allow")?;
        a.ecrire(
            "rust/m12w-sys/src/liaison_jbig.rs",
            "#![allow(unsafe_code)]\n#[allow(unsafe_code)]\nmod m {}\n",
        )?;
        let constats = controler(&a.0);
        assert_eq!(constats.len(), 1, "{constats:?}");
        assert!(
            constats.iter().any(|c| c.contains("EXACTEMENT un")),
            "{constats:?}"
        );
        a.ecrire(
            "rust/m12w-sys/src/liaison_jbig.rs",
            "fn f() { unsafe { } }\n",
        )?;
        let constats = controler(&a.0);
        assert_eq!(constats.len(), 1, "sans aucun allow : {constats:?}");
        Ok(())
    }

    /// Chaque fichier de la liste est contrôlé POUR LUI-MÊME : un `unsafe` sans `allow` de tête, un deuxième `allow`, ou le fichier
    /// retiré, sont refusés pour chacune des quatre liaisons, pas seulement pour la première.
    #[test]
    fn chaque_liaison_listee_est_controlee() -> Result<(), String> {
        for liaison in LIAISONS {
            let a = arbre_sain("chaque-liaison")?;
            a.ecrire(liaison, "fn f() { unsafe { } }\n")?;
            let constats = controler(&a.0);
            assert_eq!(constats.len(), 1, "{liaison} sans allow : {constats:?}");
            assert!(
                constats.iter().any(|c| c.contains("EXACTEMENT un")),
                "{constats:?}"
            );
            a.ecrire(
                liaison,
                "#![allow(unsafe_code)]\n#[allow(unsafe_code)]\nmod m {}\n",
            )?;
            let constats = controler(&a.0);
            assert_eq!(constats.len(), 1, "{liaison} deux allow : {constats:?}");
            fs::remove_file(a.0.join(liaison)).map_err(|e| e.to_string())?;
            let constats = controler(&a.0);
            assert!(
                constats.iter().any(|c| c.contains("fichier(s) de liaison")),
                "{liaison} retirée : {constats:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn une_liaison_retiree_ou_renommee_est_signalee() -> Result<(), String> {
        let a = arbre_sain("liaison-absente")?;
        fs::remove_file(a.0.join("rust/m12w-sys/src/liaison_jbig.rs"))
            .map_err(|e| e.to_string())?;
        let constats = controler(&a.0);
        assert!(
            constats.iter().any(|c| c.contains("fichier(s) de liaison")),
            "{constats:?}"
        );
        // Renommée : le nouveau nom n'est pas dans la liste, son `unsafe` est refusé EN PLUS.
        a.ecrire(
            "rust/m12w-sys/src/autre.rs",
            "#![allow(unsafe_code)]\nfn f() { unsafe { } }\n",
        )?;
        let constats = controler(&a.0);
        assert!(constats.len() >= 3, "{constats:?}");
        Ok(())
    }

    #[test]
    fn le_lib_rs_de_m12w_sys_doit_garder_deny() -> Result<(), String> {
        let a = arbre_sain("sys-sans-deny")?;
        a.ecrire("rust/m12w-sys/src/lib.rs", "mod liaison_jbig;\n")?;
        assert_eq!(controler(&a.0).len(), 1);
        // Un `deny` seulement dans un commentaire n'en est pas un.
        a.ecrire(
            "rust/m12w-sys/src/lib.rs",
            "// #![deny(unsafe_code)]\nmod liaison_jbig;\n",
        )?;
        assert_eq!(controler(&a.0).len(), 1);
        a.ecrire(
            "rust/m12w-sys/src/lib.rs",
            "#![forbid(unsafe_code)]\nmod liaison_jbig;\n",
        )?;
        assert_eq!(controler(&a.0), Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn un_dossier_target_est_ignore_et_un_crate_vide_est_signale() -> Result<(), String> {
        let a = arbre_sain("cible")?;
        a.ecrire("rust/m12w-core/target/debug/gen.rs", "unsafe fn x() {}\n")?;
        assert_eq!(controler(&a.0), Vec::<String>::new());
        let b = Arbre::nouveau("vide")?;
        b.ecrire("rust/m12w-sys/src/lib.rs", "#![deny(unsafe_code)]\n")?;
        let constats = controler(&b.0);
        assert!(
            constats
                .iter()
                .any(|c| c.contains("illisible") || c.contains("aucun fichier")),
            "{constats:?}"
        );
        Ok(())
    }

    #[test]
    fn le_depot_tel_quel_est_conforme() {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(controler(&racine), Vec::<String>::new());
    }
}
