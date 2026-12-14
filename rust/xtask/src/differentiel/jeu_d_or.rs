//! Les flux raster du JEU D'OR (`tests/golden/entrees/<famille>/<nom>.ras.gz`) pour les corpus réels de `page` et de `raster`.
//!
//! Ce sont les entrées que cupsd a vraiment données au filtre HP pendant les mesures : 317 flux, 3,4 Go une fois décompressés. On
//! n'en lit que la TÊTE (l'en-tête de page, puis quelques lignes) : `gzip -dc` est lancé sur le fichier, on prend les `limite`
//! premiers octets de sa sortie, puis on le tue. Le pid tué est celui du processus qu'on vient de lancer, jamais un autre.

use m12w_core::raster::{EnTete, Raster, SourceMemoire};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Taille d'une signature de flux (4 octets) suivie d'un en-tête de page v2/v3 (1796 octets).
pub const TETE_MIN: usize = 4 + 1796;

/// Les fichiers `.ras.gz` du jeu d'or, triés, avec leur étiquette `famille/nom`. Un jeu absent est une faute, jamais un saut.
fn fichiers(racine: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entrees = racine.join("tests/golden/entrees");
    let mut v = Vec::new();
    for famille in
        fs::read_dir(&entrees).map_err(|e| format!("{} illisible : {e}", entrees.display()))?
    {
        let dossier = famille
            .map_err(|e| format!("lecture de {} : {e}", entrees.display()))?
            .path();
        if !dossier.is_dir() {
            continue;
        }
        let nom_famille = dossier
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        for f in fs::read_dir(&dossier).map_err(|e| format!("{} : {e}", dossier.display()))? {
            let chemin = f
                .map_err(|e| format!("{} : {e}", dossier.display()))?
                .path();
            let Some(nom) = chemin.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if let Some(court) = nom.strip_suffix(".ras.gz") {
                v.push((format!("{nom_famille}/{court}"), chemin));
            }
        }
    }
    v.sort();
    if v.is_empty() {
        return Err(format!(
            "aucun .ras.gz sous {} : le corpus réel du jeu d'or est introuvable",
            entrees.display()
        ));
    }
    Ok(v)
}

/// Les `limite` premiers octets du flux décompressé de `chemin` (moins si le flux est plus court).
fn tete(chemin: &Path, limite: usize) -> Result<Vec<u8>, String> {
    let mut enfant = Command::new("gzip")
        .arg("-dc")
        .arg(chemin)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("gzip ne se lance pas : {e}"))?;
    let Some(sortie) = enfant.stdout.take() else {
        return Err("sortie de gzip introuvable".into());
    };
    let borne = u64::try_from(limite).map_err(|_| "limite hors limites")?;
    let mut octets = Vec::new();
    let lecture = sortie.take(borne).read_to_end(&mut octets);
    if octets.len() >= limite {
        // Le reste du flux (des dizaines de Mo) ne nous sert pas : on arrête CE gzip, le nôtre.
        let _ = enfant.kill();
    }
    let statut = enfant
        .wait()
        .map_err(|e| format!("attente de gzip : {e}"))?;
    lecture.map_err(|e| format!("{} : lecture de gzip : {e}", chemin.display()))?;
    if octets.len() < limite && !statut.success() {
        return Err(format!(
            "{} : gzip -dc a échoué ({statut}) après {} octets",
            chemin.display(),
            octets.len()
        ));
    }
    Ok(octets)
}

/// Les têtes de tous les flux du jeu d'or : `(étiquette, limite premiers octets du flux)`.
pub fn flux_tronques(racine: &Path, limite: usize) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut sortie = Vec::new();
    for (etiquette, chemin) in fichiers(racine)? {
        let octets = tete(&chemin, limite)?;
        if octets.len() < TETE_MIN {
            return Err(format!(
                "{etiquette} : {} octets seulement, moins que la signature et l'en-tête ({TETE_MIN})",
                octets.len()
            ));
        }
        sortie.push((etiquette, octets));
    }
    Ok(sortie)
}

/// Les 16 champs de `m12w_hdr`, dans l'ordre de la structure du C.
pub const fn champs(h: &EnTete) -> [u32; 16] {
    [
        h.largeur,
        h.hauteur,
        h.bits_couleur,
        h.bits_pixel,
        h.octets_par_ligne,
        h.ordre_couleur,
        h.espace_couleur,
        h.compression,
        h.res_x,
        h.res_y,
        h.page_l,
        h.page_h,
        h.copies,
        h.position_media,
        h.type_media,
        h.assemblage,
    ]
}

/// Les en-têtes de page DISTINCTS du jeu d'or, lus par le lecteur Rust (que le différentiel `raster` valide contre le C : ici il ne
/// sert qu'à extraire les champs, le même jeu de champs est ensuite donné au C et au Rust).
pub fn en_tetes(racine: &Path) -> Result<Vec<(String, [u32; 16])>, String> {
    let mut vus = BTreeSet::new();
    let mut sortie = Vec::new();
    for (etiquette, octets) in flux_tronques(racine, TETE_MIN)? {
        let mut r = Raster::ouvrir(SourceMemoire::new(&octets))
            .map_err(|e| format!("{etiquette} : ouverture refusée ({e:?})"))?;
        let h = r
            .suivante()
            .map_err(|e| format!("{etiquette} : en-tête refusé ({e:?})"))?
            .ok_or_else(|| format!("{etiquette} : aucune page dans le flux"))?;
        let c = champs(&h);
        if vus.insert(c) {
            sortie.push((etiquette, c));
        }
    }
    Ok(sortie)
}
