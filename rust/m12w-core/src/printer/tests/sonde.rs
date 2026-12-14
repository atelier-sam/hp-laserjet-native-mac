//! Les jetons, la capture réelle de l'écho, la sonde et l'attente d'une intervention avant le premier octet de travail. Port de `tokens`,
//! `echo_real_capture`, `probe_*`, `attention_*` et `probe_then_attention` de `tests/unit/test_printer.c`.
//!
//! La pompe C rend un entier ET peut nourrir l'imprimante dans le même appel ; la pompe Rust REND les octets (D19) et ne peut annoncer
//! que l'un ou l'autre par tour. Le cas « une seule lecture livre la réponse et annonce la fermeture » du C n'existe donc plus : il
//! devient « des octets, puis la fermeture au tour suivant », et la sonde relit la réponse avant de conclure (`la_sonde_fermee_...`).

use super::*;
use crate::ustatus::JETON_MAX;

/// Une sonde jouée sur la pompe donnée : le résultat et le temps qu'elle a pris.
fn sonder(imp: &mut Imp<'_>, monde: &Monde, pompe: &mut impl Pompe) -> (Sonde, u64) {
    let t0 = monde.now.get();
    let r = imp.sonder(pompe, &mut ArretDe(monde));
    (r, depuis(monde, t0))
}

fn attendre(imp: &mut Imp<'_>, monde: &Monde, pompe: &mut impl Pompe) -> (Attente, u64) {
    let t0 = monde.now.get();
    let r = imp.attendre_intervention(pompe, &mut ArretDe(monde));
    (r, depuis(monde, t0))
}

// ------------------------------------------------------------------------------------------------------------------------ jetons

#[test]
fn les_jetons() {
    let monde = Monde::new(0);
    let mut imp = mk(&monde, Langue::En);
    assert_eq!(imp.observer().preuve, PREUVE_PAR_DEFAUT);
    assert_eq!(imp.observer().preuve, Preuve::Echo);
    assert_eq!(imp.jeton(), None); // rien d'armé : aucune ligne d'écho à écrire

    // le jeton généré : [0-9a-f-], 1 à 40 octets, différent à chaque armement, et il commence par le pid
    let mut vus: Vec<Vec<u8>> = Vec::new();
    for compteur in 0..8_u32 {
        imp.armer(0x1a2b, 123_456_789 + u64::from(compteur), compteur);
        let t = imp.jeton().map(<[u8]>::to_vec).unwrap_or_default();
        assert!(!t.is_empty() && t.len() <= JETON_MAX);
        assert!(
            t.iter()
                .all(|&c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c) || c == b'-')
        );
        assert!(t.starts_with(b"1a2b-"));
        assert!(!vus.contains(&t));
        vus.push(t);
        assert!(!imp.observer().echo_vu);
    }

    // la preuve par trame : aucun jeton, rien d'armé
    let mut q = mk_avec(&monde, durees_avec_rebond(500), Langue::En, Preuve::Trame);
    q.armer(0x1a2b, 1, 2);
    assert_eq!(q.jeton(), None);
    assert_eq!(q.observer().jeton, None);
    // ... et même un jeton posé à la main ne ressort pas : c'est `jeton()` qui dit à l'émetteur s'il y a une ligne d'écho à écrire, et en
    // mode trame il n'y en a aucune
    assert_eq!(q.imposer_jeton(b"ab-1"), Ok(()));
    assert_eq!(q.jeton(), None);

    // imposer_jeton : la forme exacte, rien d'autre
    let mut imp = mk(&monde, Langue::En);
    let quarante = vec![b'a'; JETON_MAX];
    assert_eq!(imp.imposer_jeton(&quarante), Ok(()));
    let quarante_et_un = vec![b'a'; JETON_MAX + 1];
    assert_eq!(imp.imposer_jeton(&quarante_et_un), Err(JetonRefuse));
    assert_eq!(imp.jeton().map(<[u8]>::len), Some(JETON_MAX)); // un refus laisse l'ancien jeton
    for mauvais in [
        &b""[..],
        b"a b",
        b"a\r\nb",
        b"a\"b",
        "é".as_bytes(),
        b"a;b",
        b"a.b",
        b"a/b",
        b"@PJL",
        b"a\tb",
        b"a\0b", // le C s'arrête au NUL et accepterait « a » : le Rust refuse (jeton hors de l'alphabet), hors de la plage du différentiel
    ] {
        assert_eq!(imp.imposer_jeton(mauvais), Err(JetonRefuse), "{mauvais:?}");
    }
    for bon in [&b"Abc_9-Z"[..], b"m12w-jeton-0001", b"x"] {
        assert_eq!(imp.imposer_jeton(bon), Ok(()));
    }

    // un nouveau jeton oublie la réponse déjà vue
    feed_str(&mut imp, "@PJL ECHO x\r\n\x0c");
    assert!(imp.observer().echo_vu);
    assert_eq!(imp.imposer_jeton(b"y"), Ok(()));
    assert!(!imp.observer().echo_vu);
}

