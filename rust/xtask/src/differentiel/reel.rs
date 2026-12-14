//! Les entrées RÉELLES du dépôt que plusieurs modules du différentiel se partagent : les cas du jeu d'or (`tests/golden/entrees/`,
//! avec ce que `tests/golden/refus.txt` en dit) et les PPD (ceux du dépôt, celui de la file HP de la machine).
//!
//! POURQUOI une primitive à part : `triple` (pages), `pjl`, `job`, `duplex`, `flux` et `travail` lisent tous les mêmes `.cmd` ; le
//! même découpage recopié six fois aurait fini par diverger sur le titre vide ou sur la ligne de `refus.txt`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Le PPD de la file HP de cette machine, celui que `tests/golden/run-golden.sh` donne au filtre par défaut.
pub const PPD_HP_SYSTEME: &str = "/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd";

/// Un cas du jeu d'or : la ligne de son `.cmd` et les fichiers qui l'accompagnent.
#[derive(Debug, Clone)]
pub struct CasOr {
    pub famille: String,
    /// Le nom écrit DANS le `.cmd` (celui de `refus.txt`).
    pub nom: String,
    pub options: Vec<u8>,
    pub copies: Vec<u8>,
    pub utilisateur: Vec<u8>,
    pub titre: Vec<u8>,
    pub ras: PathBuf,
    pub hp: PathBuf,
    /// Le filtre natif refuse ce cas exprès (`refus.txt`) : sortie non nulle et aucun octet.
    pub refuse: bool,
}

impl CasOr {
    /// `famille/nom`, la clé de `refus.txt`.
    pub fn etiquette(&self) -> String {
        format!("{}/{}", self.famille, self.nom)
    }
}

/// La première colonne (`famille/nom`) de chaque ligne de `refus.txt` qui n'est pas un commentaire.
fn refus(racine: &Path) -> Result<BTreeSet<String>, String> {
    let chemin = racine.join("tests/golden/refus.txt");
    let texte = std::fs::read_to_string(&chemin)
        .map_err(|e| format!("{} illisible : {e}", chemin.display()))?;
    Ok(texte
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect())
}

/// Les cas d'UN dossier de famille (`<fichier>.cmd` + `<fichier>.ras.gz`), triés par nom de fichier. `capture` dit où est la sortie
/// gelée de HP pour un fichier donné (le banc aléatoire n'en a pas : `None`) ; `refuses` est le contenu de `refus.txt`.
pub fn cas_du_dossier(
    dossier: &Path,
    famille: &str,
    refuses: &BTreeSet<String>,
    capture: &dyn Fn(&str) -> PathBuf,
) -> Result<Vec<CasOr>, String> {
    let mut cmds: Vec<PathBuf> = std::fs::read_dir(dossier)
        .map_err(|e| format!("{} : {e}", dossier.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "cmd"))
        .collect();
    cmds.sort();
    let mut cas = Vec::new();
    for cmd in cmds {
        let fichier = cmd
            .file_stem()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let contenu =
            std::fs::read(&cmd).map_err(|e| format!("{} illisible : {e}", cmd.display()))?;
        // Champs séparés par une tabulation : nom, options, copies, utilisateur, titre ; le dernier finit par un saut de ligne.
        let ligne = contenu.strip_suffix(b"\n").unwrap_or(&contenu);
        let mut champs = ligne.split(|&o| o == b'\t');
        let (Some(nom), Some(options)) = (champs.next(), champs.next()) else {
            return Err(format!("{} : moins de deux champs", cmd.display()));
        };
        let copies = champs.next().unwrap_or_default().to_vec();
        let utilisateur = champs.next().unwrap_or_default().to_vec();
        let titre = champs.next().unwrap_or_default().to_vec();
        let nom = String::from_utf8_lossy(nom).into_owned();
        cas.push(CasOr {
            ras: dossier.join(format!("{fichier}.ras.gz")),
            hp: capture(&fichier),
            refuse: refuses.contains(&format!("{famille}/{nom}")),
            famille: famille.to_string(),
            nom,
            options: options.to_vec(),
            copies,
            utilisateur,
            titre,
        });
    }
    Ok(cas)
}

/// TOUS les cas du jeu d'or, triés par famille puis par fichier, refusés compris (marqués `refuse`).
pub fn cas_or(racine: &Path) -> Result<Vec<CasOr>, String> {
    let refuses = refus(racine)?;
    let entrees = racine.join("tests/golden/entrees");
    let mut familles: Vec<PathBuf> = std::fs::read_dir(&entrees)
        .map_err(|e| format!("{} illisible : {e}", entrees.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    familles.sort();
    let mut cas = Vec::new();
    for dossier in familles {
        let famille = dossier
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let capture = |fichier: &str| racine.join(format!("captures/hp-{famille}/{fichier}.zjs"));
        cas.extend(cas_du_dossier(&dossier, &famille, &refuses, &capture)?);
    }
    if cas.is_empty() {
        return Err(format!("aucun cas sous {}", entrees.display()));
    }
    Ok(cas)
}

/// Le PPD que le filtre lit pendant le jeu d'or : `PPD_M12W` s'il est donné, sinon celui de la file HP de la machine.
pub fn chemin_ppd_hp() -> PathBuf {
    std::env::var_os("PPD_M12W").map_or_else(|| PathBuf::from(PPD_HP_SYSTEME), PathBuf::from)
}

/// Les PPD réels qu'on peut donner à un module : les deux du dépôt, puis celui de la file HP s'il est là. Chaque PPD est un
/// couple (étiquette, texte). L'absence de celui de HP est DITE, pas passée sous silence.
pub fn ppds(racine: &Path, module: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut sortie = Vec::new();
    for relatif in ["packaging/m12w-natif.ppd", "tests/fixtures/m12w-min.ppd"] {
        let octets = std::fs::read(racine.join(relatif)).map_err(|e| format!("{relatif} : {e}"))?;
        sortie.push((relatif.to_string(), octets));
    }
    let systeme = chemin_ppd_hp();
    match std::fs::read(&systeme) {
        Ok(octets) => sortie.push(("PPD HP de la machine".to_string(), octets)),
        Err(e) => eprintln!(
            "differentiel {module} : {} absent ou illisible ({e}) : ce corpus réel n'est pas joué sur cette machine",
            systeme.display()
        ),
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn racine() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn le_jeu_d_or_se_lit_en_entier_refus_compris() -> Result<(), String> {
        let cas = cas_or(&racine())?;
        assert!(cas.len() > 300, "{} cas", cas.len());
        assert!(cas.iter().any(|c| c.refuse), "refus.txt est lu");
        assert!(cas.iter().any(|c| !c.refuse));
        // Chaque cas a un raster gelé ; le refus ne dit pas que la capture manque, seulement que le filtre natif la refuse.
        assert!(cas.iter().all(|c| c.ras.is_file()), "un raster manque");
        Ok(())
    }
}
