"""Les états de l'imprimante deviennent visibles dans CUPS : le VRAI binaire, lancé comme cupsd le lance, avec un descripteur 3
SCRIPTÉ (ce que le backend USB y écrit), et les lignes de stderr que cupsd lirait (STATE:, INFO:, DEBUG:).

La chaîne entière est prouvée de bout en bout : fd 3 -> lecteur d'emit.c -> puits -> analyseur ustatus -> table states ->
émetteur de printer -> log -> stderr. Aucun module n'est joué seul ici. Aucun test ne touche l'imprimante réelle ni le backend
usb : les trames sont des captures réelles (tests/unit/retour-reel/) ou fabriquées.

Pour que le filtre soit à l'écoute pendant que les trames arrivent, on ne lit pas sa sortie tant que le scénario joue : un
travail de deux grandes pages remplit le tuyau de stdout, le filtre reste dans sa boucle d'écriture (poll sur la sortie ET le
fd 3), exactement comme devant une imprimante qui n'avale plus. Le test lit ensuite la sortie, le filtre finit."""
import json
import os
import resource
import select
import signal
import subprocess
import threading
import time
import unittest

from m12w_e2e import FILTER, ROOT, FilterCase, _live, drain, feed, filter_env, pipe_high, raster, run

RETOUR = ROOT / "tests" / "unit" / "retour-reel"
BIG = ("1200x1200:pattern=noise,seed=5", "1200x1200:pattern=grad")  # bien plus qu'un tuyau : le filtre reste bloqué sur stdout

EN_41102 = "The printer is waiting for a sheet in the manual feed tray: load one."
FR_41102 = "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la."
IGNORED_10209 = "DEBUG: état ignoré : code 10209, imprimante en ligne"


def frame(code, online="FALSE", display="x", kind="DEVICE"):
    """Une trame d'état telle que le backend la rend : lignes en CR LF, FF à la fin."""
    on = f"ONLINE={online}\r\n" if online else ""
    return f'@PJL USTATUS {kind}\r\nCODE={code}\r\nDISPLAY="{display}"\r\n{on}\f'.encode()


def own(err):
    """Les lignes que le filtre écrit pour l'état : tout sauf PAGE: et les messages du travail lui-même."""
    return [ln for ln in err.splitlines() if ln.startswith(("STATE:", "INFO:", "DEBUG: état", "DEBUG: plafond", "DEBUG: raison"))]


def balanced(lines, final=True):
    """Chaque `STATE: -x-error` retire un `STATE: +x-error` posé ; jamais `STATE: none` ; jamais deux raisons à la fois
    (les évènements REMPLACENT l'état affiché) ; plus rien de posé à la fin. Rend le nombre maximal de raisons simultanées."""
    posed, peak = [], 0
    for ln in lines:
        if not ln.startswith("STATE: "):
            continue
        assert ln != "STATE: none", "jamais STATE: none (effacerait les raisons du backend)"
        sign, reason = ln[7], ln[8:]
        assert sign in "+-" and reason.endswith("-error") and reason[:-6].replace("-", "").isalpha(), ln
        if sign == "+":
            assert reason not in posed, f"{reason} posée deux fois"
            posed.append(reason)
            peak = max(peak, len(posed))
        else:
            assert reason in posed, f"{reason} retirée sans avoir été posée"
            posed.remove(reason)
    if final:
        assert not posed, f"encore posées à la fin : {posed}"
    return peak