/// La capture RÉELLE : l'écho de « m12w-jeton-0001 » précédé d'un PAGECOUNT périmé, d'un bloc et un octet à la fois.
#[test]
fn la_capture_reelle_de_l_echo() -> Result<(), String> {
    let cap = fixture("echo-jeton-avec-pagecount-perime.bin")?;
    assert_eq!(cap.len(), 55);
    for mode in 0..3 {
        let monde = Monde::new(1000);
        let mut imp = mk(&monde, Langue::En);
        assert_eq!(imp.imposer_jeton(b"m12w-jeton-0001"), Ok(()));
        if mode == 0 {
            imp.alimenter(&cap);
        } else {
            for octet in &cap {
                imp.alimenter(std::slice::from_ref(octet));
            }
        }
        assert_eq!(sortie(&mut imp), "", "l'écho ne dit rien d'un état");
        let o = imp.observer();
        assert!(o.echo_vu);
        assert_eq!(o.echo_autre, 0);
        assert!(!o.trame_vue, "l'écho n'est pas une trame d'état");
        assert_eq!(o.att_classe, Classe::Info);
    }
    // un autre jeton : la même capture est une réponse périmée
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    assert_eq!(imp.imposer_jeton(b"m12w-jeton-0002"), Ok(()));
    imp.alimenter(&cap);
    assert!(!imp.observer().echo_vu);
    assert_eq!(imp.observer().echo_autre, 1);
    // aucun jeton armé : rien ne passe pour une réponse
    let mut imp = mk(&monde, Langue::En);
    imp.alimenter(&cap);
    assert!(!imp.observer().echo_vu);
    assert_eq!(imp.observer().echo_autre, 1);
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------------------- sonde

#[test]
fn la_sonde_repond() {
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(80, ECHO_NOTRE.as_bytes())]);
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Sonde::Repond);
    assert_eq!(duree, 80);
    assert_eq!(sortie(&mut imp), "", "une réponse rapide ne dit rien");
    assert_eq!(pompe.mauvais_delais, 0);
    assert!(imp.observer().echo_vu);

    // la réponse est arrivée PENDANT l'écriture du préambule, avant que la sonde ne commence : aucune attente
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_str(&mut imp, ECHO_NOTRE);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(sortie(&mut imp), "");
    assert_eq!(pompe.appels, 0);

    // la réponse arrive lentement, après le message « ne répond pas encore » : il est effacé
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(7000, ECHO_NOTRE.as_bytes())]);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(
        sortie(&mut imp),
        format!("{LIGNE_DOUCE}INFO:\n"),
        "lente : INFO puis effacé"
    );
    assert!(!imp.observer().info_posee);
    assert!(!imp.observer().sonde_info);

    // à 4999 ms : pas encore de message
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(4999, ECHO_NOTRE.as_bytes())]);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(sortie(&mut imp), "", "juste avant le seuil doux");
}

/// Une sonde muette, datée : le message doux à 5000 ms exactement (pas avant, pas plus tard), l'ERROR à 45 000 ms, par pas bornés.
#[test]
fn la_sonde_muette_dit_son_message_doux_puis_son_erreur() {
    let monde = Monde::new(1_000_000);
    let mut imp = Imprimante::nouvelle(
        durees_avec_rebond(500),
        Langue::En,
        HorlogeDe(&monde),
        JournalDate {
            monde: &monde,
            lignes: Vec::new(),
        },
    );
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    let t0 = monde.now.get();
    let mut pompe = PompeDe::new(&monde);
    let r = imp.sonder(&mut pompe, &mut ArretDe(&monde));
    assert_eq!(r, Sonde::Silence);
    assert_eq!(depuis(&monde, t0), 45_000);
    assert_eq!(
        imp.journal().lignes,
        vec![
            (t0 + 5_000, LIGNE_DOUCE.to_owned()), // rien n'est écrit avant 5000 ms, le doux l'est à 5000 ms pile
            (t0 + 45_000, LIGNE_DURE.to_owned()),
        ],
        "muette : un INFO doux puis une ERROR"
    );
    assert_eq!(pompe.mauvais_delais, 0);
    assert!(pompe.appels >= 45_000 / u64::from(PAS_MS)); // par pas bornés, pas d'un seul bloc de 45 s
    assert!(imp.observer().sonde_info);
    imp.terminer();
    // finish efface le message doux ; l'ERROR n'est pas un message d'état : rien d'autre à retirer
    assert_eq!(
        imp.journal().lignes.last().map(|l| l.1.as_str()),
        Some("INFO:\n")
    );
    assert_eq!(imp.journal().lignes.len(), 3);
    assert!(!imp.observer().info_posee);
}

