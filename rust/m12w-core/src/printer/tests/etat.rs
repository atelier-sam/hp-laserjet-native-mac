//! L'état et son affichage : le bruit, les bords de l'horloge et du différé, le tableau des raisons plein, et ce que le Rust prouve en plus
//! (la borne du texte d'attente, le jeton d'exécution au maximum). Port de `noise`, `clock_and_pending_edges`,
//! `table_full_through_events` de `tests/unit/test_printer.c`.

use super::*;
use crate::states::{self, Classe};
use crate::ustatus::{CODE_MAX, EnLigne, JETON_MAX, jeton_valide};

/// Un générateur congruentiel : le bruit est rejouable, sans dépendance.
struct Alea(u32);

impl Alea {
    fn suivant(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 8
    }
}

const CODES: [u32; 21] = [
    10001, 10023, 10209, 41102, 41104, 41002, 40021, 40120, 40600, 42000, 42005, 50003, 40060,
    41300, 40099, 12345, 0, 99999, 41100, 41199, 42001,
];

const DECHETS: [&[u8]; 6] = [
    b"@PJL USTATUS JOB\r\nSTART\r\n\x0c",
    b"@PJL USTATUS PAGE\r\nPAGES=4\r\n\x0c",
    b"\x0c\x0c\x0c",
    b"\r\n\r\n",
    b"@PJL INFO PAGECOUNT\r\n427\r\n\x0c",
    b"CODE=41102\r\nONLINE=FALSE\r\n\x0c",
];

/// 60 000 trames au hasard (codes connus et inconnus, avec et sans ONLINE, des octets de déchet), découpées en morceaux de 1 à 17
/// octets, le temps qui passe : la sortie reste une suite de lignes que cupsd sait lire, sous le plafond, et chaque `INFO:` est un texte
/// constant de la table.
#[test]
fn le_bruit_ne_casse_rien() {
    let en_lignes = [Some("TRUE"), Some("FALSE"), None];
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    let mut alea = Alea(1);
    for _ in 0..60_000_u32 {
        let r = alea.suivant();
        let trame: Vec<u8> = if r.is_multiple_of(7) {
            DECHETS
                .get(usize::try_from((r >> 8) % 6).unwrap_or(0))
                .copied()
                .unwrap_or_default()
                .to_vec()
        } else if r % 7 == 1 {
            (0..40)
                .map(|_| u8::try_from(alea.suivant() % 255 + 1).unwrap_or(1))
                .collect()
        } else {
            let code = CODES
                .get(usize::try_from((r >> 8) % 21).unwrap_or(0))
                .copied()
                .unwrap_or(0);
            let en_ligne = en_lignes
                .get(usize::try_from((r >> 20) % 3).unwrap_or(0))
                .copied()
                .flatten();
            trame_dev(code, en_ligne).into_bytes()
        };
        let mut reste: &[u8] = &trame;
        while !reste.is_empty() {
            let piece = usize::try_from(1 + alea.suivant() % 17)
                .unwrap_or(1)
                .min(reste.len());
            let (tete, suite) = reste.split_at(piece);
            imp.alimenter(tete);
            reste = suite;
        }
        monde.avance(u64::from(alea.suivant() % 900));
        if alea.suivant().is_multiple_of(5) {
            imp.tick();
        }
    }
    imp.terminer();
    let out = sortie(&mut imp);
    assert!(out.len() < 256 * 1024);
    assert!(lignes_etat_equilibrees(&out, true));
    assert!(imp.observer().lignes <= LIGNES_MAX);
    assert!(
        lignes_commencant_par(&out, "STATE:") + lignes_commencant_par(&out, "INFO:")
            <= usize::try_from(LIGNES_MAX).unwrap_or(0) + 2
    );
    assert_eq!(
        nombre_de_lignes(&out),
        lignes_commencant_par(&out, "STATE: ")
            + lignes_commencant_par(&out, "INFO:")
            + lignes_commencant_par(&out, "DEBUG: ")
    );

    // chaque message INFO: est un texte constant de la table, pour un des codes joués, avec ou sans « (code N) »
    let attendus: Vec<String> = CODES
        .iter()
        .flat_map(|&code| {
            [EnLigne::Vrai, EnLigne::Faux, EnLigne::Inconnu]
                .into_iter()
                .filter_map(move |en_ligne| {
                    let e = states::consulter(code, en_ligne, Langue::En);
                    let texte = e.texte?;
                    e.raison?;
                    Some(if e.connu {
                        texte.to_owned()
                    } else {
                        format!("{texte} (code {})", e.code)
                    })
                })
        })
        .collect();
    for ligne in out.lines() {
        if let Some(texte) = ligne.strip_prefix("INFO: ") {
            assert!(
                attendus.iter().any(|a| a == texte),
                "INFO: inattendu : {texte}"
            );
        }
    }
}

