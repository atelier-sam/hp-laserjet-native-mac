//! Les CAMPAGNES du différentiel (D27) : un rapport JSON par famille dans `build/campagne/`, pour qu'un tirage de 500 000 cas par module
//! puisse être REPRIS après un arrêt (un garde mémoire qui a tué, un redémarrage) sans rejouer ce qui est déjà prouvé, et pour que la
//! preuve se LISE : « 500 000 cas » est une propriété mesurée, pas une intention.
//!
//! D27 : un cas est COMPARÉ quand les DEUX côtés ont produit leur sortie et que les octets ont été confrontés. Pour chaque famille,
//! `demandés = comparés + refus voulus` ; un compte qui ne tombe pas juste est un ÉCHEC (une aide C qui s'arrête tôt, un cas sauté en
//! silence, un banc qui compte ce qu'il n'a pas regardé). Une panique du Rust (`catch_unwind`, « erreur interne » du binaire) est
//! comptée à part et doit être ZÉRO ; un incident (le C qui meurt sur un signal, un délai dépassé) aussi.
//!
//! Format : un objet JSON PLAT, une clé par ligne (`  "cle": valeur,`), le même que celui que `tools/garde-memoire.py` écrit : pas de
//! bibliothèque JSON (aucune dépendance, D5), un lecteur de lignes qui refuse ce qu'il ne comprend pas.
//!
//! Fichiers : `<famille>.json` (ce programme), `<famille>.garde.json` (le garde : pic de mémoire, durée, raison d'arrêt), où `<famille>`
//! est le nom du module, suivi de `.repro` pour le contrôle de reproductibilité (`<module>.repro.json`).

use std::path::{Path, PathBuf};
use std::process::Command;

/// Nom du fichier du rapport d'une famille jouée dans un mode (`differentiel`, `reproductibilite`, `hostiles`).
pub fn nom_fichier(module: &str, mode: &str) -> String {
    match mode {
        "differentiel" => format!("{module}.json"),
        "reproductibilite" => format!("{module}.repro.json"),
        autre => format!("{module}.{autre}.json"),
    }
}

/// Le résultat d'une famille jouée jusqu'au bout.
#[derive(Debug, Clone, PartialEq)]
pub struct Rapport {
    pub module: String,
    pub mode: String,
    /// Le `--cas` demandé (le tirage de l'aide C, hors corpus réel).
    pub cas: u64,
    pub graine: u64,
    /// Cas à comparer : le tirage plus le corpus réel.
    pub demandes: u64,
    /// Cas dont les deux sorties ont été confrontées.
    pub compares: u64,
    /// Cas que le banc écarte VOLONTAIREMENT de la comparaison (jamais un cas perdu).
    pub refus_voulus: u64,
    pub ecarts: u64,
    pub panics: u64,
    /// Un incident n'est ni un écart ni un refus : le C mort sur un signal, un délai dépassé, le Rust mort hors de ses garde-fous.
    pub incidents: u64,
    /// `git rev-parse HEAD` au moment du lancement ; `propre` : aucune modification (suivie ou non) hors des dossiers ignorés.
    pub arbre: String,
    pub propre: bool,
    pub duree_s: f64,
    pub complet: bool,
}

impl Rapport {
    /// Ce qui manque pour que ce rapport soit une PREUVE : vide = conforme. `minimum` : comparés exigés (0 = pas d'exigence).
    pub fn constats(&self, minimum: u64) -> Vec<String> {
        let mut c = Vec::new();
        let nom = format!("{} ({})", self.module, self.mode);
        if !self.complet {
            c.push(format!("{nom} : campagne INCOMPLÈTE"));
        }
        if self.compares.saturating_add(self.refus_voulus) != self.demandes {
            c.push(format!(
                "{nom} : D27 : demandés {} ≠ comparés {} + refus voulus {}",
                self.demandes, self.compares, self.refus_voulus
            ));
        }
        if self.ecarts != 0 {
            c.push(format!("{nom} : {} écart(s)", self.ecarts));
        }
        if self.panics != 0 {
            c.push(format!("{nom} : {} panique(s) du Rust", self.panics));
        }
        if self.incidents != 0 {
            c.push(format!("{nom} : {} incident(s)", self.incidents));
        }
        if self.compares < minimum {
            c.push(format!(
                "{nom} : {} cas comparés, {minimum} exigés",
                self.compares
            ));
        }
        c
    }

