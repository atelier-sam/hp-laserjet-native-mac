//! La fin du travail : les verdicts du JOB END, les deux régimes d'attente, la capture réelle P5, les frontières, les écritures qui
//! expirent et la fermeture du canal vue par CHAQUE attente. Port de `jobend_*`, `real_capture_p5`, `frontier`,
//! `write_timeouts_and_accessors` et `closed_through_every_wait` de `tests/unit/test_printer.c`.
//!
//! Les dates des arrivées sont relatives au premier tour de pompe, qui est celui de `epilogue_ecrit` (la marque) : `(5000, trame)`
//! arrive 5 s après l'épilogue.

use super::*;

const AVERT_63S: &str = "WARNING: l'imprimante n'a pas confirmé la fin du travail 63 s après l'épilogue : on ne peut pas savoir s'il a été imprimé\n";

/// Ce qu'une fin de travail jouée a rendu.
struct Jeu {
    r: FinDeTravail,
    duree: u64,
    out: String,
    obs: Observation,
    mauvais_delais: u64,
}

/// Une imprimante neuve (les trois durées de la fin de travail au choix, 0 = le défaut) : `avant` est lu AVANT la marque de l'épilogue,
/// puis la marque, puis l'attente du JOB END sur le calendrier `arrivees`, avec une fermeture éventuelle.
fn jouer(
    pre: u32,
    mid: u32,
    fin: u32,
    avant: &[u8],
    arrivees: &[(u64, &[u8])],
    ferme: Option<u64>,
) -> Jeu {
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, pre, mid, fin);
    let mut pompe = PompeDe::avec(&monde, arrivees);
    if let Some(f) = ferme {
        pompe.ferme_dans(f);
    }
    imp.alimenter(avant);
    imp.epilogue_ecrit(&mut pompe);
    let t0 = monde.now.get();
    let r = imp.attendre_fin_de_travail(&mut pompe, &mut ArretDe(&monde));
    Jeu {
        r,
        duree: depuis(&monde, t0),
        out: sortie(&mut imp),
        obs: imp.observer(),
        mauvais_delais: pompe.mauvais_delais,
    }
}

/// Le cas courant : les durées par défaut, rien lu avant, pas de fermeture.
fn jouer_simple(arrivees: &[(u64, &[u8])]) -> Jeu {
    jouer(0, 0, 0, b"", arrivees, None)
}