/// `poser()` est une écriture comme une autre pour l'anti-rebond ; retirer à la main la raison AFFICHÉE fait que le même état annoncé de
/// nouveau la REPOSE ; un changement différé que NOTRE écriture directe a dépassé est oublié, pas écrit plus tard à contretemps.
///
/// L'horloge par défaut (la monotone de `emit.c`) est celle du processus : elle se teste avec `m12w-sys` (P3.5b).
#[test]
fn les_bords_de_l_horloge_et_du_differe() {
    // pose() est une écriture comme une autre : un état qui la suit de près est DIFFÉRÉ
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    assert_eq!(imp.poser(b"aa"), Pose::Posee);
    monde.now.set(1100);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(sortie(&mut imp), "STATE: +aa-error\n");
    assert_eq!(imp.observer().stats.differes, 1);
    monde.now.set(1500);
    imp.tick();
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: +media-needed-error\nINFO: {EN_41102}\n")
    );

    // retirer à la main la raison AFFICHÉE : le même état annoncé de nouveau la REPOSE (`montre` ne la décrit plus)
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    imp.retirer(b"media-needed");
    monde.now.set(2000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nSTATE: -media-needed-error\nINFO:\nSTATE: +media-needed-error\nINFO: {EN_41102}\n"
        )
    );
    assert_eq!(imp.observer().posees.len(), 1);

    // un changement différé que NOTRE écriture directe a dépassé est oublié : A à 1000, B différé à 1200, puis C arrive quand le délai
    // vient de s'écouler pendant le traitement même (l'horloge avance de 100 à chaque lecture) : C s'écrit, B ne revient jamais
    let monde = Monde::new(1000);
    let pas = Cell::new(0);
    let mut imp = Imprimante::nouvelle(
        durees_avec_rebond(500),
        Langue::En,
        HorlogePas {
            monde: &monde,
            pas: &pas,
        },
        Vec::new(),
    );
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(1200);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    assert!(imp.observer().en_attente.is_some());
    monde.now.set(1450);
    pas.set(100);
    feed_dev(&mut imp, 42000, Some("FALSE"));
    pas.set(0);
    monde.now.set(9000);
    imp.tick();
    imp.tick();
    let got = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&got, "STATE: +cover-open"), 0);
    assert_eq!(lignes_commencant_par(&got, "STATE: +media-jam-error"), 1);
    assert_eq!(lignes_commencant_par(&got, "STATE: "), 3); // +media-needed, -media-needed, +media-jam
    assert!(imp.observer().en_attente.is_none());
}

/// Pose les raisons données à la main : chacune écrit sa ligne `STATE: +`.
fn pose_en_silence(imp: &mut Imp<'_>, noms: &[&str]) {
    for nom in noms {
        assert_eq!(imp.poser(nom.as_bytes()), Pose::Posee, "{nom}");
    }
    assert_eq!(lignes_commencant_par(&sortie(imp), "STATE: +"), noms.len());
}

#[test]
fn le_tableau_des_raisons_plein_vu_par_les_evenements() {
    // 7 posées à la main + 1 par un état : le tableau est plein ; un AUTRE état remplace celui-là, sa place est libérée avant
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    pose_en_silence(&mut imp, &["aa", "bb", "cc", "dd", "ee", "ff", "gg"]);
    monde.now.set(1000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(imp.observer().posees.len(), 8);
    monde.now.set(2000);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nSTATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"
        )
    );
    assert_eq!(imp.observer().posees.len(), 8);
    assert_eq!(imp.observer().stats.refuses, 0);

    // tableau plein de huit raisons à la main dont celle de l'état : l'état n'a pas besoin d'une place de plus, son texte s'affiche et
    // aucune ligne STATE: n'est écrite (la raison l'est déjà)
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    pose_en_silence(
        &mut imp,
        &["cover-open", "aa", "bb", "cc", "dd", "ee", "ff", "gg"],
    );
    monde.now.set(1000);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "INFO: The printer cover is open: close it.\n"
    );
    assert_eq!(imp.observer().posees.len(), 8);
    assert_eq!(imp.observer().stats.refuses, 0);

    // tableau plein de huit raisons à la main, état d'une neuvième : REFUSÉ en entier (ni STATE: ni INFO:), une ligne DEBUG, rien ne
    // déborde ; une place libérée, le même état s'affiche à l'annonce suivante
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    pose_en_silence(&mut imp, &["aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh"]);
    monde.now.set(1000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.now.set(2000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        "DEBUG: raison d'état refusée : trop de raisons posées à la fois\n"
    );
    assert_eq!(imp.observer().stats.refuses, 2);
    assert_eq!(imp.observer().posees.len(), 8);
    assert!(!imp.observer().montre.actif);
    imp.retirer(b"aa");
    monde.now.set(3000);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(
        sortie(&mut imp),
        format!("STATE: -aa-error\nSTATE: +media-needed-error\nINFO: {EN_41102}\n")
    );
    assert_eq!(imp.observer().posees.len(), 8);
    imp.terminer();
    let got = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&got, "STATE: -"), 8);
    assert_eq!(lignes_commencant_par(&got, "INFO:"), 1);
    assert!(imp.observer().posees.is_empty());
}

