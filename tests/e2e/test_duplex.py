"""Recto-verso manuel du VRAI binaire (`sides=two-sided-long-edge|short-edge`, docs/FORMAT-ZJS-M12W.md §6).
L'ordre des pages est celui que HP produit (mesuré : bancs contre le filtre HP vivant et jeu d'or « duplex »), mais ces tests
n'en dépendent pas : l'ORACLE est notre propre filtre en simplex. Chaque page est passée seule, en simplex ; le flux attendu est
recomposé octet pour octet à partir de ces pages seules, dans l'ordre du recto-verso (paires à rebours, PAUSE, impaires) ; la
page blanche d'un nombre impair est la dernière page passée en blanc, mêmes champs d'en-tête (c'est ce que HP aurait dû faire :
il plante, et le point n'est vérifiable qu'à l'impression réelle).
Contrat d'erreur propre au recto-verso : la première page émise est la dernière lue, donc rien ne part avant la fin de l'entrée ;
toute erreur d'ici là laisse ZÉRO octet sur la sortie (un recto sans verso ne sort jamais)."""
import concurrent.futures
import functools
import signal
import time
import unittest

from m12w_e2e import (END_DOC, EPILOGUE, ONE_PAGE, PAUSE, PAUSE_CHUNK, START_DOC, FilterCase, chunks, drain, feed, raster,
                      run, spawn, split_stream)
from test_wait import BIG, Printing, frame, job_end, own, until, with_echo  # le banc à fd 3 scripté de test_wait

LONG = "sides=two-sided-long-edge"
SHORT = "sides=two-sided-short-edge"
SPOOL_PAGES_MAX = 10000  # src/spool.h : M12W_SPOOL_PAGES_MAX

A4, LETTER, A5 = (595, 842), (612, 792), (420, 595)
PATTERNS = ("grad", "bars", "noise", "blocks", "checker", "sparse")


def spec(w, h, **kw):
    return f"{w}x{h}" + (":" + ",".join(f"{k}={v}" for k, v in kw.items()) if kw else "")


def job_pages(n):
    """n pages toutes différentes : motif, taille, format de papier, copies et assemblage varient d'une page à l'autre."""
    pages = []
    for i in range(n):
        pw, ph = (A4, LETTER, A5)[i % 3]
        pages.append((24 + 13 * (i % 5), 16 + 5 * i, dict(pattern=PATTERNS[i % len(PATTERNS)], seed=i, pw=pw, ph=ph,
                                                       copies=i % 3 + 1, collate=i % 2)))
    return pages


def white(page):
    """La page blanche qui complète un nombre impair : la dernière page, tout en blanc, mêmes champs d'en-tête."""
    w, h, kw = page
    return (w, h, {k: v for k, v in kw.items() if k not in ("pattern", "seed", "fill")})


def raster_of(pages, **kw):
    return raster(*[spec(w, h, **opts) for w, h, opts in pages], **kw)


@functools.lru_cache(maxsize=None)
def simplex(spec_text):
    """(tête, page, queue) d'un travail d'UNE page passé en simplex : les briques de l'oracle."""
    rc, out, err = run(raster(spec_text))
    assert rc == 0, err
    head, units, tail = split_stream(out)
    assert len(units) == 1
    return head, units[0], tail


def expected_duplex(pages):
    """Le flux du recto-verso de `pages`, recomposé à partir des pages passées seules en simplex."""
    head, _, tail = simplex(spec(*pages[0][:2], **pages[0][2]))
    units = [simplex(spec(w, h, **kw))[1] for w, h, kw in pages]
    if len(units) % 2:
        w, h, kw = white(pages[-1])
        units.append(simplex(spec(w, h, **kw))[1])
    n = len(units)
    # Pages numérotées à partir de 1 : les paires d'abord, de la dernière à la 2e ; puis les impaires, de la 1re à l'avant-dernière.
    return head + b"".join(units[i] for i in range(n - 1, 0, -2)) + PAUSE_CHUNK + b"".join(units[0:n:2]) + tail


def page_lines(err):
    return [line for line in err.splitlines() if line.startswith("PAGE: ")]


