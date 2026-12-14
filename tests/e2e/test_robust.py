"""Robustesse du VRAI binaire : ce que le filtre fait quand tout va de travers autour de lui.
Entrée coupée à chaque octet, flux de signature différente, en-têtes hostiles, SIGTERM de cupsd pendant qu'il attend son
entrée, backend lent ou mort, canal retour (fd 3) bavard ou fermé. Le contrat est partout le même : jamais un octet avant
la 1re page complète, un travail commencé se clôt, aucune mort par signal, aucun blocage, aucune mémoire démesurée."""
import concurrent.futures
import os
import resource
import signal
import struct
import subprocess
import sys
import threading
import time
import unittest

from m12w_e2e import (END_DOC, FILTER, ONE_PAGE, START_DOC, FilterCase, chunks, drain, feed, filter_env, pipe_high,
                      raster, run, spawn)


# Décalages dans l'en-tête de page CUPS de 1796 octets (cups_page_header2_t, mots de 32 bits, boutisme de la machine).
# L'en-tête de la 1re page suit la signature de 4 octets (SYNC) ; une page suivante n'a pas de signature.
SYNC = 4
OFF_WIDTH, OFF_HEIGHT, OFF_BPC, OFF_BPP, OFF_BPL = 372, 376, 384, 388, 392
HEADER_SIZE = 1796

# Lance le filtre sous un parent qui rend la crête de mémoire du seul enfant (RUSAGE_CHILDREN d'un processus neuf : pas de
# pollution par les autres tests). ru_maxrss est en octets sous macOS, en Kio sous Linux.
PEAK_WRAPPER = (
    "import resource, subprocess, sys\n"
    "data = sys.stdin.buffer.read()\n"
    "p = subprocess.run(sys.argv[1:], input=data, capture_output=True)\n"
    "print(p.returncode, len(p.stdout), resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)\n"
)


def peak_rss(stdin_bytes):
    """(code du filtre, octets écrits, crête mémoire en octets) pour une entrée donnée."""
    q = subprocess.run([sys.executable, "-I", "-c", PEAK_WRAPPER, str(FILTER), "7", "sam", "essai", "1", ""],
                       input=stdin_bytes, capture_output=True, env=filter_env(), timeout=60, check=True)
    rc, written, rss = (int(x) for x in q.stdout.split())
    return rc, written, rss if sys.platform == "darwin" else rss * 1024


class TruncationSweep(FilterCase):
    """L'entrée est coupée à CHAQUE octet, dans les deux signatures lisibles par le filtre."""

    def sweep(self, mode):
        pages = ("16x8:pattern=grad", "16x8:pattern=bars")
        full = raster(*pages, mode=mode)
        first = raster(pages[0], mode=mode)
        boundary = len(first)
        self.assertEqual(full[:boundary], first, "le flux d'une page doit être le début du flux de deux pages")
        _, _, _, _ = chunks(run(full)[1])  # le flux entier passe

        def one(cut):
            return cut, run(full[:cut], timeout=30)

        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(one, range(len(full) + 1)))
        seen = {"rien": 0, "close": 0, "complet": 0}
        for cut, (rc, out, err) in results:
            with self.subTest(mode=mode, cut=cut):
                if cut == 0:
                    self.assertEqual((rc, out), (1, b""), err)
                    self.assertIn("ERROR:", err)
                    seen["rien"] += 1
                elif cut < boundary:
                    self.assertEqual((rc, out), (1, b""), err)  # 1re page incomplète : zéro octet
                    self.assertIn("ERROR:", err)
                    seen["rien"] += 1
                elif cut == boundary:
                    self.assertEqual(rc, 0, err)  # fin propre après une page
                    self.assertEqual(chunks(out)[1], ONE_PAGE)
                    seen["complet"] += 1
                elif cut < len(full):
                    self.assert_closed_after_one_page(rc, out, err)  # 2e page coupée : le travail se clôt
                    seen["close"] += 1
                else:
                    self.assertEqual(rc, 0, err)
                    self.assertEqual(chunks(out)[1], [START_DOC] + ONE_PAGE[1:-1] * 2 + [END_DOC])
                    seen["complet"] += 1
        # Non-vacuité : le balayage a bien visité les trois issues.
        self.assertGreater(seen["rien"], 100)
        self.assertGreater(seen["close"], 50)
        self.assertEqual(seen["complet"], 2)

    def test_every_cut_of_a_raw_stream(self):
        self.sweep(None)

    def test_every_cut_of_a_compressed_stream(self):
        self.sweep("ras2")


