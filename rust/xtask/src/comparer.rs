//! `cargo xtask comparer <ppd-hp> --rapport FICHIER` : comparaison, option par option, de NOTRE PPD et d'un PPD de HP.
//!
//! Lecture seule des deux côtés. Le rapport complet (noms d'options, charges utiles et valeurs de HP) est écrit HORS du dépôt
//! (refus si `--rapport` pointe dedans) : le PPD de HP n'a pas sa place ici, ni ses textes. Seuls les COMPTES
//! identiques / ajoutés / retirés sortent sur la sortie standard, et vont dans `docs/PPD.md`.
//!
//! Définitions (reprises dans le rapport) :
//! - une option est « identique » si les deux PPD la déclarent (même nom) ; « ajoutée » si seulement le nôtre, « retirée » si
//!   seulement celui de HP ;
//! - un choix est un triplet (option, nom, charge utile) : « identique » si les trois concordent ; un choix de même nom dont
//!   la charge diffère compte pour UN retiré (celui de HP) et UN ajouté (le nôtre) ; les choix d'une option absente d'un côté
//!   sont tous ajoutés ou tous retirés ;
//! - un format est un triplet (nom, PaperDimension, ImageableArea), comparé numériquement (« 12 » = « 12.0 ») ;
//! - un libellé est identique si HP porte le même texte sous la même clé (langue, mot-clé, nom) ; on y distingue les libellés
//!   qui ne sont que le nom du choix (`A4/A4`) de ceux qui sont du texte en langage naturel. Le PPD natif est écrit pour ce
//!   dépôt (docs/PPD.md) : cette mesure dit ce que les deux ont en commun malgré tout, des termes d'usage courant.

use crate::ppd_lecture::{OptionLue, PpdLu};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Compte de chaque catégorie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Trio {
    pub identiques: usize,
    pub ajoutes: usize,
    pub retires: usize,
}

impl Trio {
    fn identique(&mut self) {
        self.identiques = self.identiques.saturating_add(1);
    }
    fn ajoute(&mut self) {
        self.ajoutes = self.ajoutes.saturating_add(1);
    }
    fn retire(&mut self) {
        self.retires = self.retires.saturating_add(1);
    }
}

/// Libellés (textes lisibles) de notre PPD, et ce qu'ils ont de commun MOT POUR MOT avec ceux de HP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComptesLibelles {
    /// Libellés chez nous (anglais de base et traductions).
    pub total: usize,
    /// Même clé (langue, mot-clé, nom) et même texte chez HP.
    pub identiques: usize,
    /// Parmi eux, ceux qui ne sont que le nom du choix lui-même (`A4/A4`, `1/1`) : aucun texte.
    pub noms_de_choix: usize,
    /// Parmi eux, du texte en langage naturel (`Yes`, `Oui`, `Envelope`, `Impression recto verso`...).
    pub langage_naturel: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Comptes {
    pub options: Trio,
    pub choix: Trio,
    pub formats: Trio,
    pub libelles: ComptesLibelles,
}

pub struct Comparaison {
    pub comptes: Comptes,
    /// Rapport complet en Markdown : à écrire HORS du dépôt.
    pub rapport: String,
}

/// Espaces repliées : deux charges utiles qui ne diffèrent que par la mise en forme sont la même.
fn replie(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Égalité de deux valeurs de géométrie : nombres comparés à 0,01 près, sinon texte replié.
fn memes_valeurs(a: &str, b: &str) -> bool {
    let nombres = |s: &str| -> Option<Vec<f64>> {
        s.split_whitespace()
            .map(|n| n.parse::<f64>().ok())
            .collect()
    };
    match (nombres(a), nombres(b)) {
        (Some(x), Some(y)) if x.len() == y.len() => {
            x.iter().zip(&y).all(|(p, q)| (p - q).abs() < 0.01)
        }
        _ => replie(a) == replie(b),
    }
}

fn abrege(s: &str) -> String {
    let propre = replie(s);
    if propre.chars().count() > 90 {
        let debut: String = propre.chars().take(87).collect();
        format!("{debut}...")
    } else {
        propre
    }
}

fn choix_par_nom(o: &OptionLue) -> BTreeMap<&str, &str> {
    o.choix
        .iter()
        .map(|c| (c.nom.as_str(), c.charge.as_str()))
        .collect()
}

fn trouve<'a>(p: &'a PpdLu, nom: &str) -> Option<&'a OptionLue> {
    p.options.iter().find(|o| o.nom == nom)
}