class ManualDuplex(FilterCase):
    def test_stream_is_the_expected_recomposition(self):
        for n in range(1, 10):
            with self.subTest(pages=n):
                pages = job_pages(n)
                rc, out, err = run(raster_of(pages), options=LONG)
                self.assertEqual(rc, 0, err)
                self.assertEqual(out, expected_duplex(pages))

    def test_chunk_layout(self):
        # La structure, lisible sans oracle : START_DOC, la moitié des feuilles, PAUSE, l'autre moitié, END_DOC.
        for n, per_side in ((1, 1), (2, 1), (3, 2), (6, 3), (7, 4)):
            with self.subTest(pages=n):
                rc, out, err = run(raster_of(job_pages(n)), options=LONG)
                self.assertEqual(rc, 0, err)
                _, types, tail, _ = chunks(out)
                side = ONE_PAGE[1:-1]
                self.assertEqual(types, [START_DOC] + side * per_side + [PAUSE] + side * per_side + [END_DOC])

    def test_page_lines_count_real_pages_only(self):
        # PAGE: n 1 à l'émission, dans l'ordre d'émission ; la page blanche n'est pas une page du travail (cupsd compterait
        # une page de trop sur la file).
        for n in (1, 2, 3, 8, 9):
            with self.subTest(pages=n):
                rc, out, err = run(raster_of(job_pages(n)), options=LONG)
                self.assertEqual(rc, 0, err)
                self.assertEqual(page_lines(err), [f"PAGE: {k} 1" for k in range(1, n + 1)])
                self.assertEqual("nombre impair de pages" in err, n % 2 == 1)

    def test_the_blank_page_takes_the_geometry_of_the_last_page(self):
        # Trois pages de formats différents : la blanche (1re émise) est celle du papier et de la taille de la 3e.
        pages = job_pages(3)
        rc, out, err = run(raster_of(pages), options=LONG)
        self.assertEqual(rc, 0, err)
        _, units, _ = split_stream(out)
        w, h, kw = white(pages[-1])
        self.assertEqual(units[0], simplex(spec(w, h, **kw))[1])
        self.assertNotEqual(units[0], simplex(spec(*pages[-1][:2], **pages[-1][2]))[1])

    def test_edges_and_signatures_give_the_same_stream(self):
        pages = job_pages(5)
        want = run(raster_of(pages), options=LONG)[1]
        self.assertEqual(run(raster_of(pages), options=SHORT)[1], want, "bord court = bord long")
        self.assertEqual(run(raster_of(pages, mode="ras2"), options=LONG)[1], want, "RaS2 = RaS3")
        self.assertEqual(run(raster_of(pages, mode="ras2"), options=SHORT)[1], want)

    def test_other_sides_stay_simplex(self):
        pages = job_pages(4)
        head, _, tail = simplex(spec(*pages[0][:2], **pages[0][2]))
        want = head + b"".join(simplex(spec(w, h, **kw))[1] for w, h, kw in pages) + tail
        for opts in ("", "sides=one-sided", "Duplex=DuplexNoTumble", "Duplex=DuplexTumble"):
            with self.subTest(options=opts):
                rc, out, err = run(raster_of(pages), options=opts)
                self.assertEqual(rc, 0, err)
                self.assertEqual(out, want, "ordre d'entrée, aucune PAUSE")

    def test_a_job_of_the_maximum_number_of_pages_prints_and_one_more_is_refused(self):
        tiny = spec(13, 1)
        rc, out, err = run(raster(*[tiny] * SPOOL_PAGES_MAX), options=LONG, timeout=300)
        self.assertEqual(rc, 0, err[-400:])
        self.assertEqual(len(page_lines(err)), SPOOL_PAGES_MAX)
        _, units, _ = split_stream(out)
        self.assertEqual(len(units), SPOOL_PAGES_MAX + 1)
        self.assertEqual(units.count(PAUSE_CHUNK), 1)
        rc, out, err = run(raster(*[tiny] * (SPOOL_PAGES_MAX + 1)), options=LONG, timeout=300)
        self.assertEqual(rc, 1)
        self.assertEqual(out, b"", "refusé à la page de trop : rien n'a pu partir")
        self.assertIn(f"au plus {SPOOL_PAGES_MAX} pages", err)
        self.assertEqual(page_lines(err), [])


