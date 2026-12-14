//! Les liaisons `read`, `write`, `poll` et `fcntl` contre de VRAIS tuyaux (`std::io::pipe`, sans `unsafe`) : ce que chaque appel
//! rend, y compris les erreurs que le transport de `m12w-core` doit savoir lire (`EPIPE`, `EBADF`, `POLLHUP`, `POLLNVAL`).
//!
//! Le transport lui-même est testé sur un faux système (`m12w-core`) ; ici on prouve que le VRAI système répond comme le faux le
//! suppose, appel par appel.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use m12w_sys::{
    EBADF, EPIPE, ErreurSys, O_ACCMODE, O_RDONLY, O_WRONLY, POLLERR, POLLHUP, POLLIN, POLLNVAL,
    POLLOUT, PollFd, Systeme, SystemeReel, installer_signaux,
};
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

type Resultat = Result<(), String>;

fn tuyau() -> Result<(PipeReader, PipeWriter), String> {
    std::io::pipe().map_err(|e| e.to_string())
}

fn sonde(fd: i32, evenements: i16) -> PollFd {
    PollFd {
        fd,
        events: evenements,
        revents: 0,
    }
}

fn texte(e: ErreurSys) -> String {
    format!("errno {} ({e})", e.errno())
}

#[test]
fn lire_rend_les_octets_puis_zero_a_la_fin_du_flux() -> Resultat {
    let (lecteur, mut ecrivain) = tuyau()?;
    let sys = SystemeReel;
    ecrivain.write_all(b"bonjour").map_err(|e| e.to_string())?;
    drop(ecrivain);
    let mut tampon = [0_u8; 16];
    let n = sys.lire(lecteur.as_raw_fd(), &mut tampon).map_err(texte)?;
    assert_eq!(tampon.get(..n), Some(&b"bonjour"[..]));
    // Plus rien et l'écrivain est fermé : la fin du flux est `Ok(0)`, pas une erreur.
    assert_eq!(sys.lire(lecteur.as_raw_fd(), &mut tampon), Ok(0));
    Ok(())
}

#[test]
fn lire_sur_un_descripteur_ferme_est_ebadf() {
    let sys = SystemeReel;
    let mut tampon = [0_u8; 4];
    // -1 n'est jamais un descripteur ouvert.
    assert_eq!(
        sys.lire(-1, &mut tampon).map_err(ErreurSys::errno),
        Err(EBADF)
    );
}

#[test]
fn ecrire_rend_le_nombre_d_octets_acceptes() -> Resultat {
    let (mut lecteur, ecrivain) = tuyau()?;
    let sys = SystemeReel;
    let n = sys.ecrire(ecrivain.as_raw_fd(), b"abc").map_err(texte)?;
    assert_eq!(n, 3);
    drop(ecrivain);
    let mut recu = Vec::new();
    lecteur.read_to_end(&mut recu).map_err(|e| e.to_string())?;
    assert_eq!(recu, b"abc");
    Ok(())
}

#[test]
fn ecrire_sur_un_tuyau_sans_lecteur_est_epipe_et_ne_tue_pas_le_processus() -> Resultat {
    // SIGPIPE doit être ignoré par NOTRE installation, pas par le défaut du runtime : on l'installe avant d'écrire.
    installer_signaux().map_err(texte)?;
    let (lecteur, ecrivain) = tuyau()?;
    drop(lecteur);
    let sys = SystemeReel;
    assert_eq!(
        sys.ecrire(ecrivain.as_raw_fd(), b"x")
            .map_err(ErreurSys::errno),
        Err(EPIPE)
    );
    Ok(())
}

#[test]
fn sonder_voit_les_octets_la_fermeture_et_le_descripteur_invalide() -> Resultat {
    let (lecteur, mut ecrivain) = tuyau()?;
    let sys = SystemeReel;
    let fd_lecteur = lecteur.as_raw_fd();

    // Rien à lire, délai nul : aucun descripteur prêt, `revents` reste à zéro.
    let mut fds = [sonde(fd_lecteur, POLLIN)];
    assert_eq!(sys.sonder(&mut fds, 0), Ok(0));
    assert_eq!(fds.first().map(|f| f.revents), Some(0));

    // Des octets : POLLIN.
    ecrivain.write_all(b"x").map_err(|e| e.to_string())?;
    let mut fds = [sonde(fd_lecteur, POLLIN)];
    assert_eq!(sys.sonder(&mut fds, 0), Ok(1));
    assert_eq!(fds.first().map(|f| f.revents & POLLIN), Some(POLLIN));

    // L'écrivain se ferme APRÈS avoir écrit : l'octet reste lisible, et la fermeture se voit (POLLHUP) : c'est le cas « des
    // octets ET la fermeture » dans le même `poll`, que la pompe du transport doit savoir garder.
    drop(ecrivain);
    let mut fds = [sonde(fd_lecteur, POLLIN)];
    assert_eq!(sys.sonder(&mut fds, 0), Ok(1));
    let revents = fds.first().map_or(0, |f| f.revents);
    assert_ne!(revents & POLLIN, 0, "revents {revents:#x}");
    assert_ne!(revents & POLLHUP, 0, "revents {revents:#x}");

    // Un descripteur qui n'est pas ouvert : POLLNVAL, sans erreur de l'appel.
    let mut fds = [sonde(9_999, POLLIN)];
    assert_eq!(sys.sonder(&mut fds, 0), Ok(1));
    assert_eq!(fds.first().map(|f| f.revents), Some(POLLNVAL));
    Ok(())
}