#[test]
fn la_sonde_muette_et_ses_durees() {
    // le plafond de lignes retient le message doux comme tout le reste (jamais l'ERROR : elle dit pourquoi on sort)
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    imp.c.lignes = LIGNES_MAX;
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let out = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&out, "INFO:"), 0);
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
    assert!(!imp.observer().info_posee);
    assert!(!imp.observer().sonde_info);

    // les durées sont celles du réglage, pas des constantes de la sonde
    let durees = durees_avec_rebond(500)
        .avec(Delai::SondeDouce, Duree::depuis_ms(300))
        .avec(Delai::Sonde, Duree::depuis_ms(1000));
    let monde = Monde::new(5000);
    let mut imp = mk_avec(&monde, durees, Langue::En, Preuve::Echo);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    assert_eq!(monde.now.get(), 6000);
    assert_eq!(
        sortie(&mut imp),
        concat!(
            "INFO: l'imprimante ne répond pas encore : attente de sa réponse (au plus 1 s)\n",
            "ERROR: l'imprimante ne répond pas (aucune réponse en 1 s) : vérifiez qu'elle est allumée et reliée à ce Mac, ",
            "éteignez-la puis rallumez-la, puis relancez l'impression\n"
        )
    );

    // seuil doux >= seuil dur : l'erreur seule, pas de message doux qui précède de zéro seconde
    let durees = durees_avec_rebond(500)
        .avec(Delai::SondeDouce, Duree::depuis_ms(2000))
        .avec(Delai::Sonde, Duree::depuis_ms(1000));
    let monde = Monde::new(5000);
    let mut imp = mk_avec(&monde, durees, Langue::En, Preuve::Echo);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let out = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&out, "INFO:"), 0);
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);

    // le plancher : 50 ms partout
    let plancher = Duree::depuis_ms(crate::durees::PLANCHER.ms());
    let durees = durees_avec_rebond(500)
        .avec(Delai::SondeDouce, plancher)
        .avec(Delai::Sonde, plancher);
    let monde = Monde::new(0);
    let mut imp = mk_avec(&monde, durees, Langue::En, Preuve::Echo);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    assert_eq!(monde.now.get(), u64::from(plancher.ms()));
    assert_eq!(pompe.mauvais_delais, 0);
}

/// Le message doux est REMPLACÉ par un INFO d'état (l'imprimante parle avant de répondre à l'écho) : la réponse à l'écho ne doit pas
/// effacer, en croyant retirer son message doux, le texte d'état qui a pris sa place.
#[test]
fn le_message_doux_remplace_par_un_etat() {
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    let trame = trame_dev(41102, Some("FALSE"));
    let mut pompe = PompeDe::avec(
        &monde,
        &[(6000, trame.as_bytes()), (8000, ECHO_NOTRE.as_bytes())],
    );
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    let out = sortie(&mut imp);
    assert!(out.starts_with(LIGNE_DOUCE));
    assert_eq!(lignes_commencant_par(&out, "STATE: +media-needed"), 1);
    assert_eq!(lignes_commencant_par(&out, "INFO:"), 2); // le doux, puis le texte d'état : aucun INFO: vide à la réponse
    assert!(!out.contains("INFO:\n"));
    assert!(!imp.observer().sonde_info);
    assert!(imp.observer().info_posee);
    imp.terminer();
    let out = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&out, "STATE: -media-needed"), 1);
    assert!(out.contains("INFO:\n")); // terminer retire le texte d'état : c'est lui qui efface, une seule fois
}

/// Trouvé par le fuzz du printer (graine 1, cas 32444). Quand le plafond de lignes refuse l'effacement du message doux, le message RESTE
/// affiché : le drapeau « c'est notre message doux » doit donc rester levé, et le retrait final, lui, passe le plafond et l'efface.
#[test]
fn le_message_doux_retenu_par_le_plafond_reste_a_nous() {
    // (a) la réponse arrive lente, mais il ne reste qu'une ligne sous le plafond : le doux la prend, l'effacement ne passe pas
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    imp.c.lignes = LIGNES_MAX - 1;
    let mut pompe = PompeDe::avec(&monde, &[(7000, ECHO_NOTRE.as_bytes())]);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    let out = sortie(&mut imp);
    assert_eq!(
        lignes_commencant_par(&out, "INFO: l'imprimante ne répond pas encore"),
        1
    );
    assert_eq!(lignes_commencant_par(&out, "INFO:\n"), 0); // l'effacement est retenu par le plafond
    assert_eq!(lignes_commencant_par(&out, "DEBUG: plafond"), 1); // ... et la ligne DEBUG le dit, une fois
    assert_eq!(imp.observer().lignes, LIGNES_MAX);
    assert!(imp.observer().info_posee); // le texte est toujours à l'écran
    assert!(imp.observer().sonde_info); // ... et c'est toujours notre message doux
    imp.terminer();
    assert!(
        sortie(&mut imp).contains("INFO:\n"),
        "le retrait final passe le plafond"
    );
    assert!(!imp.observer().info_posee);

    // (b) la forme trouvée par le fuzz : une première sonde muette laisse le message doux (et l'ERROR) ; la seconde sonde, qui trouve le
    // canal fermé, veut l'effacer et le plafond le retient (le drapeau n'est pas retombé pour autant)
    let mut imp = mk_probe(&monde);
    imp.c.lignes = LIGNES_MAX - 1;
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let out = sortie(&mut imp);
    assert_eq!(
        lignes_commencant_par(&out, "INFO: l'imprimante ne répond pas encore"),
        1
    );
    assert!(imp.observer().sonde_info);
    assert_eq!(sonder(&mut imp, &monde, &mut SansPompe).0, Sonde::Ferme);
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "INFO:\n"), 0);
    assert!(imp.observer().info_posee);
    assert!(imp.observer().sonde_info);

    // (c) sans plafond en cause, rien ne change : l'effacement passe et le drapeau retombe avec lui
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(7000, ECHO_NOTRE.as_bytes())]);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "INFO:\n"), 1);
    assert!(!imp.observer().info_posee);
    assert!(!imp.observer().sonde_info);
}