#[test]
fn les_verdicts_du_job_end() {
    // RESULT=OK, sous les deux formes de la phase : fini, rien d'écrit
    for trame in [JOB_FIN_OK, JOB_FIN_OK_ENTETE] {
        let j = jouer_simple(&[(3000, trame.as_bytes())]);
        assert_eq!(j.r, FinDeTravail::Fait);
        assert_eq!(j.duree, 3000);
        assert_eq!(j.out, "", "JOB END OK");
        assert_eq!(j.mauvais_delais, 0);
    }
    // une annulation : qui l'a faite, dans le message ; sortie 1
    for (trame, attendu) in [
        (
            JOB_FIN_UTILISATEUR,
            "ERROR: le travail a été annulé depuis l'imprimante (annulation par l'utilisateur) : rien de plus ne sera imprimé\n",
        ),
        (
            JOB_FIN_ORDINATEUR,
            "ERROR: le travail a été annulé par l'ordinateur : rien de plus ne sera imprimé\n",
        ),
        (
            JOB_FIN_RESSOURCES,
            "ERROR: le travail a été annulé par l'imprimante faute de ressources (mémoire) : rien de plus ne sera imprimé\n",
        ),
        (
            JOB_ANNULE_CORPS,
            "ERROR: le travail a été annulé depuis l'imprimante (annulation par l'utilisateur) : rien de plus ne sera imprimé\n",
        ),
        (
            JOB_ANNULE_NU,
            "ERROR: le travail a été annulé sur l'imprimante : rien de plus ne sera imprimé\n",
        ),
    ] {
        let j = jouer_simple(&[(3000, trame.as_bytes())]);
        assert_eq!(j.r, FinDeTravail::Annule, "{trame:?}");
        assert_eq!(j.duree, 3000);
        assert_eq!(j.out, attendu, "annulation");
    }
    // un END sans résultat lisible n'est NI un succès NI une annulation : un signe de vie, l'attente continue (fenêtre de 60 s repartie à
    // son arrivée)
    for trame in [JOB_FIN_SANS_RESULTAT, JOB_FIN_ETRANGE] {
        let j = jouer_simple(&[(3000, trame.as_bytes())]);
        assert_eq!(j.r, FinDeTravail::NonConfirme);
        assert_eq!(j.duree, 63_000);
        assert_eq!(j.out, AVERT_63S, "END vague");
    }
    // ... et le vrai verdict qui le suit l'emporte
    let j = jouer_simple(&[
        (3000, JOB_FIN_SANS_RESULTAT.as_bytes()),
        (20_000, JOB_FIN_OK.as_bytes()),
    ]);
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 20_000));
    // un RESULT= sans la phase END n'est pas un verdict (un JOB START, ou une trame dont on ne lit que le résultat) : signe de vie
    for trame in [
        "@PJL USTATUS JOB\r\nSTART\r\nRESULT=OK\r\n\x0c",
        "@PJL USTATUS JOB\r\nRESULT=USER_CANCELED\r\n\x0c",
        "@PJL USTATUS PAGE\r\nPAGES=1\r\nRESULT=OK\r\n\x0c",
    ] {
        let j = jouer_simple(&[(3000, trame.as_bytes())]);
        assert_eq!(j.r, FinDeTravail::NonConfirme, "{trame:?}");
        assert_eq!(j.duree, 63_000);
    }
    // le PREMIER verdict reste, quel que soit l'ordre dans une même lecture
    let ok_puis_annule = format!("{JOB_FIN_OK}{JOB_FIN_UTILISATEUR}");
    let annule_puis_ok = format!("{JOB_FIN_UTILISATEUR}{JOB_FIN_OK}");
    assert_eq!(
        jouer_simple(&[(1000, ok_puis_annule.as_bytes())]).r,
        FinDeTravail::Fait
    );
    assert_eq!(
        jouer_simple(&[(1000, annule_puis_ok.as_bytes())]).r,
        FinDeTravail::Annule
    );
    // la trame et la fin du canal presque ensemble : le verdict est lu avant la fermeture (le C le faisait en UN appel de pompe ; ici la
    // trame part au tour N et la fermeture au tour N+1, et le verdict est regardé en tête de boucle)
    let j = jouer(0, 0, 0, b"", &[(1, JOB_FIN_OK.as_bytes())], Some(1));
    assert_eq!(j.r, FinDeTravail::Fait);
    assert_eq!(j.out, "", "verdict puis fermeture");
}

#[test]
fn rien_lu_avant_la_marque_ne_libere() {
    // un JOB END (et un PAGE) lus AVANT la marque ne libèrent rien : on attend jusqu'à l'échéance
    let j = jouer(0, 0, 0, format!("{JOB_FIN_OK}{PAGE}").as_bytes(), &[], None);
    assert_eq!(j.r, FinDeTravail::NonConfirme);
    assert_eq!(j.obs.trames_avant, 2);
    assert_eq!(j.obs.trames_apres, 0);
    assert_eq!(j.duree, 60_000); // et le PAGE d'avant n'a pas repoussé la fenêtre
    assert_eq!(j.out, AVERT_60S, "avant la marque");

    // le même JOB END APRÈS la marque libère : c'est le contrôle positif
    let j = jouer_simple(&[(1000, JOB_FIN_OK.as_bytes())]);
    assert_eq!(j.r, FinDeTravail::Fait);
    assert_eq!(j.obs.trames_apres, 1);

    // une trame DÉJÀ arrivée dans le canal quand l'épilogue finit de partir (non lue) est d'AVANT : la marque la vide d'abord
    let j = jouer_simple(&[(0, JOB_FIN_OK.as_bytes())]);
    assert_eq!(j.r, FinDeTravail::NonConfirme);
    assert_eq!(j.duree, 60_000);
    assert_eq!(j.obs.trames_avant, 1);
    assert_eq!(j.out, AVERT_60S, "trame périmée dans le canal");

    // un canal qui parle sans fin ne retient pas la marque : 64 tours au plus
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut bavarde = PompeBavarde { appels: 0 };
    imp.epilogue_ecrit(&mut bavarde);
    assert_eq!(bavarde.appels, 64);
    assert!(imp.observer().epi_marque);

    // l'attente compte depuis la MARQUE, pas depuis l'entrée dans l'attente : 10 s passées entre les deux sont déjà écoulées
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    imp.epilogue_ecrit(&mut pompe);
    let marque = monde.now.get();
    monde.avance(10_000);
    assert_eq!(
        imp.attendre_fin_de_travail(&mut pompe, &mut ArretDe(&monde)),
        FinDeTravail::NonConfirme
    );
    assert_eq!(depuis(&monde, marque), 60_000);

    // attendre sans avoir marqué marque d'abord (l'attente compte depuis son entrée)
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    let t0 = monde.now.get();
    assert_eq!(
        imp.attendre_fin_de_travail(&mut pompe, &mut ArretDe(&monde)),
        FinDeTravail::NonConfirme
    );
    assert_eq!(depuis(&monde, t0), 60_000);
}

