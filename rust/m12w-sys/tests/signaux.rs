//! La LIVRAISON d'un vrai SIGTERM au gestionnaire du filtre, dans un processus à part du reste des tests (chaque fichier de
//! `tests/` est son propre exécutable) : le drapeau est global au processus, et les tests unitaires de `m12w-sys` ne le lèvent
//! qu'en appelant le gestionnaire à la main.
//!
//! Le signal est envoyé par le `kill` de `/bin/sh`, lancé par `std::process::Command` : aucune liaison de plus. POURQUOI le `kill`
//! du shell et non `/bin/kill` : l'exécutable `/bin/kill` appartient à `procps` sous Debian et manque d'une image minimale (le
//! conteneur de `tools/build-linux.sh`), alors que `/bin/sh` existe partout. Le numéro du processus passe en argument (`$1`), jamais
//! collé dans le texte du script.
#![cfg(any(target_os = "macos", target_os = "linux"))]

use m12w_sys::{
    SA_RESTART, SIG_IGN, SIGPIPE, SIGTERM, Systeme, SystemeReel, arret_demande, disposition,
    installer_signaux,
};
use std::process::Command;
use std::time::{Duration, Instant};

/// Le temps qu'on laisse au signal pour arriver au gestionnaire : un `kill` rend la main avant la livraison, qui est asynchrone.
const ATTENTE_MAX: Duration = Duration::from_secs(10);

#[test]
fn un_vrai_sigterm_leve_le_drapeau_sans_tuer_le_processus() -> Result<(), String> {
    installer_signaux().map_err(|e| e.to_string())?;
    assert!(!arret_demande(), "le drapeau doit être baissé au départ");
    assert!(!SystemeReel.arret_demande());

    let statut = Command::new("/bin/sh")
        .args(["-c", "kill -TERM \"$1\"", "sh"])
        .arg(std::process::id().to_string())
        .status()
        .map_err(|e| format!("/bin/sh ne se lance pas : {e}"))?;
    assert!(statut.success(), "kill : {statut}");

    let debut = Instant::now();
    while !arret_demande() {
        if debut.elapsed() > ATTENTE_MAX {
            return Err(format!(
                "SIGTERM n'a pas levé le drapeau en {ATTENTE_MAX:?}"
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // On est encore là, et la voie « trait » voit le même drapeau que la voie directe.
    assert!(SystemeReel.arret_demande());
    Ok(())
}

#[test]
fn les_dispositions_installees_sont_celles_du_c() -> Result<(), String> {
    installer_signaux().map_err(|e| e.to_string())?;
    let sigpipe = disposition(SIGPIPE).map_err(|e| e.to_string())?;
    assert_eq!(sigpipe.sa_handler, SIG_IGN);
    let sigterm = disposition(SIGTERM).map_err(|e| e.to_string())?;
    assert_eq!(
        sigterm.sa_flags & SA_RESTART,
        0,
        "SIGTERM ne doit pas poser SA_RESTART : {sigterm:?}"
    );
    Ok(())
}