    /// Le texte du fichier : une clé par ligne, ordre fixe.
    pub fn en_json(&self) -> String {
        let mut t = String::from("{\n");
        let mut ligne = |cle: &str, valeur: String| {
            t.push_str(&format!("  \"{cle}\": {valeur},\n"));
        };
        ligne("arbre", guillemets(&self.arbre));
        ligne("cas", self.cas.to_string());
        ligne("compares", self.compares.to_string());
        ligne("complet", self.complet.to_string());
        ligne("demandes", self.demandes.to_string());
        ligne("duree_s", format!("{:.3}", self.duree_s));
        ligne("ecarts", self.ecarts.to_string());
        ligne("graine", self.graine.to_string());
        ligne("incidents", self.incidents.to_string());
        ligne("mode", guillemets(&self.mode));
        ligne("module", guillemets(&self.module));
        ligne("panics", self.panics.to_string());
        ligne("propre", self.propre.to_string());
        t.push_str(&format!("  \"refus_voulus\": {}\n}}\n", self.refus_voulus));
        t
    }

    /// Relit un rapport écrit par `en_json` (les clés en plus, celles du garde par exemple, sont ignorées ; une clé qui manque est une faute).
    pub fn depuis_json(texte: &str) -> Result<Self, String> {
        let nombre = |cle: &str| -> Result<u64, String> {
            valeur(texte, cle)
                .ok_or_else(|| format!("clé « {cle} » absente"))?
                .parse::<u64>()
                .map_err(|_| format!("clé « {cle} » : pas un entier"))
        };
        let booleen = |cle: &str| -> Result<bool, String> {
            match valeur(texte, cle) {
                Some("true") => Ok(true),
                Some("false") => Ok(false),
                _ => Err(format!("clé « {cle} » : pas un booléen")),
            }
        };
        let chaine = |cle: &str| -> Result<String, String> {
            let v = valeur(texte, cle).ok_or_else(|| format!("clé « {cle} » absente"))?;
            v.strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_string)
                .ok_or_else(|| format!("clé « {cle} » : pas une chaîne"))
        };
        Ok(Self {
            module: chaine("module")?,
            mode: chaine("mode")?,
            cas: nombre("cas")?,
            graine: nombre("graine")?,
            demandes: nombre("demandes")?,
            compares: nombre("compares")?,
            refus_voulus: nombre("refus_voulus")?,
            ecarts: nombre("ecarts")?,
            panics: nombre("panics")?,
            incidents: nombre("incidents")?,
            arbre: chaine("arbre")?,
            propre: booleen("propre")?,
            duree_s: valeur(texte, "duree_s")
                .ok_or("clé « duree_s » absente")?
                .parse::<f64>()
                .map_err(|_| "clé « duree_s » : pas un nombre".to_string())?,
            complet: booleen("complet")?,
        })
    }

    /// Ce rapport dispense-t-il de rejouer `module` en `mode` avec ces paramètres, sur cet arbre ? `Err` = la raison de rejouer.
    pub fn dispense(
        &self,
        module: &str,
        mode: &str,
        cas: u64,
        graine: u64,
        arbre: &str,
        propre: bool,
    ) -> Result<(), String> {
        if self.module != module || self.mode != mode {
            return Err(format!(
                "le rapport est celui de {} ({})",
                self.module, self.mode
            ));
        }
        if !self.constats(0).is_empty() {
            return Err(format!(
                "le rapport n'est pas conforme : {}",
                self.constats(0).join(" ; ")
            ));
        }
        if self.cas != cas || self.graine != graine {
            return Err(format!(
                "paramètres différents (rapport : {} cas, graine {} ; demandé : {cas} cas, graine {graine})",
                self.cas, self.graine
            ));
        }
        // Un arbre modifié n'a pas d'identité : on ne reprend ni sur un rapport écrit dessus, ni dessus.
        if !self.propre || !propre {
            return Err(
                "arbre modifié (rien n'est repris sur un arbre qui n'est pas un commit)".into(),
            );
        }
        if self.arbre != arbre {
            return Err(format!(
                "arbre différent (rapport : {}, courant : {arbre})",
                self.arbre
            ));
        }
        Ok(())
    }
}