#[test]
fn le_regime_b_sans_intervention() {
    // l'échéance de 60 s, sans rien : un WARNING, sortie 0
    let j = jouer_simple(&[]);
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 60_000));
    assert_eq!(j.out, AVERT_60S, "échéance");
    assert_eq!(j.mauvais_delais, 0);
    assert_eq!(j.obs.stats.differes, 0);

    // tout JOB ou PAGE valide reçu APRÈS l'épilogue repart la fenêtre : PAGE à 50 s, JOB START à 100 s, PAGE à 150 s -> 210 s
    let j = jouer_simple(&[
        (50_000, PAGE.as_bytes()),
        (100_000, JOB_DEBUT.as_bytes()),
        (150_000, PAGE.as_bytes()),
    ]);
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 210_000));
    assert_eq!(j.obs.trames_apres, 3);
    assert_eq!(
        j.out,
        "WARNING: l'imprimante n'a pas confirmé la fin du travail 3 minutes après l'épilogue : on ne peut pas savoir s'il a été imprimé\n",
        "progression"
    );

    // ... jusqu'à un plafond de AttenteMilieu depuis l'épilogue : un PAGE toutes les 50 s ne tient pas l'attente au-delà
    let sans_fin: Vec<(u64, &[u8])> = (1..=14_u64)
        .map(|i| (i * 50_000, PAGE.as_bytes()))
        .collect();
    let j = jouer_simple(&sans_fin);
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 600_000));

    // le plafond est AttenteMilieu même quand FinDeTravail est plus grand
    let j = jouer(0, 100_000, 300_000, b"", &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 100_000));

    // une panne fatale à l'échéance : sortie 1, et le texte de la panne
    let texte = states::consulter(50003, EnLigne::Faux, Langue::En)
        .texte
        .unwrap_or("");
    let j = jouer(0, 0, 0, DEV_FATAL.as_bytes(), &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 60_000));
    assert!(j.out.contains(&format!(
        "ERROR: l'imprimante n'a pas confirmé la fin du travail 60 s après l'épilogue et signale : {texte} ; le travail n'a peut-être pas été imprimé\n"
    )));
    assert_eq!(lignes_commencant_par(&j.out, "WARNING:"), 0);

    // l'arrêt demandé : rien d'écrit
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    imp.epilogue_ecrit(&mut pompe);
    monde.arret_a.set(Some(monde.now.get() + 5000));
    let t0 = monde.now.get();
    assert_eq!(
        imp.attendre_fin_de_travail(&mut pompe, &mut ArretDe(&monde)),
        FinDeTravail::Arrete
    );
    assert_eq!(depuis(&monde, t0), 5000);
    assert_eq!(sortie(&mut imp), "", "arrêt");
}

