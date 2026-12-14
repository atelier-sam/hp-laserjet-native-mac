//! Lecture STRICTE de `data/options-m12w.txt` (format : en-tête du fichier et `docs/PPD.md`).
//!
//! WHY ce module ne dépend de rien d'autre dans xtask : le cœur Rust du filtre (m12w-core) relira le même fichier et
//! doit pouvoir reprendre ce module tel quel (il importe déjà de lui la règle des jetons de PPD, source unique). WHY si strict : le PPD en sort octet pour octet ; une tolérance (espace de
//! trop, doublon, champ en trop) serait une dérive silencieuse entre le fichier et ce que le filtre lit.

use std::collections::BTreeSet;

/// Version du format que ce lecteur comprend (première ligne utile du fichier : `format|1`).
pub const VERSION_FORMAT: u32 = 1;
/// Plafond d'un nom d'option ou de choix : 47 octets (48 NUL compris, `M12W_PPD_NAME_MAX` de `src/ppdmin.h`). Dérivé de la
/// constante de `m12w-core` : la valeur n'est écrite qu'à un endroit (R7), et `cargo xtask verifier` la recoupe avec le C.
pub const NOM_MAX: usize = m12w_core::ppd::NOM_MAX - 1;
/// Plafond d'un libellé, en octets (un libellé de menu qui dépasse n'est lisible nulle part).
pub const LIBELLE_MAX: usize = 80;

/// Les neuf options que le générateur sait écrire, dans l'ordre où le PPD les présente.
pub const OPTIONS: [&str; 9] = [
    "PageSize",
    "PageRegion",
    "Duplex",
    "InputSlot",
    "MediaType",
    "pjlDensity",
    "pjlJamRecovery",
    "Resolutions",
    "EconoMode",
];
/// Les trois groupes d'options de l'interface.
pub const GROUPES: [&str; 3] = ["Paper", "PrintOptions", "PrintQuality"];
/// Options qui portent un `defaut|` (PageRegion suit PageSize).
pub const OPTIONS_A_DEFAUT: [&str; 8] = [
    "PageSize",
    "Duplex",
    "InputSlot",
    "MediaType",
    "pjlDensity",
    "pjlJamRecovery",
    "Resolutions",
    "EconoMode",
];
/// Options dont les choix sont de simples `choix|` (nom + libellés) ; les autres ont leur genre dédié.
pub const OPTIONS_A_CHOIX_SIMPLES: [&str; 4] =
    ["Duplex", "pjlDensity", "pjlJamRecovery", "EconoMode"];