pub fn comparer(nous: &PpdLu, hp: &PpdLu, source_hp: &str) -> Comparaison {
    let mut comptes = Comptes::default();
    let mut r = String::new();
    let _ = writeln!(r, "# Comparaison de notre PPD et de celui de HP\n");
    let _ = writeln!(
        r,
        "Source de HP (lecture seule, jamais copié dans le dépôt) : `{source_hp}`.\n"
    );
    let _ = writeln!(
        r,
        "Définitions : voir l'en-tête de `rust/xtask/src/comparer.rs`. Une charge utile qui diffère compte pour un choix"
    );
    let _ = writeln!(
        r,
        "retiré (HP) et un choix ajouté (nous) ; les espaces sont repliées ; la géométrie se compare à 0,01 point près.\n"
    );

    let noms_nous: BTreeSet<&str> = nous.options.iter().map(|o| o.nom.as_str()).collect();
    let noms_hp: BTreeSet<&str> = hp.options.iter().map(|o| o.nom.as_str()).collect();

    let mut detail = String::new();
    let mut tableau = String::new();
    let _ = writeln!(
        tableau,
        "| option | chez nous | chez HP | défaut nous | défaut HP | choix identiques | modifiés | ajoutés | retirés |"
    );
    let _ = writeln!(tableau, "|---|---|---|---|---|---|---|---|---|");

    for nom in noms_nous.union(&noms_hp) {
        let (en_nous, en_hp) = (trouve(nous, nom), trouve(hp, nom));
        let defaut_nous = nous.defauts.get(*nom).map_or("-", String::as_str);
        let defaut_hp = hp.defauts.get(*nom).map_or("-", String::as_str);
        let (mut ident, mut modif, mut ajout, mut retir) = (0usize, 0usize, 0usize, 0usize);
        match (en_nous, en_hp) {
            (Some(n), Some(h)) => {
                comptes.options.identique();
                let (cn, ch) = (choix_par_nom(n), choix_par_nom(h));
                let tous: BTreeSet<&str> = cn.keys().chain(ch.keys()).copied().collect();
                let _ = writeln!(detail, "### Option `{nom}`\n");
                for c in tous {
                    match (cn.get(c), ch.get(c)) {
                        (Some(a), Some(b)) if replie(a) == replie(b) => {
                            comptes.choix.identique();
                            ident = ident.saturating_add(1);
                        }
                        (Some(a), Some(b)) => {
                            comptes.choix.ajoute();
                            comptes.choix.retire();
                            modif = modif.saturating_add(1);
                            let _ = writeln!(
                                detail,
                                "- charge modifiée `{c}` : HP `{}` -> nous `{}`",
                                abrege(b),
                                abrege(a)
                            );
                        }
                        (Some(a), None) => {
                            comptes.choix.ajoute();
                            ajout = ajout.saturating_add(1);
                            let _ = writeln!(detail, "- choix ajouté `{c}` : `{}`", abrege(a));
                        }
                        (None, Some(b)) => {
                            comptes.choix.retire();
                            retir = retir.saturating_add(1);
                            let _ = writeln!(detail, "- choix retiré `{c}` : `{}`", abrege(b));
                        }
                        (None, None) => {}
                    }
                }
                if defaut_nous != defaut_hp {
                    let _ = writeln!(
                        detail,
                        "- défaut : HP `{defaut_hp}` -> nous `{defaut_nous}`"
                    );
                }
                let _ = writeln!(detail);
            }
            (Some(n), None) => {
                comptes.options.ajoute();
                for _ in &n.choix {
                    comptes.choix.ajoute();
                    ajout = ajout.saturating_add(1);
                }
                let _ = writeln!(
                    detail,
                    "### Option `{nom}` : seulement chez nous ({} choix)\n",
                    n.choix.len()
                );
            }
            (None, Some(h)) => {
                comptes.options.retire();
                for _ in &h.choix {
                    comptes.choix.retire();
                    retir = retir.saturating_add(1);
                }
                let _ = writeln!(
                    detail,
                    "### Option `{nom}` : seulement chez HP ({} choix)\n",
                    h.choix.len()
                );
            }
            (None, None) => {}
        }
        let _ = writeln!(
            tableau,
            "| `{nom}` | {} | {} | {defaut_nous} | {defaut_hp} | {ident} | {modif} | {ajout} | {retir} |",
            if en_nous.is_some() { "oui" } else { "non" },
            if en_hp.is_some() { "oui" } else { "non" },
        );
    }

    // Formats : (nom, PaperDimension, ImageableArea).
    let mut formats = String::new();
    let noms_formats: BTreeSet<&str> = nous
        .dimensions
        .keys()
        .chain(nous.zones.keys())
        .chain(hp.dimensions.keys())
        .chain(hp.zones.keys())
        .map(String::as_str)
        .collect();
    for f in noms_formats {
        let dim = (nous.dimensions.get(f), hp.dimensions.get(f));
        let zone = (nous.zones.get(f), hp.zones.get(f));
        match (dim, zone) {
            ((Some(dn), Some(dh)), (Some(zn), Some(zh))) => {
                if memes_valeurs(dn, dh) && memes_valeurs(zn, zh) {
                    comptes.formats.identique();
                } else {
                    comptes.formats.ajoute();
                    comptes.formats.retire();
                    let _ = writeln!(
                        formats,
                        "- géométrie différente `{f}` : HP `{dh}` / `{zh}` -> nous `{dn}` / `{zn}`"
                    );
                }
            }
            _ if nous.dimensions.contains_key(f) || nous.zones.contains_key(f) => {
                if hp.dimensions.contains_key(f) || hp.zones.contains_key(f) {
                    comptes.formats.ajoute();
                    comptes.formats.retire();
                    let _ = writeln!(formats, "- géométrie incomplète d'un côté pour `{f}`");
                } else {
                    comptes.formats.ajoute();
                    let _ = writeln!(formats, "- format ajouté `{f}`");
                }
            }
            _ => {
                comptes.formats.retire();
                let _ = writeln!(formats, "- format retiré `{f}`");
            }
        }
    }

    // Libellés : identiques mot pour mot à ceux de HP.
    let mut naturels = String::new();
    for (cle, texte) in &nous.libelles {
        comptes.libelles.total = comptes.libelles.total.saturating_add(1);
        if hp.libelles.get(cle) != Some(texte) {
            continue;
        }
        comptes.libelles.identiques = comptes.libelles.identiques.saturating_add(1);
        let nom = cle.rsplit('|').next().unwrap_or_default();
        if texte == nom || texte.chars().all(|c| c.is_ascii_digit()) {
            comptes.libelles.noms_de_choix = comptes.libelles.noms_de_choix.saturating_add(1);
        } else {
            comptes.libelles.langage_naturel = comptes.libelles.langage_naturel.saturating_add(1);
            let _ = writeln!(naturels, "- `{cle}` : « {texte} »");
        }
    }

    // Mots-clés de premier niveau dont le nombre de lignes diffère.
    let mut mots = String::new();
    let tous_les_mots: BTreeSet<&str> = nous
        .mots_cles
        .keys()
        .chain(hp.mots_cles.keys())
        .map(String::as_str)
        .collect();
    let _ = writeln!(mots, "| mot-clé | lignes chez nous | lignes chez HP |");
    let _ = writeln!(mots, "|---|---|---|");
    for m in tous_les_mots {
        let (a, b) = (
            nous.mots_cles.get(m).copied().unwrap_or(0),
            hp.mots_cles.get(m).copied().unwrap_or(0),
        );
        if a != b {
            let _ = writeln!(mots, "| `*{m}` | {a} | {b} |");
        }
    }

    let _ = writeln!(r, "## Comptes\n");
    let _ = writeln!(
        r,
        "| catégorie | identiques | ajoutés (chez nous seulement) | retirés (chez HP seulement) |"
    );
    let _ = writeln!(r, "|---|---|---|---|");
    for (nom, t) in [
        ("options", comptes.options),
        ("choix", comptes.choix),
        ("formats", comptes.formats),
    ] {
        let _ = writeln!(
            r,
            "| {nom} | {} | {} | {} |",
            t.identiques, t.ajoutes, t.retires
        );
    }
    let l = comptes.libelles;
    let _ = writeln!(
        r,
        "\nLibellés : {} chez nous, {} identiques mot pour mot à ceux de HP (dont {} qui ne sont que le nom du choix, {} en langage naturel).",
        l.total, l.identiques, l.noms_de_choix, l.langage_naturel
    );
    let _ = writeln!(r, "\n## Options\n\n{tableau}");
    let _ = writeln!(r, "## Détail par option\n\n{detail}");
    let _ = writeln!(
        r,
        "## Formats\n\n{}",
        if formats.is_empty() {
            "Tous les formats communs sont identiques.\n".to_string()
        } else {
            formats
        }
    );
    let _ = writeln!(
        r,
        "## Libellés en langage naturel identiques à ceux de HP\n\n{}",
        if naturels.is_empty() {
            "Aucun.\n".to_string()
        } else {
            naturels
        }
    );
    let _ = writeln!(
        r,
        "## Mots-clés de premier niveau dont le nombre de lignes diffère\n\n{mots}"
    );
    Comparaison {
        comptes,
        rapport: r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppd_lecture::lire_structure;

    const A: &str = "*OpenUI *Duplex/Recto: PickOne\n*DefaultDuplex: None\n*Duplex None/Off: \"<</Duplex false>>setpagedevice\"\n*Duplex Tumble/Court: \"<</Duplex true>>setpagedevice\"\n*CloseUI: *Duplex\n*ImageableArea A4/A4: \"12 12 583 830\"\n*PaperDimension A4/A4: \"595 842\"\n*Throughput: \"20\"\n";
    const B: &str = "*OpenUI *Duplex/Duplex: PickOne\n*DefaultDuplex: None\n*Duplex None/Off: \"<</Duplex  false>>setpagedevice\"\n*Duplex Long/Long: \"<</Duplex true>>setpagedevice\"\n*CloseUI: *Duplex\n*OpenUI *Autre/Autre: PickOne\n*DefaultAutre: X\n*Autre X/X: \"\"\n*CloseUI: *Autre\n*ImageableArea A4/A4: \"12.0 12.0 583.0 830.0\"\n*PaperDimension A4/A4: \"595.0 842.0\"\n";

    #[test]
    fn les_comptes_suivent_les_definitions() {
        let c = comparer(&lire_structure(A), &lire_structure(B), "test");
        assert_eq!(
            c.comptes.options,
            Trio {
                identiques: 1,
                ajoutes: 0,
                retires: 1
            }
        );
        // None identique (espaces repliées) ; Tumble ajouté ; Long retiré ; X retiré (option absente chez nous).
        assert_eq!(
            c.comptes.choix,
            Trio {
                identiques: 1,
                ajoutes: 1,
                retires: 2
            }
        );
        assert_eq!(
            c.comptes.formats,
            Trio {
                identiques: 1,
                ajoutes: 0,
                retires: 0
            }
        );
        assert!(c.rapport.contains("choix ajouté `Tumble`"));
    }

    #[test]
    fn les_libelles_identiques_se_comptent_par_nature() {
        let a = lire_structure(
            "*OpenUI *O/Mon option: PickOne\n*O A4/A4: \"\"\n*O Oui/Oui ou: \"\"\n*CloseUI: *O\n",
        );
        let b = lire_structure(
            "*OpenUI *O/Mon option: PickOne\n*O A4/A4: \"\"\n*O Oui/Autre: \"\"\n*CloseUI: *O\n",
        );
        let c = comparer(&a, &b, "test").comptes.libelles;
        assert_eq!(
            c,
            ComptesLibelles {
                total: 3,
                identiques: 2,
                noms_de_choix: 1,
                langage_naturel: 1
            }
        );
    }

    #[test]
    fn la_geometrie_se_compare_en_nombres() {
        assert!(memes_valeurs("12 12 583 830", "12.0 12.0 583.0 830.0"));
        assert!(!memes_valeurs("12 12 583 830", "12 12 583 831"));
    }

    #[test]
    fn une_charge_modifiee_compte_pour_un_ajout_et_un_retrait() {
        let a =
            lire_structure("*OpenUI *O/O: PickOne\n*DefaultO: 1\n*O 1/1: \"a\"\n*CloseUI: *O\n");
        let b =
            lire_structure("*OpenUI *O/O: PickOne\n*DefaultO: 1\n*O 1/1: \"b\"\n*CloseUI: *O\n");
        let c = comparer(&a, &b, "test");
        assert_eq!(
            c.comptes.choix,
            Trio {
                identiques: 0,
                ajoutes: 1,
                retires: 1
            }
        );
    }
}
