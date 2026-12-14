//! Le DIFFÉRENTIEL TRIPLE du jeu d'or : pour chacun des cas gelés de `tests/golden/entrees/`, les pages ENTIÈRES du flux raster que
//! cupsd a donné au filtre de HP sont encodées trois fois, et les trois résultats doivent être identiques à l'octet :
//! - par le C de `src/` (`build/diff_encode flux <0|1>`, qui lit le flux sur stdin comme le filtre) ;
//! - par le Rust de `m12w-core` (la jumelle `encode::en_pages`, qui rejoue le même enregistrement) ;
//! - par le filtre de HP lui-même (`captures/hp-<famille>/<cas>.zjs`, la sortie gelée de l'original).
//!
//! Le C et le Rust sont comparés enregistrement par enregistrement (bitmap : longueur et haché ; chunks : octets). Les pages
//! encodées par le Rust sont comparées aux pages de HP : celles qui vont de `START_PAGE` à `END_PAGE` dans son flux. Le niveau est
//! celui de la mission P3.3, la page : ni PJL, ni `START_DOC`/`END_DOC`, ni copies, ni recto-verso (`job.c`, P3.4) ; l'ordre des
//! pages d'un travail recto-verso est celui du travail, pas celui de la page, donc quand l'ordre diffère on exige au moins le même
//! ENSEMBLE de pages, et on le dit.
//!
//! Les cas que le filtre natif REFUSE exprès (`tests/golden/refus.txt`) n'ont pas de page à comparer : ils sont sautés et comptés.
//!
//! L'ECONOMODE d'un cas se lit dans son `.cmd` comme `job.c` le lit : l'option est présente et n'est pas `false` (sans égard à la
//! casse). `--pas K` ne joue qu'un cas sur K (la porte `make portes-rust` en joue un échantillon ; le jeu complet est à lancer à la
//! main). `--controle` altère exprès un octet du Rust sur le premier cas et exige que le banc rougisse, sur ce cas et pas ailleurs.

use super::{encode, enreg, hp_zjs, premier_ecart, reel};
use m12w_core::options::Options;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parametres {
    /// N'en jouer qu'un sur `pas` (1 = tous).
    pub pas: usize,
    /// Le contrôle positif : un octet du Rust est altéré sur le premier cas, et le banc DOIT rougir.
    pub controle: bool,
}

/// Un cas du jeu d'or.
#[derive(Debug, Clone)]
struct Cas {
    famille: String,
    /// Le nom écrit dans le `.cmd` (celui de `refus.txt`).
    nom: String,
    options: Vec<u8>,
    ras: PathBuf,
    hp: PathBuf,
}

impl Cas {
    fn etiquette(&self) -> String {
        format!("{}/{}", self.famille, self.nom)
    }

    /// `job.c` : l'option est présente et n'est pas `false`.
    fn econo(&self) -> Result<bool, String> {
        let o = Options::analyser(&self.options)
            .map_err(|e| format!("{} : options illisibles ({e:?})", self.etiquette()))?;
        Ok(o.valeur(b"EconoMode")
            .is_some_and(|v| !v.eq_ignore_ascii_case(b"false")))
    }
}

/// Les cas du jeu d'or à jouer (les cas refusés exprès, `tests/golden/refus.txt`, n'ont pas de page à comparer : sautés), triés, et
/// le nombre de cas sautés.
fn cas_du_jeu(racine: &Path) -> Result<(Vec<Cas>, usize), String> {
    let mut cas = Vec::new();
    let mut sautes = 0_usize;
    for c in reel::cas_or(racine)? {
        if c.refuse {
            sautes = sautes.saturating_add(1);
            continue;
        }
        cas.push(Cas {
            famille: c.famille,
            nom: c.nom,
            options: c.options,
            ras: c.ras,
            hp: c.hp,
        });
    }
    if cas.is_empty() {
        return Err("aucun cas à jouer dans le jeu d'or".into());
    }
    Ok((cas, sautes))
}

