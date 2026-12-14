"""Bout en bout du filtre : le VRAI binaire, lancé comme cupsd le lance. Ce que ces tests verrouillent, c'est le CONTRAT
du processus : rien ne sort avant la 1re page complète, une erreur après une page se clôt proprement, aucun octet d'un
titre hostile n'atteint l'imprimante, le backend mort ou l'arrêt de cupsd ne laissent ni plantage ni blocage.
Les aides (lancement, découpe du flux ZjStream, constantes) sont dans m12w_e2e.py ; la robustesse (signaux, troncatures,
canal retour, sortie lente) dans test_robust.py."""
import hashlib
import resource
import signal
import subprocess
import tempfile
import time
import unittest

from m12w_e2e import (BIH, BID, END_DOC, END_JBIG, END_PAGE, ENTER, EPILOGUE, FILTER, PPD, PREAMBLE_HEAD, START_DOC,
                      START_PAGE, UEL, FilterCase, chunks, drain, feed, filter_env, raster, run, spawn)


def run_with_file_limit(stdin, limit):
    """Le filtre écrit dans un FICHIER plafonné à `limit` octets (RLIMIT_FSIZE, SIGXFSZ ignoré) : la sortie est coupée à
    l'octet près, sans course avec un lecteur, et au-delà de `limit` chaque write() échoue (EFBIG). Rend (code, sortie, stderr)."""

    def prepare():
        resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))
        signal.signal(signal.SIGXFSZ, signal.SIG_IGN)

    with tempfile.TemporaryFile() as out:
        p = subprocess.run([str(FILTER), "42", "sam", "essai", "1", ""], input=stdin, stdout=out, stderr=subprocess.PIPE,
                           env=filter_env(), preexec_fn=prepare, timeout=60)
        out.seek(0)
        return p.returncode, out.read(), p.stderr.decode("utf-8", "replace")