class StreamKinds(FilterCase):
    """Les deux signatures donnent le même flux d'imprimante, quelle que soit la cadence d'arrivée des octets."""

    PAGES = ("200x100:pattern=grad", "200x100:pattern=blocks,seed=3", "130x70:pattern=noise,seed=9")

    def test_compressed_equals_raw(self):
        for pages in (self.PAGES, ("300x40:pattern=sparse",), ("64x64:fill=0",), ("64x64:pattern=white",)):
            with self.subTest(pages=pages):
                raw = run(raster(*pages))
                ras2 = run(raster(*pages, mode="ras2"))
                self.assertEqual(raw[0], 0, raw[2])
                self.assertEqual(ras2, raw)

    def test_input_arriving_in_small_pieces(self):
        for mode in (None, "ras2"):
            with self.subTest(mode=mode):
                ras = raster(*self.PAGES, mode=mode)
                p = spawn()
                feed(p, ras, piece=997, pause=0.0003)
                out, err, rc = drain(p)
                self.assertEqual(rc, 0, err)
                self.assertEqual(out, run(raster(*self.PAGES))[1])


class HostileHeaders(FilterCase):
    """Un en-tête qui promet des milliards d'octets n'alloue rien et ne laisse aucun octet sortir."""

    def patched(self, **fields):
        ras = bytearray(raster("200x100:pattern=grad"))
        # Garde-fou des décalages : si la structure de libcups changeait, ce test le dirait avant de mentir.
        self.assertEqual(struct.unpack_from("=II", ras, SYNC + OFF_WIDTH), (200, 100))
        self.assertEqual(struct.unpack_from("=III", ras, SYNC + OFF_BPC), (8, 8, 200))
        for name, v in fields.items():
            struct.pack_into("=I", ras, SYNC + {"width": OFF_WIDTH, "height": OFF_HEIGHT, "bpl": OFF_BPL}[name], v)
        return bytes(ras)

    def test_huge_fields_are_refused_without_allocating(self):
        for fields in ({"bpl": 0x7FFFFFFF}, {"bpl": 0xFFFFFFFF}, {"bpl": 1 << 21}, {"width": 0xFFFFFFFF, "bpl": 0xFFFFFFFF},
                       {"height": 0xFFFFFFFF}, {"width": 0x7FFFFFFF, "bpl": 0x7FFFFFFF}):
            with self.subTest(**fields):
                rc, written, rss = peak_rss(self.patched(**fields))
                self.assertEqual((rc, written), (1, 0))
                self.assertLess(rss, 40 << 20, f"{rss >> 20} Mio pour un en-tête refusé")

    def test_huge_second_page_closes_the_job(self):
        good = raster("200x100:pattern=grad")
        for v in (0x7FFFFFFF, 0xFFFFFFFF):
            with self.subTest(bpl=v):
                hdr = bytearray(good[SYNC:SYNC + HEADER_SIZE])  # en-tête d'une 2e page, sans signature
                struct.pack_into("=I", hdr, OFF_BPL, v)
                self.assert_closed_after_one_page(*run(good + bytes(hdr)))

    def test_mixed_up_stream_is_refused(self):
        # Une entrée qui ressemble à du raster sans l'être : on veut une erreur franche, rien en sortie.
        for blob in (b"RaS3" + bytes(5000), b"UNIR" + bytes(5000), b"\x00" * 4096, b"%PDF-1.7\n" + b"x" * 5000):
            with self.subTest(head=blob[:4]):
                rc, out, err = run(blob)
                self.assertEqual((rc, out), (1, b""), err)
                self.assertIn("ERROR:", err)


