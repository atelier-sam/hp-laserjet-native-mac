//! Le binaire `rastertom12w` lancé pour de vrai : ce que `main` branche et qu'aucun test de la bibliothèque ne voit (le processus, ses
//! descripteurs, ses signaux, son code de sortie). Rien n'est envoyé à une imprimante : la « sortie du backend » est un tuyau que le test
//! tient, il n'y a pas de `DEVICE_URI`.
//!
//! Les tests de processus ont des bornes DURES et nommées ([`BORNE_DURE_MS`], [`MARGE_PROCESSUS_MS`]) : un filtre qui ne rend pas la main
//! est tué (SON pid, jamais un autre) et le test échoue, il ne reste pas pendu. Un signal n'est envoyé qu'à l'enfant que le test a lancé.

use m12w_core::transport::{GRACE_ARRET_MS, POLL_MS};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

type Res = Result<(), String>;

const BINAIRE: &str = env!("CARGO_BIN_EXE_rastertom12w");
const PPD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/m12w-min.ppd"
);

/// Au-delà, le filtre est considéré pendu : on le tue et le test échoue. Très au-dessus de tout ce que ces scénarios demandent.
const BORNE_DURE_MS: u64 = 30_000;
/// Ce que l'ordonnanceur et le lancement d'un processus peuvent ajouter à `POLL_TIMEOUT_MS + STOP_GRACE_MS` sans que le filtre y soit
/// pour quelque chose. Une marge nommée, pas un nombre nu (brief, B.5).
const MARGE_PROCESSUS_MS: u64 = 2_000;
/// Le temps laissé au filtre pour remplir le tuyau que le test ne lit pas, avant le SIGTERM : de quoi écrire 64 ko, très largement.
const REMPLISSAGE_MS: u64 = 1_500;

/// Un seul test lance un processus à la fois. POURQUOI : sous macOS, `std` crée un tuyau puis lui pose `FD_CLOEXEC` en deux appels (pas de
/// `pipe2`) ; un processus lancé par un AUTRE fil entre les deux hérite des bouts du tuyau. Le test de l'EPIPE (« le bout lecteur est
/// fermé ») verrait alors un lecteur fantôme tenu par le fils d'un voisin et le filtre réussirait au lieu d'échouer. MESURÉ le 10/11
/// (rustc 1.99.1, macOS 27) : trois fils qui lancent des processus en boucle, un quatrième en lance 4000 : 14 enfants héritent de
/// descripteurs qui ne sont pas à eux. La série coûte quatre secondes.
static SERIE: Mutex<()> = Mutex::new(());