class FilterContract(FilterCase):
    # ---- chemin nominal -------------------------------------------------------------------------------------------
    def test_two_pages(self):
        rc, out, err = run(raster("200x100", "200x120:fill=0"))
        self.assertEqual(rc, 0, err)
        head, types, tail, _ = chunks(out)
        self.assertTrue(head.startswith(PREAMBLE_HEAD + b"@PJL JOB NAME=essai\r\n@PJL SET DENSITY = 3\r\n"))
        self.assertEqual(types, [START_DOC] + [START_PAGE, BIH, BID, END_JBIG, END_PAGE] * 2 + [END_DOC])
        self.assertEqual(tail, EPILOGUE)
        self.assertEqual(err.count("PAGE: "), 2)
        self.assertIn("PAGE: 1 1", err)
        self.assertIn("PAGE: 2 1", err)

    def test_deterministic(self):
        ras = raster("300x150:pattern=grad", "300x150:pattern=bars")
        hashes = {hashlib.sha256(run(ras)[1]).hexdigest() for _ in range(3)}
        self.assertEqual(len(hashes), 1)

    def test_file_argument_equals_stdin(self):
        ras = raster("120x60:pattern=bars")
        import tempfile
        with tempfile.NamedTemporaryFile(suffix=".ras") as f:
            f.write(ras)
            f.flush()
            _, via_file, _ = run(b"", argv=[str(FILTER), "1", "sam", "t", "1", "", f.name])
        self.assertEqual(via_file, run(ras, title="t")[1])
        self.assertGreater(len(via_file), 100)

    def test_file_argument_with_closed_fd3_equals_stdin(self):
        """Régression de la revue terminale (11/11/2026). Lancé sans descripteur 3 (ligne de commande, `cupsfilter`),
        `open(argv[6])` rend le numéro 3 : le filtre, qui testait le canal retour APRÈS l'ouverture, prenait alors le fichier
        raster pour le canal de l'imprimante et en consommait des octets. Un fichier de plusieurs pages doit donner
        EXACTEMENT la sortie de la même entrée sur stdin, descripteur 3 fermé (cas par défaut de subprocess) comme ouvert
        (cupsd fournit un tube de retour : contrôle positif, le chemin qui marchait déjà)."""
        ras = raster("400x300:pattern=grad", "400x300:pattern=bars", "400x300:pattern=checker")
        ref_rc, ref_out, ref_err = run(ras, title="t")
        self.assertEqual(ref_rc, 0, ref_err)
        self.assertEqual(chunks(ref_out)[1].count(START_PAGE), 3)  # le contrôle ne vaut que si les 3 pages sortent
        with tempfile.NamedTemporaryFile(suffix=".ras") as f:
            f.write(ras)
            f.flush()
            filtre = [str(FILTER), "42", "sam", "t", "1", "", f.name]
            with self.subTest(fd3="fermé"):
                rc, out, err = run(b"", argv=filtre)
                self.assertEqual((rc, err.count("PAGE: ")), (0, 3), err)
                self.assertEqual(out, ref_out)
            with self.subTest(fd3="ouvert sur /dev/null"):
                # le 3 est posé par un shell qui exécute le filtre à sa place (close_fds de subprocess ferme tout autre 3)
                rc, out, err = run(b"", argv=["/bin/sh", "-c", 'exec "$@" 3</dev/null', "sh"] + filtre)
                self.assertEqual((rc, err.count("PAGE: ")), (0, 3), err)
                self.assertEqual(out, ref_out)

    def test_copies_come_from_header_not_argv(self):
        rc, out, err = run(raster("100x50:copies=3"), copies="9")
        self.assertEqual(rc, 0, err)
        start_page = chunks(out)[3][1]
        self.assertEqual([v for (_, t, _, v) in start_page if t == 4], [3])  # DMCOPIES

    def test_pjl_options_and_econo(self):
        rc, out, err = run(raster("100x50"), options="pjlDensity=5 pjlJamRecovery=True EconoMode")
        self.assertEqual(rc, 0, err)
        head, _, _, items = chunks(out)
        self.assertIn(b"@PJL SET DENSITY = 5\r\n@PJL SET JAMRECOVERY = AUTO\r\n", head)
        self.assertEqual([v for (_, t, _, v) in items[1] if t == 23], [1])  # ECONOMODE

    def test_unknown_choice_warns_and_uses_default(self):
        rc, out, err = run(raster("100x50"), options="pjlDensity=9")
        self.assertEqual(rc, 0, err)
        self.assertIn("WARNING:", err)
        self.assertIn(b"@PJL SET DENSITY = 3\r\n", chunks(out)[0])

    # ---- sécurité du titre ------------------------------------------------------------------------------------------
    def test_hostile_title_cannot_inject_pjl(self):
        evil = "x\r\n@PJL SET DENSITY = 5\r\n" + UEL.decode("latin-1") + "@PJL EOJ"
        rc, out, err = run(raster("100x50"), title=evil)
        self.assertEqual(rc, 0, err)
        head = chunks(out)[0]
        self.assertEqual(head.count(b"\n"), 8)  # 3 USTATUS + INFO + JOB + 2 réglages (densité, bourrage) + ENTER
        self.assertEqual(head.count(b"\x1b"), 1)
        # Le texte du titre reste DANS la ligne JOB NAME : ce qui compte est qu'aucune autre ligne ne commence par lui.
        lines = head.split(b"\r\n")
        self.assertEqual([x for x in lines if x.startswith(b"@PJL SET DENSITY")], [b"@PJL SET DENSITY = 3"])
        self.assertEqual(len([x for x in lines if b"JOB NAME=" in x]), 1)
        self.assertFalse(any(x.startswith(b"@PJL EOJ") for x in lines))

    # ---- aucun octet avant la 1re page complète ----------------------------------------------------------------------
    def test_empty_input_writes_nothing(self):
        rc, out, err = run(b"")
        self.assertEqual((rc, out), (1, b""))
        self.assertIn("ERROR:", err)

    def test_not_raster_writes_nothing(self):
        rc, out, err = run(b"ceci n'est pas du raster CUPS, ni rien qui y ressemble")
        self.assertEqual((rc, out), (1, b""))
        self.assertIn("ERROR:", err)

    def test_truncated_inside_first_page_writes_nothing(self):
        ras = raster("200x100:pattern=grad")
        for cut in (3, 4, 100, 1800, len(ras) // 2, len(ras) - 1):
            with self.subTest(cut=cut):
                rc, out, err = run(ras[:cut])
                self.assertEqual((rc, out), (1, b""), err)
                self.assertIn("ERROR:", err)

    def test_refused_first_page_writes_nothing(self):
        for spec in ("200x100:cs=1,bpl=600", "200x100:comp=2", "200x100:bpc=1,bpp=1,bpl=25", "5x5", "200x100:bpl=201"):
            with self.subTest(spec=spec):
                rc, out, err = run(raster(spec))
                self.assertEqual((rc, out), (1, b""), err)
                self.assertIn("ERROR:", err)

    def test_ppd_template_that_is_not_a_setting_writes_nothing(self):
        # Un PPD dont un gabarit *cupsPJL écrit « @PJL EOJ » + un autre JOB, avec des spécificateurs tous connus : refus net,
        # zéro octet (revue Codex, 23/10). Le PPD installé est celui de l'administrateur ; ce n'est pas une porte pour autant.
        ref = PPD.read_text()
        evil = ref.replace('"@PJL SET DENSITY = %s%n"', '"@PJL EOJ%n@PJL JOB NAME=INJECTED%n"')
        self.assertNotEqual(evil, ref)
        with tempfile.NamedTemporaryFile("w", suffix=".ppd") as f:
            f.write(evil)
            f.flush()
            rc, out, err = run(raster("100x50"), ppd=f.name)
        self.assertEqual((rc, out), (1, b""), err)
        self.assertIn("ERROR:", err)
        self.assertNotIn("INJECTED", err + out.decode("latin-1"))

    def test_missing_or_bad_ppd_writes_nothing(self):
        ras = raster("100x50")
        for kwargs in ({"ppd": None}, {"ppd": "/nonexistent/x.ppd"}):
            with self.subTest(**kwargs):
                rc, out, err = run(ras, **kwargs)
                self.assertEqual((rc, out), (1, b""), err)
                self.assertIn("ERROR:", err)

    def test_wrong_argument_count(self):
        rc, out, err = run(b"", argv=[str(FILTER), "1", "sam", "t"])
        self.assertEqual((rc, out), (1, b""))
        rc, out, err = run(b"", argv=[str(FILTER), "1", "sam", "t", "1", "", "/nonexistent.ras"])
        self.assertEqual((rc, out), (1, b""))

    # ---- une erreur APRÈS une page se clôt proprement ---------------------------------------------------------------------
    def assert_closed_after_one_page(self, rc, out, err):
        super().assert_closed_after_one_page(rc, out, err)
        self.assertIn("ERROR:", err)  # ici la cause est une faute du travail ; un arrêt de cupsd n'en est pas une (INFO)

    def test_truncated_second_page_closes_the_job(self):
        one = raster("200x100:pattern=bars")
        two = raster("200x100:pattern=bars", "200x100:pattern=grad")
        for cut in (len(one) + 6, len(one) + 1800, len(two) - 1):
            with self.subTest(cut=cut):
                self.assert_closed_after_one_page(*run(two[:cut]))

    def test_refused_second_page_closes_the_job(self):
        self.assert_closed_after_one_page(*run(raster("200x100", "200x100:comp=2")))
        self.assert_closed_after_one_page(*run(raster("200x100", "200x100:cs=1,bpl=600")))
        self.assert_closed_after_one_page(*run(raster("200x100", "8x8")))

    # ---- backend mort, arrêt de cupsd ----------------------------------------------------------------------------------
    def test_dead_backend_is_an_error_not_a_crash(self):
        p = spawn()
        feed(p, raster("1500x1500:pattern=grad", "1500x1500:pattern=grad"))
        p.stdout.read(10)
        p.stdout.close()  # le backend meurt : le prochain write() reçoit EPIPE
        p.wait(timeout=30)
        self.assertEqual(p.returncode, 1, "SIGPIPE aurait donné -13")
        self.assertIn(b"ERROR:", p.stderr.read())

    def test_sigterm_while_backend_stalled(self):
        p = spawn()
        feed(p, raster("2500x2500:pattern=grad"))
        time.sleep(1.5)  # la page est encodée, le tuyau plein : le filtre attend le backend
        self.assertIsNone(p.poll(), "le filtre devait attendre un backend qui ne lit pas")
        t0 = time.monotonic()
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, 4.0)
        self.assertEqual(p.returncode, 1)

    def test_sigterm_during_the_first_page_still_closes_the_stream(self):
        # Le préambule est parti, la 1re page est en cours d'envoi vers un backend qui lit lentement : cupsd annule. La page
        # en cours est finie (le backend avale encore), puis le flux se clôt : jamais un travail PJL laissé ouvert dans
        # l'imprimante parce que « aucune page n'était encore complète » (revue Codex, 23/10).
        ras = raster("1500x1500:pattern=noise,seed=3")
        whole = run(ras)[1]
        self.assertGreater(len(whole), 200 * 1024, "l'essai doit dépasser largement la capacité d'un tuyau")
        p = spawn()
        feed(p, ras)
        started = p.stdout.read(4096)  # le préambule est parti : la 1re page est en cours d'envoi
        time.sleep(0.3)  # personne ne lit : le tuyau est plein, le filtre est BLOQUÉ dans poll() au milieu de la page
        self.assertIsNone(p.poll())
        p.send_signal(signal.SIGTERM)
        rest, err, rc = drain(p, piece=20000, pause=0.01)
        out = started + rest
        self.assertEqual(rc, 1, err)
        _, types, tail, _ = chunks(out)  # chunks() vérifie aussi que chaque chunk est entier
        self.assertEqual(types[:3], [START_DOC, START_PAGE, BIH])
        self.assertEqual(set(types[3:-3]), {BID})  # une grande page tient en plusieurs chunks de données
        self.assertEqual(types[-3:], [END_JBIG, END_PAGE, END_DOC])
        self.assertEqual(tail, EPILOGUE)
        self.assertEqual(out, whole, "la page en cours est finie et le flux est celui d'un travail d'une page")
        self.assertIn("arrêt demandé", err)
        self.assertNotIn("ERROR:", err)

    def test_sigterm_with_a_stalled_backend_adds_nothing_after_a_cut_page(self):
        # Le backend n'avale plus du tout : la page est coupée, le filtre part après son délai de grâce et n'AJOUTE RIEN
        # derrière (END_DOC et l'épilogue seraient lus par l'imprimante comme la suite de la page coupée).
        p = spawn()
        feed(p, raster("2500x2500:pattern=grad"))
        time.sleep(1.5)
        self.assertIsNone(p.poll(), "le filtre devait attendre un backend qui ne lit pas")
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        out, err = p.stdout.read(), p.stderr.read().decode("utf-8", "replace")
        p.stdout.close()
        p.stderr.close()
        self.assertEqual(p.returncode, 1, err)
        self.assertTrue(out.startswith(PREAMBLE_HEAD))
        self.assertFalse(out.endswith(EPILOGUE), "rien ne doit être écrit derrière une page coupée")
        self.assertNotIn(UEL, out[len(PREAMBLE_HEAD):], "ni UEL ni épilogue dans la queue du flux coupé")
        self.assertIn("coupé au milieu", err)
        # L'arrêt vient de cupsd : le journal d'un travail annulé ne porte pas d'ERROR (ISSUE-001 du /qa, capture 020),
        # seul l'avertissement sur le flux coupé reste.
        self.assertNotIn("ERROR:", err)
        self.assertIn("arrêt demandé", err)

    # ---- l'épilogue est une partie du travail : s'il ne part pas, le travail a échoué --------------------------------------
    def test_a_failed_epilogue_is_a_failed_job(self):
        ras = raster("200x100:pattern=bars")
        rc, whole, err = run(ras)
        self.assertEqual(rc, 0, err)
        end_doc = len(whole) - len(EPILOGUE) - 16  # début du chunk END_DOC (16 octets), juste après la dernière page
        self.assertEqual(chunks(whole)[1][-1], END_DOC)
        for limit, why in ((end_doc, "pas un octet de l'épilogue"), (end_doc + 5, "END_DOC coupé en deux"),
                           (len(whole) - 3, "épilogue PJL coupé à 3 octets de la fin")):
            with self.subTest(why):
                rc, out, err = run_with_file_limit(ras, limit)
                self.assertEqual(out, whole[:limit])
                self.assertEqual(rc, 1, "la sortie 0 promet que tout est parti : l'épilogue manque")
                self.assertTrue("épilogue" in err or "coupé" in err, err)

    def test_a_cut_inside_the_first_page_fails_without_appending(self):
        ras = raster("200x100:pattern=grad")
        whole = run(ras)[1]
        pre = len(chunks(whole)[0]) + 4 + 28  # préambule PJL, signature JZJZ, START_DOC
        for limit in (10, pre - 1, pre, pre + 20, len(whole) // 2):
            with self.subTest(limit=limit):
                rc, out, err = run_with_file_limit(ras, limit)
                self.assertEqual(out, whole[:limit])
                self.assertEqual(rc, 1, err)
                self.assertIn("ERROR:", err)


if __name__ == "__main__":
    unittest.main()