class Signals(FilterCase):
    """SIGTERM : cupsd annule un travail. Le filtre doit partir vite, qu'il attende l'entrée ou le backend."""

    def term_and_wait(self, p, limit=4.0):
        t0 = time.monotonic()
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, limit, "le filtre a mis trop longtemps à obéir à SIGTERM")

    def test_sigterm_while_waiting_for_input(self):
        p = spawn()
        time.sleep(0.6)
        self.assertIsNone(p.poll(), "le filtre devait attendre une entrée qui ne vient pas")
        self.term_and_wait(p)
        out, err = p.stdout.read(), p.stderr.read().decode("utf-8", "replace")
        p.stdout.close()
        p.stderr.close()
        self.assertEqual(p.returncode, 1, err)
        self.assertEqual(out, b"")
        self.assertIn("arrêt demandé", err)
        self.assertNotIn("ERROR:", err, "un arrêt demandé n'est pas une faute du travail")

    def test_sigterm_in_the_middle_of_a_first_page(self):
        ras = raster("200x100:pattern=grad")
        for cut in (2, 700, SYNC + HEADER_SIZE + 5, len(ras) - 1):
            with self.subTest(cut=cut):
                p = spawn()
                p.stdin.write(ras[:cut])
                p.stdin.flush()
                time.sleep(0.4)
                self.assertIsNone(p.poll())
                self.term_and_wait(p)
                out, err = p.stdout.read(), p.stderr.read().decode("utf-8", "replace")
                p.stdout.close()
                p.stderr.close()
                p.stdin.close()
                self.assertEqual((p.returncode, out), (1, b""), err)
                self.assertIn("arrêt demandé", err)

    def test_sigterm_between_pages_closes_the_job(self):
        p = spawn()
        p.stdin.write(raster("120x60:pattern=bars"))
        p.stdin.flush()
        time.sleep(0.8)  # la page est encodée et écrite dans le tuyau (petite : il l'a avalée), le filtre attend la suivante
        self.assertIsNone(p.poll())
        self.term_and_wait(p)
        out, err = p.stdout.read(), p.stderr.read().decode("utf-8", "replace")
        p.stdout.close()
        p.stderr.close()
        p.stdin.close()
        self.assert_closed_after_one_page(p.returncode, out, err)
        self.assertIn("arrêt demandé", err)

    def test_sigterm_twice_is_harmless(self):
        p = spawn()
        time.sleep(0.4)
        p.send_signal(signal.SIGTERM)
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=10)
        self.assertEqual(p.returncode, 1)
        p.stdout.close()
        p.stderr.close()


class BackendBehaviour(FilterCase):
    """Le backend lit lentement, par petits morceaux, ou disparaît."""

    BIG = ("1200x1200:pattern=noise,seed=5", "1200x1200:pattern=grad")

    @classmethod
    def baseline(cls):
        rc, out, err = run(raster(*cls.BIG))
        assert rc == 0, err
        return out

    def test_slow_reader_gets_the_same_bytes(self):
        want = self.baseline()
        self.assertGreater(len(want), 256 * 1024, "l'essai doit dépasser largement la capacité d'un tuyau")
        p = spawn()
        feed(p, raster(*self.BIG))
        got, err, rc = drain(p, piece=1000, pause=0.0)
        self.assertEqual(rc, 0, err)
        self.assertEqual(got, want)

    def test_reader_that_pauses_midway(self):
        want = self.baseline()
        p = spawn()
        feed(p, raster(*self.BIG))
        head = p.stdout.read(5000)
        time.sleep(1.5)  # le filtre est bloqué sur un write() qui ne passe plus
        self.assertIsNone(p.poll())
        got, err, rc = drain(p)
        self.assertEqual(rc, 0, err)
        self.assertEqual(head + got, want)

    def test_backend_dies_at_any_moment(self):
        ras = raster(*self.BIG)
        for take in (0, 1, 100, 4096, 70000):
            with self.subTest(read_before_dying=take):
                p = spawn()
                feed(p, ras)
                if take:
                    p.stdout.read(take)
                p.stdout.close()
                p.wait(timeout=30)
                err = p.stderr.read().decode("utf-8", "replace")
                p.stderr.close()
                self.assertEqual(p.returncode, 1, f"SIGPIPE aurait donné -13 ; stderr : {err}")
                self.assertIn("ERROR:", err)


