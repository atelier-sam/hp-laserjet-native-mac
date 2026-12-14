//! Les captures RÉELLES du canal retour de la M12w (`tests/unit/retour-reel/`) que les modules `ustatus`, `states` et `printer` se
//! partagent : les octets bruts (`*.bin`, tels que le backend usb les rend sur le descripteur 3) et leurs chronologies
//! (`*-chronologie.jsonl`, une ligne par évènement avec son heure).
//!
//! POURQUOI une primitive à part : trois modules lisent les mêmes fichiers ; le même découpage des lignes JSON recopié trois fois
//! aurait fini par diverger sur l'arrondi d'une heure. Pas de crate JSON (A3) : on lit les deux clés qui comptent (`hex`, `t`) des seules
//! lignes `"ev": "back"`, et toute ligne `back` dont l'une manque est une ERREUR (un corpus qui se tait ne prouve plus rien).

use std::path::{Path, PathBuf};

/// Le dossier des captures, relatif à la racine du dépôt.
pub const DOSSIER: &str = "tests/unit/retour-reel";

/// Une capture brute : son nom de fichier et ses octets.
#[derive(Debug, Clone)]
pub struct Brute {
    pub nom: String,
    pub octets: Vec<u8>,
}

/// Une chronologie : ce que l'imprimante a envoyé et QUAND (millisecondes depuis le début de la capture).
#[derive(Debug, Clone)]
pub struct Chronologie {
    pub nom: String,
    pub arrivees: Vec<(u64, Vec<u8>)>,
}

fn fichiers(racine: &Path, suffixe: &str) -> Result<Vec<PathBuf>, String> {
    let dossier = racine.join(DOSSIER);
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dossier)
        .map_err(|e| format!("{} illisible : {e}", dossier.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(suffixe))
        })
        .collect();
    v.sort();
    Ok(v)
}

fn nom_de(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Tous les `*.bin`, triés par nom. Aucun fichier est une erreur : un corpus vide ne prouve rien.
pub fn brutes(racine: &Path) -> Result<Vec<Brute>, String> {
    let mut sortie = Vec::new();
    for p in fichiers(racine, ".bin")? {
        let octets = std::fs::read(&p).map_err(|e| format!("{} illisible : {e}", p.display()))?;
        sortie.push(Brute {
            nom: nom_de(&p),
            octets,
        });
    }
    if sortie.is_empty() {
        return Err(format!("aucun *.bin sous {DOSSIER}"));
    }
    Ok(sortie)
}

/// Tous les `*-chronologie.jsonl`, triés par nom, réduits à leurs arrivées (`"ev": "back"`).
pub fn chronologies(racine: &Path) -> Result<Vec<Chronologie>, String> {
    let mut sortie = Vec::new();
    for p in fichiers(racine, "-chronologie.jsonl")? {
        let texte =
            std::fs::read_to_string(&p).map_err(|e| format!("{} illisible : {e}", p.display()))?;
        let nom = nom_de(&p);
        let mut arrivees = Vec::new();
        for (i, ligne) in texte.lines().enumerate() {
            if !ligne.contains("\"ev\": \"back\"") {
                continue;
            }
            let ou = || format!("{nom}, ligne {}", i.saturating_add(1));
            let hex = valeur_texte(ligne, "hex").ok_or_else(|| format!("{} : pas de hex", ou()))?;
            let t = valeur_nombre(ligne, "t").ok_or_else(|| format!("{} : pas de t", ou()))?;
            let octets = decoder_hex(hex).map_err(|e| format!("{} : {e}", ou()))?;
            let ms =
                secondes_en_ms(t).ok_or_else(|| format!("{} : heure illisible « {t} »", ou()))?;
            arrivees.push((ms, octets));
        }
        if arrivees.is_empty() {
            return Err(format!("{nom} : aucune arrivée (\"ev\": \"back\")"));
        }
        sortie.push(Chronologie { nom, arrivees });
    }
    if sortie.is_empty() {
        return Err(format!("aucune chronologie sous {DOSSIER}"));
    }
    Ok(sortie)
}

/// La valeur de `"cle": "…"` dans une ligne JSON plate.
fn valeur_texte<'a>(ligne: &'a str, cle: &str) -> Option<&'a str> {
    let (_, apres) = ligne.split_once(&format!("\"{cle}\": \""))?;
    apres.split_once('"').map(|(v, _)| v)
}

/// La valeur de `"cle": nombre` dans une ligne JSON plate.
fn valeur_nombre<'a>(ligne: &'a str, cle: &str) -> Option<&'a str> {
    let (_, apres) = ligne.split_once(&format!("\"{cle}\": "))?;
    let fin = apres
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(apres.len());
    apres.get(..fin).filter(|v| !v.is_empty())
}