/// Le flux raster ENTIER d'un cas (jusqu'à 40 Mo décompressés).
pub(super) fn decompresser(chemin: &Path) -> Result<Vec<u8>, String> {
    let mut enfant = Command::new("gzip")
        .arg("-dc")
        .arg(chemin)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("gzip ne se lance pas : {e}"))?;
    let mut octets = Vec::new();
    let lecture = enfant
        .stdout
        .take()
        .ok_or("sortie de gzip introuvable")?
        .read_to_end(&mut octets);
    let statut = enfant
        .wait()
        .map_err(|e| format!("attente de gzip : {e}"))?;
    lecture.map_err(|e| format!("{} : lecture de gzip : {e}", chemin.display()))?;
    if !statut.success() {
        return Err(format!(
            "{} : gzip -dc a échoué ({statut})",
            chemin.display()
        ));
    }
    Ok(octets)
}

/// Les enregistrements d'un côté (C ou Rust) : un par page, puis la fin.
type Enregistrements = Vec<Vec<u8>>;

/// Les enregistrements du C pour ce flux, et ceux du Rust, calculés ENSEMBLE (le C est un processus, le Rust un fil).
fn encoder_deux_fois(
    racine: &Path,
    aide: &Path,
    flux: &[u8],
    econo: bool,
) -> Result<(Enregistrements, Enregistrements), String> {
    let mut enfant = Command::new(aide)
        .args(["flux", if econo { "1" } else { "0" }])
        .current_dir(racine)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))?;
    let (Some(mut entree_aide), Some(sortie_aide)) = (enfant.stdin.take(), enfant.stdout.take())
    else {
        return Err("tubes de l'aide introuvables".into());
    };
    let resultat = std::thread::scope(|s| {
        let ecrivain = s.spawn(move || -> Result<(), String> {
            match entree_aide.write_all(flux) {
                // L'aide peut s'arrêter avant la fin (page refusée en fin de flux) : son code de sortie dit si c'est une faute.
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                autre => autre.map_err(|e| format!("envoi du flux à l'aide : {e}")),
            }
        });
        let rust = s.spawn(move || encode::en_pages(flux, econo));
        let lecture = (|| {
            let mut tube = BufReader::with_capacity(1 << 20, sortie_aide);
            let mut c = Vec::new();
            while let Some(rec) = enreg::lire(&mut tube)? {
                c.push(rec);
            }
            Ok::<_, String>(c)
        })();
        let envoi = ecrivain
            .join()
            .map_err(|_| "le fil d'envoi a paniqué".to_string())
            .and_then(|r| r);
        let rust = rust
            .join()
            .map_err(|_| "le fil du Rust a paniqué".to_string())
            .and_then(|r| r);
        (lecture, envoi, rust)
    });
    let (lecture, envoi, rust) = resultat;
    super::terminer(enfant, lecture.is_err(), "encode")?;
    envoi?;
    Ok((lecture?, rust?))
}

/// Les octets de chunks de la page que décrit un enregistrement du mode `flux`, ou `None` si ce n'est pas une page jouée.
fn chunks_de_enreg(rec: &[u8]) -> Result<Option<&[u8]>, String> {
    let mut l = enreg::Lecteur::nouveau(rec);
    if l.u32()? != 0 {
        return Ok(None);
    }
    let code_bitmap = l.u32()?;
    for _ in 0..4 {
        l.u32()?; // le BLOB du bitmap : longueur, haché (deux mots), drapeau
    }
    let code_chunks = l.u32()?;
    let (longueur, _, _, inclus) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?);
    if code_bitmap != 0 || code_chunks != 0 || inclus != 1 {
        return Err(format!(
            "page non encodée : code du bitmap {code_bitmap}, code des chunks {code_chunks}, octets inclus {inclus}"
        ));
    }
    let octets = rec.get(44..).ok_or("enregistrement de page trop court")?;
    if usize::try_from(longueur).ok() != Some(octets.len()) {
        return Err("longueur des chunks incohérente avec l'enregistrement".into());
    }
    Ok(Some(octets))
}