// ------------------------------------------------------------------------------------- ce que le Rust prouve en plus du C

/// Le C copie le texte d'attente dans un `char[192]` ; le Rust a un `String`. La coupe n'existe donc plus, mais la borne du C reste une
/// promesse du contrat (la ligne `INFO:` du journal porte ce texte), et ce test la prouve pour TOUT code que l'analyseur laisse passer
/// (0 à 99 999), dans les deux langues, avec et sans « (code N) ».
#[test]
fn le_texte_d_attente_tient_toujours_sous_la_borne() {
    let mut plus_long = 0_usize;
    for langue in [Langue::En, Langue::Fr] {
        for en_ligne in [EnLigne::Inconnu, EnLigne::Faux, EnLigne::Vrai] {
            for code in 0..=CODE_MAX {
                let e = states::consulter(code, en_ligne, langue);
                if e.raison.is_none() {
                    continue;
                }
                let texte = e.texte.unwrap_or("");
                let n = if e.connu {
                    texte.len()
                } else {
                    format!("{texte} (code {})", e.code).len()
                };
                plus_long = plus_long.max(n);
            }
        }
    }
    assert!(
        plus_long < TEXTE_MAX,
        "le texte le plus long fait {plus_long} octets, la borne du C est {TEXTE_MAX}"
    );
    // et la table elle-même, sans la règle de famille : chaque texte + le plus long « (code 99999) »
    for e in states::table() {
        for texte in [e.texte_fr, e.texte_en] {
            assert!(texte.len() + " (code 99999)".len() < TEXTE_MAX, "{texte}");
        }
    }
}

/// Le jeton d'exécution au maximum de chaque champ : 34 octets, toujours valide, donc `armer` ne peut pas échouer en silence.
#[test]
fn le_jeton_d_execution_est_toujours_valide() {
    let pire = jeton_d_execution(u32::MAX, u64::MAX, u32::MAX);
    assert_eq!(pire, "ffffffff-ffffffffffffffff-ffffffff");
    assert_eq!(pire.len(), 34);
    assert!(pire.len() <= JETON_MAX);
    assert!(jeton_valide(pire.as_bytes()));
    let petit = jeton_d_execution(0, 0, 0);
    assert_eq!(petit, "0-0-0");
    assert!(jeton_valide(petit.as_bytes()));
    // le même triplet donne le même jeton, un compteur de plus en donne un autre
    assert_eq!(jeton_d_execution(7, 9, 1), jeton_d_execution(7, 9, 1));
    assert_ne!(jeton_d_execution(7, 9, 1), jeton_d_execution(7, 9, 2));
    // et `armer` pose bien ce jeton, que `jeton()` rend tel quel
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    assert_eq!(imp.jeton(), None);
    imp.armer(u32::MAX, u64::MAX, u32::MAX);
    assert_eq!(imp.jeton(), Some(pire.as_bytes()));
}

/// La classe d'un état vient de la table : une famille entière (50xxx, 40xxx) est fatale, 41xxx récupérable : les attentes en dépendent.
#[test]
fn les_classes_qui_pilotent_les_attentes() {
    let monde = Monde::new(0);
    for (code, attendue) in [
        (10001_u32, Classe::Info),
        (41102, Classe::Recuperable),
        (50003, Classe::Fatale),
        (40999, Classe::Fatale),
    ] {
        let mut imp = mk(&monde, Langue::En);
        let ligne = if code == 10001 { "TRUE" } else { "FALSE" };
        feed_dev(&mut imp, code, Some(ligne));
        assert_eq!(imp.observer().att_classe, attendue, "{code}");
        assert_eq!(imp.fatale(), attendue == Classe::Fatale, "{code}");
    }
}

/// Un tour d'attente reste dans `1..=PAS_MS`, quelle que soit la durée restante. Ce test a trouvé un défaut de rustc 1.99.1 : la forme
/// `if reste > PAS_MS { PAS_MS } else { u32::try_from(reste.max(1)).unwrap_or(PAS_MS) }` rendait `reste` une fois optimisée (voir `pas`).
/// Il est joué à l'`opt-level` de la bibliothèque (3, voir `rust/Cargo.toml`), pas à celui du débogage.
#[test]
fn un_tour_d_attente_est_borne() {
    for (reste, attendu) in [
        (0_u64, 1_u32),
        (1, 1),
        (2, 2),
        (199, 199),
        (200, 200),
        (201, 200),
        (5000, 200),
        (600_000, 200),
        (u64::from(u32::MAX), 200),
        (u64::from(u32::MAX) + 1, 200),
        (u64::MAX, 200),
    ] {
        assert_eq!(pas(std::hint::black_box(reste)), attendu, "reste = {reste}");
    }
}
