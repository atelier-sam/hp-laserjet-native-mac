//! Lecture STRICTE de `data/options-m12w.txt` (format : en-tête du fichier et `docs/PPD.md`).
//!
//! WHY ce module ne dépend de rien d'autre dans xtask : le cœur Rust du filtre (m12w-core) relira le même fichier et
//! doit pouvoir reprendre ce module tel quel (il importe déjà de lui la règle des jetons de PPD, source unique). WHY si strict : le PPD en sort octet pour octet ; une tolérance (espace de
//! trop, doublon, champ en trop) serait une dérive silencieuse entre le fichier et ce que le filtre lit.

use std::collections::BTreeSet;

/// Version du format que ce lecteur comprend (première ligne utile du fichier : `format|2`). Le 2 remplace l'enregistrement unique
/// `modele|` du format 1 par des `famille|` (un PPD chacune) et des `modele|` rattachés à une famille. Depuis la v0.2.2 chaque `famille|`
/// porte UN SEUL `modele|` (un PPD par modèle), le format reste le 2.
pub const VERSION_FORMAT: u32 = 2;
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

/// Un PPD = UN modèle (v0.2.2 ; la v0.2.0 en faisait un par identifiant USB, comme les `hpm11.ppd` et `hpm11w.ppd` de HP). Plusieurs PPD
/// partagent un même identifiant USB : le filtre est le même, c'est le NickName, le `*Product` et le 1284DeviceID qui distinguent le modèle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Famille {
    /// Clé courte du PPD (le MDL en minuscules : `m12w`), celle du `modele|`.
    pub cle: String,
    pub fabricant: String,
    /// `*ModelName` du PPD : le nom du modèle (« HP LaserJet Pro M13cw »).
    pub nom: String,
    pub nom_court: String,
    /// `*PCFileName` (8.3 : la spécification PPD l'exige).
    pub pc_file_name: String,
    /// Identifiant USB `vvvv:pppp`, hexadécimal minuscule.
    pub usb: String,
    /// PPD commité, relatif à la racine du dépôt.
    pub fichier: String,
    /// Nom sous lequel `install.sh --sans-file` pose le PPD pour Réglages > Imprimantes.
    pub fichier_systeme: String,
}

/// Un modèle servi par le PPD d'une famille. Son nom (`*Product`, `MODEL:` du 1284) est celui de HP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modele {
    pub famille: String,
    pub nom: String,
    pub id1284: String,
    /// Imprimé sur papier par nous (`tested`) ou jamais vu sur le matériel (`untested`).
    pub teste: bool,
}