/// Ce que le jeu d'or dit d'un cas.
#[derive(Debug, Default)]
struct Verdict {
    pages: usize,
    /// Les pages du Rust égales à celles du C (enregistrement entier).
    c_egal_rust: bool,
    /// Les pages du Rust égales à celles de HP : dans l'ordre, ou seulement comme ensemble.
    hp: Egalite,
    /// Ce qui ne va pas, lisible.
    ecarts: Vec<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Egalite {
    #[default]
    Non,
    Ordre,
    Ensemble,
}

fn comparer_c_et_rust(c: &[Vec<u8>], rust: &[Vec<u8>], v: &mut Verdict) {
    if c.len() != rust.len() {
        v.ecarts.push(format!(
            "C et Rust ne rendent pas le même nombre d'enregistrements : C {}, Rust {}",
            c.len(),
            rust.len()
        ));
        return;
    }
    v.c_egal_rust = true;
    for (k, (a, b)) in c.iter().zip(rust).enumerate() {
        if let Some(d) = premier_ecart(a, b) {
            v.c_egal_rust = false;
            v.ecarts.push(format!(
                "C et Rust diffèrent à l'enregistrement {k}, décalage {d} (C {} octets, Rust {} octets ; C {}, Rust {})",
                a.len(),
                b.len(),
                a.get(d).map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
                b.get(d).map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}"))
            ));
        }
    }
}

fn comparer_a_hp(rust: &[Vec<u8>], hp_octets: &[u8], v: &mut Verdict) {
    let nos: Result<Vec<&[u8]>, String> = rust
        .iter()
        .filter_map(|r| chunks_de_enreg(r).transpose())
        .collect();
    let nos = match nos {
        Ok(n) => n,
        Err(e) => {
            v.ecarts.push(format!("Rust : {e}"));
            return;
        }
    };
    let hp = match hp_zjs::pages(hp_octets) {
        Ok(h) => h,
        Err(e) => {
            v.ecarts.push(format!("flux de HP illisible : {e}"));
            return;
        }
    };
    v.pages = nos.len();
    if nos == hp {
        v.hp = Egalite::Ordre;
        return;
    }
    let (mut a, mut b) = (nos.clone(), hp.clone());
    a.sort_unstable();
    b.sort_unstable();
    if a == b {
        v.hp = Egalite::Ensemble;
        return;
    }
    v.hp = Egalite::Non;
    v.ecarts.push(format!(
        "Rust et HP ne rendent pas les mêmes pages : Rust {} page(s) [{}], HP {} page(s) [{}]",
        nos.len(),
        nos.iter()
            .map(|p| p.len().to_string())
            .collect::<Vec<_>>()
            .join(" "),
        hp.len(),
        hp.iter()
            .map(|p| p.len().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    ));
    for (k, (n, h)) in nos.iter().zip(&hp).enumerate() {
        if let Some(d) = premier_ecart(n, h) {
            v.ecarts.push(format!(
                "  page {k} : premier octet différent au décalage {d} (Rust {}, HP {})",
                n.get(d)
                    .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
                h.get(d)
                    .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}"))
            ));
        }
    }
}

/// Joue un cas. `defaut` : altère exprès un octet de la sortie du Rust (contrôle positif).
fn jouer_cas(
    racine: &Path,
    aide: &Path,
    cas: &Cas,
    defaut: Option<super::Defaut>,
) -> Result<Verdict, String> {
    let flux = decompresser(&cas.ras)?;
    let econo = cas.econo()?;
    let hp_octets = std::fs::read(&cas.hp)
        .map_err(|e| format!("{} : capture de HP illisible : {e}", cas.etiquette()))?;
    let (c, mut rust) = encoder_deux_fois(racine, aide, &flux, econo)?;
    if let Some(d) = defaut
        && let Some(premier) = rust.first_mut()
    {
        d.appliquer(premier);
    }
    let mut v = Verdict::default();
    comparer_c_et_rust(&c, &rust, &mut v);
    comparer_a_hp(&rust, &hp_octets, &mut v);
    Ok(v)
}