class BackChannel(FilterCase):
    """Le canal retour du backend (fd 3) : bavard, fermé d'emblée, ou absent ne change pas un octet de la sortie."""

    PAGES = ("1000x1000:pattern=noise,seed=2", "1000x1000:pattern=blocks")

    def test_chatty_back_channel(self):
        ras = raster(*self.PAGES)
        want = run(ras)[1]
        r, w = pipe_high()
        # Une URI qui n'est pas celle d'un backend USB : sur `usb:` le filtre attend que l'imprimante réponde à son écho avant
        # d'envoyer le travail, et ce « backend » bavard ne répond à rien (le cas usb est dans test_wait.py).
        p = spawn(pass_fd3=r, env={"DEVICE_URI": "ipp://localhost/chatty"})
        os.close(r)
        stop = threading.Event()

        def chatter():
            line = b"@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\f"
            try:
                while not stop.is_set():
                    os.write(w, line * 40)
                    time.sleep(0.0005)
            except OSError:
                pass

        t = threading.Thread(target=chatter, daemon=True)
        t.start()
        feed(p, ras)
        got, err, rc = drain(p, piece=4000, pause=0.0002)
        stop.set()
        t.join(timeout=5)
        os.close(w)
        self.assertEqual(rc, 0, err)
        self.assertEqual(got, want)

    def test_closed_back_channel_does_not_spin(self):
        ras = raster(*self.PAGES)
        want = run(ras)[1]
        r, w = pipe_high()
        # Le backend a fermé son côté : lecture = EOF immédiat. Sous Linux poll() annonce alors POLLHUP en continu, et un
        # filtre qui ne lâche pas ce descripteur tourne à vide. Sous macOS poll() ne rend la main que par intermittence
        # (mesuré : une soixantaine de réveils en 1,5 s sans la garde) : le CPU n'y trahit pas le défaut, la garde reste
        # valable et l'identité de la sortie est vérifiée partout.
        os.close(w)
        p = spawn(pass_fd3=r)
        os.close(r)
        feed(p, ras)
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        time.sleep(2.0)  # le test ne lit pas : le filtre attend dans poll() ; s'il tournait à vide, le CPU le dirait
        self.assertIsNone(p.poll())
        got, err, rc = drain(p)
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        cpu = (after.ru_utime + after.ru_stime) - (before.ru_utime + before.ru_stime)
        self.assertEqual(rc, 0, err)
        self.assertEqual(got, want)
        self.assertLess(cpu, 1.2, f"{cpu:.2f} s de CPU : le filtre tourne à vide sur un canal retour fermé")

    def test_back_channel_that_is_not_readable(self):
        # fd 3 ouvert mais en écriture seule : read() échoue (EBADF) ; le filtre l'abandonne sans faillir.
        ras = raster(*self.PAGES)
        want = run(ras)[1]
        r, w = pipe_high()
        p = spawn(pass_fd3=w)
        os.close(r)
        os.close(w)
        feed(p, ras)
        got, err, rc = drain(p)
        self.assertEqual(rc, 0, err)
        self.assertEqual(got, want)


if __name__ == "__main__":
    unittest.main()