/// Le retrait public de la raison AFFICHÉE emporte aussi le texte qui l'accompagnait. Une raison qui n'est pas celle de l'affichage ne
/// touche pas au message. Sous le plafond, l'effacement est une ligne comme une autre : refusé, le texte reste et les drapeaux le disent
/// encore (`terminer` l'efface).
#[test]
fn le_retrait_efface_le_texte_de_la_raison_affichee() {
    // (a) l'état est affiché avec son texte ; le retrait écrit STATE: - puis INFO: vide, une fois, et c'est compté
    let monde = Monde::new(1000);
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let _ = sortie(&mut imp);
    assert!(imp.observer().info_posee);
    let lignes_a = imp.observer().lignes;
    imp.retirer(b"media-needed");
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nINFO:\n",
        "(a) retrait de la raison affichée"
    );
    assert!(!imp.observer().info_posee);
    assert!(!imp.observer().montre.actif);
    assert_eq!(imp.observer().lignes, lignes_a + 1);
    imp.retirer(b"media-needed"); // une seconde fois : plus rien à retirer, plus rien à écrire
    imp.terminer();
    assert_eq!(sortie(&mut imp), "", "(a) ni second retrait ni terminer");

    // (b) une AUTRE raison (posée par le banc) : le message de l'état affiché reste
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(imp.poser(b"aa"), Pose::Posee);
    let _ = sortie(&mut imp);
    imp.retirer(b"aa");
    assert_eq!(
        sortie(&mut imp),
        "STATE: -aa-error\n",
        "(b) une autre raison"
    );
    assert!(imp.observer().info_posee);
    assert!(imp.observer().montre.actif);

    // (c) le message « ne répond pas encore » est AFFICHÉ par-dessus l'état (sonde muette lancée après l'état) : le retrait l'efface
    // aussi, et le drapeau retombe avec lui
    let mut imp = mk_probe(&monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let _ = sortie(&mut imp);
    assert!(imp.observer().sonde_info);
    assert!(imp.observer().montre.actif);
    imp.retirer(b"media-needed");
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nINFO:\n",
        "(c) le message doux par-dessus l'état"
    );
    assert!(!imp.observer().info_posee);
    assert!(!imp.observer().sonde_info);

    // (d) à une ligne du plafond l'effacement passe (199 -> 200) ; au plafond, STATE: - passe (un retrait ne se refuse jamais) mais
    // l'effacement du texte est refusé : DEBUG une fois, le texte et ses drapeaux restent, terminer l'efface
    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let _ = sortie(&mut imp);
    imp.c.lignes = LIGNES_MAX - 1;
    imp.retirer(b"media-needed");
    assert_eq!(
        sortie(&mut imp),
        "STATE: -media-needed-error\nINFO:\n",
        "(d) une ligne sous le plafond"
    );
    assert_eq!(imp.observer().lignes, LIGNES_MAX);
    assert!(!imp.observer().info_posee);

    let mut imp = mk(&monde, Langue::En);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let _ = sortie(&mut imp);
    imp.c.lignes = LIGNES_MAX;
    imp.c.sonde_info = true; // le texte affiché est le message doux : le drapeau doit survivre au refus comme le texte
    imp.retirer(b"media-needed");
    let got = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&got, "STATE: -media-needed-error"), 1);
    assert_eq!(lignes_commencant_par(&got, "INFO:"), 0);
    assert_eq!(lignes_commencant_par(&got, "DEBUG: plafond"), 1);
    assert_eq!(imp.observer().lignes, LIGNES_MAX);
    assert!(imp.observer().info_posee);
    assert!(imp.observer().sonde_info);
    assert!(!imp.observer().montre.actif);
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        "INFO:\n",
        "(d) terminer efface ce que le plafond a retenu"
    );
    assert!(!imp.observer().info_posee);
}

