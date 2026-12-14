//! Deux lectures d'un PPD, toutes deux EN LECTURE SEULE sur un texte :
//!
//! 1. `lire_comme_le_filtre` : refait ce que `src/ppdmin.c` lit (gabarits `*cupsPJL`, défaut et choix de chaque option à
//!    gabarit), avec les mêmes bornes (lues dans `src/ppdmin.h`). Sert à `cargo xtask verifier` : le PPD commité est celui que
//!    le filtre lira, pas seulement celui que le générateur croit écrire.
//! 2. `lire_structure` : options, défauts, choix et charges utiles d'un PPD quelconque, pour la comparaison avec le PPD de HP.

use crate::c_source::LimitesPpd;
use crate::donnees::octet_de_nom;
use std::collections::BTreeMap;

/// Une option à gabarit PJL telle que le filtre la comprend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionPjlLue {
    pub nom: String,
    pub gabarit: String,
    pub defaut: String,
    pub choix: Vec<String>,
}

fn saute_blancs(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

/// Le mot qui commence en `s` : jusqu'à une espace, une tabulation, `/`, `:` ou la fin (`word_len` de `src/ppdmin.c`).
fn mot(s: &str) -> &str {
    let fin = s.find([' ', '\t', '/', ':']).unwrap_or(s.len());
    s.get(..fin).unwrap_or_default()
}

/// `token_ok` du filtre : 1 à (nom_max - 1) octets, tous dans [A-Za-z0-9_.+-].
fn jeton_ok(s: &str, lim: &LimitesPpd) -> bool {
    let plafond = usize::try_from(lim.nom_max).unwrap_or(0);
    !s.is_empty() && s.len() < plafond && s.bytes().all(octet_de_nom)
}

/// Un gabarit ne doit écrire qu'une ligne `@PJL SET ...` en ASCII imprimable, avec les seuls spécificateurs `%s`, `%n` et
/// `%?choix:texte;` (le filtre, `src/pjl.c`, est l'autorité ; ceci est une défense en profondeur côté PPD).
fn gabarit_sain(g: &str) -> Result<(), String> {
    if !g.starts_with("@PJL SET ") {
        return Err("ne commence pas par `@PJL SET `".into());
    }
    if let Some(c) = g.chars().find(|c| !(' '..='~').contains(c)) {
        return Err(format!("caractère non ASCII imprimable {c:?}"));
    }
    let mut it = g.chars().peekable();
    while let Some(c) = it.next() {
        if c == '%' && !matches!(it.peek(), Some('s' | 'n' | '?')) {
            return Err("spécificateur `%` autre que %s, %n ou %?".into());
        }
    }
    Ok(())
}

/// Lit le PPD comme le fait `m12w_ppd_parse` ; toutes les entorses sont rendues (pas seulement la première).
pub fn lire_comme_le_filtre(
    texte: &str,
    lim: &LimitesPpd,
) -> Result<Vec<OptionPjlLue>, Vec<String>> {
    let mut problemes = Vec::new();
    if usize::try_from(lim.octets_max).is_ok_and(|m| texte.len() > m) {
        problemes.push(format!(
            "PPD de {} octets : le filtre refuse au-delà de {}",
            texte.len(),
            lim.octets_max
        ));
    }
    let lignes: Vec<&str> = texte.split(['\r', '\n']).collect();
    let ligne_max = usize::try_from(lim.ligne_max).unwrap_or(usize::MAX);
    if let Some(l) = lignes.iter().find(|l| l.len() >= ligne_max) {
        problemes.push(format!(
            "ligne de {} octets ou plus (le filtre en ignore la fin) : « {}… »",
            lim.ligne_max,
            l.chars().take(40).collect::<String>()
        ));
    }
    let mut options: Vec<OptionPjlLue> = Vec::new();
    // Passe 1 : `*cupsPJL <option>: "<gabarit>"`
    for l in &lignes {
        let Some(reste) = l.strip_prefix("*cupsPJL") else {
            continue;
        };
        if !reste.starts_with([' ', '\t']) {
            continue;
        }
        let nom = saute_blancs(reste);
        let nom_mot = mot(nom);
        if !jeton_ok(nom_mot, lim) {
            problemes.push(format!(
                "*cupsPJL : « {nom_mot} » n'est pas un nom que le filtre accepte"
            ));
            continue;
        }
        if options.iter().any(|o| o.nom == nom_mot) {
            problemes.push(format!(
                "*cupsPJL {nom_mot} : deux gabarits pour la même option"
            ));
            continue;
        }
        let apres = nom.get(nom_mot.len()..).unwrap_or_default();
        let Some(apres) = saute_blancs(apres).strip_prefix(':') else {
            problemes.push(format!("*cupsPJL {nom_mot} : `:` attendu après le nom"));
            continue;
        };
        let p = saute_blancs(apres);
        let (Some(debut), Some(fin)) = (p.find('"'), p.rfind('"')) else {
            problemes.push(format!(
                "*cupsPJL {nom_mot} : gabarit entre guillemets attendu"
            ));
            continue;
        };
        if debut != 0 || fin == 0 {
            problemes.push(format!(
                "*cupsPJL {nom_mot} : gabarit entre guillemets attendu"
            ));
            continue;
        }
        let gabarit = p.get(1..fin).unwrap_or_default();
        if usize::try_from(lim.gabarit_max).is_ok_and(|m| gabarit.len() >= m) {
            problemes.push(format!(
                "*cupsPJL {nom_mot} : gabarit de {} octets (plafond {} NUL compris)",
                gabarit.len(),
                lim.gabarit_max
            ));
        }
        if let Err(e) = gabarit_sain(gabarit) {
            problemes.push(format!("*cupsPJL {nom_mot} : gabarit refusé ({e})"));
        }
        options.push(OptionPjlLue {
            nom: nom_mot.to_string(),
            gabarit: gabarit.to_string(),
            defaut: String::new(),
            choix: Vec::new(),
        });
    }
    if usize::try_from(lim.pjl_max).is_ok_and(|m| options.len() > m) {
        problemes.push(format!(
            "{} options à gabarit PJL : le filtre en lit {} au plus",
            options.len(),
            lim.pjl_max
        ));
    }
    // Passe 2 : défaut et choix de chaque option.
    let choix_max = usize::try_from(lim.choix_max).unwrap_or(usize::MAX);
    for o in &mut options {
        for l in &lignes {
            if let Some(reste) = l
                .strip_prefix("*Default")
                .and_then(|r| r.strip_prefix(o.nom.as_str()))
                && let Some(v) = reste.strip_prefix(':')
            {
                let valeur = mot(saute_blancs(v));
                if jeton_ok(valeur, lim) {
                    o.defaut = valeur.to_string();
                } else {
                    problemes.push(format!(
                        "*Default{} : « {valeur} » n'est pas un nom que le filtre accepte",
                        o.nom
                    ));
                }
                continue;
            }
            let Some(reste) = l
                .strip_prefix('*')
                .and_then(|r| r.strip_prefix(o.nom.as_str()))
            else {
                continue;
            };
            if !reste.starts_with([' ', '\t']) {
                continue;
            }
            let choix = mot(saute_blancs(reste));
            if !jeton_ok(choix, lim) {
                problemes.push(format!(
                    "*{} : choix « {choix} » n'est pas un nom que le filtre accepte",
                    o.nom
                ));
            } else if o.choix.len() >= choix_max {
                problemes.push(format!(
                    "*{} : plus de {} choix (le filtre s'arrête)",
                    o.nom, lim.choix_max
                ));
            } else {
                o.choix.push(choix.to_string());
            }
        }
        if o.choix.is_empty()
            || o.defaut.is_empty()
            || !o.choix.iter().any(|c| c.eq_ignore_ascii_case(&o.defaut))
        {
            problemes.push(format!(
                "{} : défaut « {} » absent des choix {:?} (le filtre refuse le PPD)",
                o.nom, o.defaut, o.choix
            ));
        }
        if let Err(e) = gabarit_choix(o) {
            problemes.push(e);
        }
    }
    if problemes.is_empty() {
        Ok(options)
    } else {
        Err(problemes)
    }
}

/// Les `%?choix:texte;` d'un gabarit citent des choix de LEUR option.
fn gabarit_choix(o: &OptionPjlLue) -> Result<(), String> {
    for morceau in o.gabarit.split("%?").skip(1) {
        let Some((choix, _)) = morceau.split_once(':') else {
            return Err(format!("{} : `%?` sans `:` dans le gabarit", o.nom));
        };
        if !o.choix.iter().any(|c| c == choix) {
            return Err(format!(
                "{} : le gabarit cite le choix « {choix} », qui n'existe pas",
                o.nom
            ));
        }
    }
    Ok(())
}

/// Un choix d'option lu : nom et charge utile (texte entre guillemets, sans interprétation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoixLu {
    pub nom: String,
    pub charge: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionLue {
    pub nom: String,
    pub choix: Vec<ChoixLu>,
}

/// Structure d'un PPD : options d'interface, géométrie des formats, mots-clés comptés.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PpdLu {
    pub options: Vec<OptionLue>,
    /// Libellés lisibles, clé `langue|mot|nom` (langue vide = base) : `|OpenUI|Duplex`, `|Duplex|None`, `fr|Translation|Duplex`,
    /// `fr|Duplex|None`. Sert à mesurer ce que deux PPD ont de commun en texte.
    pub libelles: BTreeMap<String, String>,
    /// `*Default<nom>: valeur`, où qu'il soit dans le fichier (clé = `<nom>`).
    pub defauts: BTreeMap<String, String>,
    /// `*ImageableArea <format>` -> valeur.
    pub zones: BTreeMap<String, String>,
    /// `*PaperDimension <format>` -> valeur.
    pub dimensions: BTreeMap<String, String>,
    /// Nombre de lignes par mot-clé de premier niveau (traductions comptées à part sous `<traductions>`).
    pub mots_cles: BTreeMap<String, usize>,
}