#[test]
fn le_regime_a_avec_une_intervention_en_cours() {
    // un état récupérable actif : on attend jusqu'à AttenteMilieu (10 minutes), pas 60 s ; à l'échéance l'état est l'erreur
    let j = jouer(0, 0, 0, DEV_PAPIER.as_bytes(), &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 600_000));
    assert_eq!(lignes_commencant_par(&j.out, "ERROR:"), 1);
    assert!(j.out.contains(&format!(
        "ERROR: l'imprimante n'a pas confirmé la fin du travail 10 minutes après l'épilogue et signale : {EN_41102}"
    )));
    assert_eq!(j.mauvais_delais, 0);

    // le plafond est compté depuis la MARQUE : 100 s passées entre la marque et l'entrée dans l'attente sont déjà écoulées
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    feed_str(&mut imp, DEV_PAPIER);
    imp.epilogue_ecrit(&mut pompe);
    let marque = monde.now.get();
    monde.avance(100_000);
    assert_eq!(
        imp.attendre_fin_de_travail(&mut pompe, &mut ArretDe(&monde)),
        FinDeTravail::Echec
    );
    assert_eq!(depuis(&monde, marque), 600_000);

    // le Go à 100 s, puis plus rien : l'impression a 60 s à partir du Go (pas de l'épilogue : sinon l'échéance serait déjà passée)
    let j = jouer(
        0,
        0,
        0,
        DEV_PAPIER.as_bytes(),
        &[(100_000, DEV_PRET.as_bytes())],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 160_000));

    // le Go à la minute 9 et le JOB END cinq secondes après : fini (un Go tardif ne coûte rien)
    let j = jouer(
        0,
        0,
        0,
        DEV_PAPIER.as_bytes(),
        &[
            (540_000, DEV_PRET.as_bytes()),
            (545_000, JOB_FIN_OK.as_bytes()),
        ],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 545_000));

    // le Go à 560 s sans JOB END : le plafond de 600 s coupe la fenêtre de 60 s (qui irait à 620 s)
    let j = jouer(
        0,
        0,
        0,
        DEV_PAPIER.as_bytes(),
        &[(560_000, DEV_PRET.as_bytes())],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 600_000));

    // l'intervention apparaît PENDANT l'attente (régime B puis A) : on bascule, l'échéance de 60 s ne tombe pas
    let j = jouer_simple(&[(30_000, DEV_PAPIER.as_bytes())]);
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 600_000));

    // le verdict l'emporte sur l'état : papier absent, puis le JOB END OK (par exemple d'une autre feuille déjà passée)
    let j = jouer(
        0,
        0,
        0,
        DEV_PAPIER.as_bytes(),
        &[(7000, JOB_FIN_OK.as_bytes())],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 7000));

    // les durées sont celles de l'imprimante, pas des nombres du module
    let j = jouer(0, 30_000, 5000, DEV_PAPIER.as_bytes(), &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 30_000));
    let j = jouer(0, 30_000, 5000, b"", &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::NonConfirme, 5000));
}