fn guillemets(s: &str) -> String {
    // Nos chaînes sont des noms de module, des modes et un sha : jamais de guillemet ni d'antislash. Si l'une en portait une, mieux vaut
    // qu'elle y soit remplacée que de produire un fichier que `depuis_json` lirait de travers.
    let propre: String = s
        .chars()
        .map(|c| {
            if c == '"' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("\"{propre}\"")
}

/// La valeur brute (sans la virgule finale) de la clé `cle` dans un objet JSON à une clé par ligne.
pub fn valeur<'a>(texte: &'a str, cle: &str) -> Option<&'a str> {
    let debut = format!("\"{cle}\": ");
    texte.lines().find_map(|l| {
        l.trim()
            .strip_prefix(debut.as_str())
            .map(|v| v.trim_end_matches(',').trim())
    })
}

/// Écriture atomique (fichier voisin puis renommage) : une campagne arrêtée au milieu d'une écriture ne laisse jamais un rapport tronqué.
pub fn ecrire(dossier: &Path, r: &Rapport) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dossier).map_err(|e| format!("{} : {e}", dossier.display()))?;
    let chemin = dossier.join(nom_fichier(&r.module, &r.mode));
    let tmp = dossier.join(format!(
        ".{}.{}.tmp",
        nom_fichier(&r.module, &r.mode),
        std::process::id()
    ));
    std::fs::write(&tmp, r.en_json()).map_err(|e| format!("{} : {e}", tmp.display()))?;
    std::fs::rename(&tmp, &chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
    Ok(chemin)
}

pub fn lire(dossier: &Path, module: &str, mode: &str) -> Result<Rapport, String> {
    let chemin = dossier.join(nom_fichier(module, mode));
    let texte = std::fs::read_to_string(&chemin)
        .map_err(|e| format!("{} illisible : {e}", chemin.display()))?;
    Rapport::depuis_json(&texte).map_err(|e| format!("{} : {e}", chemin.display()))
}

/// L'identité de l'arbre : le commit courant et si l'arbre est propre. Ce que `git` ne sait pas dire (pas un dépôt, pas de `git`) donne
/// `("inconnu", false)` : un arbre sans identité ne dispense de rien.
///
/// Les variables `GIT_*` sont retirées de l'environnement du fils : un banc lancé depuis un hook en hériterait (`GIT_DIR`, `GIT_INDEX_FILE`)
/// et lirait l'index d'un AUTRE dépôt, ou le modifierait.
pub fn arbre_git(racine: &Path) -> (String, bool) {
    let git = |args: &[&str]| -> Option<String> {
        let mut c = Command::new("git");
        c.arg("-C").arg(racine).args(args);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                c.env_remove(&k);
            }
        }
        let sortie = c.output().ok()?;
        sortie
            .status
            .success()
            .then(|| String::from_utf8_lossy(&sortie.stdout).trim().to_string())
    };
    let Some(tete) = git(&["rev-parse", "HEAD"]) else {
        return ("inconnu".into(), false);
    };
    let propre = git(&["status", "--porcelain"]).is_some_and(|s| s.is_empty());
    (tete, propre)
}

/// Le rapport de `dossier` dispense-t-il de rejouer `module` en `mode` ? `Ok` = le message à montrer ; `Err` = la raison de rejouer (rapport
/// absent compris : une famille jamais jouée n'est pas une erreur, c'est la première fois).
pub fn deja(
    dossier: &Path,
    racine: &Path,
    module: &str,
    mode: &str,
    cas: u64,
    graine: u64,
) -> Result<String, String> {
    let (arbre, propre) = arbre_git(racine);
    let r = lire(dossier, module, mode)?;
    r.dispense(module, mode, cas, graine, &arbre, propre)?;
    Ok(format!(
        "{module} ({mode}) : déjà prouvé sur le commit {arbre} ({} cas comparés en {:.1} s, rapport conforme, mêmes paramètres)",
        r.compares, r.duree_s
    ))
}