fn decoder_hex(h: &str) -> Result<Vec<u8>, String> {
    if !h.len().is_multiple_of(2) {
        return Err("hex de longueur impaire".into());
    }
    let mut v = Vec::with_capacity(h.len() / 2);
    let octets = h.as_bytes();
    for paire in octets.chunks(2) {
        let chiffre = |c: Option<&u8>| {
            c.and_then(|&c| char::from(c).to_digit(16))
                .ok_or_else(|| "caractère hors de 0-9a-f dans un hex".to_string())
        };
        let (hi, lo) = (chiffre(paire.first())?, chiffre(paire.get(1))?);
        let octet = hi
            .checked_mul(16)
            .and_then(|h| h.checked_add(lo))
            .and_then(|o| u8::try_from(o).ok())
            .ok_or("octet hors limites")?;
        v.push(octet);
    }
    Ok(v)
}

/// Des secondes décimales (« 6.933 », « 0.1888 ») en millisecondes ENTIÈRES, arrondies au plus proche : sans passer par un flottant,
/// dont l'arrondi dépendrait de la plateforme.
fn secondes_en_ms(t: &str) -> Option<u64> {
    let (entier, fraction) = t.split_once('.').unwrap_or((t, ""));
    let entier: u64 = entier.parse().ok()?;
    let mut chiffres = fraction.bytes().chain(std::iter::repeat(b'0'));
    let mut ms = 0_u64;
    for _ in 0..3 {
        let c = chiffres.next()?;
        if !c.is_ascii_digit() {
            return None;
        }
        ms = ms
            .checked_mul(10)?
            .checked_add(u64::from(c.saturating_sub(b'0')))?;
    }
    if chiffres.next()? >= b'5' {
        ms = ms.checked_add(1)?;
    }
    entier.checked_mul(1000)?.checked_add(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn racine() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn les_heures_se_convertissent_sans_flottant() {
        assert_eq!(secondes_en_ms("6.933"), Some(6933));
        assert_eq!(secondes_en_ms("0.1888"), Some(189)); // 188,8 ms -> 189
        assert_eq!(secondes_en_ms("0.1884"), Some(188));
        assert_eq!(secondes_en_ms("0.0005"), Some(1));
        assert_eq!(secondes_en_ms("12"), Some(12_000));
        assert_eq!(secondes_en_ms("0.9996"), Some(1000));
        assert_eq!(secondes_en_ms("x"), None);
        assert_eq!(secondes_en_ms("1.2x"), None);
    }

    #[test]
    fn les_lignes_json_se_lisent_a_plat() {
        let l = r#"{"n": 3, "hex": "0a0d0c", "t": 0.305, "ev": "back"}"#;
        assert_eq!(valeur_texte(l, "hex"), Some("0a0d0c"));
        assert_eq!(valeur_nombre(l, "t"), Some("0.305"));
        assert_eq!(valeur_nombre(l, "n"), Some("3"));
        assert_eq!(valeur_texte(l, "absent"), None);
        assert_eq!(decoder_hex("0a0d0c"), Ok(vec![10, 13, 12]));
        assert!(decoder_hex("0a0").is_err());
        assert!(decoder_hex("0g").is_err());
    }

    #[test]
    fn les_captures_du_depot_se_lisent_et_s_accordent() -> Result<(), String> {
        let brutes = brutes(&racine())?;
        let chronos = chronologies(&racine())?;
        assert!(brutes.len() >= 9, "{} captures brutes", brutes.len());
        assert_eq!(chronos.len(), 3);
        // Une chronologie est EXACTEMENT le fichier brut du même nom, découpé : les arrivées mises bout à bout le redonnent.
        for (chrono, brut) in [
            ("travail-auto-1page", "travail-auto-1page.bin"),
            (
                "travail-manuel-page-tenue-41104",
                "travail-manuel-page-tenue-41104.bin",
            ),
            ("essai-A-manuel", "essai-A-manuel-JOB-START-41102.bin"),
        ] {
            let c = chronos
                .iter()
                .find(|c| c.nom.starts_with(chrono))
                .ok_or_else(|| format!("chronologie {chrono} absente"))?;
            let b = brutes
                .iter()
                .find(|b| b.nom == brut)
                .ok_or_else(|| format!("capture {brut} absente"))?;
            let bout_a_bout: Vec<u8> = c
                .arrivees
                .iter()
                .flat_map(|(_, o)| o.iter().copied())
                .collect();
            assert_eq!(bout_a_bout, b.octets, "{chrono}");
            assert!(
                c.arrivees.windows(2).all(|w| match w {
                    [a, b] => a.0 <= b.0,
                    _ => true,
                }),
                "{chrono} : heures non croissantes"
            );
        }
        Ok(())
    }
}