#[test]
fn les_bords_de_l_echeance_dure() {
    for (arrivee, attendu) in [
        (44_999_u64, Sonde::Repond),
        (45_000, Sonde::Repond),
        (45_001, Sonde::Silence),
        (60_000, Sonde::Silence),
    ] {
        let monde = Monde::new(0);
        let mut imp = mk_probe(&monde);
        let mut pompe = PompeDe::avec(&monde, &[(arrivee, ECHO_NOTRE.as_bytes())]);
        let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
        let out = sortie(&mut imp);
        assert_eq!(r, attendu, "arrivée à {arrivee}");
        if attendu == Sonde::Silence {
            assert_eq!(duree, 45_000);
            assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
            assert!(
                !imp.observer().echo_vu,
                "la réponse tardive n'a même pas été lue"
            );
        } else {
            assert_eq!(lignes_commencant_par(&out, "ERROR:"), 0);
        }
    }
}

#[test]
fn un_canal_bavard_et_des_reponses_perimees() {
    let monde = Monde::new(0);
    // Un canal BAVARD : une trame d'état toutes les 10 ms et l'écho d'un AUTRE travail toutes les 30 ms, pendant plus que l'échéance.
    // Aucune de ces arrivées ne repousse l'échéance ni ne vaut réponse.
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    let trame = trame_dev(10001, Some("TRUE"));
    for t in (10..=70_000_u64).step_by(10) {
        pompe.arrive(t, trame.as_bytes());
        if t % 30 == 0 {
            pompe.arrive(t, ECHO_PERIME.as_bytes());
        }
    }
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    let out = sortie(&mut imp);
    assert_eq!(r, Sonde::Silence);
    assert!((45_000..=45_010).contains(&duree), "{duree}");
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
    assert_eq!(
        lignes_commencant_par(&out, "INFO: l'imprimante ne répond pas encore"),
        1
    );
    assert!(!imp.observer().echo_vu);
    assert!(imp.observer().echo_autre > 1000);
    assert!(
        imp.observer().trame_vue,
        "des trames d'état sont venues : en mode écho, elles ne prouvent rien"
    );

    // l'écho d'un AUTRE jeton ne sauve pas la sonde, quelle que soit sa ressemblance avec le nôtre ; le bon passe
    let proches: [(u64, &str); 8] = [
        (100, "@PJL ECHO 1a2b-3c4d5e6f-00\r\n\x0c"), // le nôtre plus un caractère
        (200, "@PJL ECHO 1a2b-3c4d5e6f-\r\n\x0c"),   // le nôtre moins un caractère
        (300, "@PJL ECHO 1A2B-3C4D5E6F-0\r\n\x0c"),  // la casse change le jeton
        (400, "@PJL ECHO 1a2b-3c4d5e6f-0x\r\n\x0c"),
        (500, "@PJL ECHO a1a2b-3c4d5e6f-0\r\n\x0c"),
        (600, "@PJL ECHO\r\n\x0c"),
        (700, ECHO_PERIME),
        (800, ECHO_NOTRE),
    ];
    let mut imp = mk_probe(&monde);
    let arrivees: Vec<(u64, &[u8])> = proches.iter().map(|(t, s)| (*t, s.as_bytes())).collect();
    let mut pompe = PompeDe::avec(&monde, &arrivees);
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Sonde::Repond);
    assert_eq!(duree, 800);
    assert_eq!(sortie(&mut imp), "", "seul le bon jeton répond");
    assert_eq!(imp.observer().echo_autre, 6); // les six autres jetons ; « @PJL ECHO » sans jeton n'est pas un écho du tout

    // un INFO STATUS (et un PAGECOUNT périmé) ne répondent pas à notre écho
    let statut = "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\x0c";
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(
        &monde,
        &[
            (50, b"@PJL INFO PAGECOUNT\r\n427\r\n\x0c"),
            (100, statut.as_bytes()),
            (150, statut.as_bytes()),
        ],
    );
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let _ = sortie(&mut imp);
    assert!(!imp.observer().echo_vu);
}