/// P5 (27/10) : les trames RÉELLES d'un travail d'une page, jouées à leurs HEURES (`tests/unit/retour-reel/`, `travail-auto-1page.bin` et
/// `travail-manuel-page-tenue-41104.bin`). Le JOB END réel PORTE un RESULT=OK (le verdict est « fait », pas un « signe de vie »), la
/// trame PAGE ne porte pas `PAGES=` (elle ne prolonge pas moins la fenêtre), et la page tenue au bac manuel est 41104, qui se dit comme
/// 41102. Les heures : PAGE arrive à 6,670 s de la marque, JOB END à 6,690 s, et le DEVICE 10209 final à 6,780 s (90 ms APRÈS le JOB
/// END : le filtre est déjà sorti, il appartient à la session suivante).
#[test]
fn la_capture_reelle_p5() -> Result<(), String> {
    let cap = fixture("travail-auto-1page.bin")?;
    assert_eq!(cap.len(), 300);
    let tranche = |a: usize, b: usize| cap.get(a..b).ok_or(format!("{a}..{b} hors de la capture"));
    // octets 0..174 : INFO STATUS, ECHO, DEVICE 10023, JOB START (lus avant l'épilogue) ; 174 : PAGE (23) ; 197 : JOB END (44) ; 241 :
    // DEVICE 10209 (59)
    let avant = tranche(0, 174)?;
    let page = tranche(174, 197)?;
    let fin = tranche(197, 241)?;
    let repos = tranche(241, 300)?;
    assert_eq!(page, b"@PJL USTATUS PAGE\r\n1\r\n\x0c");
    assert_eq!(
        fin,
        b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\x0c"
    );

    let j = jouer(
        0,
        0,
        0,
        avant,
        &[(6670, page), (6690, fin), (6780, repos)],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 6690)); // le JOB END libère tout de suite, sans attendre le 10209 qui le suit
    assert_eq!(
        j.out, "DEBUG: état ignoré : code 10209, imprimante en ligne\n",
        "travail réel en Auto"
    );
    assert_eq!(j.mauvais_delais, 0);

    // sans la trame PAGE (perdue, ou d'une autre version du micrologiciel) : le même verdict, à la même heure
    let j = jouer(0, 0, 0, avant, &[(6690, fin)], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 6690));

    // le travail dure plus que la fenêtre de 60 s : les trames de progression la prolongent, le JOB END réel conclut
    let j = jouer(
        0,
        0,
        0,
        avant,
        &[(50_000, page), (100_000, page), (130_000, fin)],
        None,
    );
    assert_eq!((j.r, j.duree), (FinDeTravail::Fait, 130_000));

    // la page tenue au bac manuel : l'imprimante ne dit plus rien après 41104 ; à l'échéance de l'intervention, c'est l'état qui est
    // l'erreur (5 minutes ici, c'est la valeur de la mesure ; 10 minutes par défaut)
    let tenue = fixture("travail-manuel-page-tenue-41104.bin")?;
    assert_eq!(tenue.len(), 241);
    let j = jouer(0, 300_000, 0, &tenue, &[], None);
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 300_000));
    assert_eq!(lignes_commencant_par(&j.out, "ERROR:"), 1);
    assert!(
        j.out
            .contains(&format!("STATE: +media-needed-error\nINFO: {EN_41102}\n"))
    );
    assert!(j.out.contains(&format!(
        "ERROR: l'imprimante n'a pas confirmé la fin du travail 5 minutes après l'épilogue et signale : {EN_41102}"
    )));
    assert_eq!(j.mauvais_delais, 0);
    Ok(())
}

#[test]
fn le_canal_se_ferme_pendant_l_attente_de_fin() {
    // le canal se ferme sans verdict ni état d'erreur : on ne peut pas savoir, WARNING, sortie 0
    let j = jouer(0, 0, 0, b"", &[], Some(7000));
    assert_eq!((j.r, j.duree), (FinDeTravail::SansCanal, 7000));
    assert_eq!(
        j.out,
        "WARNING: le canal retour de l'imprimante s'est fermé 7 s après l'épilogue sans confirmer la fin du travail : on ne peut pas savoir s'il a été imprimé\n",
        "canal fermé"
    );
    // ... avec un état d'erreur actif : sortie 1
    let j = jouer(0, 0, 0, DEV_PAPIER.as_bytes(), &[], Some(7000));
    assert_eq!((j.r, j.duree), (FinDeTravail::Echec, 7000));
    assert!(j.out.contains(&format!(
        "ERROR: le canal retour de l'imprimante s'est fermé 7 s après l'épilogue et elle signale : {EN_41102}"
    )));
    // pas de pompe du tout : même chose, tout de suite
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    imp.epilogue_ecrit(&mut SansPompe);
    assert_eq!(
        imp.attendre_fin_de_travail(&mut SansPompe, &mut SansArret),
        FinDeTravail::SansCanal
    );
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "WARNING:"), 1);
}

// ------------------------------------------------------------------------------------------------------------------- frontières

fn frontiere(imp: &mut Imp<'_>, monde: &Monde, pompe: &mut impl Pompe) -> (Attente, u64) {
    let t0 = monde.now.get();
    let r = imp.attendre_frontiere(pompe, &mut ArretDe(monde));
    (r, depuis(monde, t0))
}

