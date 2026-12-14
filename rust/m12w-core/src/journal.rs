//! Les lignes écrites pour cupsd sur stderr, au format des filtres CUPS (filter(7)) : `ERROR: `, `WARNING: `, `INFO: `,
//! `DEBUG: `, `STATE: `, `PAGE: n copies`. Miroir de `src/log.c`, octet pour octet.
//!
//! Une valeur venue du travail (titre, option) ne doit jamais glisser un retour à la ligne qui fabriquerait une fausse
//! ligne de journal : tout octet de contrôle (inférieur à 0x20, ou 0x7f) est remplacé par `?`. Les octets 0x80 et plus
//! passent tels quels : **le C ne valide PAS l'UTF-8** (il opère sur des octets), et le Rust non plus ; un message qui
//! porte de l'UTF-8 invalide sort donc invalide, comme avec le C.
//!
//! Ce module est PUR : il fabrique les octets d'une ligne, il ne les écrit pas ([`ecrire_ligne`] fait l'écriture, en un
//! seul `write_all` : deux messages de deux processus ne s'entrelacent pas au milieu d'une ligne).
//!
//! Différence assumée avec le C : un message C est une chaîne, il ne peut pas contenir de NUL. Un message Rust le peut ; le
//! NUL est un contrôle comme les autres et devient `?` (le C n'a pas de cas équivalent). Le différentiel ne tire donc jamais
//! de NUL dans un message ; [`crate::jusqu_au_nul`] donne la coupe du C à qui voudrait la reproduire.

use std::io::{self, Write};

/// Longueur maximale du texte d'un message, en octets : le tampon du C fait 1024 octets, NUL compris.
pub const MESSAGE_MAX: usize = 1023;

/// Longueur maximale d'une raison d'état (sans le suffixe `-error`) : `M12W_REASON_MAX` de `src/log.h`.
pub const RAISON_MAX: usize = 47;

/// Le niveau d'un message de journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Niveau {
    /// `ERROR: `
    Erreur,
    /// `WARNING: `
    Avertissement,
    /// `INFO: ` : cupsd le range dans `printer-state-message`.
    Info,
    /// `DEBUG: ` : cupsd l'écrit au journal en niveau debug et ne le range JAMAIS dans `printer-state-message`.
    Debug,
}

impl Niveau {
    /// Le préfixe, espace comprise.
    #[must_use]
    pub const fn prefixe(self) -> &'static [u8] {
        match self {
            Self::Erreur => b"ERROR: ",
            Self::Avertissement => b"WARNING: ",
            Self::Info => b"INFO: ",
            Self::Debug => b"DEBUG: ",
        }
    }
}

/// Le texte d'un message tel que le C l'écrit : tronqué à [`MESSAGE_MAX`] octets (au niveau de l'octet, comme `vsnprintf`,
/// donc possiblement au milieu d'un caractère UTF-8), chaque contrôle remplacé par `?`.
#[must_use]
pub fn assainir(message: &[u8]) -> Vec<u8> {
    message
        .iter()
        .take(MESSAGE_MAX)
        .map(|&b| if b < 0x20 || b == 0x7f { b'?' } else { b })
        .collect()
}

/// La ligne complète (préfixe, texte assaini, `\n`) d'un message de ce niveau.
#[must_use]
pub fn ligne(niveau: Niveau, message: &[u8]) -> Vec<u8> {
    assembler(niveau.prefixe(), message)
}

/// `prefixe` + texte assaini + `\n` : la forme unique de toute ligne que `log.c` compose (`emit`).
fn assembler(prefixe: &[u8], message: &[u8]) -> Vec<u8> {
    let texte = assainir(message);
    let mut ligne = Vec::with_capacity(prefixe.len().saturating_add(texte.len()).saturating_add(1));
    ligne.extend_from_slice(prefixe);
    ligne.extend_from_slice(&texte);
    ligne.push(b'\n');
    ligne
}

/// `INFO:` seul : remet à vide le message d'état de la file (`printer-state-message`), comme le fait le filtre HP avant
/// chaque notification. Attention : le préfixe C est `INFO:` SANS espace (`emitf("INFO:", "%s", "")`), la ligne est donc
/// `INFO:\n` et non `INFO: \n`.
#[must_use]
pub fn ligne_info_vide() -> Vec<u8> {
    assembler(b"INFO:", b"")
}

/// `PAGE: <numéro> <copies>` : comptage des pages pour cupsd.
#[must_use]
pub fn ligne_page(numero: u32, copies: u32) -> Vec<u8> {
    format!("PAGE: {numero} {copies}\n").into_bytes()
}

/// Une raison d'état n'a le droit que de ressembler à `media-needed` : c'est ce qui rend impossible d'y glisser une espace
/// (une seconde raison sur la même ligne), un retour à la ligne ou un signe (`+-x`). Vide, commençant par `-`, plus longue
/// que [`RAISON_MAX`] ou contenant un caractère hors `[a-z-]` : refusée.
#[must_use]
pub fn raison_valide(raison: &[u8]) -> bool {
    match raison.first() {
        None | Some(b'-') => return false,
        Some(_) => {}
    }
    raison.len() <= RAISON_MAX && raison.iter().all(|&b| b.is_ascii_lowercase() || b == b'-')
}