class NothingBeforeTheEnd(FilterCase):
    """Une erreur avant la fin de l'entrée ne laisse aucun octet sur la sortie : ni recto seul, ni préambule."""

    def test_truncation_at_any_point(self):
        small = [(16, 8, dict(pattern=p, seed=s)) for s, p in enumerate(("grad", "bars", "noise"))]
        full = raster_of(small)
        ends = {len(raster_of(small[:k])): k for k in (1, 2, 3)}  # une coupe juste après une page est un travail plus court
        cuts = sorted({c for c in range(0, len(full) + 1, 11)} | {e + d for e in ends for d in range(-2, 3)
                                                              if 0 <= e + d <= len(full)})

        def one(cut):
            return cut, run(full[:cut], options=LONG, timeout=30)

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(one, cuts))
        whole = 0
        for cut, (rc, out, err) in results:
            if cut in ends:
                whole += 1
                self.assertEqual((rc, out), (0, expected_duplex(small[:ends[cut]])), f"coupe {cut} : {err}")
            else:
                self.assertEqual((rc, out), (1, b""), f"coupe {cut} : le flux ne doit rien laisser partir")
                self.assertIn("ERROR:", err, f"coupe {cut}")
        self.assertEqual(whole, 3)
        self.assertGreater(len(cuts), 400)

    def test_a_refused_page_anywhere_prints_nothing(self):
        good = ("16x8:pattern=grad", "16x8:pattern=bars")
        for bad in ("200x100:comp=2", "200x100:cs=1,bpl=600", "8x8"):
            for before in (0, 1, 2):
                with self.subTest(bad=bad, pages_before=before):
                    rc, out, err = run(raster(*good[:before], bad, "16x8"), options=LONG)
                    self.assertEqual((rc, out), (1, b""), err)
                    self.assertIn("ERROR:", err)

    def test_sigterm_while_waiting_for_input(self):
        p = spawn(options=LONG)
        p.stdin.write(raster("16x8:pattern=grad", "16x8:pattern=bars"))  # tient dans le tuyau : pas d'interblocage
        p.stdin.flush()
        time.sleep(0.5)  # les deux pages sont lues, le filtre attend la suivante
        self.assertIsNone(p.poll())
        t0 = time.monotonic()
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, 4.0)
        self.assertEqual(p.returncode, 1)
        self.assertEqual(p.stdout.read(), b"", "deux pages lues, aucune émise")
        err = p.stderr.read().decode()
        self.assertIn("arrêt demandé", err)
        self.assertNotIn("ERROR:", err, "un arrêt de cupsd n'est pas une faute du travail")
        p.stdin.close()


class DuringTheDespool(FilterCase):
    """Le backend meurt ou se bloque PENDANT l'impression des pages gardées : le flux est commencé, il se clôt ou s'arrête."""

    def test_dead_backend_is_an_error_not_a_crash(self):
        p = spawn(options=LONG)
        feed(p, raster("1500x1500:pattern=grad", "1500x1500:pattern=grad"))
        self.assertEqual(len(p.stdout.read(10)), 10)  # le dépilage a commencé : l'entrée a été lue en entier
        p.stdout.close()  # le backend meurt : le prochain write() reçoit EPIPE
        p.wait(timeout=30)
        self.assertEqual(p.returncode, 1, "SIGPIPE aurait donné -13")
        self.assertIn(b"ERROR:", p.stderr.read())

    def test_sigterm_during_the_despool_closes_the_stream(self):
        # Le backend lit, lentement : cupsd annule en cours d'impression. Ce qui est déjà parti reste, le flux se clôt
        # proprement (END_DOC + épilogue) au lieu de rester ouvert ; ce n'est pas une faute du travail.
        ras = raster(*[f"1200x1200:pattern=noise,seed={i}" for i in range(4)])
        whole = run(ras, options=LONG)[1]
        p = spawn(options=LONG)
        feed(p, ras)
        started = p.stdout.read(4096)  # le dépilage a commencé : l'entrée a été lue en entier
        p.send_signal(signal.SIGTERM)
        rest, err, rc = drain(p, piece=20000, pause=0.01)
        out = started + rest
        self.assertEqual(rc, 1, err)
        self.assertTrue(out.startswith(whole[:200]))
        self.assertTrue(out.endswith(EPILOGUE), "le flux doit se clore (END_DOC + épilogue) après un arrêt")
        _, types, tail, _ = chunks(out)  # et se clore VALIDEMENT : chaque chunk entier, END_DOC derrière le dernier
        self.assertEqual(types[-1], END_DOC)
        self.assertEqual(tail, EPILOGUE)
        self.assertLess(len(out), len(whole), "l'arrêt devait interrompre l'impression")
        self.assertIn("arrêt demandé", err)
        self.assertNotIn("ERROR:", err)

    def test_sigterm_while_backend_stalled(self):
        p = spawn(options=LONG)
        feed(p, raster("2500x2500:pattern=grad", "2500x2500:pattern=grad"))
        time.sleep(2.5)  # entrée lue, pages encodées, tuyau plein : le filtre attend le backend
        self.assertIsNone(p.poll(), "le filtre devait attendre un backend qui ne lit pas")
        t0 = time.monotonic()
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, 4.0)
        self.assertEqual(p.returncode, 1)
        self.assertNotIn(b"ERROR:", p.stderr.read())