#[test]
fn la_frontiere() {
    let texte_fatal = states::consulter(50003, EnLigne::Faux, Langue::En)
        .texte
        .unwrap_or("");
    // rien à attendre : on y va, après un tour de pompe à 0 ms qui rafraîchit l'état
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert_eq!(pompe.appels, 1);
    assert_eq!(pompe.delais_nuls, 1);
    assert_eq!(sortie(&mut imp), "", "frontière libre");

    // l'état est rafraîchi AVANT la décision : une panne déjà arrivée dans le canal refuse tout de suite...
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::avec(&monde, &[(0, DEV_FATAL.as_bytes())]);
    let (r, duree) = frontiere(&mut imp, &monde, &mut pompe);
    assert_eq!((r, duree), (Attente::Fatale, 0));
    let out = sortie(&mut imp);
    assert_eq!(lignes_commencant_par(&out, "ERROR:"), 1);
    assert!(out.contains(&format!(
        "ERROR: l'imprimante signale une panne qu'attendre ne règle pas : {texte_fatal} ; le travail est abandonné\n"
    )));
    // ... et on ne le répète pas
    imp.dire_fatal();
    assert_eq!(sortie(&mut imp), "", "une seule fois");

    // ... un état récupérable déjà RÉTABLI dans le canal ne fait pas attendre
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::avec(&monde, &[(0, DEV_PRET.as_bytes())]);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe), (Attente::Go, 0));

    // l'échéance est AttenteMilieu (30 s ici), pas AttenteAvant (100 s) ; le message dit que le travail est clos
    let mut imp = mk_p3(&monde, 100_000, 30_000, 0);
    let mut pompe = PompeDe::new(&monde);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(
        frontiere(&mut imp, &monde, &mut pompe),
        (Attente::Delai, 30_000)
    );
    assert!(sortie(&mut imp).contains(&format!(
        "ERROR: intervention non faite après 30 s : {EN_41102} ; le travail est clos là où il en est, relancez-le une fois l'imprimante prête\n"
    )));
    assert_eq!(pompe.mauvais_delais, 0);
    let mut imp = mk_p3(&monde, 100_000, 30_000, 0);
    let mut pompe = PompeDe::new(&monde);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(
        attendre_avant(&mut imp, &monde, &mut pompe),
        (Attente::Delai, 100_000)
    );
    assert!(sortie(&mut imp).contains("le travail est abandonné"));

    // l'intervention est faite à 3 s : la frontière s'ouvre
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::avec(&monde, &[(3000, DEV_PRET.as_bytes())]);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe), (Attente::Go, 3000));

    // le canal se ferme à l'instant du rafraîchissement : ce qu'il a dit avant reste vrai (une panne connue refuse encore)
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    pompe.ferme_dans(0);
    feed_str(&mut imp, DEV_FATAL);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe).0, Attente::Fatale);

    // la panne fatale arrive pendant l'attente : refus dès son arrivée
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::avec(&monde, &[(2000, DEV_FATAL.as_bytes())]);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(
        frontiere(&mut imp, &monde, &mut pompe),
        (Attente::Fatale, 2000)
    );

    // l'arrêt demandé : rien d'écrit par l'attente
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get() + 4000));
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe).0, Attente::Arrete);
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 0);
    monde.arret_a.set(None);

    // le canal se ferme : on ne saura plus rien, on continue
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut pompe = PompeDe::new(&monde);
    pompe.ferme_dans(1500);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(frontiere(&mut imp, &monde, &mut pompe).0, Attente::Go);
    assert_eq!(lignes_commencant_par(&sortie(&mut imp), "ERROR:"), 0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    feed_str(&mut imp, DEV_PAPIER);
    assert_eq!(frontiere(&mut imp, &monde, &mut SansPompe).0, Attente::Go);

    // un canal qui parle sans fin ne retient pas le rafraîchissement : 64 tours au plus
    let mut imp = mk_p3(&monde, 0, 0, 0);
    let mut bavarde = PompeBavarde { appels: 0 };
    assert_eq!(
        imp.attendre_frontiere(&mut bavarde, &mut SansArret),
        Attente::Go
    );
    assert_eq!(bavarde.appels, 64);
}

fn attendre_avant(imp: &mut Imp<'_>, monde: &Monde, pompe: &mut impl Pompe) -> (Attente, u64) {
    let t0 = monde.now.get();
    let r = imp.attendre_intervention(pompe, &mut ArretDe(monde));
    (r, depuis(monde, t0))
}