#[test]
fn la_sonde_fermee_ou_arretee() {
    let monde = Monde::new(0);
    // le canal se ferme avant le seuil doux : continuer comme avant, sans rien écrire
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    pompe.ferme_dans(120);
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Sonde::Ferme);
    assert_eq!(sortie(&mut imp), "", "fermé tôt");
    assert_eq!(duree, 120);

    // après le seuil doux : le message est effacé, ce n'est pas une panne
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    pompe.ferme_dans(6000);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Ferme);
    assert_eq!(
        sortie(&mut imp),
        format!("{LIGNE_DOUCE}INFO:\n"),
        "fermé après le seuil doux"
    );

    // la réponse et la fermeture à la même date : la réponse compte (elle est livrée avant la fermeture)
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(100, ECHO_NOTRE.as_bytes())]);
    pompe.ferme_dans(100);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(sortie(&mut imp), "", "réponse puis fermeture");

    // ... et le cas le plus serré : la réponse est lue au dernier tour avant la fermeture. Le C pouvait la livrer ET annoncer la fin dans
    // le même appel (`feed_then_close_pump`) ; une pompe Rust rend l'un OU l'autre, donc la réponse part au tour N et la fermeture au tour
    // N+1, et c'est le test de réponse en tête de boucle qui la sauve avant que la fermeture soit lue
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(0, ECHO_NOTRE.as_bytes())]);
    pompe.ferme_dans(0);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(sortie(&mut imp), "", "réponse puis fermeture, sans écart");
    assert_eq!(pompe.appels, 1, "la fermeture n'a même pas eu à être lue");
    // témoin : la même fermeture avec la réponse d'un AUTRE jeton n'est pas une réponse
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(0, ECHO_PERIME.as_bytes())]);
    pompe.ferme_dans(0);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Ferme);
    assert_eq!(pompe.appels, 2);

    // pas de pompe : pas de canal
    let mut imp = mk_probe(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut SansPompe).0, Sonde::Ferme);
    assert_eq!(sortie(&mut imp), "", "sans pompe");

    // arrêt demandé : tout de suite, sans rien écrire
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get())); // déjà demandé à l'entrée
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Arrete);
    assert_eq!(sortie(&mut imp), "", "arrêt à l'entrée");
    assert_eq!(pompe.appels, 0);

    // arrêt en cours d'attente, avant le seuil doux
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get() + 1234));
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Sonde::Arrete);
    assert_eq!(sortie(&mut imp), "", "arrêt avant le seuil doux");
    assert!((1234..1234 + u64::from(PAS_MS)).contains(&duree), "{duree}"); // vu au pas près

    // ... et après le seuil doux : terminer efface le message
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get() + 8000));
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Arrete);
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        format!("{LIGNE_DOUCE}INFO:\n"),
        "arrêt après le seuil doux : terminer efface le message"
    );

    // l'arrêt qui arrive en même temps que la réponse : la réponse (vue d'abord) ne se perd pas, aucune ERROR
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_str(&mut imp, ECHO_NOTRE);
    monde.arret_a.set(Some(monde.now.get()));
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(sortie(&mut imp), "");
}

/// La garde P5 (D20) : avec la preuve par trame, toute trame d'état valide répond, et aucun jeton n'est à écrire.
#[test]
fn la_sonde_par_trame() {
    let monde = Monde::new(500);
    let mut imp = mk_avec(&monde, durees_avec_rebond(500), Langue::En, Preuve::Trame);
    imp.armer(1, 2, 3);
    assert_eq!(imp.jeton(), None);
    let statut = "@PJL INFO STATUS\r\nCODE=10209\r\nONLINE=TRUE\r\n\x0c";
    let mut pompe = PompeDe::avec(
        &monde,
        &[(40, ECHO_NOTRE.as_bytes()), (90, statut.as_bytes())],
    );
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Sonde::Repond);
    assert_eq!(duree, 90); // l'écho ne répond pas dans ce mode ; la trame d'état, si
    assert!(imp.observer().trame_vue);
    let _ = sortie(&mut imp);

    // et muette, elle échoue de même
    let mut imp = mk_avec(&monde, durees_avec_rebond(500), Langue::En, Preuve::Trame);
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Silence);
    let _ = sortie(&mut imp);

    // la même scène en mode écho : la trame ne répond pas, l'écho oui
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(
        &monde,
        &[(40, statut.as_bytes()), (90, ECHO_NOTRE.as_bytes())],
    );
    let (r, duree) = sonder(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Sonde::Repond, 90));
}

// ----------------------------------------------------------------------------------------------- l'attente d'une intervention

#[test]
fn l_attente_va_quand_rien_n_empeche() {
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    // aucun état lu : on ne devine pas
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert_eq!(sortie(&mut imp), "", "aucun état");
    assert_eq!(pompe.appels, 0);

    // prêt (connu, ou inconnu en ligne) : on y va
    for code in [10001, 10003, 10023, 10209, 12345] {
        let mut imp = mk_probe(&monde);
        let mut pompe = PompeDe::new(&monde);
        feed_dev(&mut imp, code, Some("TRUE"));
        assert_eq!(
            attendre(&mut imp, &monde, &mut pompe).0,
            Attente::Go,
            "{code}"
        );
        assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 0);
        assert_eq!(pompe.appels, 0);
    }
    // un état inconnu SANS indication de ligne : on ne devine pas non plus
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 12345, None);
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
}