def spawn_back(env=None):
    """Lance le filtre avec fd 3 = lecture d'un tuyau que le test alimente. Rend (processus, écriture du tuyau).
    Comme m12w_e2e.spawn, mais avec un environnement (M12W_T_*, LANG) que ce dernier ne permet pas de donner.

    DEVICE_URI vaut ici une URI qui n'est PAS celle d'un backend USB : ces tests prouvent la chaîne des états (fd 3 -> STATE:),
    avec un « backend » qui ne répond à aucun écho. Sur `usb:` ou `socket:` le filtre attend cette réponse avant d'envoyer le
    travail (tests/e2e/test_wait.py) et refuserait ces scénarios après T_PROBE_MS ; `ipp:` garde le comportement d'avant."""
    env = {"DEVICE_URI": "ipp://localhost/m12w-test", **(env or {})}
    r, w = pipe_high()
    try:
        os.fstat(3)
    except OSError:
        pass
    else:
        os.close(r)
        os.close(w)
        raise unittest.SkipTest("le descripteur 3 du processus de test est déjà pris")
    os.dup2(r, 3)
    try:
        p = subprocess.Popen([str(FILTER), "7", "sam", "essai", "1", ""], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, env=filter_env(env), pass_fds=(3,))
    finally:
        os.close(3)
        os.close(r)
    _live.append(p)
    return p, w


def script(w, items, close=True):
    """Joue `items` sur le tuyau, dans un fil : des octets s'écrivent, un nombre est une pause en secondes."""

    def go():
        try:
            for it in items:
                if isinstance(it, (int, float)):
                    time.sleep(it)
                else:
                    _write_all(w, it)
        except OSError:
            pass  # le filtre est parti : ce que certains scénarios provoquent
        finally:
            if close:
                try:
                    os.close(w)
                except OSError:
                    pass

    t = threading.Thread(target=go, daemon=True)
    t.start()
    return t


def _write_all(fd, data):
    view = memoryview(data)
    while view:
        view = view[os.write(fd, view):]


class Stderr:
    """Lit stderr du filtre PENDANT qu'il tourne (les attentes « la ligne est-elle déjà là ? »), puis rend le reste."""

    def __init__(self, p):
        self.p = p
        self.buf = b""

    def pump(self, timeout):
        r, _, _ = select.select([self.p.stderr], [], [], timeout)
        if r:
            chunk = os.read(self.p.stderr.fileno(), 65536)
            self.buf += chunk
            return bool(chunk)
        return False

    def wait_for(self, text, timeout):
        end = time.monotonic() + timeout
        while text.encode() not in self.buf:
            left = end - time.monotonic()
            if left <= 0:
                return False
            self.pump(min(left, 0.05))
        return True

    def text(self):
        return self.buf.decode("utf-8", "replace")


def finish(p, seen):
    """Lit la sortie puis le reste de stderr ; rend (stdout, stderr complet, code)."""
    out, err, rc = drain(p)
    return out, seen.text() + err, rc