/// `STATE: +<raison>-error`, ou `None` (rien ne doit être écrit) si la raison est refusée.
#[must_use]
pub fn ligne_etat_pose(raison: &[u8]) -> Option<Vec<u8>> {
    ligne_etat(b'+', raison)
}

/// `STATE: -<raison>-error`, ou `None` si la raison est refusée.
#[must_use]
pub fn ligne_etat_retire(raison: &[u8]) -> Option<Vec<u8>> {
    ligne_etat(b'-', raison)
}

fn ligne_etat(signe: u8, raison: &[u8]) -> Option<Vec<u8>> {
    if !raison_valide(raison) {
        return None;
    }
    let mut message = Vec::with_capacity(raison.len().saturating_add(7));
    message.push(signe);
    message.extend_from_slice(raison);
    message.extend_from_slice(b"-error");
    Some(assembler(b"STATE: ", &message))
}

/// Écrit une ligne en UN SEUL `write_all` : sur un flux non tamponné comme stderr, c'est un seul appel système pour une
/// ligne qui tient dans le tube, donc pas d'entrelacement avec les lignes d'un autre processus.
///
/// # Errors
/// L'erreur d'écriture du flux.
pub fn ecrire_ligne<W: Write>(sortie: &mut W, ligne: &[u8]) -> io::Result<()> {
    sortie.write_all(ligne)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_quatre_niveaux_ont_leur_prefixe() {
        assert_eq!(ligne(Niveau::Erreur, b"x"), b"ERROR: x\n");
        assert_eq!(ligne(Niveau::Avertissement, b"x"), b"WARNING: x\n");
        assert_eq!(ligne(Niveau::Info, b"x"), b"INFO: x\n");
        assert_eq!(ligne(Niveau::Debug, b"x"), b"DEBUG: x\n");
    }

    #[test]
    fn les_controles_deviennent_des_points_d_interrogation() {
        assert_eq!(assainir(b"a\r\nb\x1b[0m\x7f\t"), b"a??b?[0m??");
        assert_eq!(assainir(b"a\0b"), b"a?b");
    }

    #[test]
    fn les_octets_hauts_passent_sans_validation_utf8() {
        let invalide = [b'a', 0xC3, b'b', 0xFF, 0x80];
        assert_eq!(assainir(&invalide), invalide);
        assert_eq!(assainir("é".as_bytes()), "é".as_bytes());
    }

    #[test]
    fn un_message_long_est_coupe_a_1023_octets() {
        let long = vec![b'x'; 5000];
        assert_eq!(assainir(&long).len(), MESSAGE_MAX);
        let exact = vec![b'y'; MESSAGE_MAX];
        assert_eq!(assainir(&exact).len(), MESSAGE_MAX);
        assert_eq!(
            ligne(Niveau::Avertissement, &long).len(),
            9 + MESSAGE_MAX + 1
        );
    }

    #[test]
    fn la_coupe_se_fait_a_l_octet_meme_au_milieu_d_un_caractere() {
        let mut texte = vec![b'a'; MESSAGE_MAX - 1];
        texte.extend_from_slice("é".as_bytes()); // le premier octet d'« é » est le 1023e, le second est coupé
        let sortie = assainir(&texte);
        assert_eq!(sortie.len(), MESSAGE_MAX);
        assert_eq!(sortie.last(), Some(&0xC3));
    }

    #[test]
    fn info_vide_n_a_pas_d_espace() {
        assert_eq!(ligne_info_vide(), b"INFO:\n");
    }

    #[test]
    fn la_ligne_de_page_est_celle_de_cups() {
        assert_eq!(ligne_page(3, 2), b"PAGE: 3 2\n");
        assert_eq!(ligne_page(u32::MAX, 0), b"PAGE: 4294967295 0\n");
    }

    #[test]
    fn une_raison_ne_ressemble_qu_a_media_needed() {
        for bonne in ["media-needed", "a", "connecting-to-device", "a-"] {
            assert!(raison_valide(bonne.as_bytes()), "{bonne}");
        }
        for mauvaise in ["", "-x", "a b", "A", "a\n", "a_b", "a1", "é", "a+"] {
            assert!(!raison_valide(mauvaise.as_bytes()), "{mauvaise:?}");
        }
        assert!(raison_valide(&[b'a'; RAISON_MAX]));
        assert!(!raison_valide(&[b'a'; RAISON_MAX + 1]));
    }

    #[test]
    fn les_lignes_d_etat_posent_ou_retirent() {
        assert_eq!(
            ligne_etat_pose(b"media-needed").as_deref(),
            Some(&b"STATE: +media-needed-error\n"[..])
        );
        assert_eq!(
            ligne_etat_retire(b"media-needed").as_deref(),
            Some(&b"STATE: -media-needed-error\n"[..])
        );
        assert_eq!(ligne_etat_pose(b"Pas Valide"), None);
        assert_eq!(ligne_etat_retire(b""), None);
    }

    #[test]
    fn ecrire_ligne_ecrit_la_ligne_telle_quelle() -> io::Result<()> {
        let mut tampon = Vec::new();
        ecrire_ligne(&mut tampon, &ligne(Niveau::Info, b"bonjour"))?;
        assert_eq!(tampon, b"INFO: bonjour\n");
        Ok(())
    }
}
