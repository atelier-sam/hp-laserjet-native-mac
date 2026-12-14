//! `principal` lit le fichier raster d'`argv[6]` et NON l'entrée standard, jouée dans SON PROCESSUS.
//!
//! POURQUOI un binaire de test à part. `principal` ouvre un vrai fichier et donne son vrai numéro de descripteur au système qu'on lui
//! passe ; le faux système des tests unitaires (`transport/faux.rs`) donne un sens aux numéros 0, 1 et 3. Dans le binaire des tests
//! unitaires, des dizaines de tests ouvrent et ferment des fichiers en parallèle : le numéro du fichier d'`argv[6]` y dépend de
//! l'instant, et il est tombé sur 3 (le canal retour du faux) une fois sur sept, ce qui faisait attendre `SourceDescripteur` sans fin
//! sur une horloge fausse. La table de descripteurs est celle du PROCESSUS : seul un processus où ce test est seul à ouvrir un fichier
//! rend le numéro prévisible. Ce binaire n'a donc UN SEUL test, et doit le rester (un second test ouvrirait des fichiers en parallèle
//! et ramènerait la course) : en ajouter un autre = un autre fichier dans `tests/`.
//!
//! Le système ci-dessous n'est pas un faux scripté : c'est un espion minimal, aux appels comptés et bornés, qui refuse toute lecture et
//! note chaque numéro qu'on lui demande de lire.

use m12w_core::hote::{ENTREE, RETOUR, principal};
use m12w_sys::{EBADF, ErreurSys, POLLIN, PollFd, Systeme};
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::os::fd::AsRawFd;

type Res = Result<(), String>;

/// Au-delà, l'espion est appelé en boucle : il échoue net au lieu de tourner (borne dure, voir `Plafonds` du faux des tests unitaires).
const APPELS_MAX: usize = 10_000;

const PPD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/m12w-min.ppd"
);

/// Un système qui refuse tout et note les numéros de descripteur dont on demande la lecture.
#[derive(Default)]
struct Espion {
    lus: RefCell<Vec<i32>>,
    ecritures: Cell<usize>,
    appels: Cell<usize>,
    ns: Cell<u64>,
}

impl Espion {
    fn compter(&self) {
        self.appels.set(self.appels.get().saturating_add(1));
        assert!(
            self.appels.get() <= APPELS_MAX,
            "plus de {APPELS_MAX} appels : une boucle sans fin sur l'espion"
        );
    }
}

impl Systeme for Espion {
    fn lire(&self, fd: i32, _: &mut [u8]) -> Result<usize, ErreurSys> {
        self.compter();
        self.lus.borrow_mut().push(fd);
        Err(ErreurSys::depuis_errno(EBADF))
    }

    fn ecrire(&self, _: i32, _: &[u8]) -> Result<usize, ErreurSys> {
        self.compter();
        self.ecritures.set(self.ecritures.get().saturating_add(1));
        Err(ErreurSys::depuis_errno(EBADF))
    }

    fn sonder(&self, fds: &mut [PollFd], _: i32) -> Result<usize, ErreurSys> {
        self.compter();
        // Tout descripteur est « prêt à lire » : la source lit aussitôt, l'espion note le numéro et refuse.
        for f in fds.iter_mut() {
            f.revents = f.events & POLLIN;
        }
        Ok(fds.len())
    }

    fn drapeaux_descripteur(&self, _: i32) -> Result<i32, ErreurSys> {
        self.compter();
        Err(ErreurSys::depuis_errno(EBADF)) // pas de canal retour
    }

    fn drapeaux_ouverture(&self, _: i32) -> Result<i32, ErreurSys> {
        self.compter();
        Err(ErreurSys::depuis_errno(EBADF))
    }

    fn maintenant_ns(&self) -> u64 {
        self.compter();
        self.ns.set(self.ns.get().saturating_add(1_000_000));
        self.ns.get()
    }

    fn arret_demande(&self) -> bool {
        self.compter();
        false
    }
}

/// Ouvre `/dev/null` jusqu'à ce que le numéro obtenu dépasse celui du canal retour : les fichiers rendus tiennent 0 à 3 occupés pour la
/// durée du test (stdin fermé par le lanceur, ou non). Sûr ICI parce que ce processus n'a pas d'autre fil qui ouvre ou ferme un fichier.
fn occuper_les_descripteurs_bas() -> Result<Vec<File>, String> {
    let mut gardes = Vec::new();
    for _ in 0..16 {
        let f = File::open("/dev/null").map_err(|e| e.to_string())?;
        let numero = f.as_raw_fd();
        gardes.push(f);
        if numero > RETOUR {
            return Ok(gardes);
        }
    }
    Err("seize ouvertures de /dev/null sans dépasser le descripteur 3".to_owned())
}

#[test]
fn principal_lit_le_fichier_d_argv_6_et_non_l_entree() -> Res {
    let occupes = occuper_les_descripteurs_bas()?;
    let occupes_fd: Vec<i32> = occupes.iter().map(AsRawFd::as_raw_fd).collect();

    let args: Vec<Vec<u8>> = [
        "rastertom12w",
        "1",
        "sam",
        "essai",
        "1",
        "",
        // Le fichier d'argv[6] : n'importe quel fichier lisible, l'espion refuse de le lire ; seul son NUMÉRO compte.
        "/dev/null",
    ]
    .iter()
    .map(|a| a.as_bytes().to_vec())
    .collect();
    let env = |nom: &str| (nom == "PPD").then(|| PPD.as_bytes().to_vec());
    let espion = Espion::default();
    let mut journal: Vec<u8> = Vec::new();

    let code = principal(&espion, &args, &env, &mut journal);

    let sortie = String::from_utf8_lossy(&journal).into_owned();
    assert_eq!(code, 1, "{sortie}");
    assert!(sortie.contains("ERROR: lecture du raster : "), "{sortie}");
    assert_eq!(espion.ecritures.get(), 0, "aucun octet n'est parti");
    let lus = espion.lus.borrow().clone();
    assert!(!lus.is_empty(), "le raster n'a jamais été lu");
    assert!(
        !lus.contains(&ENTREE),
        "l'entrée standard a été lue ({lus:?}) alors que le fichier d'argv[6] existe"
    );
    assert!(
        lus.iter()
            .all(|fd| *fd > RETOUR && !occupes_fd.contains(fd)),
        "le descripteur lu {lus:?} n'est pas celui du fichier fraîchement ouvert (occupés : {occupes_fd:?})"
    );
    drop(occupes);
    Ok(())
}