fn en_serie() -> MutexGuard<'static, ()> {
    SERIE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ko<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Les cinq arguments de CUPS (le titre en octets : cupsd ne promet pas de l'UTF-8).
fn commande(titre: &[u8]) -> Command {
    let mut c = Command::new(BINAIRE);
    c.args([
        std::ffi::OsStr::new("1"),
        std::ffi::OsStr::new("sam"),
        std::ffi::OsStr::from_bytes(titre),
        std::ffi::OsStr::new("1"),
        std::ffi::OsStr::new(""),
    ]);
    // L'environnement de CUPS, rien d'hérité : ni DEVICE_URI (le filtre ne sonde donc pas), ni LC_*.
    c.env_clear();
    c
}

fn poser(v: &mut [u8], off: usize, val: u32) -> Res {
    v.get_mut(off..off.saturating_add(4))
        .ok_or("décalage hors de l'en-tête")?
        .copy_from_slice(&val.to_ne_bytes());
    Ok(())
}

/// Un flux raster CUPS v3 d'une page de gris 8 bits `largeur` x `hauteur`, ses pixels tirés d'un générateur congruentiel : du bruit,
/// donc un flux encodé qui ne se compresse pas (de quoi remplir un tuyau).
fn raster(largeur: u32, hauteur: u32) -> Result<Vec<u8>, String> {
    let mut flux = 0x5261_5333_u32.to_ne_bytes().to_vec(); // « RaS3 »
    let mut entete = vec![0_u8; 1796];
    for (off, val) in [
        (276, 600),
        (280, 400),
        (340, 1),
        (352, 595),
        (356, 842),
        (372, largeur),
        (376, hauteur),
        (384, 8),
        (388, 8),
        (392, largeur),
        (404, 401),
    ] {
        poser(&mut entete, off, val)?;
    }
    flux.extend(entete);
    let mut graine: u32 = 12345;
    for _ in 0..u64::from(largeur).saturating_mul(u64::from(hauteur)) {
        graine = graine.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        flux.push(u8::try_from(graine >> 24).map_err(ko)?);
    }
    Ok(flux)
}

fn texte(octets: &[u8]) -> String {
    String::from_utf8_lossy(octets).into_owned()
}

/// Attend la fin de `enfant` au plus `BORNE_DURE_MS` ; au-delà, le tue (lui seul) et dit l'échec.
fn attendre(enfant: &mut Child) -> Result<ExitStatus, String> {
    let debut = Instant::now();
    loop {
        if let Some(statut) = enfant.try_wait().map_err(ko)? {
            return Ok(statut);
        }
        if debut.elapsed() > Duration::from_millis(BORNE_DURE_MS) {
            let _ = enfant.kill();
            let _ = enfant.wait();
            return Err(format!(
                "le filtre n'a pas rendu la main en {BORNE_DURE_MS} ms (tué)"
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Le signal `-TERM` à `enfant` (et à lui seul : son pid exact).
fn sigterm(enfant: &Child) -> Res {
    let statut = Command::new("/bin/kill")
        .arg("-TERM")
        .arg(enfant.id().to_string())
        .status()
        .map_err(ko)?;
    statut
        .success()
        .then_some(())
        .ok_or_else(|| format!("kill -TERM {} a échoué : {statut}", enfant.id()))
}

#[test]
fn sans_argument_le_filtre_dit_l_usage_et_sort_en_1() -> Res {
    let _serie = en_serie();
    let sortie = Command::new(BINAIRE)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .map_err(ko)?;
    assert_eq!(sortie.status.code(), Some(1));
    assert_eq!(
        texte(&sortie.stderr),
        "ERROR: usage: rastertom12w job utilisateur titre copies options [fichier]\n"
    );
    assert!(sortie.stdout.is_empty(), "rien ne part vers le backend");
    Ok(())
}

/// Un chemin `PPD` qui n'est pas de l'UTF-8 est légal : le C le passe tel quel à `open`, et le message nomme ces octets-là (le texte après
/// les deux-points est `m12w_strerror`, pas celui de libc). `std::env::var` aurait rendu une erreur, `unwrap` une panique.
#[test]
fn un_chemin_ppd_qui_n_est_pas_de_l_utf8_est_lu_en_octets() -> Res {
    let _serie = en_serie();
    let sortie = commande(b"essai")
        .env(
            "PPD",
            std::ffi::OsStr::from_bytes(b"/nonexistent/dossier-\xe9.ppd"),
        )
        .stdin(Stdio::null())
        .output()
        .map_err(ko)?;
    assert_eq!(sortie.status.code(), Some(1));
    let attendu = [
        "ERROR: PPD « ".as_bytes(),
        b"/nonexistent/dossier-\xe9.ppd",
        " » : erreur d'entrée-sortie\n".as_bytes(),
    ]
    .concat();
    assert_eq!(sortie.stderr, attendu, "{}", texte(&sortie.stderr));
    Ok(())
}

#[test]
fn une_variable_ppd_absente_ou_vide_est_la_meme_erreur() -> Res {
    let _serie = en_serie();
    for vide in [false, true] {
        let mut c = commande(b"essai");
        if vide {
            c.env("PPD", "");
        }
        let sortie = c.stdin(Stdio::null()).output().map_err(ko)?;
        assert_eq!(sortie.status.code(), Some(1), "vide = {vide}");
        assert_eq!(
            texte(&sortie.stderr),
            "ERROR: la variable PPD est absente : cupsd ne l'a pas fournie\n",
            "vide = {vide}"
        );
    }
    Ok(())
}

/// Un travail complet : l'entrée standard est le raster, la sortie standard le flux PJL/ZjStream, stderr le journal de cupsd.
#[test]
fn un_travail_complet_ecrit_le_flux_de_hp_et_compte_sa_page() -> Res {
    let _serie = en_serie();
    let flux = raster(64, 16)?;
    let mut enfant = commande(b"essai")
        .env("PPD", PPD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ko)?;
    // Le raster tient dans le tuyau d'entrée : l'écrire d'un coup, puis fermer, ne peut pas se bloquer.
    let mut entree = enfant.stdin.take().ok_or("pas d'entrée")?;
    entree.write_all(&flux).map_err(ko)?;
    drop(entree);
    let sortie = enfant.wait_with_output().map_err(ko)?;
    assert_eq!(sortie.status.code(), Some(0), "{}", texte(&sortie.stderr));
    assert!(
        sortie.stdout.starts_with(b"\x1b%-12345X@PJL"),
        "le flux commence par l'UEL puis PJL : {:?}",
        sortie.stdout.get(..24)
    );
    assert_eq!(texte(&sortie.stderr), "PAGE: 1 1\n");
    Ok(())
}

/// Le backend meurt avant la première écriture (le lecteur ferme son bout du tuyau). SIGPIPE est IGNORÉ : le filtre reçoit `EPIPE`, le dit,
/// et sort en 1 ; il ne meurt pas du signal (ce que le défaut du runtime Rust ne garantit pas, et que `installer_signaux` pose).
#[test]
fn un_backend_mort_donne_epipe_et_le_code_1_jamais_une_mort_par_sigpipe() -> Res {
    let _serie = en_serie();
    let flux = raster(64, 16)?;
    let mut enfant = commande(b"essai")
        .env("PPD", PPD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ko)?;
    drop(enfant.stdout.take()); // le bout lecteur est fermé : toute écriture vers le backend est un EPIPE
    let mut entree = enfant.stdin.take().ok_or("pas d'entrée")?;
    match entree.write_all(&flux) {
        Ok(()) => {}
        // Le filtre peut sortir (EPIPE sur sa sortie) avant d'avoir lu toute l'entrée : ce n'est pas le sujet du test, qui juge le statut.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(e) => return Err(ko(e)),
    }
    drop(entree);
    let mut erreur = enfant.stderr.take().ok_or("pas de stderr")?;
    let lecteur = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = erreur.read_to_end(&mut v);
        v
    });
    let statut = attendre(&mut enfant)?;
    let journal = lecteur.join().map_err(|_| "lecteur de stderr tombé")?;
    assert_eq!(
        statut.signal(),
        None,
        "le filtre est mort d'un signal : {statut}"
    );
    assert_eq!(statut.code(), Some(1), "{}", texte(&journal));
    assert!(texte(&journal).contains("ERROR: "), "{}", texte(&journal));
    Ok(())
}

/// SIGTERM pendant une écriture bloquée sur un tuyau plein (brief, B.5) : le test ne lit JAMAIS la sortie, le filtre se bloque dans
/// `poll`, reçoit SIGTERM, doit rendre la main en `POLL_TIMEOUT_MS + STOP_GRACE_MS` (+ marge nommée), avec le code 1 et un INFO (un arrêt
/// n'est pas une faute du travail), sans ERROR.
#[test]
fn sigterm_pendant_une_ecriture_bloquee_rend_la_main_dans_la_borne() -> Res {
    let _serie = en_serie();
    let flux = raster(1024, 1024)?;
    let mut enfant = commande(b"essai")
        .env("PPD", PPD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(ko)?;
    // Une page de 1 Mo ne tient pas dans le tuyau d'entrée : un fil l'y verse pendant que le filtre lit.
    let mut entree = enfant.stdin.take().ok_or("pas d'entrée")?;
    let verse = thread::spawn(move || {
        let _ = entree.write_all(&flux); // le filtre mort ferme le tuyau : l'écriture échoue, ce n'est pas le sujet
    });
    let mut erreur = enfant.stderr.take().ok_or("pas de stderr")?;
    let lecteur = thread::spawn(move || {
        let mut v = Vec::new();
        let _ = erreur.read_to_end(&mut v);
        v
    });
    // Le premier octet de sortie prouve que le filtre écrit ; on s'arrête de lire là, le tuyau se remplit, le filtre se bloque.
    let mut sortie = enfant.stdout.take().ok_or("pas de sortie")?;
    let mut premier = [0_u8; 1];
    sortie.read_exact(&mut premier).map_err(ko)?;
    thread::sleep(Duration::from_millis(REMPLISSAGE_MS));

    let envoye = Instant::now();
    sigterm(&enfant)?;
    let statut = attendre(&mut enfant)?;
    let duree = envoye.elapsed();
    drop(sortie); // le test ferme lui-même son bout du tuyau
    let _ = verse.join();
    let journal = texte(&lecteur.join().map_err(|_| "lecteur de stderr tombé")?);

    let borne = Duration::from_millis(POLL_MS + GRACE_ARRET_MS + MARGE_PROCESSUS_MS);
    eprintln!(
        "SIGTERM -> sortie du filtre en {} ms (borne {} ms = POLL_TIMEOUT_MS {POLL_MS} + STOP_GRACE_MS {GRACE_ARRET_MS} + marge {MARGE_PROCESSUS_MS})",
        duree.as_millis(),
        borne.as_millis()
    );
    assert!(duree <= borne, "{duree:?} > {borne:?}");
    assert_eq!(statut.signal(), None, "mort d'un signal : {statut}");
    assert_eq!(statut.code(), Some(1), "{journal}");
    assert!(
        journal.contains("INFO: arrêt demandé"),
        "un arrêt demandé est un INFO : {journal}"
    );
    assert!(!journal.contains("ERROR:"), "{journal}");
    assert!(
        !journal.contains("PAGE: "),
        "la page n'est pas partie : {journal}"
    );
    Ok(())
}

/// Le dossier de travail du test ne sert à rien d'autre qu'à vérifier que la fixture est là avant d'accuser le binaire.
#[test]
fn la_fixture_ppd_existe() {
    let _serie = en_serie();
    assert!(Path::new(PPD).is_file(), "{PPD}");
}