/// Pic de mémoire (Mo) et raison d'arrêt écrits par le garde pour cette famille, s'il y a un rapport du garde.
pub fn garde_de(dossier: &Path, module: &str, mode: &str) -> Option<(u64, String)> {
    let base = nom_fichier(module, mode);
    let chemin = dossier.join(base.replace(".json", ".garde.json"));
    let texte = std::fs::read_to_string(chemin).ok()?;
    let pic = valeur(&texte, "pic_mo")?.parse::<u64>().ok()?;
    let raison = valeur(&texte, "raison")?.trim_matches('"').to_string();
    Some((pic, raison))
}

/// Le bilan d'un dossier de campagne : une ligne par famille attendue, et si tout est conforme (D27, minimum de cas comparés).
pub fn bilan(dossier: &Path, attendus: &[(String, String)], minimum: u64) -> (Vec<String>, bool) {
    let mut lignes = vec![format!(
        "{:<14} {:<16} {:>10} {:>10} {:>6} {:>6} {:>6} {:>9} {:>8}  {}",
        "famille",
        "mode",
        "demandés",
        "comparés",
        "refus",
        "écarts",
        "panics",
        "durée s",
        "pic Mo",
        "constats"
    )];
    let mut ok = true;
    for (module, mode) in attendus {
        match lire(dossier, module, mode) {
            Err(e) => {
                ok = false;
                lignes.push(format!("{module:<14} {mode:<16} ABSENT ou illisible : {e}"));
            }
            Ok(r) => {
                let constats = r.constats(minimum);
                ok &= constats.is_empty();
                let pic = garde_de(dossier, module, mode)
                    .map_or_else(|| "?".to_string(), |(p, _)| p.to_string());
                lignes.push(format!(
                    "{:<14} {:<16} {:>10} {:>10} {:>6} {:>6} {:>6} {:>9.1} {:>8}  {}",
                    r.module,
                    r.mode,
                    r.demandes,
                    r.compares,
                    r.refus_voulus,
                    r.ecarts,
                    r.panics,
                    r.duree_s,
                    pic,
                    if constats.is_empty() {
                        "conforme".to_string()
                    } else {
                        constats.join(" ; ")
                    }
                ));
            }
        }
    }
    (lignes, ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exemple() -> Rapport {
        Rapport {
            module: "jbig".into(),
            mode: "differentiel".into(),
            cas: 500_000,
            graine: 1,
            demandes: 500_309,
            compares: 500_309,
            refus_voulus: 0,
            ecarts: 0,
            panics: 0,
            incidents: 0,
            arbre: "71b0bec".into(),
            propre: true,
            duree_s: 12.5,
            complet: true,
        }
    }

    fn dossier(nom: &str) -> Result<PathBuf, String> {
        let d = std::env::temp_dir().join(format!("m12w-campagne-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    #[test]
    fn un_rapport_se_relit_tel_qu_il_a_ete_ecrit() -> Result<(), String> {
        let r = exemple();
        assert_eq!(Rapport::depuis_json(&r.en_json())?, r);
        Ok(())
    }

    #[test]
    fn les_cles_du_garde_ne_gênent_pas_la_relecture() -> Result<(), String> {
        let mut t = exemple().en_json();
        t = t.replace(
            "{\n",
            "{\n  \"pic_mo\": 842,\n  \"commande\": [\n    \"cargo\"\n  ],\n",
        );
        assert_eq!(Rapport::depuis_json(&t)?, exemple());
        Ok(())
    }

    #[test]
    fn une_cle_absente_ou_mal_typee_est_une_faute() {
        let t = exemple().en_json();
        assert!(Rapport::depuis_json(&t.replace("\"panics\"", "\"pannes\"")).is_err());
        assert!(
            Rapport::depuis_json(&t.replace("\"compares\": 500309", "\"compares\": beaucoup"))
                .is_err()
        );
        assert!(Rapport::depuis_json(&t.replace("\"complet\": true", "\"complet\": 1")).is_err());
        assert!(Rapport::depuis_json("").is_err());
    }

    #[test]
    fn un_compte_qui_ne_tombe_pas_juste_est_un_echec_d27() {
        let mut r = exemple();
        assert!(r.constats(500_000).is_empty());
        r.compares = r.compares.saturating_sub(1);
        let c = r.constats(0);
        assert!(c.iter().any(|x| x.contains("D27")), "{c:?}");
        // Un refus voulu rétablit le compte : demandés = comparés + refus.
        r.refus_voulus = 1;
        assert!(r.constats(0).is_empty());
    }

    #[test]
    fn ecarts_paniques_incidents_et_minimum_sont_des_echecs() {
        let mut r = exemple();
        r.ecarts = 1;
        r.panics = 2;
        r.incidents = 3;
        r.complet = false;
        let c = r.constats(1_000_000);
        for mot in ["INCOMPLÈTE", "écart", "panique", "incident", "exigés"] {
            assert!(c.iter().any(|x| x.contains(mot)), "{mot} : {c:?}");
        }
    }

    #[test]
    fn la_reprise_exige_memes_parametres_meme_commit_et_arbre_propre() {
        let r = exemple();
        assert!(
            r.dispense("jbig", "differentiel", 500_000, 1, "71b0bec", true)
                .is_ok()
        );
        for (module, mode, cas, graine, arbre, propre, dit) in [
            (
                "ppd",
                "differentiel",
                500_000,
                1,
                "71b0bec",
                true,
                "celui de",
            ),
            (
                "jbig",
                "reproductibilite",
                500_000,
                1,
                "71b0bec",
                true,
                "celui de",
            ),
            (
                "jbig",
                "differentiel",
                20_000,
                1,
                "71b0bec",
                true,
                "paramètres",
            ),
            (
                "jbig",
                "differentiel",
                500_000,
                2,
                "71b0bec",
                true,
                "paramètres",
            ),
            (
                "jbig",
                "differentiel",
                500_000,
                1,
                "autre",
                true,
                "arbre différent",
            ),
            (
                "jbig",
                "differentiel",
                500_000,
                1,
                "71b0bec",
                false,
                "arbre modifié",
            ),
        ] {
            let e = r.dispense(module, mode, cas, graine, arbre, propre).err();
            assert!(
                e.as_deref().is_some_and(|m| m.contains(dit)),
                "{module} {mode} {cas}: {e:?}"
            );
        }
        let mut sale = exemple();
        sale.propre = false;
        assert!(
            sale.dispense("jbig", "differentiel", 500_000, 1, "71b0bec", true)
                .is_err()
        );
        let mut rouge = exemple();
        rouge.ecarts = 1;
        assert!(
            rouge
                .dispense("jbig", "differentiel", 500_000, 1, "71b0bec", true)
                .is_err()
        );
    }

    #[test]
    fn ecrire_puis_lire_et_le_bilan_voit_un_rapport_manquant() -> Result<(), String> {
        let d = dossier("bilan")?;
        ecrire(&d, &exemple())?;
        assert_eq!(lire(&d, "jbig", "differentiel")?, exemple());
        std::fs::write(
            d.join("jbig.garde.json"),
            "{\n  \"pic_mo\": 842,\n  \"raison\": \"fin\"\n}\n",
        )
        .map_err(|e| e.to_string())?;
        let attendus = vec![
            ("jbig".to_string(), "differentiel".to_string()),
            ("ppd".to_string(), "differentiel".to_string()),
        ];
        let (lignes, ok) = bilan(&d, &attendus, 500_000);
        assert!(!ok, "un rapport manquant doit rougir le bilan");
        let texte = lignes.join("\n");
        assert!(
            texte.contains("conforme") && texte.contains("842"),
            "{texte}"
        );
        assert!(texte.contains("ABSENT"), "{texte}");
        let (_, ok) = bilan(&d, attendus.get(..1).unwrap_or(&[]), 500_000);
        assert!(ok);
        let (_, ok) = bilan(&d, attendus.get(..1).unwrap_or(&[]), 600_000);
        assert!(!ok, "moins de cas que le minimum exigé");
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn un_arbre_sans_git_n_a_pas_d_identite() {
        let d = std::env::temp_dir().join(format!("m12w-sans-git-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        // Un dossier vide (hors de tout dépôt, ou dans un dépôt qui ignore /tmp) : si git répond quand même, c'est un commit, pas « inconnu ».
        let (tete, _) = arbre_git(&d);
        assert!(tete == "inconnu" || tete.len() >= 7, "{tete}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn les_noms_de_fichier_separent_les_modes() {
        assert_eq!(nom_fichier("jbig", "differentiel"), "jbig.json");
        assert_eq!(nom_fichier("jbig", "reproductibilite"), "jbig.repro.json");
        assert_eq!(nom_fichier("travail", "hostiles"), "travail.hostiles.json");
    }
}