// ----------------------------------------------------------------------------------- écritures qui expirent, accesseurs

#[test]
fn les_ecritures_expirees_et_les_accesseurs() {
    let monde = Monde::new(0);
    let mut imp = mk_p3(&monde, 0, 0, 0);
    imp.dire_ecriture_expiree(Duree::depuis_ms(600_000), false);
    imp.dire_ecriture_expiree(Duree::depuis_ms(5000), true);
    assert_eq!(
        sortie(&mut imp),
        concat!(
            "ERROR: l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en 10 minutes) : le travail ",
            "est interrompu et la dernière page peut être coupée\n",
            "ERROR: l'imprimante n'a pas accepté la fin du travail en 5 s : éteignez puis rallumez l'imprimante, puis relancez l'impression\n"
        ),
        "écritures expirées"
    );
    // les paliers de l'unité lisible : ms sous la seconde, s jusqu'à 2 minutes exclues, minutes ensuite
    for (ms, dit) in [
        (0_u32, "0 ms"),
        (999, "999 ms"),
        (1000, "1 s"),
        (119_999, "119 s"),
        (120_000, "2 minutes"),
    ] {
        imp.dire_ecriture_expiree(Duree::depuis_ms(ms), false);
        assert!(sortie(&mut imp).contains(&format!("(aucun octet accepté en {dit})")));
    }
    // une durée négative du banc C (jamais produite par la configuration, bornée à 50 ms) n'existe pas en Rust : `Duree` est non signée.
    // Le différentiel les ramène à 0 (`i32` -> `u32::try_from(..).unwrap_or(0)`), et le C écrit alors « 0 ms » comme ici.

    // les durées se demandent à l'imprimante
    let imp = mk_p3(&monde, 111_000, 222_000, 33_000);
    assert_eq!(imp.duree(Delai::AttenteAvant).ms(), 111_000);
    assert_eq!(imp.duree(Delai::AttenteMilieu).ms(), 222_000);
    assert_eq!(imp.duree(Delai::FinDeTravail).ms(), 33_000);
    assert_eq!(imp.duree(Delai::Fermeture).ms(), 5000);

    // « a répondu » : seul l'écho au bon jeton le dit (preuve par écho)
    let mut imp = mk_p3(&monde, 0, 0, 0);
    assert!(!imp.a_repondu());
    feed_dev(&mut imp, 10001, Some("TRUE"));
    assert!(!imp.a_repondu());
    feed_str(&mut imp, ECHO_NOTRE);
    assert!(imp.a_repondu());
    // ... et par la preuve de trame, une trame d'état suffit
    let mut imp = mk_avec(&monde, durees_avec_rebond(500), Langue::En, Preuve::Trame);
    assert!(!imp.a_repondu());
    feed_str(&mut imp, ECHO_NOTRE);
    assert!(!imp.a_repondu());
    feed_dev(&mut imp, 10001, Some("TRUE"));
    assert!(imp.a_repondu());

    // « panne fatale » suit le DERNIER état lu
    let mut imp = mk_p3(&monde, 0, 0, 0);
    assert!(!imp.fatale());
    feed_dev(&mut imp, 50003, Some("FALSE"));
    assert!(imp.fatale());
    monde.avance(600);
    feed_dev(&mut imp, 10001, Some("TRUE"));
    assert!(!imp.fatale());
    feed_dev(&mut imp, 41102, Some("FALSE"));
    assert!(!imp.fatale(), "récupérable n'est pas fatal");
}

// -------------------------------------------------------------------------------------------- fermeture vue par une attente

const COVER_APRES_MEDIA: &str = "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n";

/// A (bac manuel) est écrit ; B (capot ouvert) arrive 100 ms plus tard, dans le délai de 500 ms : différé.
fn deux_trames_la_seconde_differee(monde: &Monde) -> Imp<'_> {
    let mut imp = mk_probe(monde);
    feed_dev(&mut imp, 41102, Some("FALSE"));
    monde.avance(100);
    feed_dev(&mut imp, 40021, Some("FALSE"));
    imp
}