#[test]
fn l_attente_se_resout_quand_l_intervention_est_faite() {
    let monde = Monde::new(0);
    // papier absent (41102), rétabli à 3 s : la file voit la pose, puis le retrait, et le travail part
    let pret = trame_dev(10001, Some("TRUE"));
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(3000, pret.as_bytes())]);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Attente::Go);
    assert_eq!(duree, 3000);
    let out = sortie(&mut imp);
    assert_eq!(
        out,
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nSTATE: -media-needed-error\nINFO:\n"
        ),
        "papier absent puis rétabli"
    );
    assert!(lignes_etat_equilibrees(&out, true));
    assert_eq!(pompe.mauvais_delais, 0);

    // le dernier état lu décide : [récupérable][prêt] déjà là à l'entrée, on y va sans attendre
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.avance(600);
    feed_dev(&mut imp, 10001, Some("TRUE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert_eq!(pompe.appels, 0);

    // et [prêt][récupérable] : on attend
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(500, pret.as_bytes())]);
    feed_dev(&mut imp, 10001, Some("TRUE"));
    monde.avance(600);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Go, 500));
    let out = sortie(&mut imp);
    assert!(out.contains("STATE: +cover-open-error\n"));
    assert!(lignes_etat_equilibrees(&out, true));

    // une famille non listée de 41xxx attend aussi, avec son code dans le texte
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(100, pret.as_bytes())]);
    feed_dev(&mut imp, 41999, Some("FALSE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert!(sortie(&mut imp).contains("(code 41999)"));
}

#[test]
fn l_attente_a_une_echeance() {
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    imp.terminer();
    let out = sortie(&mut imp);
    assert_eq!(r, Attente::Delai);
    assert_eq!(duree, 600_000);
    assert_eq!(pompe.mauvais_delais, 0);
    assert_eq!(
        out,
        format!(
            "STATE: +media-needed-error\nINFO: {EN_41102}\nERROR: intervention non faite après 10 minutes : {EN_41102} ; le travail est abandonné, relancez-le une fois l'imprimante prête\nSTATE: -media-needed-error\nINFO:\n"
        ),
        "jamais rétabli"
    );
    assert!(lignes_etat_equilibrees(&out, true));

    // le français suit la langue du travail ; la durée suit le réglage
    let durees = durees_avec_rebond(500).avec(Delai::AttenteAvant, Duree::depuis_ms(90_000));
    let monde = Monde::new(10);
    let mut imp = mk_avec(&monde, durees, Langue::Fr, Preuve::Echo);
    assert_eq!(imp.imposer_jeton(TOK.as_bytes()), Ok(()));
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Delai);
    assert_eq!(monde.now.get(), 90_010);
    assert!(sortie(&mut imp).contains(&format!("intervention non faite après 90 s : {FR_41102}")));

    // un état qui CHANGE en restant récupérable ne repousse pas l'échéance
    let cover = trame_dev(40021, Some("FALSE"));
    let jam = trame_dev(41002, Some("FALSE"));
    let monde = Monde::new(0);
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    for t in (100..=700_000_u64).step_by(100) {
        pompe.arrive(
            t,
            if (t / 100) % 2 == 1 {
                cover.as_bytes()
            } else {
                jam.as_bytes()
            },
        );
    }
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Attente::Delai);
    assert!((600_000..=600_100).contains(&duree), "{duree}");
    imp.terminer();
    let out = sortie(&mut imp);
    assert!(lignes_etat_equilibrees(&out, true));
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
    assert!(nombre_de_lignes(&out) <= 2 + usize::try_from(LIGNES_MAX).unwrap_or(0) + 4); // le plafond de lignes tient aussi ici

    // le dernier instant : un rétablissement à la limite passe, une ms après est trop tard
    let pret = trame_dev(10001, Some("TRUE"));
    for (arrivee, attendu) in [(600_000_u64, Attente::Go), (600_001, Attente::Delai)] {
        let mut imp = mk_probe(&monde);
        let mut pompe = PompeDe::avec(&monde, &[(arrivee, pret.as_bytes())]);
        feed_dev(&mut imp, 41102, Some("FALSE"));
        assert_eq!(
            attendre(&mut imp, &monde, &mut pompe).0,
            attendu,
            "{arrivee}"
        );
    }

    // revue Codex du 05/11 : un code INCONNU sans indication de ligne, après un « papier absent », ne libère pas l'attente. Il ne dit pas
    // que l'imprimante est rétablie, et l'affichage garde l'erreur (noter_ignore). Avant le correctif l'envoi repartait à 1 s avec
    // « media-needed-error » encore affiché.
    let inconnu_sans_ligne = "@PJL USTATUS DEVICE\r\nCODE=12345\r\n\x0c";
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(1000, inconnu_sans_ligne.as_bytes())]);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Delai, 600_000));
    imp.terminer();
    let out = sortie(&mut imp);
    assert!(lignes_etat_equilibrees(&out, true));
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
    assert!(out.contains(&format!(
        "intervention non faite après 10 minutes : {EN_41102}"
    )));

    // en revanche un code inconnu que l'imprimante dit EN LIGNE reste une preuve de disponibilité : l'attente se libère
    let inconnu_en_ligne = "@PJL USTATUS DEVICE\r\nCODE=12345\r\nONLINE=TRUE\r\n\x0c";
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(1000, inconnu_en_ligne.as_bytes())]);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Go, 1000));
}