#[test]
fn un_tuyau_dont_le_lecteur_est_parti_se_signale_a_l_ecrivain() -> Resultat {
    // Le sens inverse : la sortie est un tuyau, le backend disparaît. Sur Darwin, `poll` rend POLLERR (et non POLLHUP) à
    // l'écrivain d'un tuyau sans lecteur ; Linux rend POLLERR avec POLLOUT : c'est ce que le transport traduit en `Erreur::Io`.
    // L'assertion accepte donc l'un quelconque des trois bits, et refuse seulement un `revents` à zéro.
    let (lecteur, ecrivain) = tuyau()?;
    drop(lecteur);
    let sys = SystemeReel;
    let mut fds = [sonde(ecrivain.as_raw_fd(), POLLOUT)];
    assert_eq!(sys.sonder(&mut fds, 0), Ok(1));
    let revents = fds.first().map_or(0, |f| f.revents);
    assert_ne!(revents & (POLLERR | POLLHUP | POLLOUT), 0, "{revents:#x}");
    Ok(())
}

#[test]
fn le_delai_de_sonder_est_respecte() -> Resultat {
    // Un vrai `poll` de 60 ms sur un tuyau muet : il revient à vide, ni avant ni (très) après. La borne haute est large
    // exprès : c'est un test de câblage du délai, pas de précision.
    const DELAI_MS: i32 = 60;
    const MARGE_HAUTE: Duration = Duration::from_millis(1500);
    let (lecteur, _ecrivain) = tuyau()?;
    let sys = SystemeReel;
    let mut fds = [sonde(lecteur.as_raw_fd(), POLLIN)];
    let debut = Instant::now();
    assert_eq!(sys.sonder(&mut fds, DELAI_MS), Ok(0));
    let ecoule = debut.elapsed();
    assert!(ecoule >= Duration::from_millis(55), "{ecoule:?}");
    assert!(ecoule < MARGE_HAUTE, "{ecoule:?}");
    Ok(())
}

#[test]
fn les_drapeaux_disent_le_sens_du_descripteur() -> Resultat {
    let (lecteur, ecrivain) = tuyau()?;
    let sys = SystemeReel;
    let lecture = sys.drapeaux_ouverture(lecteur.as_raw_fd()).map_err(texte)?;
    let ecriture = sys
        .drapeaux_ouverture(ecrivain.as_raw_fd())
        .map_err(texte)?;
    assert_eq!(lecture & O_ACCMODE, O_RDONLY);
    assert_eq!(ecriture & O_ACCMODE, O_WRONLY);
    // `F_GETFD` n'a qu'une question : le descripteur est-il ouvert ?
    sys.drapeaux_descripteur(lecteur.as_raw_fd())
        .map_err(texte)?;
    Ok(())
}

#[test]
fn un_descripteur_ferme_est_ebadf_pour_les_deux_fcntl() {
    let sys = SystemeReel;
    // 100 000 et -1 ne sont jamais des descripteurs ouverts d'un test (la limite par défaut en ouvre 256) : pas de course avec
    // un autre test qui réattribuerait un numéro libéré.
    for fd in [100_000, -1] {
        assert_eq!(
            sys.drapeaux_descripteur(fd).map_err(ErreurSys::errno),
            Err(EBADF),
            "F_GETFD {fd}"
        );
        assert_eq!(
            sys.drapeaux_ouverture(fd).map_err(ErreurSys::errno),
            Err(EBADF),
            "F_GETFL {fd}"
        );
    }
}

#[test]
fn l_horloge_monotone_avance_en_nanosecondes_et_en_millisecondes() {
    let sys = SystemeReel;
    let a = sys.maintenant_ns();
    std::thread::sleep(Duration::from_millis(5));
    let b = sys.maintenant_ns();
    assert!(a > 0 && b > a, "{a} {b}");
    // `maintenant_ms` est `maintenant_ns` tronqué à la milliseconde, comme `m12w_now_ms` du C.
    assert!(sys.maintenant_ms() >= b / 1_000_000);
}