/// Après l'attente : le différé est écrit à la fermeture, le canal est dit fermé, et les lignes d'état se répondent.
fn la_fermeture_a_ete_dite(imp: &mut Imp<'_>) {
    let out = sortie(imp);
    assert!(out.contains(COVER_APRES_MEDIA), "{out}");
    assert!(imp.observer().en_attente.is_none());
    assert!(imp.observer().ferme);
    assert!(lignes_etat_equilibrees(&out, false));
}

/// Le banc C jouait une pompe minimale qui ne rappelle RIEN et rend -1 dès le premier appel : c'est donc chaque ATTENTE du filtre qui
/// doit dire la fermeture au différé (`pomper`), sonde, intervention, frontière, épilogue, fin de travail. Sans cela une pompe qui ne
/// passe pas par `emit` perdrait le dernier état lu. Joué avec une pompe qui répond « fermé » ET sans pompe du tout.
#[test]
fn la_fermeture_est_dite_par_chaque_attente() {
    for avec_pompe in [true, false] {
        let monde = Monde::new(0);
        let mut fermee = PompeFermee { appels: 0 };
        let mut sans = SansPompe;
        let pompe: &mut dyn Pompe = if avec_pompe { &mut fermee } else { &mut sans };

        // sonde
        let mut imp = deux_trames_la_seconde_differee(&monde);
        assert!(imp.observer().en_attente.is_some());
        assert_eq!(imp.sonder(&mut *pompe, &mut SansArret), Sonde::Ferme);
        la_fermeture_a_ete_dite(&mut imp);

        // attente d'intervention avant le premier octet
        let mut imp = deux_trames_la_seconde_differee(&monde);
        assert_eq!(
            imp.attendre_intervention(&mut *pompe, &mut SansArret),
            Attente::Go
        );
        la_fermeture_a_ete_dite(&mut imp);

        // attente à une frontière : le tour de vidage voit déjà la fermeture
        let mut imp = deux_trames_la_seconde_differee(&monde);
        assert_eq!(
            imp.attendre_frontiere(&mut *pompe, &mut SansArret),
            Attente::Go
        );
        la_fermeture_a_ete_dite(&mut imp);

        // l'épilogue : un tour de vidage, sans autre attente
        let mut imp = deux_trames_la_seconde_differee(&monde);
        imp.epilogue_ecrit(&mut *pompe);
        la_fermeture_a_ete_dite(&mut imp);

        // l'attente de fin : l'épilogue a été marqué par une pompe qui ne dit rien (son vidage ne voit donc pas la fermeture), c'est la
        // BOUCLE d'attente qui la voit. Elle conclut sans canal (WARNING), le dernier état est affiché quand même
        let mut imp = deux_trames_la_seconde_differee(&monde);
        if avec_pompe {
            imp.epilogue_ecrit(&mut PompeInerte);
            assert!(imp.observer().en_attente.is_some());
        } else {
            imp.epilogue_ecrit(&mut SansPompe);
            assert!(imp.observer().en_attente.is_none());
        }
        let _ = imp.attendre_fin_de_travail(&mut *pompe, &mut SansArret);
        la_fermeture_a_ete_dite(&mut imp);
        imp.terminer();
        assert_eq!(
            sortie(&mut imp),
            "STATE: -cover-open-error\nINFO:\n",
            "retrait final de la dernière raison lue"
        );
        if avec_pompe {
            assert!(fermee.appels >= 5, "chaque attente a tiré la pompe");
        }
    }

    // témoin : un canal OUVERT ne ferme rien. Le tour de pompe qui rend « rien » (le temps passe, avant le délai) ne lâche pas le différé, et
    // le filtre n'est pas déclaré fermé
    let monde = Monde::new(0);
    let mut imp = deux_trames_la_seconde_differee(&monde);
    let mut pompe = PompeDe::new(&monde);
    monde.arret_a.set(Some(monde.now.get() + 200)); // l'attente s'arrête à 200 ms : B (écrit à 500 ms) n'est toujours que différé
    assert_eq!(imp.sonder(&mut pompe, &mut ArretDe(&monde)), Sonde::Arrete);
    assert!(!sortie(&mut imp).contains("STATE: +cover-open-error"));
    assert!(imp.observer().en_attente.is_some());
    assert!(!imp.observer().ferme);
    imp.terminer();
}