PAUSE_TEXT = "Manual duplex: flip the printed stack and load it again in the manual feed tray."
PAUSE_CODES = (40120, 40121, 40131)  # les trois codes que l'imprimante annonce quand elle attend la pile retournée


class PauseFrontier(Printing):
    """La PAUSE du recto-verso avec une imprimante qui parle (fd 3 scripté, DEVICE_URI usb:). L'imprimante annonce 40120 / 40121 /
    40131 (« retournez la pile ») : un état RÉCUPÉRABLE. Le filtre l'attend à ses frontières (avant la PAUSE, avant la page qui la
    suit) et, s'il ne l'a vu qu'après, après l'épilogue (régime A de l'attente du JOB END). Les deux ordres d'arrivée sont joués.
    Pour 2 pages, l'ordre d'émission est : page 2, PAUSE, page 1 ; stdout est RETENU par le test pour décider où en est le filtre
    quand l'état arrive. Jamais un octet de plus ni de moins que le flux de HP (c'est l'oracle)."""
    ENV = {"M12W_T_ATTENTION_MID_MS": "2500", "M12W_T_ATTENTION_PRE_MS": "4000", "M12W_T_JOBEND_MS": "800"}

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.small = "300x300:pattern=blocks"

    def test_state_known_before_the_frontier_holds_the_pause_back(self):
        """ORDRE 1 : l'état est déjà là quand le filtre arrive à la frontière. Page 2 (grande) bloquée, 40120 arrive, la page 2 finit :
        la PAUSE ne part PAS tant que la pile n'est pas retournée. Pour chacun des trois codes."""
        ras = raster(BIG, BIG)
        rc, want, err = run(ras, options=LONG)
        self.assertEqual(rc, 0, err)
        for code in PAUSE_CODES:
            with self.subTest(code=code):
                r = self.start(ras=ras, options=LONG, hold=True)
                time.sleep(0.4)
                r.say(frame(code))
                time.sleep(0.3)
                self.assertIsNone(r.p.poll())
                r.release()
                time.sleep(1.0)
                self.assertIsNone(r.p.poll(), "le filtre est parti alors que la pile n'est pas retournée")
                out = r.stdout()
                self.assertNotIn(PAUSE_CHUNK, out, "la PAUSE est partie alors que l'état d'attente est connu")
                self.assertTrue(with_echo(want, r.tok).startswith(out))
                self.assertIn("STATE: +media-needed-error", own(r.stderr()))
                r.say(frame(10023, "TRUE"))  # la pile est retournée
                t = r.wait_epilogue()
                self.assertIsNotNone(t, r.stderr())
                r.say(0.2, job_end())
                err = self.assert_clean_exit(r, 0)
                self.assertEqual(r.stdout(), with_echo(want, r.tok), "le flux de HP à l'octet, plus la seule ligne d'écho")
                self.assertNotIn("ERROR:", err)

    def test_state_known_before_the_frontier_and_never_solved_closes_the_job_cleanly(self):
        ras = raster(BIG, BIG)
        r = self.start(ras=ras, options=LONG, hold=True, env={"M12W_T_ATTENTION_MID_MS": "1500"})
        time.sleep(0.4)
        r.say(frame(40120))
        time.sleep(0.3)
        r.release()
        t = time.monotonic()
        te = r.exit_time(timeout=8)
        self.assertIsNotNone(te, r.stderr())
        self.assertTrue(1.5 - 0.3 <= te - t <= 1.5 + 0.5, f"sorti à {te - t:.2f} s de la fin de la page 2, attendu ~1,5 s")
        err = self.assert_clean_exit(r, 1)
        out = r.stdout()
        _, types, tail, _ = chunks(out)
        one_big = chunks(run(raster(BIG))[1])[1]  # START_DOC, la page (plusieurs bandes), END_DOC
        self.assertEqual(types, one_big, "la page 2 seule, puis END_DOC : le recto sans verso ne se termine pas par une PAUSE")
        self.assertEqual(tail, EPILOGUE)
        self.assertNotIn(PAUSE_CHUNK, out)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("intervention non faite après", errors[0])
        self.assertIn(PAUSE_TEXT, errors[0])
        self.assertEqual(own(err)[-1], "INFO:")

    def test_state_arriving_after_the_pause_waits_at_the_end(self):
        """ORDRE 2 : l'état n'arrive qu'APRÈS que le filtre a passé ses frontières (il écrit la dernière page, bloqué). Il ne peut
        plus rien retenir avant l'épilogue, mais l'attente du JOB END le voit : régime A, le filtre attend la pile retournée au lieu
        de sortir à la fenêtre de 0,8 s. Page 1 grande (émise en dernier), page 2 petite."""
        ras = raster(BIG, self.small)
        rc, want, err = run(ras, options=LONG)
        self.assertEqual(rc, 0, err)
        r = self.start(ras=ras, options=LONG, hold=True)
        time.sleep(0.5)
        self.assertIsNone(r.p.poll())
        r.say(frame(40120))  # le filtre écrit la page 1 (bloqué) : il a passé la frontière d'après la PAUSE
        time.sleep(0.3)
        r.release()
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        self.assertEqual(r.stdout(), with_echo(want, r.tok), "rien n'a changé dans le flux : l'état est arrivé trop tard pour le retenir")
        until(t, 1.8)
        self.assertIsNone(r.p.poll(), "régime A : la fenêtre B (0,8 s) ne s'applique pas tant que la pile n'est pas retournée")
        r.say(frame(10023, "TRUE"), 0.1, job_end())
        err = self.assert_clean_exit(r, 0)
        self.assertNotIn("WARNING:", err)
        self.assertNotIn("ERROR:", err)
        # TÉMOIN : jamais retournée, le travail échoue au plafond (2,5 s depuis l'épilogue), avec le texte de l'attente
        r = self.start(ras=ras, options=LONG, hold=True)
        time.sleep(0.5)
        r.say(frame(40121))
        time.sleep(0.3)
        r.release()
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        self.exit_between(r, t, 2.5 - 0.25, 2.5 + 0.25, "plafond de l'attente de la pile retournée")
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn(PAUSE_TEXT, errors[0])
        self.assertIn("le travail n'a peut-être pas été imprimé", errors[0])

    def test_sigterm_while_waiting_for_the_stack_to_be_flipped(self):
        ras = raster(BIG, BIG)
        r = self.start(ras=ras, options=LONG, hold=True, env={"M12W_T_ATTENTION_MID_MS": "60000"})
        time.sleep(0.4)
        r.say(frame(40120))
        time.sleep(0.3)
        r.release()
        time.sleep(0.8)
        self.assertIsNone(r.p.poll())
        self.assertNotIn(PAUSE_CHUNK, r.stdout())
        t1 = time.monotonic()
        r.p.send_signal(signal.SIGTERM)
        te = r.exit_time(timeout=5)
        self.assertIsNotNone(te, r.stderr())
        self.assertLess(te - t1, 1.5)
        err = self.assert_clean_exit(r, 1)
        self.assertIn("arrêt demandé : le travail est interrompu pendant l'attente de l'imprimante", err)
        self.assertFalse(self.errors(err), "un arrêt de cupsd n'est pas une faute")
        _, types, tail, _ = chunks(r.stdout())  # le flux se clôt validement : la page 2, END_DOC, épilogue
        self.assertEqual(types, chunks(run(raster(BIG))[1])[1])
        self.assertEqual(tail, EPILOGUE)
        self.assertIn("STATE: -media-needed-error", own(err))

    def test_a_stalled_write_in_the_despool_says_why(self):
        """Le recto-verso est écrit APRÈS la lecture de toute l'entrée (chemin à part de la page à page) : une imprimante qui n'avale
        plus y est jugée et dite de la même façon (borne 1,5 s)."""
        r = self.start(ras=raster(BIG, BIG), options=LONG, hold=True, env={"M12W_T_ATTENTION_MID_MS": "1500"})
        t0 = time.monotonic()
        self.exit_between(r, t0, 1.5 - 0.25, 1.5 + 0.25, "borne d'écriture dans le dépilage")
        r.release()
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la", errors[0])
        self.assertTrue(with_echo(run(raster(BIG, BIG), options=LONG)[1], r.tok).startswith(r.stdout()))

    def test_a_silent_printer_changes_nothing_in_the_duplex_stream(self):
        """TÉMOIN des précédents : même travail, l'imprimante répond à l'écho et n'annonce rien d'autre : le flux est celui de HP."""
        ras = raster(BIG, self.small)
        rc, want, err = run(ras, options=LONG)
        self.assertEqual(rc, 0, err)
        r = self.start(ras=ras, options=LONG)
        t = self.finished(r)
        r.say(job_end())
        self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), with_echo(want, r.tok))


if __name__ == "__main__":
    unittest.main()