/// Options lues par le filtre dans le PPD (gabarit `*cupsPJL`).
pub const OPTIONS_PJL: [&str; 2] = ["pjlDensity", "pjlJamRecovery"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Libelle {
    pub en: String,
    pub fr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modele {
    pub fabricant: String,
    pub nom: String,
    pub nom_court: String,
    pub id1284: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marque {
    pub longue: String,
    pub courte: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marges {
    pub gauche: u32,
    pub bas: u32,
    pub droite: u32,
    pub haut: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PapierLibre {
    pub largeur_min: u32,
    pub largeur_max: u32,
    pub hauteur_min: u32,
    pub hauteur_max: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionLibelle {
    pub nom: String,
    pub libelle: Libelle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaut {
    pub option: String,
    pub choix: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Papier {
    pub choix: String,
    pub libelle: Libelle,
    pub largeur: u32,
    pub hauteur: u32,
    /// DMPAPER de la table du filtre pour `largeur` x `hauteur` (0 = aucun).
    pub code: u32,
    /// DMPAPER pour `hauteur` x `largeur` (0 = aucun).
    pub code_tourne: u32,
    /// `PaperDimension` tel que le PPD l'écrit : « largeur hauteur ».
    pub dimension: String,
    /// `ImageableArea` tel que le PPD l'écrit : « gauche bas droite haut ».
    pub zone: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoixSimple {
    pub option: String,
    pub nom: String,
    pub libelle: Libelle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bac {
    pub choix: String,
    pub libelle: Libelle,
    pub position: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Support {
    pub choix: String,
    pub libelle: Libelle,
    pub type_cups: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub choix: String,
    pub libelle: Libelle,
    pub res_x: u32,
    pub res_y: u32,
    pub compression: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incompatibilite {
    pub option_a: String,
    pub choix_a: Vec<String>,
    pub option_b: String,
    pub choix_b: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pjl {
    pub option: String,
    pub gabarit: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Donnees {
    pub modele: Modele,
    pub version: String,
    pub marque: Marque,
    pub filtre: String,
    pub marges: Marges,
    pub papier_libre: PapierLibre,
    pub options: Vec<OptionLibelle>,
    pub groupes: Vec<OptionLibelle>,
    pub defauts: Vec<Defaut>,
    pub papiers: Vec<Papier>,
    pub choix: Vec<ChoixSimple>,
    pub incompatibilites: Vec<Incompatibilite>,
    pub bacs: Vec<Bac>,
    pub supports: Vec<Support>,
    pub pjl: Vec<Pjl>,
    pub resolutions: Vec<Resolution>,
}

/// Un nom d'option ou de choix : [A-Za-z0-9_.+-], 1 à 47 octets. Même règle que `token_ok` de `src/ppdmin.c`.
pub fn nom_valide(s: &str) -> bool {
    !s.is_empty() && s.len() <= NOM_MAX && s.bytes().all(octet_de_nom)
}

/// Un octet permis dans un nom : la règle de `m12w_core::ppd::octet_de_nom` (source unique, R7) ; `verifier` recoupe `token_ok` du C.
pub fn octet_de_nom(b: u8) -> bool {
    m12w_core::ppd::octet_de_nom(b)
}

/// Champs d'une ligne, consommés dans l'ordre ; `fin` refuse un champ en trop.
struct Champs<'a> {
    numero: usize,
    genre: &'a str,
    restant: std::vec::IntoIter<&'a str>,
}

impl<'a> Champs<'a> {
    fn erreur(&self, msg: &str) -> String {
        format!("ligne {} ({}) : {}", self.numero, self.genre, msg)
    }

    fn texte(&mut self, nom: &str) -> Result<&'a str, String> {
        match self.restant.next() {
            Some(t) if !t.is_empty() => Ok(t),
            Some(_) => Err(self.erreur(&format!("champ « {nom} » vide"))),
            None => Err(self.erreur(&format!("champ « {nom} » manquant"))),
        }
    }

    fn nom(&mut self, champ: &str) -> Result<String, String> {
        let t = self.texte(champ)?;
        if nom_valide(t) {
            Ok(t.to_string())
        } else {
            Err(self.erreur(&format!(
                "« {t} » n'est pas un nom valide pour « {champ} » ([A-Za-z0-9_.+-], 1 à {NOM_MAX} octets)"
            )))
        }
    }

    fn libelle_seul(&mut self, champ: &str) -> Result<String, String> {
        let t = self.texte(champ)?;
        if t.len() > LIBELLE_MAX {
            return Err(self.erreur(&format!(
                "libellé « {champ} » de plus de {LIBELLE_MAX} octets"
            )));
        }
        if let Some(c) = t
            .chars()
            .find(|c| c.is_control() || matches!(c, '|' | ':' | '/' | '"'))
        {
            return Err(self.erreur(&format!("libellé « {t} » : caractère interdit {c:?}")));
        }
        Ok(t.to_string())
    }

    /// Deux champs consécutifs : anglais puis français.
    fn libelle(&mut self) -> Result<Libelle, String> {
        let en = self.libelle_seul("anglais")?;
        let fr = self.libelle_seul("français")?;
        Ok(Libelle { en, fr })
    }

    fn entier(&mut self, champ: &str) -> Result<u32, String> {
        let t = self.texte(champ)?;
        let chiffres = t.bytes().all(|b| b.is_ascii_digit());
        let zero_initial = t.len() > 1 && t.starts_with('0');
        if !chiffres || zero_initial {
            return Err(self.erreur(&format!(
                "« {t} » n'est pas un nombre décimal sans zéro initial (champ « {champ} »)"
            )));
        }
        t.parse::<u32>().map_err(|_| {
            self.erreur(&format!(
                "« {t} » hors des nombres admis (champ « {champ} »)"
            ))
        })
    }

    /// Un champ de décimaux séparés par une espace (`n` nombres exactement) ; rend le texte tel quel.
    fn decimaux(&mut self, champ: &str, n: usize) -> Result<String, String> {
        let t = self.texte(champ)?;
        let parts: Vec<&str> = t.split(' ').collect();
        if parts.len() != n || !parts.iter().all(|p| decimal(p).is_some()) {
            return Err(self.erreur(&format!(
                "champ « {champ} » : {n} nombres décimaux séparés par une espace attendus, trouvé « {t} »"
            )));
        }
        Ok(t.to_string())
    }

    fn fin(mut self) -> Result<(), String> {
        match self.restant.next() {
            None => Ok(()),
            Some(t) => Err(self.erreur(&format!("champ en trop : « {t} »"))),
        }
    }
}

/// Un décimal `123` ou `123.4567` (pas de signe, pas d'exposant) en `f64`.
pub fn decimal(s: &str) -> Option<f64> {
    let (entier, frac) = match s.split_once('.') {
        Some((e, f)) => (e, Some(f)),
        None => (s, None),
    };
    let ok_chiffres = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if !ok_chiffres(entier) || frac.is_some_and(|f| !ok_chiffres(f)) {
        return None;
    }
    s.parse::<f64>().ok()
}

/// Lit et valide le fichier. Toute entorse est une erreur qui dit la ligne.
pub fn lire(texte: &str) -> Result<Donnees, String> {
    if texte.contains('\r') {
        return Err("retour chariot (CR) interdit : fins de ligne LF seulement".into());
    }
    if texte.contains('\t') {
        return Err("tabulation interdite".into());
    }
    if !texte.ends_with('\n') {
        return Err("le fichier doit finir par une fin de ligne".into());
    }
    let mut format_vu = false;
    let mut modele = None;
    let mut version = None;
    let mut marque = None;
    let mut filtre = None;
    let mut marges = None;
    let mut papier_libre = None;
    let mut d = Donnees {
        modele: Modele {
            fabricant: String::new(),
            nom: String::new(),
            nom_court: String::new(),
            id1284: String::new(),
        },
        version: String::new(),
        marque: Marque {
            longue: String::new(),
            courte: String::new(),
        },
        filtre: String::new(),
        marges: Marges {
            gauche: 0,
            bas: 0,
            droite: 0,
            haut: 0,
        },
        papier_libre: PapierLibre {
            largeur_min: 0,
            largeur_max: 0,
            hauteur_min: 0,
            hauteur_max: 0,
        },
        options: Vec::new(),
        groupes: Vec::new(),
        defauts: Vec::new(),
        papiers: Vec::new(),
        choix: Vec::new(),
        incompatibilites: Vec::new(),
        bacs: Vec::new(),
        supports: Vec::new(),
        pjl: Vec::new(),
        resolutions: Vec::new(),
    };
    let mut cles: BTreeSet<String> = BTreeSet::new();

    for (i, ligne) in texte.lines().enumerate() {
        let numero = i.saturating_add(1);
        if ligne.is_empty() || ligne.starts_with('#') {
            continue;
        }
        if ligne.starts_with(' ') || ligne.ends_with(' ') {
            return Err(format!("ligne {numero} : espace en début ou fin de ligne"));
        }
        let mut morceaux = ligne.split('|');
        let genre = morceaux.next().unwrap_or_default();
        let champs_bruts: Vec<&str> = morceaux.collect();
        if let Some(c) = champs_bruts
            .iter()
            .find(|c| c.starts_with(' ') || c.ends_with(' '))
        {
            return Err(format!(
                "ligne {numero} ({genre}) : espace en début ou fin du champ « {c} »"
            ));
        }
        let mut c = Champs {
            numero,
            genre,
            restant: champs_bruts.into_iter(),
        };
        if genre != "format" && !format_vu {
            return Err(format!(
                "ligne {numero} : la première ligne utile doit être `format|{VERSION_FORMAT}`, trouvé « {genre} »"
            ));
        }
        // Clé d'unicité de l'enregistrement : le genre seul pour les enregistrements uniques, genre + nom sinon.
        let cle_unique = |extra: &str| format!("{genre}|{extra}");
        let unique = |cle: String, cles: &mut BTreeSet<String>| -> Result<(), String> {
            if cles.insert(cle.clone()) {
                Ok(())
            } else {
                Err(format!("ligne {numero} ({genre}) : doublon « {cle} »"))
            }
        };
        match genre {
            "format" => {
                let v = c.entier("version")?;
                c.fin()?;
                if format_vu {
                    return Err(format!("ligne {numero} : `format` déclaré deux fois"));
                }
                if v != VERSION_FORMAT {
                    return Err(format!(
                        "ligne {numero} : format {v} inconnu (ce lecteur comprend le format {VERSION_FORMAT})"
                    ));
                }
                format_vu = true;
            }
            "modele" => {
                let m = Modele {
                    fabricant: c.libelle_seul("fabricant")?,
                    nom: c.libelle_seul("nom")?,
                    nom_court: c.libelle_seul("nom court")?,
                    id1284: c.texte("id1284")?.to_string(),
                };
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                modele = Some(m);
            }
            "version" => {
                let v = c.texte("version")?.to_string();
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                version = Some(v);
            }
            "marque" => {
                let m = Marque {
                    longue: c.texte("suffixe long")?.to_string(),
                    courte: c.texte("suffixe court")?.to_string(),
                };
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                marque = Some(m);
            }
            "filtre" => {
                let f = c.texte("chemin")?.to_string();
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                filtre = Some(f);
            }
            "marges" => {
                let m = Marges {
                    gauche: c.entier("gauche")?,
                    bas: c.entier("bas")?,
                    droite: c.entier("droite")?,
                    haut: c.entier("haut")?,
                };
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                marges = Some(m);
            }
            "papier-perso" => {
                let p = PapierLibre {
                    largeur_min: c.entier("largeur min")?,
                    largeur_max: c.entier("largeur max")?,
                    hauteur_min: c.entier("hauteur min")?,
                    hauteur_max: c.entier("hauteur max")?,
                };
                c.fin()?;
                unique(cle_unique(""), &mut cles)?;
                papier_libre = Some(p);
            }
            "option" | "groupe" => {
                let o = OptionLibelle {
                    nom: c.nom("nom")?,
                    libelle: c.libelle()?,
                };
                c.fin()?;
                unique(cle_unique(&o.nom), &mut cles)?;
                if genre == "option" {
                    d.options.push(o);
                } else {
                    d.groupes.push(o);
                }
            }
            "defaut" => {
                let e = Defaut {
                    option: c.nom("option")?,
                    choix: c.nom("choix")?,
                };
                c.fin()?;
                unique(cle_unique(&e.option), &mut cles)?;
                d.defauts.push(e);
            }
            "papier" => {
                let p = Papier {
                    choix: c.nom("choix")?,
                    libelle: c.libelle()?,
                    largeur: c.entier("largeur")?,
                    hauteur: c.entier("hauteur")?,
                    code: c.entier("DMPAPER droit")?,
                    code_tourne: c.entier("DMPAPER tourné")?,
                    dimension: c.decimaux("PaperDimension", 2)?,
                    zone: c.decimaux("ImageableArea", 4)?,
                };
                c.fin()?;
                unique(cle_unique(&p.choix), &mut cles)?;
                d.papiers.push(p);
            }
            "choix" => {
                let option = c.nom("option")?;
                let s = ChoixSimple {
                    nom: c.nom("choix")?,
                    libelle: c.libelle()?,
                    option,
                };
                c.fin()?;
                if !OPTIONS_A_CHOIX_SIMPLES.contains(&s.option.as_str()) {
                    return Err(format!(
                        "ligne {numero} (choix) : l'option « {} » n'a pas de choix simples (utiliser son genre dédié)",
                        s.option
                    ));
                }
                unique(format!("{genre}|{}|{}", s.option, s.nom), &mut cles)?;
                d.choix.push(s);
            }
            "incompatible" => {
                let option_a = c.nom("option A")?;
                let choix_a = liste_de_noms(&mut c, "choix A")?;
                let option_b = c.nom("option B")?;
                let choix_b = liste_de_noms(&mut c, "choix B")?;
                c.fin()?;
                unique(format!("{genre}|{option_a}|{option_b}"), &mut cles)?;
                d.incompatibilites.push(Incompatibilite {
                    option_a,
                    choix_a,
                    option_b,
                    choix_b,
                });
            }
            "bac" => {
                let b = Bac {
                    choix: c.nom("choix")?,
                    libelle: c.libelle()?,
                    position: c.entier("MediaPosition")?,
                };
                c.fin()?;
                unique(cle_unique(&b.choix), &mut cles)?;
                d.bacs.push(b);
            }
            "support" => {
                let s = Support {
                    choix: c.nom("choix")?,
                    libelle: c.libelle()?,
                    type_cups: c.entier("cupsMediaType")?,
                };
                c.fin()?;
                unique(cle_unique(&s.choix), &mut cles)?;
                d.supports.push(s);
            }
            "pjl" => {
                let option = c.nom("option")?;
                let gabarit = c.texte("gabarit")?.to_string();
                c.fin()?;
                unique(cle_unique(&option), &mut cles)?;
                d.pjl.push(Pjl { option, gabarit });
            }
            "resolution" => {
                let r = Resolution {
                    choix: c.nom("choix")?,
                    libelle: c.libelle()?,
                    res_x: c.entier("HWResolution x")?,
                    res_y: c.entier("HWResolution y")?,
                    compression: c.entier("cupsCompression")?,
                };
                c.fin()?;
                unique(cle_unique(&r.choix), &mut cles)?;
                d.resolutions.push(r);
            }
            autre => {
                return Err(format!(
                    "ligne {numero} : genre d'enregistrement inconnu « {autre} »"
                ));
            }
        }
    }

    let manque = |nom: &str| format!("enregistrement `{nom}` absent");
    d.modele = modele.ok_or_else(|| manque("modele"))?;
    d.version = version.ok_or_else(|| manque("version"))?;
    d.marque = marque.ok_or_else(|| manque("marque"))?;
    d.filtre = filtre.ok_or_else(|| manque("filtre"))?;
    d.marges = marges.ok_or_else(|| manque("marges"))?;
    d.papier_libre = papier_libre.ok_or_else(|| manque("papier-perso"))?;
    if !format_vu {
        return Err("`format|1` absent".into());
    }
    valider(&d)?;
    Ok(d)
}

fn liste_de_noms(c: &mut Champs<'_>, champ: &str) -> Result<Vec<String>, String> {
    let t = c.texte(champ)?;
    let noms: Vec<&str> = t.split(',').collect();
    if let Some(mauvais) = noms.iter().find(|n| !nom_valide(n)) {
        return Err(c.erreur(&format!(
            "« {mauvais} » n'est pas un nom valide dans la liste « {champ} »"
        )));
    }
    Ok(noms.into_iter().map(str::to_string).collect())
}

/// Les noms de choix connus d'une option, dans l'ordre du fichier.
pub fn noms_de_choix(d: &Donnees, option: &str) -> Vec<String> {
    match option {
        "PageSize" | "PageRegion" => d.papiers.iter().map(|p| p.choix.clone()).collect(),
        "InputSlot" => d.bacs.iter().map(|b| b.choix.clone()).collect(),
        "MediaType" => d.supports.iter().map(|s| s.choix.clone()).collect(),
        "Resolutions" => d.resolutions.iter().map(|r| r.choix.clone()).collect(),
        _ => d
            .choix
            .iter()
            .filter(|c| c.option == option)
            .map(|c| c.nom.clone())
            .collect(),
    }
}

/// Cohérence du fichier pris EN ENTIER (la lecture ligne à ligne a déjà vérifié chaque forme).
fn valider(d: &Donnees) -> Result<(), String> {
    // Options et groupes : exactement ceux que le générateur sait écrire, chacun une fois.
    let noms_options: Vec<&str> = d.options.iter().map(|o| o.nom.as_str()).collect();
    for attendu in OPTIONS {
        if !noms_options.contains(&attendu) {
            return Err(format!("`option|{attendu}|...` absent"));
        }
    }
    if let Some(inconnue) = noms_options.iter().find(|n| !OPTIONS.contains(n)) {
        return Err(format!("option « {inconnue} » inconnue du générateur"));
    }
    let noms_groupes: Vec<&str> = d.groupes.iter().map(|g| g.nom.as_str()).collect();
    for attendu in GROUPES {
        if !noms_groupes.contains(&attendu) {
            return Err(format!("`groupe|{attendu}|...` absent"));
        }
    }
    if let Some(inconnu) = noms_groupes.iter().find(|n| !GROUPES.contains(n)) {
        return Err(format!("groupe « {inconnu} » inconnu du générateur"));
    }
    // Défauts : un par option (sauf PageRegion), qui est un de ses choix.
    for option in OPTIONS_A_DEFAUT {
        let defaut = d
            .defauts
            .iter()
            .find(|e| e.option == option)
            .ok_or_else(|| format!("`defaut|{option}|...` absent"))?;
        let choix = noms_de_choix(d, option);
        if choix.is_empty() {
            return Err(format!("l'option {option} n'a aucun choix"));
        }
        if !choix.contains(&defaut.choix) {
            return Err(format!(
                "défaut de {option} : « {} » n'est pas un de ses choix ({})",
                defaut.choix,
                choix.join(", ")
            ));
        }
    }
    if let Some(e) = d
        .defauts
        .iter()
        .find(|e| !OPTIONS_A_DEFAUT.contains(&e.option.as_str()))
    {
        return Err(format!(
            "`defaut|{}|...` : cette option n'a pas de défaut propre",
            e.option
        ));
    }
    // Ensembles de choix fixés par la nature de l'option.
    let exige = |option: &str, attendus: &[&str]| -> Result<(), String> {
        let mut a = noms_de_choix(d, option);
        a.sort();
        let mut b: Vec<String> = attendus.iter().map(|s| s.to_string()).collect();
        b.sort();
        if a == b {
            Ok(())
        } else {
            Err(format!(
                "choix de {option} : {} attendus, trouvé {}",
                b.join(", "),
                a.join(", ")
            ))
        }
    };
    exige("Duplex", &["None", "DuplexNoTumble", "DuplexTumble"])?;
    exige("pjlJamRecovery", &["True", "False"])?;
    exige("EconoMode", &["True", "False"])?;
    if noms_de_choix(d, "pjlDensity").is_empty() {
        return Err("choix de pjlDensity : aucun".into());
    }
    // Gabarits PJL : exactement pour les options que le filtre lit.
    let mut avec_gabarit: Vec<&str> = d.pjl.iter().map(|p| p.option.as_str()).collect();
    avec_gabarit.sort_unstable();
    let mut attendues = OPTIONS_PJL.to_vec();
    attendues.sort_unstable();
    if avec_gabarit != attendues {
        return Err(format!(
            "gabarits `pjl|` pour {} attendus, trouvé {}",
            attendues.join(", "),
            avec_gabarit.join(", ")
        ));
    }
    // Incompatibilités : options et choix existants.
    for i in &d.incompatibilites {
        for (option, choix) in [(&i.option_a, &i.choix_a), (&i.option_b, &i.choix_b)] {
            let connus = noms_de_choix(d, option);
            if let Some(x) = choix.iter().find(|x| !connus.contains(x)) {
                return Err(format!(
                    "incompatible|{}|... : « {x} » n'est pas un choix de {option}",
                    i.option_a
                ));
            }
        }
    }
    // Formats : géométrie cohérente avec les marges, entiers cohérents avec les dimensions.
    let libre = d.papier_libre;
    if libre.largeur_min > libre.largeur_max || libre.hauteur_min > libre.hauteur_max {
        return Err("papier-perso : minimum plus grand que le maximum".into());
    }
    for p in &d.papiers {
        let dim: Vec<f64> = p.dimension.split(' ').filter_map(decimal).collect();
        let zone: Vec<f64> = p.zone.split(' ').filter_map(decimal).collect();
        let (Some(&dl), Some(&dh)) = (dim.first(), dim.get(1)) else {
            return Err(format!("papier {} : PaperDimension illisible", p.choix));
        };
        let (Some(&zg), Some(&zb), Some(&zd), Some(&zh)) =
            (zone.first(), zone.get(1), zone.get(2), zone.get(3))
        else {
            return Err(format!("papier {} : ImageableArea illisible", p.choix));
        };
        if (dl - f64::from(p.largeur)).abs() > 0.5 || (dh - f64::from(p.hauteur)).abs() > 0.5 {
            return Err(format!(
                "papier {} : PaperDimension « {} » s'écarte de plus d'un demi-point du PageSize {}x{}",
                p.choix, p.dimension, p.largeur, p.hauteur
            ));
        }
        let m = d.marges;
        let attendue = (
            f64::from(m.gauche),
            f64::from(m.bas),
            dl - f64::from(m.droite),
            dh - f64::from(m.haut),
        );
        if (zg - attendue.0).abs() > 0.001
            || (zb - attendue.1).abs() > 0.001
            || (zd - attendue.2).abs() > 0.001
            || (zh - attendue.3).abs() > 0.001
        {
            return Err(format!(
                "papier {} : ImageableArea « {} » n'est pas PaperDimension moins les marges ({} {} {} {})",
                p.choix, p.zone, attendue.0, attendue.1, attendue.2, attendue.3
            ));
        }
        if p.largeur < libre.largeur_min
            || p.largeur > libre.largeur_max
            || p.hauteur < libre.hauteur_min
            || p.hauteur > libre.hauteur_max
        {
            return Err(format!(
                "papier {} : hors de la plage de papier-perso",
                p.choix
            ));
        }
    }
    // Bac : une position par choix, deux choix ne partagent pas la leur.
    let mut positions: Vec<u32> = d.bacs.iter().map(|b| b.position).collect();
    positions.sort_unstable();
    positions.dedup();
    if positions.len() != d.bacs.len() {
        return Err("bac : deux choix partagent une MediaPosition".into());
    }
    for r in &d.resolutions {
        if r.compression == 0 || r.res_x == 0 || r.res_y == 0 {
            return Err(format!("resolution {} : valeur nulle", r.choix));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le vrai fichier du dépôt, lu à la compilation (le test échoue si le fichier ne se lit plus).
    const FICHIER: &str = include_str!("../../../data/options-m12w.txt");

    #[test]
    fn le_fichier_du_depot_se_lit() -> Result<(), String> {
        let d = lire(FICHIER)?;
        assert_eq!(d.papiers.len(), 18);
        assert_eq!(d.bacs.len(), 2);
        assert_eq!(d.supports.len(), 16);
        assert_eq!(d.resolutions.len(), 2);
        assert_eq!(d.marque.longue, "(natif arm64)");
        Ok(())
    }

    #[test]
    fn le_bac_par_defaut_est_auto() -> Result<(), String> {
        let d = lire(FICHIER)?;
        let defaut = d
            .defauts
            .iter()
            .find(|e| e.option == "InputSlot")
            .ok_or("pas de defaut InputSlot")?;
        assert_eq!(defaut.choix, "Auto");
        Ok(())
    }

    fn refuse(modif: impl Fn(&str) -> String, attendu: &str) -> Result<(), String> {
        let texte = modif(FICHIER);
        match lire(&texte) {
            Ok(_) => Err(format!(
                "le fichier modifié a été accepté (attendu : refus contenant « {attendu} »)"
            )),
            Err(e) if e.contains(attendu) => Ok(()),
            Err(e) => Err(format!(
                "refus pour une autre raison : {e} (attendu « {attendu} »)"
            )),
        }
    }

    #[test]
    fn un_nombre_avec_zero_initial_est_refuse() -> Result<(), String> {
        refuse(
            |t| t.replace("marges|12|12|12|12", "marges|012|12|12|12"),
            "zéro initial",
        )
    }

    #[test]
    fn un_champ_en_trop_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                t.replace(
                    "bac|Auto|Automatic|Automatique|7",
                    "bac|Auto|Automatic|Automatique|7|x",
                )
            },
            "champ en trop",
        )
    }

    #[test]
    fn un_doublon_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                t.replace(
                    "bac|Manual|Manual feed|Alimentation manuelle|4",
                    "bac|Auto|Manual feed|Alimentation manuelle|4",
                )
            },
            "doublon",
        )
    }

    #[test]
    fn une_espace_de_fin_de_champ_est_refusee() -> Result<(), String> {
        refuse(
            |t| t.replace("|Automatic|", "|Automatic |"),
            "espace en début ou fin du champ",
        )
    }

    #[test]
    fn un_nom_de_choix_hors_du_jeu_de_caracteres_est_refuse() -> Result<(), String> {
        refuse(
            |t| t.replace("choix|pjlDensity|3|3|3", "choix|pjlDensity|3\"x|3|3"),
            "pas un nom valide",
        )
    }

    #[test]
    fn un_defaut_qui_n_est_pas_un_choix_est_refuse() -> Result<(), String> {
        refuse(
            |t| t.replace("defaut|InputSlot|Auto", "defaut|InputSlot|Tray9"),
            "n'est pas un de ses choix",
        )
    }

    #[test]
    fn un_genre_inconnu_est_refuse() -> Result<(), String> {
        refuse(
            |t| format!("{t}machin|1\n"),
            "genre d'enregistrement inconnu",
        )
    }

    #[test]
    fn un_fichier_sans_fin_de_ligne_est_refuse() -> Result<(), String> {
        refuse(|t| t.trim_end().to_string(), "fin de ligne")
    }

    #[test]
    fn une_zone_imprimable_incoherente_est_refusee() -> Result<(), String> {
        refuse(
            |t| t.replace("|612 792|12 12 600 780", "|612 792|12 12 600 781"),
            "moins les marges",
        )
    }

    #[test]
    fn un_format_inconnu_est_refuse() -> Result<(), String> {
        refuse(|t| t.replace("format|1", "format|2"), "format 2 inconnu")
    }

    #[test]
    fn decimal_refuse_les_formes_larges() {
        assert_eq!(decimal("12"), Some(12.0));
        assert_eq!(decimal("515.9055"), Some(515.9055));
        assert_eq!(decimal("-1"), None);
        assert_eq!(decimal("1e3"), None);
        assert_eq!(decimal("1."), None);
        assert_eq!(decimal(".5"), None);
    }
}