fn entre_guillemets(s: &str) -> String {
    match (s.find('"'), s.rfind('"')) {
        (Some(a), Some(b)) if b > a => s
            .get(a.saturating_add(1)..b)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

/// Une ligne traduite `*fr.Mot Nom/Libellé: ""` : rend (langue, ce qui suit le point). La langue est de la forme `fr` ou
/// `zh_CN` : deux lettres minuscules, puis `_` et deux majuscules facultatifs, puis `.`.
fn traduction(ligne: &str) -> Option<(&str, &str)> {
    let (langue, reste) = ligne.strip_prefix('*')?.split_once('.')?;
    let (base, region) = match langue.split_once('_') {
        Some((b, r)) => (b, Some(r)),
        None => (langue, None),
    };
    let langue_ok = base.len() == 2
        && base.bytes().all(|b| b.is_ascii_lowercase())
        && region.is_none_or(|r| r.len() == 2 && r.bytes().all(|b| b.is_ascii_uppercase()));
    langue_ok.then_some((langue, reste))
}

/// Mémorise le libellé d'un enregistrement `Nom/Libellé: ...` sous la clé `langue|mot|nom` (langue vide = base).
fn noter_libelle(ppd: &mut PpdLu, langue: &str, mot: &str, reste: &str) {
    if let Some((nom, suite)) = reste.split_once('/') {
        let libelle = suite.split(':').next().unwrap_or_default().trim();
        ppd.libelles.insert(
            format!("{langue}|{mot}|{}", nom.trim()),
            libelle.to_string(),
        );
    }
}

/// Lignes LOGIQUES d'un PPD : une valeur entre guillemets peut courir sur plusieurs lignes physiques (spécification PPD),
/// elles sont rejointes par un `\n`. Les commentaires `*%` et les lignes qui ne commencent pas par `*` restent telles quelles.
fn lignes_logiques(texte: &str) -> Vec<String> {
    let mut sortie = Vec::new();
    let mut en_cours: Option<String> = None;
    for brute in texte.split('\n') {
        let ligne = brute.trim_end_matches('\r');
        if let Some(mut acc) = en_cours.take() {
            acc.push('\n');
            acc.push_str(ligne);
            if ligne.contains('"') {
                sortie.push(acc);
            } else {
                en_cours = Some(acc);
            }
        } else if ligne.starts_with('*')
            && !ligne.starts_with("*%")
            && ligne.matches('"').count() % 2 == 1
        {
            en_cours = Some(ligne.to_string());
        } else {
            sortie.push(ligne.to_string());
        }
    }
    sortie.extend(en_cours);
    sortie
}

fn compter(ppd: &mut PpdLu, mot_cle: &str) {
    let n = ppd.mots_cles.entry(mot_cle.to_string()).or_insert(0);
    *n = n.saturating_add(1);
}

/// Nom d'un enregistrement `*Mot nom/libellé: valeur` : de la fin du mot-clé jusqu'à `/` ou `:`.
fn nom_apres(reste: &str) -> String {
    reste
        .split(['/', ':'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn lire_structure(texte: &str) -> PpdLu {
    let mut ppd = PpdLu::default();
    let mut courante: Option<usize> = None;
    for ligne in lignes_logiques(texte) {
        if !ligne.starts_with('*') || ligne.starts_with("*%") {
            continue;
        }
        if let Some((langue, apres)) = traduction(&ligne) {
            compter(&mut ppd, "<traductions>");
            if let Some((mot, reste)) = apres.split_once(' ') {
                noter_libelle(&mut ppd, langue, mot, reste);
            }
            continue;
        }
        if let Some(reste) = ligne.strip_prefix("*OpenGroup: ") {
            noter_libelle(&mut ppd, "", "OpenGroup", reste);
        }
        if let Some(reste) = ligne.strip_prefix("*OpenUI *") {
            compter(&mut ppd, "OpenUI");
            noter_libelle(&mut ppd, "", "OpenUI", reste);
            ppd.options.push(OptionLue {
                nom: nom_apres(reste),
                choix: Vec::new(),
            });
            courante = ppd.options.len().checked_sub(1);
            continue;
        }
        if ligne.starts_with("*CloseUI:") {
            compter(&mut ppd, "CloseUI");
            courante = None;
            continue;
        }
        if let Some(reste) = ligne.strip_prefix("*ImageableArea ") {
            ppd.zones.insert(nom_apres(reste), entre_guillemets(reste));
            continue;
        }
        if let Some(reste) = ligne.strip_prefix("*PaperDimension ") {
            ppd.dimensions
                .insert(nom_apres(reste), entre_guillemets(reste));
            continue;
        }
        // Un défaut est une donnée de l'option (où qu'il soit écrit), pas un mot-clé de premier niveau.
        if let Some((nom, valeur)) = ligne
            .strip_prefix("*Default")
            .and_then(|r| r.split_once(':'))
            && !nom.is_empty()
            && !nom.contains(' ')
            && !nom.contains('/')
        {
            ppd.defauts
                .insert(nom.to_string(), valeur.trim().to_string());
            continue;
        }
        // Dans un bloc d'option, les lignes `*<option> <choix>/<libellé>: "<charge>"` sont ses choix.
        if let Some(i) = courante
            && let Some(nom_option) = ppd.options.get(i).map(|o| o.nom.clone())
            && let Some(reste) = ligne
                .strip_prefix('*')
                .and_then(|r| r.strip_prefix(nom_option.as_str()))
                .and_then(|r| r.strip_prefix(' '))
        {
            noter_libelle(&mut ppd, "", &nom_option, reste);
            if let Some(o) = ppd.options.get_mut(i) {
                o.choix.push(ChoixLu {
                    nom: nom_apres(reste),
                    charge: entre_guillemets(reste),
                });
            }
            continue;
        }
        let mot_cle = ligne
            .get(1..)
            .and_then(|r| r.split([' ', ':']).next())
            .unwrap_or_default();
        compter(&mut ppd, mot_cle);
    }
    ppd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::c_source::lire_limites;

    const PPDMIN_H: &str = include_str!("../../../src/ppdmin.h");

    fn limites() -> Result<LimitesPpd, String> {
        lire_limites(PPDMIN_H)
    }

    const BON: &str = "*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n*OpenUI *pjlDensity/Densite: PickOne\n*DefaultpjlDensity: 3\n*pjlDensity 1/1: \"\"\n*pjlDensity 3/3: \"\"\n*CloseUI: *pjlDensity\n";

    #[test]
    fn un_ppd_correct_se_lit_comme_le_filtre() -> Result<(), String> {
        let lim = limites()?;
        let o = lire_comme_le_filtre(BON, &lim).map_err(|e| e.join("; "))?;
        assert_eq!(o.len(), 1);
        let premiere = o.first().ok_or("aucune option")?;
        assert_eq!(premiere.defaut, "3");
        assert_eq!(premiere.choix, vec!["1".to_string(), "3".to_string()]);
        Ok(())
    }

    #[test]
    fn un_defaut_hors_des_choix_est_refuse() -> Result<(), String> {
        let lim = limites()?;
        let mauvais = BON.replace("*DefaultpjlDensity: 3", "*DefaultpjlDensity: 9");
        assert!(lire_comme_le_filtre(&mauvais, &lim).is_err());
        Ok(())
    }

    #[test]
    fn un_nom_de_choix_hors_du_jeu_de_caracteres_est_refuse() -> Result<(), String> {
        let lim = limites()?;
        let mauvais = BON.replace("*pjlDensity 3/3", "*pjlDensity 3#/3");
        assert!(lire_comme_le_filtre(&mauvais, &lim).is_err());
        Ok(())
    }

    #[test]
    fn un_gabarit_qui_ne_commence_pas_par_pjl_set_est_refuse() -> Result<(), String> {
        let lim = limites()?;
        let mauvais = BON.replace("@PJL SET DENSITY", "@PJL ENTER LANGUAGE");
        assert!(lire_comme_le_filtre(&mauvais, &lim).is_err());
        Ok(())
    }

    #[test]
    fn un_gabarit_qui_cite_un_choix_inconnu_est_refuse() -> Result<(), String> {
        let lim = limites()?;
        let mauvais = BON.replace("%s%n", "%?Zorg:OFF;%n");
        assert!(lire_comme_le_filtre(&mauvais, &lim).is_err());
        Ok(())
    }

    #[test]
    fn les_libelles_se_lisent_en_base_et_en_traduction() {
        let p = lire_structure(
            "*OpenGroup: Paper/Papier base\n*OpenUI *Duplex/Recto: PickOne\n*Duplex None/Off: \"\"\n*CloseUI: *Duplex\n*CloseGroup: Paper\n*fr.Translation Duplex/Impression: \"\"\n*fr.Duplex None/Désactivé: \"\"\n",
        );
        let lu = |k: &str| p.libelles.get(k).map(String::as_str);
        assert_eq!(lu("|OpenGroup|Paper"), Some("Papier base"));
        assert_eq!(lu("|OpenUI|Duplex"), Some("Recto"));
        assert_eq!(lu("|Duplex|None"), Some("Off"));
        assert_eq!(lu("fr|Translation|Duplex"), Some("Impression"));
        assert_eq!(lu("fr|Duplex|None"), Some("Désactivé"));
    }

    #[test]
    fn la_structure_se_lit() {
        let p = lire_structure(
            "*OpenUI *Duplex/Recto: PickOne\n*DefaultDuplex: None\n*Duplex None/Off: \"<</Duplex false>>setpagedevice\"\n*CloseUI: *Duplex\n*fr.Duplex None/Off: \"\"\n",
        );
        assert_eq!(p.options.len(), 1);
        assert_eq!(p.mots_cles.get("<traductions>"), Some(&1));
        assert_eq!(p.defauts.get("Duplex").map(String::as_str), Some("None"));
        assert_eq!(
            p.options
                .first()
                .and_then(|o| o.choix.first())
                .map(|c| c.charge.as_str()),
            Some("<</Duplex false>>setpagedevice")
        );
    }
}