#[test]
fn l_attente_devant_une_panne_fatale() {
    let monde = Monde::new(0);
    let texte = states::consulter(50003, EnLigne::Faux, Langue::En)
        .texte
        .unwrap_or("");
    assert_eq!(
        states::consulter(50003, EnLigne::Faux, Langue::En).classe,
        Classe::Fatale
    );
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 50003, Some("FALSE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Fatale);
    imp.terminer();
    assert_eq!(
        sortie(&mut imp),
        format!(
            "STATE: +connecting-to-device-error\nINFO: {texte}\nERROR: l'imprimante signale une panne qu'attendre ne règle pas : {texte} ; le travail est abandonné\nSTATE: -connecting-to-device-error\nINFO:\n"
        ),
        "panne"
    );
    assert_eq!(pompe.appels, 0, "tout de suite");

    // une famille entière : 40xxx non listé et 50xxx non listé sont fatals, leur code est dit
    for code in [40999, 50999, 40050, 40072, 50007] {
        let mut imp = mk_probe(&monde);
        let mut pompe = PompeDe::new(&monde);
        feed_dev(&mut imp, code, Some("FALSE"));
        assert_eq!(
            attendre(&mut imp, &monde, &mut pompe).0,
            Attente::Fatale,
            "{code}"
        );
        assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 1);
        assert_eq!(pompe.appels, 0);
    }

    // récupérable, puis fatale pendant l'attente : refus dès l'arrivée de la panne, pas à la fin du délai
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(&monde, &[(2000, DEV_FATAL.as_bytes())]);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Fatale, 2000));

    // fatale puis rétablie dans la même rafale : le DERNIER état décide
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    feed_dev(&mut imp, 50003, Some("FALSE"));
    monde.avance(600);
    feed_dev(&mut imp, 10001, Some("TRUE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
}

#[test]
fn l_attente_fermee_ou_arretee() {
    let monde = Monde::new(0);
    // canal fermé pendant l'attente : on ne saura plus rien, on envoie comme avant (ni erreur ni message)
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    pompe.ferme_dans(1500);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Go, 1500));
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 0);
    imp.terminer();

    // pas de pompe : même chose
    let mut imp = mk_probe(&monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert_eq!(attendre(&mut imp, &monde, &mut SansPompe).0, Attente::Go);

    // arrêt demandé : pendant l'attente, sans ERROR
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get() + 5000));
    feed_dev(&mut imp, 41102, Some("FALSE"));
    let (r, duree) = attendre(&mut imp, &monde, &mut pompe);
    assert_eq!(r, Attente::Arrete);
    assert!((5000..5000 + u64::from(PAS_MS)).contains(&duree), "{duree}");
    imp.terminer();
    let out = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 0);
    assert!(lignes_etat_equilibrees(&out, true));

    // ... et à l'entrée : l'arrêt prime sur la panne
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get()));
    feed_dev(&mut imp, 50003, Some("FALSE"));
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Arrete);
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 0);
    assert_eq!(pompe.appels, 0);
}

/// La sonde puis l'attente, dans l'ordre du cycle de vie : un état reçu AVANT l'écho est celui qui décide ensuite.
#[test]
fn la_sonde_puis_l_attente() {
    let monde = Monde::new(0);
    let papier = "@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\x0c";
    let pret = trame_dev(10001, Some("TRUE"));
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(
        &monde,
        &[
            (40, papier.as_bytes()),
            (90, ECHO_NOTRE.as_bytes()),
            (4000, pret.as_bytes()),
        ],
    );
    let t0 = monde.now.get();
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(depuis(&monde, t0), 90);
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert_eq!(depuis(&monde, t0), 4000);
    imp.terminer();
    let out = sortie(&mut imp);
    assert!(out.contains("STATE: +media-needed-error\n"));
    assert!(out.contains("STATE: -media-needed-error\n"));
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 0);
    assert!(lignes_etat_equilibrees(&out, true));

    // une réponse périmée (INFO STATUS « papier absent » d'une session précédente) puis la réponse à NOTRE écho et un état prêt : l'état
    // qui décide est le dernier lu avant l'écho
    let mut imp = mk_probe(&monde);
    let mut pompe = PompeDe::avec(
        &monde,
        &[
            (
                30,
                b"@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c",
            ),
            (60, b"@PJL INFO STATUS\r\nCODE=10209\r\nONLINE=TRUE\r\n\x0c"),
            (90, ECHO_NOTRE.as_bytes()),
        ],
    );
    assert_eq!(sonder(&mut imp, &monde, &mut pompe).0, Sonde::Repond);
    assert_eq!(attendre(&mut imp, &monde, &mut pompe).0, Attente::Go);
    let _ = sortie(&mut imp);
}