impl Modele {
    /// Le MDL : dernier mot du nom (« M12w »), hors le mot « MFP » que HP met derrière le nom d'un multifonction (« HP LaserJet
    /// Professional M1132 MFP » a pour MDL « M1132 »). Le shell le compare, en minuscules, à ce que `lpinfo -v` annonce.
    pub fn mdl(&self) -> &str {
        let mut mots = self.nom.rsplit(' ');
        match mots.next() {
            Some("MFP") => mots.next().unwrap_or_default(),
            autre => autre.unwrap_or_default(),
        }
    }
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
    pub familles: Vec<Famille>,
    pub modeles: Vec<Modele>,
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
    let mut version = None;
    let mut marque = None;
    let mut filtre = None;
    let mut marges = None;
    let mut papier_libre = None;
    let mut d = Donnees {
        familles: Vec::new(),
        modeles: Vec::new(),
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
            "famille" => {
                let f = Famille {
                    cle: c.nom("clé")?,
                    fabricant: c.libelle_seul("fabricant")?,
                    nom: c.libelle_seul("nom")?,
                    nom_court: c.libelle_seul("nom court")?,
                    pc_file_name: c.texte("PCFileName")?.to_string(),
                    usb: c.texte("VID:PID")?.to_string(),
                    fichier: c.texte("PPD commité")?.to_string(),
                    fichier_systeme: c.texte("PPD de Réglages")?.to_string(),
                };
                c.fin()?;
                unique(cle_unique(&f.cle), &mut cles)?;
                d.familles.push(f);
            }
            "modele" => {
                let m = Modele {
                    famille: c.nom("famille")?,
                    nom: c.libelle_seul("nom")?,
                    id1284: c.texte("id1284")?.to_string(),
                    teste: match c.texte("état")? {
                        "tested" => true,
                        "untested" => false,
                        autre => {
                            return Err(c.erreur(&format!(
                                "état « {autre} » : `tested` ou `untested` attendu"
                            )));
                        }
                    },
                };
                c.fin()?;
                unique(cle_unique(&m.nom), &mut cles)?;
                d.modeles.push(m);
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
    d.version = version.ok_or_else(|| manque("version"))?;
    d.marque = marque.ok_or_else(|| manque("marque"))?;
    d.filtre = filtre.ok_or_else(|| manque("filtre"))?;
    d.marges = marges.ok_or_else(|| manque("marges"))?;
    d.papier_libre = papier_libre.ok_or_else(|| manque("papier-perso"))?;
    if !format_vu {
        return Err(format!("`format|{VERSION_FORMAT}` absent"));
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

/// `vvvv:pppp` en hexadécimal minuscule, ou `-` : l'identifiant USB du modèle n'est pas établi (aucune source : ni usb.ids ni HP ne le
/// donnent). On n'invente jamais un identifiant ; le shell l'affiche alors comme inconnu et reconnaît le modèle par le nom de l'URI.
fn usb_valide(s: &str) -> bool {
    s == USB_INCONNU
        || s.split_once(':').is_some_and(|(v, p)| {
            [v, p].iter().all(|m| {
                m.len() == 4
                    && m.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        })
}

/// Valeur de la colonne VID:PID quand l'identifiant USB du modèle n'est pas établi.
pub const USB_INCONNU: &str = "-";

/// Un nom de fichier `.ppd` sans dossier : lettres, chiffres, `_`, `-`, `.` ; `max_souche` plafonne la partie avant `.ppd` (8 pour 8.3).
fn nom_ppd_valide(s: &str, max_souche: usize) -> bool {
    s.strip_suffix(".ppd").is_some_and(|souche| {
        !souche.is_empty()
            && souche.len() <= max_souche
            && souche
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// Les familles et les modèles : ce que le shell (tableau généré dans `lib-m12w.sh`) et le générateur de PPD lisent tous deux.
fn valider_modeles(d: &Donnees) -> Result<(), String> {
    if d.familles.is_empty() {
        return Err("aucune `famille|`".into());
    }
    if d.modeles.is_empty() {
        return Err("aucun `modele|`".into());
    }
    let distincts = |valeurs: Vec<String>, quoi: &str| -> Result<(), String> {
        let ensemble: BTreeSet<&String> = valeurs.iter().collect();
        if ensemble.len() == valeurs.len() {
            Ok(())
        } else {
            Err(format!("deux familles partagent le même {quoi}"))
        }
    };
    // Pas d'unicité du VID:PID : trois PPD partagent chaque identifiant USB (un par modèle de la famille matérielle).
    distincts(
        d.familles.iter().map(|f| f.fichier.clone()).collect(),
        "PPD commité",
    )?;
    distincts(
        d.familles
            .iter()
            .map(|f| f.fichier_systeme.clone())
            .collect(),
        "nom de PPD pour Réglages",
    )?;
    distincts(
        d.familles.iter().map(|f| f.pc_file_name.clone()).collect(),
        "PCFileName",
    )?;
    distincts(
        d.familles.iter().map(|f| f.nom.clone()).collect(),
        "ModelName",
    )?;
    for f in &d.familles {
        if !usb_valide(&f.usb) {
            return Err(format!(
                "famille {} : VID:PID « {} » : `vvvv:pppp` en hexadécimal minuscule attendu",
                f.cle, f.usb
            ));
        }
        if !nom_ppd_valide(&f.pc_file_name, 8) {
            return Err(format!(
                "famille {} : PCFileName « {} » n'est pas au format 8.3 (`.ppd`, 8 caractères au plus avant le point)",
                f.cle, f.pc_file_name
            ));
        }
        if !nom_ppd_valide(&f.fichier_systeme, 63) {
            return Err(format!(
                "famille {} : nom de PPD pour Réglages « {} » : lettres, chiffres, `_` et `-` seulement, `.ppd` au bout",
                f.cle, f.fichier_systeme
            ));
        }
        let ok_chemin = f
            .fichier
            .strip_prefix("packaging/")
            .is_some_and(|nom| nom_ppd_valide(nom, 63));
        if !ok_chemin {
            return Err(format!(
                "famille {} : PPD commité « {} » : `packaging/<nom>.ppd` attendu",
                f.cle, f.fichier
            ));
        }
        // UN PPD PAR MODÈLE : le NickName, le `*Product` et le 1284DeviceID d'un PPD disent le modèle qu'on choisit dans Réglages.
        let nb = d.modeles.iter().filter(|m| m.famille == f.cle).count();
        if nb != 1 {
            return Err(format!(
                "famille {} : {nb} `modele|` rattachés, un seul attendu (un PPD par modèle)",
                f.cle
            ));
        }
    }
    let mut mdl_vus: BTreeSet<String> = BTreeSet::new();
    for m in &d.modeles {
        if !d.familles.iter().any(|f| f.cle == m.famille) {
            return Err(format!(
                "modele « {} » : famille « {} » inconnue",
                m.nom, m.famille
            ));
        }
        // Le nom est écrit tel quel dans une variable shell citée (modeles.rs) : lettres, chiffres et espaces seulement.
        if !m
            .nom
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b' ')
        {
            return Err(format!(
                "modele « {} » : lettres, chiffres et espaces seulement dans le nom",
                m.nom
            ));
        }
        let mdl = m.mdl();
        if mdl.is_empty() || !mdl.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!(
                "modele « {} » : le dernier mot du nom (le MDL) doit être alphanumérique",
                m.nom
            ));
        }
        if !mdl_vus.insert(mdl.to_ascii_lowercase()) {
            return Err(format!(
                "modele « {} » : le MDL « {mdl} » existe déjà (la casse ne compte pas : `lpinfo -v` est lu en minuscules)",
                m.nom
            ));
        }
        if !m.id1284.ends_with(&format!(";MODEL:{}", m.nom)) {
            return Err(format!(
                "modele « {} » : l'identifiant IEEE 1284 doit finir par `;MODEL:{}`",
                m.nom, m.nom
            ));
        }
    }
    Ok(())
}

/// Cohérence du fichier pris EN ENTIER (la lecture ligne à ligne a déjà vérifié chaque forme).
fn valider(d: &Donnees) -> Result<(), String> {
    valider_modeles(d)?;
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
        refuse(|t| t.replace("format|2", "format|3"), "format 3 inconnu")
    }

    #[test]
    fn les_modeles_et_leurs_ppd_se_lisent() -> Result<(), String> {
        let d = lire(FICHIER)?;
        // Six M11-M13, douze P1100 (six « sans w », six « w »), dix-sept multifonctions M1130 / M1210 : un PPD par modèle.
        assert_eq!(d.familles.len(), 35);
        assert_eq!(d.modeles.len(), 35);
        let mdl: Vec<&str> = d.modeles.iter().map(Modele::mdl).collect();
        assert_eq!(
            mdl,
            [
                "M12w", "M11w", "M13cw", "M12a", "M11a", "M13c", "P1102", "P1104", "P1106",
                "P1107", "P1108", "P1109", "P1102w", "P1104w", "P1106w", "P1107w", "P1108w",
                "P1109w", "M1132", "M1134", "M1136", "M1137", "M1138", "M1139", "M1212nf",
                "M1213nf", "M1214nfh", "M1216nfh", "M1217nfw", "M1218nf", "M1219nf", "M1218nfs",
                "M1218nfg", "M1219nfs", "M1219nfg"
            ]
        );
        // Un seul modèle a été imprimé sur papier.
        let testes: Vec<&str> = d
            .modeles
            .iter()
            .filter(|m| m.teste)
            .map(Modele::mdl)
            .collect();
        assert_eq!(testes, ["M12w"]);
        let usb: Vec<&str> = d.familles.iter().map(|f| f.usb.as_str()).collect();
        assert_eq!(
            usb.get(..6),
            Some(
                &[
                    "03f0:952a",
                    "03f0:952a",
                    "03f0:952a",
                    "03f0:942a",
                    "03f0:942a",
                    "03f0:942a"
                ][..]
            )
        );
        // Les seuls identifiants USB des nouveaux modèles qu'une source établit (usb.ids) : P1102, P1102w, M1132, M1212nf.
        let connus: Vec<(&str, &str)> = d
            .familles
            .iter()
            .skip(6)
            .filter(|f| f.usb != USB_INCONNU)
            .map(|f| (f.cle.as_str(), f.usb.as_str()))
            .collect();
        assert_eq!(
            connus,
            [
                ("p1102", "03f0:002a"),
                ("p1102w", "03f0:102a"),
                ("m1132", "03f0:042a"),
                ("m1212nf", "03f0:052a")
            ]
        );
        let cles: Vec<&str> = d.familles.iter().map(|f| f.cle.as_str()).collect();
        assert_eq!(
            cles.get(..6),
            Some(&["m12w", "m11w", "m13cw", "m12a", "m11a", "m13c"][..])
        );
        Ok(())
    }

    #[test]
    fn le_mdl_d_un_multifonction_saute_le_mot_mfp() {
        let m = Modele {
            famille: "m1132".into(),
            nom: "HP LaserJet Professional M1132 MFP".into(),
            id1284: String::new(),
            teste: false,
        };
        assert_eq!(m.mdl(), "M1132");
        let p = Modele {
            famille: "p1102".into(),
            nom: "HP LaserJet Professional P1102".into(),
            id1284: String::new(),
            teste: false,
        };
        assert_eq!(p.mdl(), "P1102");
    }

    #[test]
    fn un_modele_sans_famille_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                // Un modèle de plus, rattaché à une famille qui n'existe pas (chaque PPD garde son modèle).
                t.replace(
                    "version|1.2",
                    "modele|z|HP LaserJet Pro M14a|MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M14a|untested\nversion|1.2",
                )
            },
            "famille « z » inconnue",
        )
    }

    #[test]
    fn deux_ppd_peuvent_partager_un_identifiant_usb() -> Result<(), String> {
        // Trois PPD par identifiant USB : voulu (un PPD par modèle), donc jamais un refus.
        let d = lire(FICHIER)?;
        assert_eq!(
            d.familles.iter().filter(|f| f.usb == "03f0:942a").count(),
            3
        );
        Ok(())
    }

    #[test]
    fn un_ppd_qui_sert_deux_modeles_est_refuse() -> Result<(), String> {
        refuse(
            |t| t.replace("modele|m11a|", "modele|m12a|"),
            "un seul attendu",
        )
    }

    #[test]
    fn un_ppd_sans_modele_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                t.replace(
                    "modele|m11a|HP LaserJet Pro M11a|MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M11a|untested\n",
                    "",
                )
            },
            "0 `modele|` rattachés",
        )
    }

    #[test]
    fn un_mdl_en_double_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                t.replace("modele|m11a|HP LaserJet Pro M11a|MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M11a|", "modele|m11a|HP LaserJet Pro M12A|MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M12A|")
            },
            "existe déjà",
        )
    }

    #[test]
    fn un_identifiant_1284_qui_ne_dit_pas_le_modele_est_refuse() -> Result<(), String> {
        refuse(
            |t| {
                t.replace(
                    ";MODEL:HP LaserJet Pro M13cw|",
                    ";MODEL:HP LaserJet Pro M13w|",
                )
            },
            "doit finir par",
        )
    }

    #[test]
    fn un_etat_inconnu_est_refuse() -> Result<(), String> {
        refuse(
            |t| t.replace("|untested\n", "|maybe\n"),
            "`tested` ou `untested`",
        )
    }

    #[test]
    fn un_pcfilename_hors_8_3_est_refuse() -> Result<(), String> {
        refuse(|t| t.replace("m12anat.ppd", "m12anative.ppd"), "8.3")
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