class States(FilterCase):
    ras = None
    want = None

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.ras = raster(*BIG)
        cls.want = run(cls.ras)[1]
        assert len(cls.want) > 256 * 1024, "le travail doit dépasser largement la capacité d'un tuyau"

    def play(self, items, env=None, settle=0.4, close=True):
        """Le filtre tourne, bloqué sur stdout ; `items` s'écrivent sur fd 3 ; PUIS on lit la sortie. Rend (stdout, stderr, code)."""
        p, w = spawn_back(env)
        feed(p, self.ras)
        seen = Stderr(p)
        time.sleep(settle)
        t = script(w, items, close)
        t.join(timeout=120)
        self.assertFalse(t.is_alive(), "le scénario ne finit pas")
        out, err, rc = finish(p, seen)
        return out, err, rc

    # ------------------------------------------------------------------ captures réelles

    def test_real_capture_manual_job(self):
        """La séquence RÉELLE du 26/10 (travail manuel de 2 pages) rejouée à ses heures : seul 41102 se voit, posé avec son
        texte, puis retiré à la fin du travail ; rien d'autre en STATE."""
        events = [(e["t"], bytes.fromhex(e["hex"])) for e in map(json.loads, (RETOUR / "essai-A-manuel-chronologie.jsonl").read_text().splitlines())
                  if e["ev"] == "back"]
        self.assertEqual(b"".join(b for _, b in events), (RETOUR / "essai-A-manuel-JOB-START-41102.bin").read_bytes())
        items, prev = [], events[0][0]
        for t, data in events:
            items += [t - prev, data]
            prev = t
        out, err, rc = self.play(items)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want, "les octets du flux ne dépendent pas de ce que dit l'imprimante")
        self.assertEqual(own(err), [IGNORED_10209, "STATE: +media-needed-error", "INFO: " + EN_41102,
                                    "STATE: -media-needed-error", "INFO:"])
        self.assertEqual([ln for ln in own(err) if ln.startswith("STATE:")], ["STATE: +media-needed-error", "STATE: -media-needed-error"])
        self.assertEqual(balanced(own(err)), 1)
        self.assertLess(err.index("STATE: +media-needed-error"), err.index("STATE: -media-needed-error"))
        self.assertEqual(err.count("PAGE: "), 2)  # le comptage des pages de cupsd n'a pas bougé

    def _real_p5(self, stem):
        """Rejoue une capture du 27/10 (P5) dans l'ordre et au rythme des trames réelles, les pauses plafonnées à 0,4 s (un travail
        réel dure 7 s : seul l'ORDRE compte ici). Rend (stdout, stderr, code)."""
        events = [(e["t"], bytes.fromhex(e["hex"])) for e in map(json.loads, (RETOUR / f"{stem}-chronologie.jsonl").read_text().splitlines())
                  if e["ev"] == "back"]
        self.assertEqual(b"".join(b for _, b in events), (RETOUR / f"{stem}.bin").read_bytes())
        items, prev = [], events[0][0]
        for t, data in events:
            items += [min(t - prev, 0.4), data]
            prev = t
        return self.play(items)

    def test_real_capture_auto_job_says_nothing(self):
        """Le travail RÉEL d'une page en Auto (27/10, P5) : INFO STATUS 10209, ECHO, DEVICE 10023, JOB START, PAGE `1`, JOB END
        RESULT=OK PAGES=1, DEVICE 10209. L'imprimante n'a rien à dire : aucune raison posée, pas un INFO:, le flux inchangé ; les seuls
        témoins sont les deux lignes DEBUG du 10209 (celle du début, celle de la fin : le 10023 « prêt » les sépare)."""
        out, err, rc = self._real_p5("travail-auto-1page")
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want, "les octets du flux ne dépendent pas de ce que dit l'imprimante")
        self.assertEqual(own(err), [IGNORED_10209, IGNORED_10209])
        self.assertEqual(balanced(own(err)), 0)
        self.assertEqual(err.count("PAGE: "), 2)

    def test_real_capture_page_held_in_manual_tray(self):
        """La page tenue au bac manuel (27/10, P5) : le code réel est 41104 « Normal » ONLINE=FALSE (le 26/10 : 41102). Même état
        affiché, même texte ; l'imprimante ne dit plus rien ensuite, la raison reste posée jusqu'à la fin du travail."""
        out, err, rc = self._real_p5("travail-manuel-page-tenue-41104")
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), [IGNORED_10209, "STATE: +media-needed-error", "INFO: " + EN_41102,
                                    "STATE: -media-needed-error", "INFO:"])
        self.assertEqual(balanced(own(err)), 1)

    def test_real_capture_in_french(self):
        out, err, rc = self.play([(RETOUR / "essai-A-manuel-JOB-START-41102.bin").read_bytes()], env={"LANG": "fr_FR.UTF-8"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), [IGNORED_10209, "STATE: +media-needed-error", "INFO: " + FR_41102,
                                    "STATE: -media-needed-error", "INFO:"])

    def test_language_follows_posix_priority(self):
        raw = (RETOUR / "etat-41102-apres-travail.bin").read_bytes()
        for env, text in (({"LC_ALL": "C", "LANG": "fr_FR.UTF-8"}, EN_41102), ({"LC_MESSAGES": "fr", "LANG": "en_US"}, FR_41102),
                          ({"LC_ALL": "fr_CA.UTF-8"}, FR_41102), ({}, EN_41102)):
            with self.subTest(env=env):
                _, err, rc = self.play([raw], env=env)
                self.assertEqual(rc, 0, err)
                self.assertEqual(own(err)[:2], ["STATE: +media-needed-error", "INFO: " + text])

    def test_every_real_capture_is_safe(self):
        """Toutes les captures réelles, d'un seul tenant : rien ne casse, rien n'est inventé."""
        want = {"repos-10209.bin": [IGNORED_10209], "pagecount-seul-sans-trame-d-etat.bin": [],
                "echo-jeton-avec-pagecount-perime.bin": [], "pagecount-puis-info-status.bin": [IGNORED_10209],
                "deux-INFO-STATUS-dont-une-perimee.bin": [IGNORED_10209]}
        for name, lines in want.items():
            with self.subTest(capture=name):
                out, err, rc = self.play([(RETOUR / name).read_bytes()])
                self.assertEqual(rc, 0, err)
                self.assertEqual(out, self.want)
                self.assertEqual(own(err), lines)

    # ------------------------------------------------------------------ changements d'état

    def test_ready_clears_what_we_posed(self):
        out, err, rc = self.play([frame(41102), 0.7, frame(10023, "TRUE")])
        self.assertEqual(rc, 0, err)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    def test_stale_unknown_status_does_not_clear_a_state(self):
        """Une réponse périmée (10209 « en ligne », inconnu) ne défait pas une trame plus récente : une ligne DEBUG, pas un retrait."""
        out, err, rc = self.play([frame(41102), 0.7, frame(10209, "TRUE", kind="DEVICE"), 0.2])
        self.assertEqual(rc, 0, err)
        lines = own(err)
        self.assertEqual(lines[:3], ["STATE: +media-needed-error", "INFO: " + EN_41102, IGNORED_10209])
        self.assertEqual(lines[3:], ["STATE: -media-needed-error", "INFO:"], "le retrait n'arrive qu'à la fin du travail")

    def test_nine_distinct_states_in_a_row(self):
        """Neuf états différents à la suite (sept raisons, dont deux textes d'une même raison) : jamais plus d'une raison posée
        à la fois, tout est retiré à la fin, le flux est identique."""
        codes = [40021, 40060, 40120, 40600, 41003, 42001, 50005, 41300, 40099, 12345, 41102]
        items = []
        for c in codes:
            items += [frame(c), 0.12]
        out, err, rc = self.play(items, env={"M12W_T_DEBOUNCE_MS": "50"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        lines = own(err)
        self.assertEqual(balanced(lines), 1)
        reasons = {ln[8:-6] for ln in lines if ln.startswith("STATE: +")}
        self.assertEqual(reasons, {"cover-open", "other", "media-needed", "toner-empty", "media-empty", "media-jam",
                                   "connecting-to-device"})
        self.assertIn("INFO: Printer offline (code 12345)", lines)
        self.assertIn("INFO: The printer is waiting for paper: check the paper tray. (code 41300)", lines)
        self.assertEqual(lines[-2:], ["STATE: -media-needed-error", "INFO:"])

    # ------------------------------------------------------------------ canal hostile

    def test_trapped_title_and_display_make_no_state(self):
        hostile = [b'@PJL USTATUS JOB\r\nSTART\r\nNAME="x CODE=40021"\r\n\f',
                   frame(10001, "TRUE", display="ZZ-SECRET-ZZ\r\nSTATE: +evil-error\r\nINFO: pwned"),
                   b'@PJL USTATUS DEVICE\r\nDISPLAY="CODE=40021"\r\nONLINE=FALSE\r\n\f']
        out, err, rc = self.play(hostile)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), [])
        for bad in ("SECRET", "evil", "pwned", "40021"):
            self.assertNotIn(bad, err)

    def test_printer_text_never_reaches_stderr(self):
        out, err, rc = self.play([frame(41102, display="ZZ-SECRET-ZZ éè \x1b[31m")])
        self.assertEqual(rc, 0, err)
        self.assertNotIn("SECRET", err)
        self.assertEqual(own(err)[:2], ["STATE: +media-needed-error", "INFO: " + EN_41102])

    def test_flood_of_identical_frames(self):
        """10 000 trames identiques (650 Ko, bien plus qu'un tuyau) : UNE pose, le flux identique, le CPU borné."""
        flood = [frame(41102) * 100] * 100
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        out, err, rc = self.play(flood)
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])
        cpu = (after.ru_utime + after.ru_stime) - (before.ru_utime + before.ru_stime)
        self.assertLess(cpu, 4.0, f"{cpu:.2f} s de CPU pour la rafale")

    def test_flood_of_alternating_frames(self):
        """5 Mo de trames VALIDES qui alternent entre deux états, sans une pause : l'anti-rebond (500 ms) borne ce qui s'écrit, le
        flux reste identique, le CPU est borné. C'est le canal bavard le plus méchant que le backend puisse produire."""
        blob = (frame(41102) + frame(40021)) * 400
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        t0 = time.monotonic()
        out, err, rc = self.play([blob] * 100)
        elapsed = time.monotonic() - t0
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        lines = own(err)
        written = [ln for ln in lines if ln.startswith(("STATE:", "INFO:"))]
        # au plus un changement (3 lignes) par délai d'anti-rebond écoulé, plus le premier, plus le retrait final (2 lignes)
        self.assertLessEqual(len(written), 3 * (int(elapsed / 0.5) + 2) + 2, f"{len(written)} lignes en {elapsed:.1f} s")
        self.assertEqual(lines[-2].startswith("STATE: -"), True, lines[-4:])
        self.assertEqual(lines[-1], "INFO:")
        balanced(lines)
        cpu = (after.ru_utime + after.ru_stime) - (before.ru_utime + before.ru_stime)
        self.assertLess(cpu, 4.0, f"{cpu:.2f} s de CPU pour la rafale")

    def test_line_cap_then_one_debug_line(self):
        """Deux états qui alternent à chaque changement : 200 lignes STATE:/INFO: au plus par travail, UNE ligne DEBUG, puis le
        silence ; le retrait final passe outre le plafond, et le flux reste identique. Lent par nature (≥ 50 ms entre deux
        changements, le plancher de l'anti-rebond)."""
        items = []
        for i in range(78):
            items += [frame(41102 if i % 2 == 0 else 40021), 0.1]
        out, err, rc = self.play(items, env={"M12W_T_DEBOUNCE_MS": "50"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        lines = own(err)
        state_info = [ln for ln in lines if ln.startswith(("STATE:", "INFO:"))]
        self.assertEqual(len(state_info), 202, "200 lignes comptées + le retrait final (STATE: - et INFO: vide)")
        debug = [ln for ln in lines if ln.startswith("DEBUG:")]
        self.assertEqual(len(debug), 1, debug)
        self.assertIn("plafond de 200 lignes d'état pour ce travail", debug[0])
        self.assertIn("refusé en entier", debug[0])
        self.assertEqual(lines[-2:], ["STATE: -media-needed-error", "INFO:"])
        self.assertEqual(balanced(lines), 1)
        self.assertLess(len(err), 40000, "stderr borné : le filtre ne doit jamais remplir le tuyau que cupsd lit")

    def test_hostile_durations_never_hang_or_disappear(self):
        for value in ("garbage", "", "0", "-5", "99999999999999999999", "1e3", " 7", "0x10"):
            with self.subTest(M12W_T_DEBOUNCE_MS=value):
                out, err, rc = self.play([frame(41102), 0.2, frame(40021), 0.2], env={"M12W_T_DEBOUNCE_MS": value, "M12W_T_CLOSE_MS": value})
                self.assertEqual(rc, 0, err)
                self.assertEqual(out, self.want)
                balanced(own(err))
                self.assertEqual(own(err)[:2], ["STATE: +media-needed-error", "INFO: " + EN_41102])

    # ------------------------------------------------------------------ anti-rebond piloté par l'horloge

    def test_deferred_state_is_written_by_the_idle_tick(self):
        """Un changement qui arrive dans le délai d'anti-rebond est DIFFÉRÉ, puis écrit au réveil suivant de poll() sans qu'aucun
        octet ne vienne : le filtre est bloqué sur sa sortie, le temps seul le décide."""
        p, w = spawn_back()
        feed(p, self.ras)
        seen = Stderr(p)
        time.sleep(0.4)
        os.write(w, frame(41102))
        self.assertTrue(seen.wait_for("STATE: +media-needed-error", 5), seen.text())
        time.sleep(0.1)
        os.write(w, frame(40021))
        seen.wait_for("STATE: +cover-open-error", 0.15)
        self.assertNotIn("cover-open", seen.text(), "écrit trop tôt : l'anti-rebond (500 ms) n'a pas joué")
        self.assertTrue(seen.wait_for("STATE: +cover-open-error", 5), "le changement différé n'a jamais été écrit : " + seen.text())
        os.close(w)
        out, err, rc = finish(p, seen)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error",
                                    "STATE: +cover-open-error", "INFO: The printer cover is open: close it.",
                                    "STATE: -cover-open-error", "INFO:"])

    def test_flapping_inside_the_delay_writes_nothing(self):
        out, err, rc = self.play([frame(41102), 0.05, frame(10023, "TRUE"), 0.05, frame(41102), 0.05])
        self.assertEqual(rc, 0, err)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    def test_two_frames_read_together_then_close_show_the_last_state(self):
        """Deux trames d'un même bloc : la seconde tombe dans le délai d'anti-rebond de la première, donc elle est DIFFÉRÉE ; puis le
        canal se ferme. Plus aucune trame ne viendra la remplacer : elle doit s'écrire tout de suite, et l'affichage finit égal au
        dernier état lu (avant, le différé était jeté par `finish` : seul le premier état était affiché). Trace : le rouge
        intermittent de test_nine_distinct_states_in_a_row, quand le filtre, retardé, lisait ses deux dernières trames d'un bloc.
        Le flux d'impression, lui, ne change pas d'un octet."""
        out, err, rc = self.play([frame(12345) + frame(41102), 0.12], env={"M12W_T_DEBOUNCE_MS": "50"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +other-error", "INFO: Printer offline (code 12345)", "STATE: -other-error",
                                    "STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    def test_close_inside_the_debounce_window_writes_the_deferred_state(self):
        """Le canal se ferme 0,1 s après la trame qui avait été différée, bien avant la fin du délai d'anti-rebond (500 ms par défaut) :
        elle s'écrit à la fermeture, sans attendre. (Le premier correctif envisagé, un réveil du puits à la fin de fichier, la perdait
        encore : le délai n'était pas écoulé.)"""
        out, err, rc = self.play([frame(41102), 0.1, frame(40021), 0.1])
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error",
                                    "STATE: +cover-open-error", "INFO: The printer cover is open: close it.", "STATE: -cover-open-error",
                                    "INFO:"])

    def test_close_with_nothing_deferred_writes_nothing_more(self):
        """Témoin : un canal qui se ferme alors qu'aucun changement n'est différé n'ajoute aucune ligne (ni état, ni INFO:)."""
        out, err, rc = self.play([frame(41102), 0.7])
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    # ------------------------------------------------------------------ canal qui se ferme, qui manque

    def test_channel_closes_midway(self):
        out, err, rc = self.play([frame(41102), 0.3])  # le script ferme le tuyau en finissant
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    def test_no_channel_no_state_lines(self):
        rc, out, err = run(self.ras)
        self.assertEqual(rc, 0, err)
        self.assertEqual(own(err), [])

    def test_empty_channel_is_not_a_failure(self):
        out, err, rc = self.play([])
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, self.want)
        self.assertEqual(own(err), [])

    # ------------------------------------------------------------------ fin de travail et signaux

    def assert_posed_stop_then_retracted(self, lines):
        """La pose, le message d'arrêt du filtre (INFO: arrêt demandé…, écrit par run() depuis avant P1), PUIS le retrait de main() :
        le retrait vient après, sinon le message d'arrêt resterait affiché dans la file quand le travail est fini."""
        self.assertEqual(len(lines), 5, lines)
        self.assertEqual(lines[:2], ["STATE: +media-needed-error", "INFO: " + EN_41102])
        self.assertTrue(lines[2].startswith("INFO: arrêt demandé"), lines)
        self.assertEqual(lines[3:], ["STATE: -media-needed-error", "INFO:"])

    def test_sigterm_retires_the_reason_when_the_filter_exits_cleanly(self):
        p, w = spawn_back()
        feed(p, self.ras)
        seen = Stderr(p)
        time.sleep(0.4)
        os.write(w, frame(41102))
        self.assertTrue(seen.wait_for("INFO: " + EN_41102, 5), seen.text())
        os.kill(p.pid, signal.SIGTERM)
        out, err, rc = finish(p, seen)  # on lit : le backend « avale », le filtre finit son travail en cours puis s'arrête
        os.close(w)
        self.assertEqual(rc, 1, err)  # un arrêt demandé n'est pas un succès du travail
        self.assertNotIn(rc, (-signal.SIGTERM, -signal.SIGPIPE))
        self.assert_posed_stop_then_retracted(own(err))

    def test_sigterm_with_a_stalled_backend_still_retires_the_reason(self):
        p, w = spawn_back()
        feed(p, self.ras)
        seen = Stderr(p)
        time.sleep(0.4)
        os.write(w, frame(41102))
        self.assertTrue(seen.wait_for("INFO: " + EN_41102, 5), seen.text())
        os.kill(p.pid, signal.SIGTERM)
        t0 = time.monotonic()
        p.wait(timeout=15)  # la sortie n'est pas lue : le filtre renonce après sa grâce de 2 s
        self.assertLess(time.monotonic() - t0, 8)
        err = seen.text() + p.stderr.read().decode("utf-8", "replace")
        os.close(w)
        p.stdout.close()
        p.stderr.close()
        self.assertEqual(p.returncode, 1, err)
        self.assert_posed_stop_then_retracted(own(err))

    def test_sigkill_leaves_the_reason_posed(self):
        """Mesure de CE banc, pas une promesse : un SIGKILL ne laisse aucune chance de retirer la raison. Si cupsd la garde ensuite
        sur la file, c'est la mesure P5 sur le vrai cupsd (PLAN.md F16) ; ici on fixe seulement ce que le filtre écrit."""
        p, w = spawn_back()
        feed(p, self.ras)
        seen = Stderr(p)
        time.sleep(0.4)
        os.write(w, frame(41102))
        self.assertTrue(seen.wait_for("INFO: " + EN_41102, 5), seen.text())
        p.kill()
        p.wait(timeout=10)
        err = seen.text() + p.stderr.read().decode("utf-8", "replace")
        os.close(w)
        p.stdout.close()
        p.stderr.close()
        self.assertEqual(p.returncode, -signal.SIGKILL)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102])

    def test_a_failed_job_retires_the_reason_too(self):
        """Un raster tronqué fait échouer le travail (sortie 1) : la raison posée pendant le travail est retirée quand même."""
        p, w = spawn_back()
        cut = raster(*BIG)[:2_000_000]
        feed(p, cut)
        seen = Stderr(p)
        time.sleep(0.4)
        t = script(w, [frame(41102), 0.3])
        t.join(timeout=30)
        out, err, rc = finish(p, seen)
        self.assertEqual(rc, 1, err)
        self.assertEqual(own(err), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])


if __name__ == "__main__":
    unittest.main()
