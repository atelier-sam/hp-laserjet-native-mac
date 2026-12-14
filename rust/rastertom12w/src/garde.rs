//! D24 : un panic ne se tait jamais et ne ressemble pas à un succès.
//!
//! `panic = "unwind"` est conservé (profil release, D25) : `catch_unwind` ne rattrape RIEN avec `panic = "abort"`. Le rattrapage rend
//! à l'opérateur ce que cupsd lit dans son journal : UNE ligne `ERROR: erreur interne du filtre (<cause>, <fichier:ligne>)`, assainie
//! comme toutes les autres lignes de `journal.rs`, puis le code d'échec du C. Sans lui, la sortie par défaut de Rust serait
//! `thread 'main' panicked at …` (plusieurs lignes, sans préfixe que cupsd comprenne) ou, avec `abort`, un SIGABRT muet.
//!
//! Ce que la garde NE fait PAS, exprès : tenter d'écrire l'épilogue après un panic. L'état du flux est inconnu (le panic peut avoir eu
//! lieu au milieu d'un tampon), un épilogue envoyé à l'aveugle risque de coller deux travaux, et le C, lui, mourrait sur SIGSEGV sans
//! rien écrire non plus. Le travail échoue (code 1), l'imprimante garde le mutisme qu'elle aurait eu sur un backend coupé.

use std::any::Any;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;

use m12w_core::journal::{self, Niveau};

/// Le code de sortie d'un travail qui échoue (`main.c` : `return rc != 0`), aussi celui d'une panique.
pub const CODE_ECHEC: i32 = 1;
/// [`CODE_ECHEC`] au format de `ExitCode` (le `u8` de `std::process`).
pub const CODE_ECHEC_U8: u8 = 1;

/// Où le crochet de panique pose l'endroit (`fichier:ligne`) de la dernière panique : le message du `catch_unwind` n'a que la cause, et
/// c'est le crochet seul qui connaît le lieu. Un `Mutex` et non un `thread_local` : la panique est rattrapée dans le thread qui l'a
/// levée, mais un `Mutex` empoisonné se lit quand même (`into_inner`), un `thread_local` détruit non.
static LIEU: Mutex<Option<String>> = Mutex::new(None);

/// Remplace le message par défaut de Rust (qui irait sur stderr, hors de tout format de cupsd) par la seule mémorisation du lieu. À
/// appeler UNE fois, au début de `main`.
pub fn installer_le_crochet_de_panique() {
    panic::set_hook(Box::new(|info| {
        let lieu = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()));
        let mut case = LIEU
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *case = lieu;
    }));
}

/// La cause d'une panique, quand c'est un texte (`panic!("…")` rend un `&str`, `panic!("{x}")` un `String`) ; un autre type de charge
/// (`panic_any`) n'a pas de texte à montrer.
fn cause(charge: &(dyn Any + Send)) -> &str {
    if let Some(s) = charge.downcast_ref::<&str>() {
        s
    } else if let Some(s) = charge.downcast_ref::<String>() {
        s
    } else {
        "panique sans message"
    }
}

/// Exécute `travail` et rend son code de sortie ; s'il panique, écrit UNE ligne `ERROR:` sur `erreur` et rend [`CODE_ECHEC`].
///
/// `erreur` est un `Write` et non stderr en dur : le test lit la ligne exacte.
pub fn proteger<W: Write>(travail: impl FnOnce() -> i32, erreur: &mut W) -> i32 {
    match panic::catch_unwind(AssertUnwindSafe(travail)) {
        Ok(code) => code,
        Err(charge) => {
            let lieu = LIEU
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            let message = match lieu {
                Some(lieu) => format!("erreur interne du filtre ({}, {lieu})", cause(&*charge)),
                None => format!("erreur interne du filtre ({})", cause(&*charge)),
            };
            // Si stderr est fermé, il n'y a plus personne à qui le dire : le code d'échec reste.
            let _ =
                journal::ecrire_ligne(erreur, &journal::ligne(Niveau::Erreur, message.as_bytes()));
            CODE_ECHEC
        }
    }
}

#[cfg(test)]
mod tests;