/// Lance le triple ; rend `true` si tout est conforme (aucun écart, ou le contrôle positif a bien rougi).
pub fn lancer(racine: &Path, p: &Parametres) -> Result<bool, String> {
    std::env::set_current_dir(racine)
        .map_err(|e| format!("impossible de se placer dans {} : {e}", racine.display()))?;
    let aide = super::localiser_aide(racine, &encode::MODULE)?;
    let (tous, refuses) = cas_du_jeu(racine)?;
    let a_jouer: Vec<&Cas> = if p.controle {
        // Le contrôle joue deux cas : le premier est altéré, le second ne l'est pas (il doit rester vert).
        tous.iter().take(2).collect()
    } else {
        tous.iter().step_by(p.pas.max(1)).collect()
    };
    let debut = Instant::now();
    let (mut pages, mut c_egal, mut hp_ordre, mut hp_ensemble) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    let mut rouges: Vec<(String, Vec<String>)> = Vec::new();
    // Les cas dont l'ordre des pages diffère de celui de HP (même ensemble) : dits, jamais cachés.
    let mut autre_ordre: Vec<(String, usize)> = Vec::new();
    for (k, cas) in a_jouer.iter().enumerate() {
        let defaut = (p.controle && k == 0).then_some(super::Defaut::Octet);
        let v = jouer_cas(racine, &aide, cas, defaut)?;
        pages = pages.saturating_add(v.pages);
        if v.c_egal_rust {
            c_egal = c_egal.saturating_add(v.pages);
        }
        match v.hp {
            Egalite::Ordre => hp_ordre = hp_ordre.saturating_add(v.pages),
            Egalite::Ensemble => {
                hp_ensemble = hp_ensemble.saturating_add(v.pages);
                autre_ordre.push((cas.etiquette(), v.pages));
            }
            Egalite::Non => {}
        }
        if !v.ecarts.is_empty() {
            rouges.push((cas.etiquette(), v.ecarts));
        }
    }
    let duree = debut.elapsed().as_secs_f64();
    println!(
        "jeu d'or triple : {} cas joués sur {} (+ {refuses} refus voulus sautés), {pages} page(s) : C = Rust {c_egal}/{pages}, Rust = HP {} (dans l'ordre {hp_ordre}, même ensemble en ordre différent {hp_ensemble}) : {} cas rouge(s) en {duree:.1} s",
        a_jouer.len(),
        tous.len(),
        hp_ordre.saturating_add(hp_ensemble),
        rouges.len()
    );
    for (nom, n) in &autre_ordre {
        println!("  ordre des pages différent de HP, même ensemble : {nom} ({n} pages)");
    }
    if p.controle {
        let attendu = a_jouer.first().map(|c| c.etiquette());
        let seul = rouges.len() == 1 && rouges.first().map(|r| r.0.as_str()) == attendu.as_deref();
        let deux_constats = rouges.first().is_some_and(|r| {
            r.1.iter().any(|m| m.starts_with("C et Rust diffèrent"))
                && r.1
                    .iter()
                    .any(|m| m.starts_with("Rust et HP ne rendent pas"))
        });
        for (nom, ecarts) in &rouges {
            for e in ecarts {
                println!("  | {nom} : {e}");
            }
        }
        if seul && deux_constats {
            println!(
                "jeu d'or triple --controle : rouge comme attendu (un octet altéré sur le premier cas : vu par la comparaison au C ET par la comparaison à HP, et le second cas reste vert)"
            );
            return Ok(true);
        }
        eprintln!(
            "CONTRÔLE POSITIF ÉCHOUÉ : {} cas rouge(s), les deux constats attendus {}",
            rouges.len(),
            if deux_constats {
                "présents"
            } else {
                "absents"
            }
        );
        return Ok(false);
    }
    for (nom, ecarts) in &rouges {
        eprintln!("ÉCART jeu d'or : {nom}");
        for e in ecarts {
            eprintln!("  {e}");
        }
    }
    Ok(rouges.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un enregistrement de page jouée, au format du mode `flux`, avec ces chunks.
    fn page_jouee(chunks: &[u8]) -> Vec<u8> {
        let mut e = enreg::Ecrivain::default();
        e.u32(0).u32(0); // page jouée, bitmap OK
        e.u32(8).u32(1).u32(2).u32(0); // BLOB du bitmap, sans octets
        e.u32(0); // chunks OK
        e.u32(u32::try_from(chunks.len()).unwrap_or(0))
            .u32(1)
            .u32(2)
            .u32(1);
        e.brut(chunks);
        e.octets()
    }

    #[test]
    fn les_chunks_d_une_page_jouee_se_relisent() -> Result<(), String> {
        let r = page_jouee(b"abcdef");
        assert_eq!(chunks_de_enreg(&r)?, Some(&b"abcdef"[..]));
        let mut fin = enreg::Ecrivain::default();
        fin.u32(1).u32(0);
        assert_eq!(chunks_de_enreg(&fin.octets())?, None);
        Ok(())
    }

    #[test]
    fn une_page_non_encodee_est_une_erreur() {
        let mut e = enreg::Ecrivain::default();
        e.u32(0).u32(8); // bitmap en échec
        e.u32(0).u32(0).u32(0).u32(0).u32(0);
        e.u32(0).u32(0).u32(0).u32(0).u32(1);
        assert!(chunks_de_enreg(&e.octets()).is_err());
    }

    #[test]
    fn la_comparaison_a_hp_distingue_ordre_ensemble_et_ecart() -> Result<(), String> {
        // deux pages de HP (chunks minimaux : START_PAGE à 0 item, END_PAGE), construites à la main
        let page = |genre_debut: u32| -> Vec<u8> {
            let mut v = Vec::new();
            for g in [genre_debut, 3] {
                v.extend(16_u32.to_be_bytes());
                v.extend(g.to_be_bytes());
                v.extend(0_u32.to_be_bytes());
                v.extend(0_u16.to_be_bytes());
                v.extend(b"ZZ");
            }
            v
        };
        let (p1, p2) = (page(2), page(2));
        let mut hp = b"JZJZ".to_vec();
        hp.extend(&p1);
        hp.extend(&p2);
        let rust = vec![page_jouee(&p1), page_jouee(&p2)];
        let mut v = Verdict::default();
        comparer_a_hp(&rust, &hp, &mut v);
        assert_eq!(
            (v.pages, v.hp, v.ecarts.is_empty()),
            (2, Egalite::Ordre, true)
        );
        // une page altérée : écart décrit
        let mut mauvaise = p2.clone();
        if let Some(o) = mauvaise.get_mut(5) {
            *o ^= 1;
        }
        let mut v = Verdict::default();
        comparer_a_hp(&[page_jouee(&p1), page_jouee(&mauvaise)], &hp, &mut v);
        assert_eq!(v.hp, Egalite::Non);
        assert!(
            v.ecarts.iter().any(|e| e.contains("page 1")),
            "{:?}",
            v.ecarts
        );
        Ok(())
    }

    #[test]
    fn le_c_et_le_rust_qui_different_sont_decrits_au_bon_decalage() {
        let mut v = Verdict::default();
        comparer_c_et_rust(&[b"abcd".to_vec()], &[b"abXd".to_vec()], &mut v);
        assert!(!v.c_egal_rust);
        assert!(
            v.ecarts
                .iter()
                .any(|e| e.contains("enregistrement 0, décalage 2")),
            "{:?}",
            v.ecarts
        );
        let mut v = Verdict::default();
        comparer_c_et_rust(&[b"ab".to_vec()], &[b"ab".to_vec()], &mut v);
        assert!(v.c_egal_rust && v.ecarts.is_empty());
        let mut v = Verdict::default();
        comparer_c_et_rust(&[b"ab".to_vec()], &[], &mut v);
        assert!(!v.c_egal_rust && !v.ecarts.is_empty());
    }
}
