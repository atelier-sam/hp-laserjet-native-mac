//! `m12w-core` : le cœur du filtre `rastertom12w`, en bibliothèque, identique à l'octet au filtre C de `src/`.
//!
//! Façade étroite : les modules ci-dessous, rien d'autre n'est public (docs/dev/RUST-ARCHITECTURE.md, « Façade »).
//! - [`erreurs`]  : les codes d'erreur internes et leur texte (`src/errors.h`) ;
//! - [`journal`]  : les lignes écrites pour cupsd, assainies (`src/log.c`) ;
//! - [`options`]  : la chaîne d'options de cupsd, analysée comme `cupsParseOptions` de libcups ;
//! - [`ppd`]      : le lecteur PPD minimal (`src/ppdmin.c`) ;
//! - [`raster`]   : le lecteur d'entrée raster CUPS, sur une source d'octets abstraite (`src/raster_in.c`) ;
//! - [`page`]     : la géométrie d'une page et la traduction de son en-tête (`src/page.c`) ;
//! - [`tampon`]   : le tampon d'octets plafonné (`src/buf.c`) ;
//! - [`tramage`]  : le tramage de HP, gris 8 bits vers niveaux sur 2 bits (`src/halftone.c`) ;
//! - [`bitmap`]   : le bitmap 1 bit d'une page, depuis les lignes du raster (`m12w_encode_bitmap_from_raster`) ;
//! - [`zjs`]      : la sérialisation des chunks ZjStream (`src/zjs.c`) ;
//! - [`jbig`]     : le codeur JBIG1, par l'interface sûre de `m12w-sys` (`src/jbigw.c`) ;
//! - [`encode`]   : une page, du raster aux chunks (`src/encode.c`) ;
//! - [`pjl`]      : le titre assaini, les gabarits `*cupsPJL`, le préambule et l'épilogue (`src/pjl.c`) ;
//! - [`duplex`]   : l'ordre d'émission du recto-verso manuel (`src/duplex.c`) ;
//! - [`spool`]    : la réserve bornée des pages encodées (`src/spool.c`) ;
//! - [`travail`]  : le travail d'impression, de ses options à son titre et ses réglages PJL (`src/job.c`) ;
//! - [`flux`]     : la composition du flux d'un travail sur une sortie abstraite (`src/emit.c`, sans le transport) ;
//! - [`traitement`] : la boucle de pages (`run()` et `despool_duplex()` de `src/main.c`), avec les crochets que l'hôte branche ;
//! - [`ustatus`]  : l'analyseur des trames d'état du canal retour, octet par octet, sans allocation (`src/ustatus.c`) ;
//! - [`states`]   : la table code d'état -> raison, classe et texte, et le choix de la langue (`src/states.c`) ;
//! - [`durees`]   : les sept durées de la conversation avec l'imprimante, nommées, avec leur unité dans le type (`T_TABLE` de `src/printer.c`) ;
//! - [`printer`]  : la conversation avec l'imprimante : émetteur d'états, sonde, attentes, JOB END (`src/printer.c`), sur quatre traits
//!   étroits (horloge, journal, pompe, arrêt) ;
//! - [`transport`] : l'écriture sur le tuyau du backend et la surveillance du canal retour, les bornes de durée et l'arrêt (`src/emit.c`,
//!   moitié transport), écrits contre le trait SÛR `Systeme` de `m12w-sys` (D22) ;
//! - [`hote`]     : le transport et l'imprimante réunis (D19), et `principal`, le `main` du filtre sans le processus (`src/main.c`).
//!
//! Aucun `unsafe` ici (`forbid`) : la seule dépendance est `m12w-sys`, notre paquet, qui porte le seul `unsafe` du dépôt derrière une
//! API sûre (ratifications D12 et D14). Les entrées-sorties sont en bordure : `ppd::charger` (lecture d'un fichier), `journal::ecrire_ligne`
//! (écriture d'une ligne dans le flux qu'on lui donne), `hote::principal` (ouvre le fichier raster d'`argv[6]`), et le transport, qui ne
//! touche le système QUE par le trait `m12w_sys::Systeme` (les tests lui donnent un faux système dont l'horloge est simulée). Aucune
//! horloge RÉELLE dans `printer` : il lit l'heure par le trait [`printer::Horloge`] qu'on lui donne (ratification A12, D19) ;
//! [`traitement::Crochets`] est le point d'accroche de tout ce qui n'est pas du calcul.
#![forbid(unsafe_code)]

pub mod bitmap;
pub mod duplex;
pub mod durees;
pub mod encode;
pub mod erreurs;
pub mod flux;
pub mod hote;
pub mod jbig;
pub mod journal;
pub mod options;
pub mod page;
pub mod pjl;
pub mod ppd;
pub mod printer;
pub mod raster;
pub mod spool;
pub mod states;
pub mod tampon;
pub mod traitement;
pub mod tramage;
pub mod transport;
pub mod travail;
mod tuiles;
pub mod ustatus;
pub mod zjs;

/// Les octets de `s` avant le premier NUL : ce que le C verrait en lisant `s` comme une chaîne.
///
/// POURQUOI : toute entrée du filtre C est une chaîne C (argv, ligne de PPD, message formaté) ; un NUL la coupe. Les
/// fonctions de ce crate qui reçoivent des octets documentent si elles appliquent cette coupe (options : oui, comme
/// `cupsParseOptions`) ou si le NUL est hors de leur domaine (journal : un message C ne peut pas en contenir).
#[must_use]
pub fn jusqu_au_nul(s: &[u8]) -> &[u8] {
    match s.iter().position(|&b| b == 0) {
        Some(n) => s.get(..n).unwrap_or(s),
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::jusqu_au_nul;

    #[test]
    fn la_coupe_au_nul_est_celle_du_c() {
        assert_eq!(jusqu_au_nul(b"abc"), b"abc");
        assert_eq!(jusqu_au_nul(b"ab\0cd"), b"ab");
        assert_eq!(jusqu_au_nul(b"\0ab"), b"");
        assert_eq!(jusqu_au_nul(b""), b"");
    }
}
