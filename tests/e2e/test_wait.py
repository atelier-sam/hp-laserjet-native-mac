"""La sonde de vie et l'attente d'intervention AVANT d'envoyer le travail : le VRAI binaire, lancé comme cupsd le lance, avec un
descripteur 3 SCRIPTÉ qui joue l'imprimante (un faux backend) et DEVICE_URI d'un backend USB.

Rien ne touche l'imprimante réelle ni le backend usb : le « retour » est un tuyau que le test écrit, et la réponse à l'écho est
fabriquée à partir du jeton que le filtre vient d'écrire sur stdout (c'est ce que fait l'imprimante : 75 ms au repos).

Le filtre écrit le préambule en deux fois quand le canal est vivant : jusqu'à `@PJL INFO STATUS` + la ligne `@PJL ECHO <jeton>`
(écriture 1), puis, si l'imprimante a répondu ET qu'elle est prête, la suite exacte du préambule de HP et les pages (écriture 2).
Tout refus laisse donc EXACTEMENT l'écriture 1 sur stdout, jamais un octet de travail ni un UEL isolé.

Durées : variables M12W_T_* (plancher 50 ms) pour que chaque scénario se joue en quelques secondes. Chaque test est borné
(délais explicites sur chaque attente) et chaque refus a son témoin positif juste à côté : un refus qui n'a jamais été vu
autrement que refusé ne prouve rien."""
import fcntl
import os
import re
import select
import signal
import struct
import subprocess
import sys
import termios
import threading
import time
import unittest

from m12w_e2e import EPILOGUE, FILTER, ONE_PAGE, FilterCase, _live, chunks, filter_env, pipe_high, raster, run, split_stream

INFO_STATUS = b"@PJL INFO STATUS\r\n"
USB = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=0000000000000000"
EN_41102 = "The printer is waiting for a sheet in the manual feed tray: load one."
# M12W_T_JOBEND_MS court : une imprimante qui répond à l'écho est attendue, après l'épilogue, jusqu'à son JOB END (60 s par défaut) ;
# les tests qui ne s'occupent pas de cette attente finissent donc par son échéance (WARNING, sortie 0) au bout de 300 ms.
SHORT = {"M12W_T_PROBE_SOFT_MS": "150", "M12W_T_PROBE_MS": "900", "M12W_T_ATTENTION_PRE_MS": "1500", "M12W_T_DEBOUNCE_MS": "50",
         "M12W_T_JOBEND_MS": "300"}
TOKEN_RE = re.compile(rb"@PJL ECHO ([0-9A-Za-z_-]{1,40})\r\n")


def frame(code, online="FALSE", kind="DEVICE"):
    return f'@PJL USTATUS {kind}\r\nCODE={code}\r\nDISPLAY="x"\r\nONLINE={online}\r\n\f'.encode()


def echo(token):
    """La réponse de l'imprimante à `@PJL ECHO <jeton>` : la ligne reprise telle quelle, puis FF."""
    return b"@PJL ECHO " + token.encode() + b"\r\n\f"


def own(err):
    return [ln for ln in err.splitlines() if ln.startswith(("STATE:", "INFO:", "ERROR:", "DEBUG: état", "DEBUG: plafond"))]


class Rig:
    """Un filtre lancé comme cupsd, fd 3 = l'imprimante jouée par le test. Un fil lit stdout et un autre stderr EN CONTINU : le
    test voit ce qui est déjà parti à tout instant (c'est tout l'objet : « rien de plus n'a été écrit »)."""

    def __init__(self, ras, env=None, uri=USB, fd3="pipe", options="", args=None, feed=True, hold=False):
        self.out = bytearray()
        self.err = bytearray()
        self.lock = threading.Lock()
        self.t0 = time.monotonic()
        self.w = None
        # Octets que le fil de stdout a le droit de lire encore (None = tout). Un test qui le met à 0 fait REMPLIR le tuyau de
        # sortie : le filtre se bloque au milieu d'un tampon, comme devant un backend dont l'imprimante n'avale plus (D2).
        self.allow = 0 if hold else None
        e = filter_env(dict(SHORT, **(env or {})))
        if uri is None:
            del e["DEVICE_URI"]
        else:
            e["DEVICE_URI"] = uri
        cmd = [str(FILTER), "7", "sam", "essai", "1", options]
        try:
            os.fstat(3)
        except OSError:
            pass
        else:
            raise unittest.SkipTest("le descripteur 3 du processus de test est déjà pris")
        r = None
        if fd3 == "pipe":
            r, self.w = pipe_high()
        elif fd3 == "writeonly":
            r, self.w = pipe_high()
            r, self.w = self.w, r  # le filtre reçoit le bout d'ÉCRITURE ; le test garde la lecture
        elif fd3 == "devnull":
            low = os.open(os.devnull, os.O_RDONLY)
            r = fcntl.fcntl(low, fcntl.F_DUPFD, 10)  # jamais le descripteur 3 lui-même (dup2(3, 3) ne ferait rien)
            os.close(low)
        elif fd3 == "none":
            pass
        else:
            raise ValueError(fd3)
        if r is not None:
            os.dup2(r, 3)
        try:
            self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e,
                                      pass_fds=(3,) if r is not None else ())
        finally:
            if r is not None:
                os.close(3)
                os.close(r)
        _live.append(self.p)
        self.readers = [threading.Thread(target=self._read, args=(stream, buf), daemon=True)
                        for stream, buf in ((self.p.stdout, self.out), (self.p.stderr, self.err))]
        for th in self.readers:
            th.start()
        if feed:
            threading.Thread(target=self._feed, args=(ras,), daemon=True).start()

    def _read(self, stream, buf):
        gated = buf is self.out  # seul stdout peut être retenu : stderr est toujours lu, le test voit ce que le filtre dit
        try:
            while True:
                room = None
                if gated:
                    if not select.select([stream.fileno()], [], [], 0.02)[0]:
                        continue
                    # Le droit de lire est regardé APRÈS l'attente de données : sinon des octets arrivés pendant le select, après un
                    # hold(), seraient lus quand même (et le compte des octets autorisés deviendrait négatif).
                    with self.lock:
                        room = self.allow
                    if room is not None and room <= 0:
                        time.sleep(0.005)
                        continue
                b = os.read(stream.fileno(), 65536 if room is None else min(65536, room))
                if not b:
                    return
                with self.lock:
                    buf += b
                    if gated and self.allow is not None:
                        self.allow = max(0, self.allow - len(b))
        except (OSError, ValueError):
            return

    def _feed(self, ras):
        try:
            self.p.stdin.write(ras)
            self.p.stdin.close()
        except (BrokenPipeError, ValueError, OSError):
            pass  # le filtre a refusé avant la fin de l'entrée : c'est ce que certains tests provoquent

    def send(self, data, last=False):
        """Entrée pilotée à la main (Rig(feed=False)) : le test choisit quand chaque page arrive."""
        try:
            self.p.stdin.write(data)
            self.p.stdin.flush()
            if last:
                self.p.stdin.close()
        except (BrokenPipeError, ValueError, OSError):
            pass

    # ------------------------------------------------------------------ retenir ou lâcher la sortie du filtre

    def hold(self):
        """Plus un octet de stdout n'est lu : le tuyau se remplit, le filtre se bloque dès qu'il a plus à écrire que la place."""
        with self.lock:
            self.allow = 0

    def sip(self, n):
        """Autorise la lecture de n octets de plus (le tuyau se vide d'autant : le filtre accepte des octets, puis se rebloque)."""
        with self.lock:
            self.allow = (self.allow or 0) + n  # None (tout est lu) ne se retient pas par sip : hold() d'abord

    def release(self):
        with self.lock:
            self.allow = None

    def take(self, n):
        """Lit n octets de stdout SOI-MÊME, tout de suite (le fil de lecture est retenu par hold()) : le test sait alors exactement
        combien d'octets ont quitté le tuyau. Rend le nombre d'octets lus (moins que n si le tuyau n'en avait pas autant)."""
        fd = self.p.stdout.fileno()
        got = 0
        while got < n:
            try:
                b = os.read(fd, n - got)
            except (BlockingIOError, OSError):
                break
            if not b:
                break
            with self.lock:
                self.out += b
            got += len(b)
        return got

    def unread(self):
        """Octets qui sont dans le tuyau de stdout, écrits par le filtre et pas encore lus par le test."""
        return struct.unpack("i", fcntl.ioctl(self.p.stdout.fileno(), termios.FIONREAD, b"\0\0\0\0"))[0]

    # ------------------------------------------------------------------ ce que le test voit

    def stdout(self):
        with self.lock:
            return bytes(self.out)

    def stderr(self):
        with self.lock:
            return bytes(self.err).decode("utf-8", "replace")

    def token(self, timeout=10.0):
        """Le jeton de la ligne d'écho, dès qu'elle est sur stdout."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            m = TOKEN_RE.search(self.stdout())
            if m:
                return m.group(1).decode()
            if self.p.poll() is not None and not TOKEN_RE.search(self.stdout()):
                return None
            time.sleep(0.005)
        return None

    def say(self, *items):
        """Écrit sur fd 3 (ce que l'imprimante dit). Un nombre = une pause en secondes. Rend False si le filtre a fermé son bout."""
        for it in items:
            if isinstance(it, (int, float)):
                time.sleep(it)
                continue
            if self.w is None:
                return False
            try:
                os.write(self.w, it)
            except OSError:
                return False
        return True

    def hang_up(self):
        if self.w is not None:
            try:
                os.close(self.w)
            except OSError:
                pass
            self.w = None

    def wait(self, timeout=20.0):
        try:
            rc = self.p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait()
            raise AssertionError(f"le filtre ne finit pas en {timeout} s. stderr : {self.stderr()}")
        for th in self.readers:
            th.join(timeout=5)  # EOF sur les deux tuyaux : tout ce que le filtre a écrit est dans nos tampons
        return rc

    def elapsed(self):
        return time.monotonic() - self.t0

    def close(self):
        self.release()
        self.hang_up()

    def epilogue_seen(self):
        return self.stdout().endswith(EPILOGUE)

    def wait_epilogue(self, timeout=15.0):
        """Rend l'instant (monotone) où l'épilogue est sur stdout, c'est-à-dire où le filtre a fini d'écrire son travail."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.epilogue_seen():
                return time.monotonic()
            if self.p.poll() is not None:
                break
            time.sleep(0.002)
        return time.monotonic() if self.epilogue_seen() else None

    def exit_time(self, timeout=20.0):
        """Rend l'instant (monotone) où le filtre est sorti, ou None s'il vit encore après `timeout` secondes. Ne tue pas."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.p.poll() is not None:
                return time.monotonic()
            time.sleep(0.002)
        return None


def with_echo(ref, token):
    """Le préambule de HP, plus la seule ligne d'écho, juste après `@PJL INFO STATUS`."""
    return ref.replace(INFO_STATUS, INFO_STATUS + b"@PJL ECHO " + token.encode() + b"\r\n", 1)


class Wait(FilterCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.ras = raster("300x300:pattern=blocks")
        rc, cls.ref, err = run(cls.ras)  # sans fd 3 : aucune porte, le flux de HP à l'octet
        assert rc == 0, err
        cls.split = cls.ref.index(INFO_STATUS) + len(INFO_STATUS)

    def rig(self, **kw):
        r = Rig(self.ras, **kw)
        self.addCleanup(r.close)
        return r

    def answered(self, **kw):
        """TÉMOIN POSITIF : une imprimante qui répond à l'écho tout de suite ; le travail sort en entier. Rend (rig, jeton)."""
        r = self.rig(**kw)
        tok = r.token()
        self.assertIsNotNone(tok, r.stderr())
        r.say(echo(tok))
        self.assertEqual(r.wait(), 0, r.stderr())
        return r, tok

    def refused(self, r, rc_wanted=1):
        """Un refus : code 1 et sur stdout EXACTEMENT l'écriture 1 (le préambule de HP jusqu'à INFO STATUS + la ligne d'écho)."""
        rc = r.wait()
        err = r.stderr()
        self.assertEqual(rc, rc_wanted, err)
        tok = r.token(0.1)
        self.assertIsNotNone(tok, "la ligne d'écho n'est jamais partie")
        self.assertEqual(r.stdout(), self.ref[:self.split] + b"@PJL ECHO " + tok.encode() + b"\r\n",
                         "un refus ne laisse que l'écriture 1 : ni JOB, ni ENTER LANGUAGE, ni START_DOC, ni UEL isolé")
        for tail in (b"@PJL JOB", b"ENTER LANGUAGE", b"JZJZ", b"@PJL EOJ"):
            self.assertNotIn(tail, r.stdout())
        return err

    # ------------------------------------------------------------------ l'imprimante répond

    def test_answer_lets_the_job_go_out(self):
        r, tok = self.answered()
        self.assertEqual(r.stdout(), with_echo(self.ref, tok), "le flux de HP à l'octet, plus la seule ligne d'écho")
        self.assertEqual(own(r.stderr()), [])
        self.assertLess(r.elapsed(), 5.0)

    def test_the_token_is_unique_and_well_formed(self):
        seen = set()
        for _ in range(3):
            r = self.rig()
            tok = r.token()
            self.assertIsNotNone(tok)
            self.assertRegex(tok, r"^[0-9a-f-]{1,40}$")
            self.assertTrue(tok.startswith(f"{r.p.pid:x}-"), f"{tok} ne commence pas par le pid du filtre ({r.p.pid:x})")
            self.assertNotIn(tok, seen)
            seen.add(tok)
            r.say(echo(tok))
            self.assertEqual(r.wait(), 0, r.stderr())

    def test_the_answer_may_come_with_the_state_frames(self):
        """Trame d'état AVANT l'écho (prêt) : la dernière trame vue décide ; prêt = le travail part."""
        r = self.rig()
        tok = r.token()
        r.say(frame(10001, "TRUE"), echo(tok))
        self.assertEqual(r.wait(), 0, r.stderr())
        self.assertEqual(r.stdout(), with_echo(self.ref, tok))

    def test_manual_duplex_goes_through_the_same_gate(self):
        ras = raster("300x300:pattern=blocks", "300x300:pattern=grad")
        ref = run(ras, options="sides=two-sided-long-edge")[1]
        r = Rig(ras, options="sides=two-sided-long-edge")
        self.addCleanup(r.close)
        tok = r.token()
        self.assertIsNotNone(tok, r.stderr())
        r.say(echo(tok))
        self.assertEqual(r.wait(), 0, r.stderr())
        self.assertEqual(r.stdout(), with_echo(ref, tok))
        # ... et muette, la même porte refuse : aucun octet de travail
        m = Rig(ras, options="sides=two-sided-long-edge")
        self.addCleanup(m.close)
        self.assertEqual(m.wait(), 1)
        tok = m.token(0.1)
        self.assertEqual(m.stdout(), ref[:ref.index(INFO_STATUS) + len(INFO_STATUS)] + b"@PJL ECHO " + tok.encode() + b"\r\n")

    # ------------------------------------------------------------------ l'imprimante ne répond pas

    def test_mute_printer_is_refused_with_nothing_but_write_one(self):
        r = self.rig()
        err = self.refused(r)
        lines = own(err)
        self.assertEqual(len(lines), 3, lines)  # le message doux, l'ERROR, puis l'effacement du message doux à la sortie
        self.assertTrue(lines[0].startswith("INFO: l'imprimante ne répond pas encore"), lines)
        self.assertTrue(lines[1].startswith("ERROR: l'imprimante ne répond pas (aucune réponse en"), lines)
        self.assertEqual(lines[2], "INFO:")
        self.assertIn("éteignez-la puis rallumez-la", lines[1])
        self.assertIn("allumée et reliée", lines[1])
        self.assertGreaterEqual(r.elapsed(), 0.85, "refusé avant l'échéance")
        self.assertLess(r.elapsed(), 6.0)

    def test_mute_with_default_durations_is_not_instant(self):
        """Témoin du témoin : sans M12W_T_*, la patience par défaut est longue (45 s) ; on ne l'attend pas, on vérifie seulement
        que le filtre est encore là, en attente, après 1,5 s, sans avoir écrit plus que l'écriture 1."""
        r = self.rig(env={"M12W_T_PROBE_SOFT_MS": "5000", "M12W_T_PROBE_MS": "45000"})
        tok = r.token()
        self.assertIsNotNone(tok)
        time.sleep(1.5)
        self.assertIsNone(r.p.poll(), "le filtre est parti sans attendre la réponse")
        self.assertEqual(r.stdout(), self.ref[:self.split] + b"@PJL ECHO " + tok.encode() + b"\r\n")
        self.assertEqual(own(r.stderr()), [], "pas un mot avant le seuil doux")
        r.p.kill()
        r.p.wait()

    def test_an_echo_of_another_token_does_not_answer(self):
        r = self.rig()
        tok = r.token()
        for other in ("deadbeef-0-0", tok + "0", tok[:-1], tok.upper() if tok.upper() != tok else tok + "-"):
            r.say(echo(other))
        self.refused(r)
        # témoin : le BON jeton, lui, répond (voir test_answer_lets_the_job_go_out)

    def test_state_frames_alone_do_not_answer(self):
        """Pas « toute trame d'état » : une trame (même prête) peut être périmée, seul notre jeton prouve que l'imprimante
        répond MAINTENANT."""
        r = self.rig()
        r.say(frame(10001, "TRUE"), frame(10023, "TRUE", kind="INFO STATUS"))
        self.refused(r)

    def test_chatty_channel_does_not_push_the_deadline_back(self):
        r = self.rig()
        stop = threading.Event()

        def chatter():
            while not stop.is_set():
                if not r.say(frame(10001, "TRUE") * 20):
                    return
                time.sleep(0.005)

        th = threading.Thread(target=chatter, daemon=True)
        th.start()
        try:
            self.refused(r)
            self.assertLess(r.elapsed(), 4.0, "un canal bavard repousse l'échéance")
        finally:
            stop.set()
            th.join(timeout=5)

    def test_chatty_channel_with_the_echo_goes_through(self):
        """Témoin du précédent : même bavardage, mais l'écho est là : le travail sort, flux inchangé."""
        r = self.rig()
        stop = threading.Event()

        def chatter():
            while not stop.is_set():
                if not r.say(frame(10001, "TRUE") * 20):
                    return
                time.sleep(0.005)

        th = threading.Thread(target=chatter, daemon=True)
        th.start()
        try:
            tok = r.token()
            self.assertIsNotNone(tok)
            r.say(echo(tok))
            self.assertEqual(r.wait(), 0, r.stderr())
            self.assertEqual(r.stdout(), with_echo(self.ref, tok))
        finally:
            stop.set()
            th.join(timeout=5)

    def test_a_late_answer_after_the_deadline_changes_nothing(self):
        r = self.rig()
        tok = r.token()
        time.sleep(1.2)  # l'échéance (900 ms) est passée
        r.say(echo(tok))
        self.refused(r)

    def test_soft_notice_then_answer_clears_it(self):
        r = self.rig()
        tok = r.token()
        time.sleep(0.5)  # au-delà du seuil doux (150 ms), en deçà de l'échéance (900 ms)
        r.say(echo(tok))
        self.assertEqual(r.wait(), 0, r.stderr())
        lines = own(r.stderr())
        self.assertEqual(len(lines), 2, lines)
        self.assertTrue(lines[0].startswith("INFO: l'imprimante ne répond pas encore"), lines)
        self.assertEqual(lines[1], "INFO:", "le message doux reste affiché jusqu'à la fin du travail")
        self.assertEqual(r.stdout(), with_echo(self.ref, tok))

    def test_channel_closing_during_the_probe_is_not_a_failure(self):
        """Le backend ferme fd 3 sans jamais répondre : pas de canal, donc pas d'attente ; le travail part comme avant."""
        r = self.rig()
        tok = r.token()
        time.sleep(0.05)
        r.hang_up()
        self.assertEqual(r.wait(), 0, r.stderr())
        self.assertEqual(r.stdout(), with_echo(self.ref, tok))
        self.assertNotIn("ERROR:", r.stderr())
        self.assertNotIn("WARNING:", r.stderr(), "l'imprimante n'a jamais répondu : il n'y a pas de JOB END à attendre")
        # même fermeture APRÈS le message doux : il est effacé
        r = self.rig()
        tok = r.token()
        time.sleep(0.4)
        r.hang_up()
        self.assertEqual(r.wait(), 0, r.stderr())
        self.assertEqual(own(r.stderr())[-1], "INFO:")
        self.assertEqual(r.stdout(), with_echo(self.ref, tok))

    # ------------------------------------------------------------------ pas de canal : pas d'attente, flux de HP à l'octet

    def test_dev_null_as_back_channel_is_the_hp_stream_without_waiting(self):
        """`3</dev/null` (le jeu d'or, un backend sans retour) : aucune ligne d'écho, aucune attente, flux strictement égal à
        la référence. Durées par DÉFAUT (45 s) : si le filtre attendait, le test le verrait."""
        r = self.rig(fd3="devnull", env={"M12W_T_PROBE_SOFT_MS": "5000", "M12W_T_PROBE_MS": "45000"})
        self.assertEqual(r.wait(timeout=10), 0, r.stderr())
        self.assertEqual(r.stdout(), self.ref)
        self.assertLess(r.elapsed(), 3.0)
        self.assertEqual(own(r.stderr()), [])

    def test_no_fd3_at_all_is_the_hp_stream(self):
        r = self.rig(fd3="none", env={"M12W_T_PROBE_MS": "45000"})
        self.assertEqual(r.wait(timeout=10), 0, r.stderr())
        self.assertEqual(r.stdout(), self.ref)

    def test_a_write_only_fd3_is_not_a_channel(self):
        """fd 3 ouvert en écriture seule : aucune réponse n'en viendra. Le filtre ne doit pas l'attendre."""
        r = self.rig(fd3="writeonly", env={"M12W_T_PROBE_MS": "45000"})
        try:
            self.assertEqual(r.wait(timeout=10), 0, r.stderr())
            self.assertEqual(r.stdout(), self.ref)
        finally:
            os.close(r.w)  # le bout de lecture que le test gardait
            r.w = None

    def test_other_uris_never_probe(self):
        """Seuls `usb:` et `socket:` sont sondés. Les autres gardent le comportement d'avant MÊME avec un canal vivant et muet."""
        for uri in ("ipp://imprimante.local/ipp/print", "ipps://imprimante.local/ipp/print", "dnssd://HP%20LaserJet._ipp._tcp.local./",
                    "lpd://192.0.2.50/queue", "http://192.0.2.50:631/", "file:///dev/null", "USB://HP/x", ""):
            with self.subTest(uri=uri):
                r = self.rig(uri=uri, env={"M12W_T_PROBE_MS": "45000"})
                self.assertEqual(r.wait(timeout=10), 0, r.stderr())
                self.assertEqual(r.stdout(), self.ref)
                self.assertLess(r.elapsed(), 3.0)
                self.assertEqual(own(r.stderr()), [])
        with self.subTest(uri="(DEVICE_URI absente)"):
            r = self.rig(uri=None, env={"M12W_T_PROBE_MS": "45000"})
            self.assertEqual(r.wait(timeout=10), 0, r.stderr())
            self.assertEqual(r.stdout(), self.ref)
            self.assertLess(r.elapsed(), 3.0)
        # TÉMOINS : les deux URI sondées, avec le même canal vivant et muet, sont refusées
        for uri in (USB, "socket://127.0.0.1:9100"):
            with self.subTest(sondee=uri):
                self.refused(self.rig(uri=uri))

    # ------------------------------------------------------------------ l'attente d'une intervention

    def test_paper_missing_then_restored_the_job_goes_out(self):
        r = self.rig()
        tok = r.token()
        r.say(frame(41102), echo(tok))  # l'état avant l'écho : la dernière trame vue à l'arrivée de l'écho décide
        time.sleep(0.7)
        self.assertIsNone(r.p.poll(), "le filtre est parti alors que l'intervention n'est pas faite")
        self.assertEqual(r.stdout(), self.ref[:self.split] + b"@PJL ECHO " + tok.encode() + b"\r\n",
                         "pas un octet de travail tant que le papier manque")
        self.assertNotIn(b"@PJL JOB", r.stdout())
        r.say(frame(10023, "TRUE"))  # chargé : prêt
        self.assertEqual(r.wait(), 0, r.stderr())
        self.assertEqual(r.stdout(), with_echo(self.ref, tok))
        self.assertEqual(own(r.stderr()), ["STATE: +media-needed-error", "INFO: " + EN_41102, "STATE: -media-needed-error", "INFO:"])

    def test_attention_not_done_in_time_refuses_the_job(self):
        r = self.rig()
        tok = r.token()
        r.say(frame(41102), echo(tok))
        err = self.refused(r)
        lines = own(err)
        self.assertIn("STATE: +media-needed-error", lines)
        self.assertEqual(lines[-1], "INFO:", lines)  # la raison posée est retirée à la sortie
        self.assertIn("STATE: -media-needed-error", lines)
        errors = [ln for ln in lines if ln.startswith("ERROR:")]
        self.assertEqual(len(errors), 1, lines)
        self.assertIn("intervention non faite", errors[0])
        self.assertIn(EN_41102, errors[0], "dit CE qu'il fallait faire")
        self.assertGreaterEqual(r.elapsed(), 1.4, "refusé avant l'échéance de l'intervention (1,5 s)")

    def test_attention_deadline_is_the_configured_one_not_a_multiple(self):
        """L'échéance de l'intervention (1,5 s ici) est celle qu'on a réglée, ni double ni triple : du moment où l'imprimante dit
        « feuille manquante » à la sortie du filtre. Avant ce test seule une borne BASSE (1,4 s) existait : un mutant qui comptait
        l'échéance deux ou trois fois (sortie à 3 s, à 4,5 s) passait toute la suite e2e.

        Borne haute 2,7 s : 1,2 s de marge sur le filtre sain (une machine chargée ne fait que retarder sa sortie, jamais
        l'avancer), alors que le défaut visé sort à 3 s au plus tôt (et la charge ne fait que l'en éloigner)."""
        r = self.rig()
        tok = r.token()
        t = time.monotonic()
        r.say(frame(41102), echo(tok))
        te = r.exit_time(timeout=10.0)
        if te is None:
            r.p.kill()
            r.p.wait()
            self.fail(f"le filtre est encore là 10 s après la raison posée (échéance : 1,5 s). stderr : {r.stderr()}")
        self.assertGreaterEqual(te - t, 1.4, "refusé avant l'échéance de l'intervention (1,5 s)")
        self.assertLess(te - t, 2.7, "l'échéance de l'intervention est plus longue que celle qu'on a réglée (1,5 s)")
        self.refused(r)

    def test_flapping_state_does_not_restart_the_attention_clock(self):
        """Le compteur de l'attente part à la PREMIÈRE vue : un état qui change de raison en restant récupérable ne le remet pas
        à zéro.

        Le verdict tient à l'ORDRE des évènements, pas à l'horloge : l'imprimante change de raison toutes les 0,2 s (moins que
        l'échéance de 1,5 s : un compteur remis à zéro à chaque changement ne conclurait jamais tant que ça dure), tant que le
        filtre est là, et au plus FLAPS fois (5 s, plus de trois fois l'échéance). Le filtre doit être SORTI avant que le dernier
        changement ne soit envoyé. La charge ne change pas ce verdict : un filtre retardé de moins de 3 s conclut quand même
        avant le dernier envoi (et un test retardé n'envoie que moins vite). L'ancienne version bornait la durée totale à 3,5 s : un
        mutant « horloge remise à zéro à chaque changement de texte » sortait à 3,0 s et passait."""
        flaps = 25
        r = self.rig()
        tok = r.token()
        r.say(frame(41102), echo(tok))
        sent = 0
        for sent in range(flaps):
            time.sleep(0.2)
            if r.p.poll() is not None:
                break  # le filtre a conclu : c'est ce qu'on attend, AVANT le dernier changement
            r.say(frame((40021, 41102)[sent % 2]))
        else:
            r.p.kill()
            r.p.wait()
            self.fail(f"le filtre n'avait pas conclu quand l'imprimante a envoyé son {flaps}e changement d'état (5 s, pour une "
                      f"échéance de 1,5 s) : le compteur a été remis à zéro à un changement. stderr : {r.stderr()}")
        err = self.refused(r)
        errors = [ln for ln in own(err) if ln.startswith("ERROR:")]
        self.assertEqual(len(errors), 1, own(err))
        self.assertIn("intervention non faite", errors[0])
        self.assertGreaterEqual(r.elapsed(), 1.4, "refusé avant l'échéance de l'intervention (1,5 s)")

    def test_fatal_state_is_refused_at_once(self):
        r = self.rig(env={"M12W_T_ATTENTION_PRE_MS": "30000"})
        tok = r.token()
        r.say(frame(50005), echo(tok))
        err = self.refused(r)
        self.assertLess(r.elapsed(), 3.0, "une panne fatale ne s'attend pas")
        errors = [ln for ln in own(err) if ln.startswith("ERROR:")]
        self.assertEqual(len(errors), 1, own(err))
        self.assertIn("panne", errors[0])
        self.assertIn("Internal printer error: turn it off, then on again.", errors[0], "dit CE qu'il faut faire")
        self.assertEqual(own(err)[-1], "INFO:")

    def test_recoverable_state_is_not_refused_at_once(self):
        """Témoin du précédent, mêmes durées : un état RÉCUPÉRABLE, lui, attend (le filtre est toujours là après 1 s)."""
        r = self.rig(env={"M12W_T_ATTENTION_PRE_MS": "30000"})
        tok = r.token()
        r.say(frame(41102), echo(tok))
        time.sleep(1.0)
        self.assertIsNone(r.p.poll())
        r.p.kill()
        r.p.wait()

    # ------------------------------------------------------------------ SIGTERM de cupsd

    def test_sigterm_during_the_probe_exits_cleanly(self):
        r = self.rig(env={"M12W_T_PROBE_SOFT_MS": "5000", "M12W_T_PROBE_MS": "30000"})
        tok = r.token()
        r.say(frame(41102))  # une raison posée : main() doit la retirer à la sortie
        time.sleep(0.4)
        t0 = time.monotonic()
        r.p.send_signal(signal.SIGTERM)
        rc = r.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, 3.0)
        err = r.stderr()
        self.assertEqual(rc, 1, err)
        self.assertEqual(r.stdout(), self.ref[:self.split] + b"@PJL ECHO " + tok.encode() + b"\r\n")
        lines = own(err)
        self.assertIn("STATE: +media-needed-error", lines)
        self.assertIn("STATE: -media-needed-error", lines, "la raison posée doit être retirée")
        self.assertIn("INFO: arrêt demandé : écriture du préambule interrompu", lines)
        self.assertFalse([ln for ln in lines if ln.startswith("ERROR:")], "un arrêt de cupsd n'est pas une faute")

    def test_sigterm_during_the_attention_wait_exits_cleanly(self):
        r = self.rig(env={"M12W_T_ATTENTION_PRE_MS": "30000"})
        tok = r.token()
        r.say(frame(41102), echo(tok))
        time.sleep(0.5)
        self.assertIsNone(r.p.poll())
        t0 = time.monotonic()
        r.p.send_signal(signal.SIGTERM)
        rc = r.wait(timeout=10)
        self.assertLess(time.monotonic() - t0, 3.0)
        err = r.stderr()
        self.assertEqual(rc, 1, err)
        self.assertEqual(r.stdout(), self.ref[:self.split] + b"@PJL ECHO " + tok.encode() + b"\r\n")
        self.assertIn("STATE: -media-needed-error", own(err))
        self.assertFalse([ln for ln in own(err) if ln.startswith("ERROR:")])


# ====================================================================================================================
# P3 : frontières, attente du JOB END après l'épilogue, borne d'écriture au milieu d'un tampon, panne fatale.
#
# Même banc : le VRAI binaire, fd 3 = l'imprimante jouée par le test. En plus, le test peut RETENIR la lecture de stdout (Rig.hold) :
# le tuyau se remplit et le filtre se bloque au milieu d'un tampon, exactement comme devant une imprimante qui n'avale plus.
#
# FORMES MESURÉES le 27/10 (P5, tests/unit/retour-reel/travail-auto-1page.bin) : le JOB END réel est
# `@PJL USTATUS JOB CR LF END CR LF RESULT=OK CR LF PAGES=1 CR LF FF` (phase sur sa propre ligne, RESULT avant PAGES, ni NAME= ni
# ID=) et la trame PAGE `@PJL USTATUS PAGE CR LF 1 CR LF FF` (numéro en ligne SEULE). Les tests ci-dessous continuent de jouer les deux
# façons d'écrire la phase (`USTATUS JOB END` sur l'en-tête, ou `END` sur sa propre ligne : la seconde est la vraie) avec un NAME= que
# la machine n'envoie pas : l'analyseur doit les lire toutes ; `test_the_real_frames_of_the_printer_release_the_filter` joue les
# octets réels, eux, tels quels. Ce qui N'est PAS mesuré : les trames après un Go qui libère une page tenue, et la forme d'une
# annulation depuis l'imprimante.
#
# Chaque durée est mesurée à ±250 ms près de l'instant où l'épilogue est visible sur stdout (ou de l'octet accepté, pour la borne
# d'écriture) ; chaque refus a son témoin positif à côté ; chaque test vérifie en sortant qu'aucun filtre n'est resté vivant.
# ====================================================================================================================

FORMS = ("en-tête", "ligne")
SETTLE = 0.1  # après l'épilogue visible : le filtre vide fd 3 puis pose sa marque ; un JOB END arrivé AVANT ne libère rien
TOL = 0.25
BIG = "1200x1200:pattern=noise,seed=5"  # 262 Ko encodés : bien plus que la place d'un tuyau (16 à 64 Ko)


def job_end(result="OK", form="en-tête", name="essai"):
    """Trame de fin de travail ; `result` None = END sans RESULT (le verdict n'est pas lisible)."""
    res = f"RESULT={result}\r\n" if result else ""
    if form == "en-tête":
        return f'@PJL USTATUS JOB END\r\nNAME="{name}"\r\nPAGES=1\r\n{res}\f'.encode()
    return f'@PJL USTATUS JOB\r\nEND\r\nNAME="{name}"\r\nPAGES=1\r\n{res}\f'.encode()


def job_canceled(result=None):
    res = f"RESULT={result}\r\n" if result else ""
    return f"@PJL USTATUS JOB CANCELED\r\n{res}\f".encode()


JOB_START = b'@PJL USTATUS JOB START\r\nNAME="essai"\r\n\f'
# Les octets RÉELS de P5 (27/10) : PAGE avec le numéro en ligne seule, JOB END sans NAME= ni ID=, RESULT avant PAGES.
REAL_PAGE = b"@PJL USTATUS PAGE\r\n1\r\n\f"
REAL_JOB_END = b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\f"


def page_frame(n=1):
    return f"@PJL USTATUS PAGE\r\nPAGES={n}\r\n\f".encode()


def until(t, secs):
    """Dort jusqu'à l'instant t + secs (monotone)."""
    time.sleep(max(0.0, t + secs - time.monotonic()))


class Printing(FilterCase):
    """Socle des scénarios P3 : un travail qui part, une imprimante (le test) qui répond à l'écho, puis ce que le test joue."""
    ENV = {"M12W_T_JOBEND_MS": "800", "M12W_T_ATTENTION_MID_MS": "3000"}

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.ras = raster("300x300:pattern=blocks")
        rc, cls.ref, err = run(cls.ras)  # sans fd 3 : le flux de HP à l'octet
        assert rc == 0, err

    def setUp(self):
        self.rigs = []

    def tearDown(self):
        # Aucun filtre ne doit survivre au test : un filtre laissé vivant est un filtre qui ne sait pas finir seul.
        alive = [r.p.pid for r in self.rigs if r.p.poll() is None]
        super().tearDown()
        self.assertEqual(alive, [], "un filtre est resté vivant à la fin du test (tué par le socle)")

    def start(self, ras=None, env=None, hold=False, answer=True, **kw):
        """Lance le filtre, attend la ligne d'écho ; `hold` retient stdout AVANT la réponse. Rend le rig (r.tok = le jeton)."""
        e = dict(self.ENV)
        e.update(env or {})
        r = Rig(ras if ras is not None else self.ras, env=e, **kw)
        self.rigs.append(r)
        self.addCleanup(r.close)
        r.tok = r.token()
        self.assertIsNotNone(r.tok, r.stderr())
        if hold:
            r.hold()
        if answer:
            r.say(echo(r.tok))
        return r

    def finished(self, r):
        """Le travail est entièrement écrit : rend l'instant où l'épilogue est visible sur stdout."""
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        time.sleep(SETTLE)
        return t

    def exit_between(self, r, t, lo, hi, what):
        te = r.exit_time(timeout=hi + 8)
        self.assertIsNotNone(te, f"{what} : le filtre est encore là. stderr : {r.stderr()}")
        d = te - t
        self.assertTrue(lo <= d <= hi, f"{what} : sorti à {d:.2f} s, attendu entre {lo:.2f} et {hi:.2f}. stderr : {r.stderr()}")
        return d

    def drip(self, r, make, period, start=0.0):
        """Un fil qui écrit `make(n)` sur fd 3 toutes les `period` secondes jusqu'à ce que le test finisse."""
        stop = threading.Event()

        def go():
            n = 0
            if stop.wait(start):
                return
            while True:
                n += 1
                if not r.say(make(n)):
                    return
                if stop.wait(period):
                    return

        th = threading.Thread(target=go, daemon=True)
        th.start()
        self.addCleanup(lambda: (stop.set(), th.join(timeout=5)))
        return stop

    def errors(self, err):
        return [ln for ln in err.splitlines() if ln.startswith("ERROR:")]

    def assert_clean_exit(self, r, rc_wanted):
        rc = r.wait()
        self.assertEqual(rc, rc_wanted, r.stderr())
        self.assertGreaterEqual(r.p.returncode, 0, "le filtre est mort par un signal")
        return r.stderr()


class JobEnd(Printing):
    """Après l'épilogue complet, le filtre attend le JOB END de l'imprimante, stdout OUVERT : le backend USB n'attend que 7 s
    après la fin du flux et sortirait 0 alors que l'imprimante tient encore la page."""

    # ------------------------------------------------------------------ le verdict

    def test_job_end_ok_releases_the_filter(self):
        for form in FORMS:
            with self.subTest(forme=form):
                r = self.start()
                t = self.finished(r)
                self.assertIsNone(r.p.poll(), "le filtre est sorti sans attendre le JOB END")
                self.assertTrue(r.readers[0].is_alive(), "stdout doit rester OUVERT pendant l'attente du JOB END")
                self.assertEqual(r.stdout(), with_echo(self.ref, r.tok), "tout le travail est déjà parti")
                r.say(job_end("OK", form))
                te = r.exit_time()
                self.assertIsNotNone(te, r.stderr())
                err = self.assert_clean_exit(r, 0)
                self.assertLess(te - t, 0.5, "un JOB END OK libère tout de suite, sans attendre la fenêtre (800 ms)")
                self.assertNotIn("WARNING:", err)
                self.assertNotIn("ERROR:", err)

    def test_the_real_frames_of_the_printer_release_the_filter(self):
        """P5 (27/10) : les octets RÉELS de la M12w. Une trame PAGE (numéro en ligne seule) ne libère rien mais prolonge la fenêtre
        (800 ms) ; le JOB END réel (RESULT=OK, ni NAME= ni ID=) libère tout de suite, sans WARNING ni ERROR, sortie 0."""
        r = self.start()
        t = self.finished(r)
        until(t, 0.5)
        r.say(REAL_PAGE)
        until(t, 1.0)  # la fenêtre seule (0,8 s) aurait déjà fait sortir le filtre : la trame PAGE l'a repartie
        self.assertIsNone(r.p.poll(), f"la trame PAGE réelle n'a pas prolongé la fenêtre. stderr : {r.stderr()}")
        r.say(REAL_JOB_END)
        te = r.exit_time()
        self.assertIsNotNone(te, r.stderr())
        err = self.assert_clean_exit(r, 0)
        self.assertLess(te - t, 1.6, "le JOB END réel libère tout de suite")
        self.assertNotIn("WARNING:", err)
        self.assertNotIn("ERROR:", err)

    def test_a_wait_beyond_five_seconds_is_not_killed(self):
        """L'épilogue d'avant armait alarm(5) : SIGALRM tuait le filtre. L'attente du JOB END dure ici plus de 5 s sans signal."""
        r = self.start(env={"M12W_T_JOBEND_MS": "20000", "M12W_T_ATTENTION_MID_MS": "30000"})
        t = self.finished(r)
        until(t, 5.7)
        self.assertIsNone(r.p.poll(), f"le filtre est mort avant 5,7 s (code {r.p.returncode}) : un signal d'horloge l'a tué ?")
        r.say(job_end())
        err = self.assert_clean_exit(r, 0)
        self.assertNotIn("WARNING:", err)

    def test_cancellations_fail_the_job(self):
        who = {"USER_CANCELED": "depuis l'imprimante (annulation par l'utilisateur)", "HOST_CANCELED": "par l'ordinateur",
               "RESOURCE_CANCELED": "par l'imprimante faute de ressources (mémoire)"}
        cases = [(f"END {result} ({form})", job_end(result, form), text) for form in FORMS for result, text in who.items()]
        cases += [("CANCELED USER", job_canceled("USER_CANCELED"), who["USER_CANCELED"]),
                  ("CANCELED sans résultat", job_canceled(), "sur l'imprimante")]
        for name, frame_bytes, text in cases:
            with self.subTest(cas=name):
                r = self.start()
                t = self.finished(r)
                r.say(frame_bytes)
                te = r.exit_time()
                self.assertIsNotNone(te, r.stderr())
                err = self.assert_clean_exit(r, 1)
                self.assertLess(te - t, 0.5)
                errors = self.errors(err)
                self.assertEqual(len(errors), 1, err)
                self.assertIn(f"le travail a été annulé {text} : rien de plus ne sera imprimé", errors[0])
                self.assertNotIn("WARNING:", err)

    def test_a_bare_end_is_only_a_sign_of_life(self):
        """Défensif (jamais vu sur la machine : le vrai END porte RESULT=OK) : un END sans RESULT lisible (ou un RESULT inconnu)
        ne dit pas que le travail est fini : il prouve seulement que l'imprimante parle, il repart la fenêtre. Ici : sorti à 0,1 + 0,8 s, par l'échéance."""
        for name, frame_bytes in (("sans RESULT", job_end(None)), ("RESULT inconnu", job_end("ALIEN"))):
            with self.subTest(cas=name):
                r = self.start()
                t = self.finished(r)
                r.say(frame_bytes)
                self.exit_between(r, t, SETTLE + 0.8 - TOL, SETTLE + 0.8 + TOL, "un END sans verdict repart la fenêtre")
                err = self.assert_clean_exit(r, 0)
                self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)

    def test_job_end_before_the_epilogue_frees_nothing(self):
        """Un JOB END arrivé AVANT que l'épilogue soit entièrement écrit est celui d'un travail précédent (ou le nôtre, trop tôt) :
        il ne libère rien. Le filtre, bloqué au milieu de sa page, reçoit un JOB END OK, puis écrit son épilogue et attend le sien.
        TÉMOIN : test_job_end_ok_releases_the_filter, même trame APRÈS l'épilogue, sortie immédiate."""
        rc, ref_big, err = run(raster(BIG))
        self.assertEqual(rc, 0, err)
        r = self.start(ras=raster(BIG), hold=True)
        time.sleep(0.4)
        self.assertIsNone(r.p.poll())
        self.assertFalse(r.epilogue_seen())
        r.say(job_end("OK"))
        time.sleep(0.3)
        self.assertIsNone(r.p.poll(), "le JOB END d'avant l'épilogue a libéré le filtre, qui n'avait pas fini d'écrire")
        r.release()
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        self.exit_between(r, t, 0.8 - TOL, 0.8 + TOL, "le JOB END d'avant l'épilogue ne compte pas : la fenêtre court")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)
        self.assertEqual(r.stdout(), with_echo(ref_big, r.tok))

    # ------------------------------------------------------------------ les deux régimes

    def test_regime_b_window_is_job_end_ms(self):
        """Aucun état récupérable actif : la fenêtre est T_JOBEND_MS (800 ms ici) ; sans JOB END, WARNING et sortie 0."""
        r = self.start()
        t = self.finished(r)
        self.exit_between(r, t, 0.8 - TOL, 0.8 + TOL, "régime B")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)
        self.assertIn("on ne peut pas savoir s'il a été imprimé", err)
        self.assertNotIn("ERROR:", err)
        self.assertEqual(r.stdout(), with_echo(self.ref, r.tok), "le travail est entièrement parti")

    def test_regime_a_waits_up_to_the_ceiling_and_then_fails(self):
        """Un état récupérable actif (l'imprimante attend une feuille, le Go) : la fenêtre B ne s'applique pas, on attend jusqu'à
        T_ATTENTION_MID_MS (3 s) depuis l'épilogue ; échéance + état d'erreur = le travail a échoué (sortie 1)."""
        r = self.start()
        t = self.finished(r)
        r.say(frame(41102))
        until(t, 1.5)
        self.assertIsNone(r.p.poll(), "régime A : la fenêtre B (0,8 s) ne doit pas s'appliquer tant que l'intervention manque")
        self.exit_between(r, t, 3.0 - TOL, 3.0 + TOL, "régime A")
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("n'a pas confirmé la fin du travail", errors[0])
        self.assertIn(EN_41102, errors[0], "dit CE que l'imprimante attend")
        self.assertIn("le travail n'a peut-être pas été imprimé", errors[0])
        lines = own(err)
        self.assertIn("STATE: +media-needed-error", lines)
        self.assertIn("STATE: -media-needed-error", lines, "la raison posée est retirée à la sortie")
        self.assertEqual(lines[-1], "INFO:")

    def test_regime_a_solved_restarts_the_window_from_the_solution(self):
        """L'intervention faite à 1,2 s : l'impression commence, la fenêtre B repart d'ICI (1,2 + 0,8 = 2,0 s). Ni 0,8 s (la fenêtre
        comptée depuis l'épilogue) ni 3,0 s (le plafond de A)."""
        r = self.start()
        t = self.finished(r)
        until(t, 0.2)
        r.say(frame(41102))
        until(t, 1.2)
        r.say(frame(10023, "TRUE"))
        self.exit_between(r, t, 2.0 - TOL, 2.0 + TOL, "fenêtre repartie à la résolution")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)
        self.assertNotIn("ERROR:", err)
        self.assertIn("STATE: -media-needed-error", own(err))

    def test_regime_a_solved_then_job_end(self):
        r = self.start()
        t = self.finished(r)
        until(t, 0.2)
        r.say(frame(41102))
        until(t, 1.2)
        r.say(frame(10023, "TRUE"))
        until(t, 1.5)
        self.assertIsNone(r.p.poll(), "la fenêtre B (0,8 s) ne devait pas courir depuis l'épilogue pendant l'intervention")
        r.say(job_end())
        self.exit_between(r, t, 1.4, 1.9, "JOB END après l'intervention")
        err = self.assert_clean_exit(r, 0)
        self.assertNotIn("WARNING:", err)
        self.assertNotIn("ERROR:", err)

    def test_fatal_state_after_the_epilogue_fails_the_job(self):
        """Pas de verdict + un état d'erreur actif (ici fatal) : le travail a échoué, sortie 1. TÉMOIN : test_regime_b_window_is_job_end_ms
        (sans état, même échéance, sortie 0 + WARNING)."""
        r = self.start()
        t = self.finished(r)
        r.say(frame(50005))
        self.exit_between(r, t, 0.8 - TOL, 0.8 + TOL, "échéance avec panne")
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("n'a pas confirmé la fin du travail", errors[0])
        self.assertIn("Internal printer error: turn it off, then on again.", errors[0])
        self.assertIn("le travail n'a peut-être pas été imprimé", errors[0])

    # ------------------------------------------------------------------ l'extension du régime B

    def test_progress_extends_the_window(self):
        """Règle de P3 (les trames réelles de P5 la confirment : PAGE et JOB END arrivent avant le verdict) : en régime B, toute
        trame JOB ou PAGE valide après l'épilogue repart la fenêtre (un
        document de 50 pages imprime plus de 60 s). Des trames toutes les 0,4 s jusqu'à 1,9 s : le filtre est encore là à 2,2 s (la
        fenêtre seule l'aurait fait sortir à 0,8 s), et sort à 1,9 + 0,8 = 2,7 s une fois les trames arrêtées."""
        env = {"M12W_T_ATTENTION_MID_MS": "5000"}
        r = self.start(env=env)
        t = self.finished(r)
        for i, at in enumerate((0.3, 0.7, 1.1, 1.5, 1.9)):
            until(t, at)
            r.say(page_frame(i + 1) if i % 2 == 0 else JOB_START)
        until(t, 2.2)
        self.assertIsNone(r.p.poll(), "des trames PAGE / JOB START ont continué d'arriver : le filtre n'avait pas à sortir")
        self.exit_between(r, t, 2.7 - TOL, 2.7 + TOL, "fenêtre repartie à la dernière trame")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)
        # ... et le JOB END, lui, libère tout de suite après les mêmes trames
        r = self.start(env=env)
        t = self.finished(r)
        for i, at in enumerate((0.3, 0.7, 1.1, 1.5, 1.9)):
            until(t, at)
            r.say(page_frame(i + 1))
        until(t, 2.3)
        r.say(job_end())
        self.exit_between(r, t, 2.2, 2.7, "JOB END après des trames de progression")
        err = self.assert_clean_exit(r, 0)
        self.assertNotIn("WARNING:", err)

    def test_the_ceiling_is_total_whatever_the_progress(self):
        """Des trames PAGE toutes les 0,3 s pour toujours : la fenêtre ne s'épuise jamais, mais le total depuis l'épilogue est borné
        par T_ATTENTION_MID_MS (2,5 s ici)."""
        r = self.start(env={"M12W_T_ATTENTION_MID_MS": "2500"})
        t = self.finished(r)
        self.drip(r, page_frame, 0.3, start=0.2)
        self.exit_between(r, t, 2.5 - TOL, 2.5 + TOL, "plafond total")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)
        self.assertNotIn("ERROR:", err)

    def test_what_is_not_a_job_or_page_frame_does_not_extend(self):
        """Du bruit toutes les 0,2 s (trame invalide, trame d'état prête, écho périmé, ordures) : aucune ne repart la fenêtre."""
        noise = [b"@PJL USTATUS PAGEX\r\nPAGES=1\r\n\f", b"garbage that is not a frame\r\n\f", frame(10001, "TRUE"),
                 echo("deadbeef-0-0"), b"@PJL USTATUS JOB ENDED\r\nRESULT=OK\r\n\f"]
        r = self.start()
        t = self.finished(r)
        self.drip(r, lambda n: noise[n % len(noise)], 0.2, start=0.15)
        self.exit_between(r, t, 0.8 - TOL, 0.8 + TOL, "le bruit ne repart pas la fenêtre")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: l'imprimante n'a pas confirmé la fin du travail", err)

    def test_fd3_is_drained_during_the_wait(self):
        """Un canal bavard (400 Ko) pendant l'attente : le filtre le lit jusqu'au bout, sinon l'imprimante (donc le backend) se
        bloque. Le fil écrivain doit finir, et la fenêtre n'est pas repoussée."""
        r = self.start()
        t = self.finished(r)
        done = threading.Event()

        def flood():
            blob = frame(10001, "TRUE") * 270  # ~16 Ko
            for _ in range(25):
                if not r.say(blob):
                    break
            done.set()

        th = threading.Thread(target=flood, daemon=True)
        th.start()
        self.assertTrue(done.wait(6.0), "le filtre ne vide plus fd 3 pendant l'attente du JOB END")
        th.join(timeout=5)
        self.exit_between(r, t, 0.8 - TOL, 0.8 + 0.4, "un canal bavard ne repousse pas la fenêtre")
        self.assert_clean_exit(r, 0)

    # ------------------------------------------------------------------ le canal se ferme pendant l'attente

    def test_channel_closing_during_the_wait(self):
        r = self.start()
        t = self.finished(r)
        r.hang_up()
        self.exit_between(r, t, 0.0, 0.6, "canal fermé : plus rien à attendre")
        err = self.assert_clean_exit(r, 0)
        self.assertIn("WARNING: le canal retour de l'imprimante s'est fermé", err)
        self.assertNotIn("ERROR:", err)
        # même fermeture avec un état d'erreur actif : le travail a peut-être échoué
        r = self.start()
        t = self.finished(r)
        r.say(frame(41102), 0.2)
        r.hang_up()
        self.exit_between(r, t, 0.0, 0.9, "canal fermé avec une intervention en attente")
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("le canal retour de l'imprimante s'est fermé", errors[0])
        self.assertIn(EN_41102, errors[0])
        self.assertEqual(own(err)[-1], "INFO:")

    # ------------------------------------------------------------------ SIGTERM de cupsd

    def test_sigterm_during_the_wait_exits_cleanly(self):
        for name, state in (("régime B", None), ("régime A", frame(41102))):
            with self.subTest(cas=name):
                r = self.start(env={"M12W_T_JOBEND_MS": "30000", "M12W_T_ATTENTION_MID_MS": "60000"})
                t = self.finished(r)
                if state is not None:
                    r.say(state)
                until(t, 0.5)
                self.assertIsNone(r.p.poll())
                t1 = time.monotonic()
                r.p.send_signal(signal.SIGTERM)
                te = r.exit_time(timeout=5)
                self.assertIsNotNone(te, r.stderr())
                self.assertLess(te - t1, 1.5)
                err = self.assert_clean_exit(r, 1)
                self.assertIn("arrêt demandé : l'attente de la fin du travail est interrompue", err)
                self.assertFalse(self.errors(err), "un arrêt de cupsd n'est pas une faute")
                if state is not None:
                    self.assertIn("STATE: -media-needed-error", own(err), "la raison posée est retirée")
                    self.assertEqual(own(err)[-1], "INFO:")


class MidBuffer(Printing):
    """D2 : au milieu d'un tampon, aucun octet accepté pendant T_ATTENTION_MID_MS (1,5 s ici) = l'imprimante est bloquée. La
    sortie du filtre est RETENUE par le test (Rig.hold) : le tuyau se remplit, le filtre se bloque."""
    ENV = {"M12W_T_ATTENTION_MID_MS": "1500", "M12W_T_ATTENTION_PRE_MS": "4000", "M12W_T_JOBEND_MS": "300"}

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.big = raster(BIG)
        rc, cls.big_ref, err = run(cls.big)
        assert rc == 0, err
        assert len(cls.big_ref) > 200000

    def blocked(self, env=None):
        r = self.start(ras=self.big, env=env, hold=True)
        return r, time.monotonic()

    def torn_prefix(self, r):
        out = r.stdout()
        full = with_echo(self.big_ref, r.tok)
        self.assertTrue(full.startswith(out), "ce qui est parti n'est pas le début du flux de HP")
        self.assertLess(len(out), len(full))
        self.assertFalse(out.endswith(EPILOGUE), "rien ne doit être écrit derrière une page coupée")

    def test_nothing_accepted_for_the_bound_fails_the_job(self):
        r, t0 = self.blocked()
        time.sleep(0.6)
        self.assertIsNone(r.p.poll(), "le filtre a renoncé avant l'échéance (1,5 s)")
        self.exit_between(r, t0, 1.5 - TOL, 1.5 + TOL, "borne d'écriture")
        r.release()
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la", errors[0])
        self.assertIn("aucun octet accepté en", errors[0])
        self.assertNotIn("n'a pas confirmé la fin du travail", err, "un travail échoué n'attend pas de JOB END")
        self.torn_prefix(r)

    def test_a_reading_backend_lets_the_job_through(self):
        """TÉMOIN du précédent : même page, même durée, mais le backend reprend sa lecture à 0,6 s : le travail sort en entier."""
        r, t0 = self.blocked()
        time.sleep(0.6)
        r.release()
        err = self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), with_echo(self.big_ref, r.tok))
        self.assertFalse(self.errors(err))

    def test_every_accepted_byte_restarts_the_bound(self):
        """Quatre fois 0,9 s (3,6 s en tout, plus de deux fois la borne) en laissant à chaque fois passer 8 Ko : la borne repart à
        chaque octet accepté et le filtre est encore là ; elle expire 1,5 s après le dernier octet accepté."""
        r, t0 = self.blocked()
        last = t0
        for i in range(4):
            avant = time.monotonic()
            time.sleep(0.9)
            vu = time.monotonic()
            # WHY le détail dans le message : sur une machine chargée (conteneur Linux sur l'Unraid) ce test a échoué « au tour 1 »
            # sans qu'on puisse dire si le FILTRE avait renoncé trop tôt ou si le TEST avait dormi bien plus que 0,9 s. Le message
            # donne le sommeil réel, le temps écoulé depuis le dernier octet accepté et le stderr du filtre : une borne de 1,5 s
            # franchie par un sommeil de 2 s n'est pas un défaut du filtre ; une sortie à 0,9 s l'est.
            self.assertIsNone(
                r.p.poll(),
                f"le filtre a renoncé alors que des octets sont acceptés (tour {i + 1} ; sommeil réel {vu - avant:.2f} s pour 0,90 s "
                f"demandées, {vu - last:.2f} s depuis le dernier octet accepté, borne 1,5 s). stderr : {r.stderr()}",
            )
            last = time.monotonic()
            r.sip(8192)
        self.assertGreater(last - t0, 3.0)
        self.exit_between(r, last, 1.5 - TOL, 1.5 + 0.35, "borne repartie du dernier octet accepté")
        r.release()
        err = self.assert_clean_exit(r, 1)
        self.assertIn("l'imprimante n'accepte plus de données", err)
        self.torn_prefix(r)

    def test_a_fatal_state_cuts_a_blocked_write_at_once(self):
        """Écriture BLOQUÉE + panne fatale lue : on n'attend pas la borne (30 s ici), on s'arrête. TÉMOIN : un état récupérable, lui,
        n'arrête rien."""
        env = {"M12W_T_ATTENTION_MID_MS": "30000"}
        r, t0 = self.blocked(env)
        time.sleep(0.4)
        self.assertIsNone(r.p.poll())
        t1 = time.monotonic()
        r.say(frame(50005))
        self.exit_between(r, t1, 0.0, 1.5, "panne fatale pendant une écriture bloquée")
        r.release()
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante signale une panne qu'attendre ne règle pas", errors[0])
        self.assertIn("Internal printer error: turn it off, then on again.", errors[0])
        self.assertNotIn("n'accepte plus de données", err)
        self.torn_prefix(r)
        # témoin : récupérable, le filtre reste bloqué (sans rien dire de plus) puis finit son travail quand la sortie repart
        r, t0 = self.blocked(env)
        time.sleep(0.4)
        r.say(frame(41102))
        time.sleep(1.2)
        self.assertIsNone(r.p.poll(), "un état récupérable ne doit pas couper une écriture bloquée")
        r.release()
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        r.say(frame(10023, "TRUE"), 0.2, job_end())
        self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), with_echo(self.big_ref, r.tok))

    def test_other_destinations_keep_the_unbounded_write(self):
        """Hors `usb:` / `socket:` il n'y a pas d'état d'imprimante à juger : un backend lent (ici 2,2 s sans rien lire, plus que la
        borne de 1,5 s) n'est pas une imprimante bloquée, et une trame de panne fatale lue pendant ce temps ne coupe rien : le travail
        sort en entier. TÉMOIN : test_nothing_accepted_for_the_bound_fails_the_job."""
        r = Rig(self.big, env=dict(self.ENV), uri="ipp://imprimante.local/ipp/print", hold=True)
        self.rigs.append(r)
        self.addCleanup(r.close)
        time.sleep(0.4)
        r.say(frame(50005))  # le canal retour d'un backend ipp/lpd/... ne dit rien de l'imprimante : même une panne ne coupe pas
        time.sleep(1.8)
        self.assertIsNone(r.p.poll(), "une destination sans retour d'état a été jugée bloquée : " + r.stderr())
        r.release()
        err = self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), self.big_ref)
        self.assertFalse(self.errors(err))

    def test_sigterm_while_blocked_exits_cleanly(self):
        env = {"M12W_T_ATTENTION_MID_MS": "30000"}
        r, t0 = self.blocked(env)
        r.say(frame(41102))
        time.sleep(0.5)
        self.assertIsNone(r.p.poll())
        t1 = time.monotonic()
        r.p.send_signal(signal.SIGTERM)
        te = r.exit_time(timeout=8)
        self.assertIsNotNone(te, r.stderr())
        self.assertLess(te - t1, 5.0, "SIGTERM doit sortir d'une écriture bloquée")
        r.release()
        err = self.assert_clean_exit(r, 1)
        self.assertIn("arrêt demandé", err)
        self.assertFalse(self.errors(err), "un arrêt de cupsd n'est pas une faute")
        self.assertIn("STATE: -media-needed-error", own(err), "la raison posée est retirée")
        self.torn_prefix(r)


@unittest.skipUnless(sys.platform == "darwin", "le modèle de tuyau est celui de macOS : poll() n'y annonce POLLOUT qu'à PIPE_BUF octets libres")
class Epilogue(Printing):
    """L'épilogue (END_DOC + PJL) est écrit en T_CLOSE_MS au plus, par poll(), SANS signal d'horloge : un backend qui n'avale plus
    fait échouer la clôture (sortie 1, « éteignez puis rallumez »), il ne fait pas mourir le filtre par SIGALRM (l'ancien alarm(5)).

    Pour bloquer le filtre sur l'épilogue et nulle part ailleurs, le test mène la lecture de stdout octet par octet : il connaît la
    contenance du tuyau (mesurée), ce que le filtre y a écrit (FIONREAD) et que poll() n'annonce POLLOUT qu'à 512 octets libres.
    Il laisse donc passer exactement ce qu'il faut pour que le dernier morceau de la page soit accepté et qu'il ne reste pas la
    place du suivant."""
    ENV = {"M12W_T_CLOSE_MS": "600", "M12W_T_ATTENTION_MID_MS": "6000", "M12W_T_JOBEND_MS": "300"}
    PAGE = "400x400:pattern=noise,seed=3"  # 30 Ko encodés : plus que la contenance du tuyau (16 Ko)

    def to_the_end_of(self, ras, stop_at, uri=USB):
        """Mène la lecture de stdout octet par octet jusqu'à ce que le filtre ait écrit EXACTEMENT les `stop_at(flux)` premiers octets du
        flux et que le morceau suivant ne passe pas. Rend (rig, flux complet, ces octets, instant du dernier octet laissé passer).

        La contenance du tuyau n'est PAS mesurée sur un tuyau jetable (macOS l'élargit à 64 Ko selon la façon dont on l'écrit, ce
        n'est pas celui que le filtre remplit) : elle se déduit du filtre lui-même. Il s'arrête quand il reste moins de 512 octets
        libres ; on lit alors 4 octets à la fois jusqu'à son premier progrès, après lequel le tuyau est plein à 3 octets près (c'est
        la contenance). Ensuite chaque lecture rend exactement la place d'un morceau de 512 octets, et le dernier morceau écrit
        (au moins 32 octets) laisse moins de 512 octets libres : le morceau d'après ne passe pas."""
        rc, ref, err = run(ras, env={"DEVICE_URI": uri})
        self.assertEqual(rc, 0, err)
        armed = uri == USB
        r = self.start(ras=ras, hold=True) if armed else self.unarmed(ras, uri)
        full = with_echo(ref, r.tok) if armed else ref
        upto, last_piece = stop_at(full)
        self.assertGreaterEqual(last_piece, 32, "le dernier morceau écrit est trop court pour que la mise en place soit sûre")
        written = lambda: len(r.stdout()) + r.unread()  # noqa: E731  (le fil de lecture est retenu : rien d'autre ne lit)
        cap = None
        slack = 0
        end = time.monotonic() + 30
        time.sleep(0.3)
        t_last = time.monotonic()
        while written() < upto:
            self.assertLess(time.monotonic(), end, f"le filtre n'avance plus : écrit {written()} sur {upto}")
            self.assertIsNone(r.p.poll(), r.stderr())
            need = 4 if cap is None else max(1, 512 - (cap - r.unread())) + slack  # ce qu'il manque pour qu'un morceau passe
            was = written()
            r.take(need)
            t_last = time.monotonic()
            # Le filtre réagit en quelques ms ; on lui laisse 10 ms pour le calibrage (où l'absence de progrès est la règle) et 150 ms
            # ensuite (où elle n'est qu'un modèle en défaut : mieux vaut attendre que corriger à tort).
            patience = time.monotonic() + (0.01 if cap is None else 0.15)
            while written() == was and time.monotonic() < patience:
                time.sleep(0.001)
            if written() != was:
                cap = max(cap or 0, r.unread())  # le tuyau vient d'être rempli par le filtre : sa contenance, à 3 octets près
            elif cap is not None:
                slack += 1  # la contenance estimée est trop forte d'un octet : on corrige et on réessaie
        self.assertLessEqual(slack, 4, f"le modèle du tuyau (contenance {cap}) ne tient pas")
        time.sleep(0.15)
        self.assertEqual(written(), upto, "le filtre a écrit plus loin que prévu : le tuyau n'est pas celui qu'on croit")
        self.assertIsNone(r.p.poll())
        return r, full, upto, t_last

    def unarmed(self, ras, uri):
        """Un filtre sur une destination sans sonde (aucun écho, aucun jeton) dont stdout est retenu dès le départ."""
        r = Rig(ras, env=dict(self.ENV), uri=uri, hold=True)
        self.rigs.append(r)
        self.addCleanup(r.close)
        return r

    def to_the_epilogue(self, uri=USB):
        """Le filtre a écrit tout sauf l'épilogue, qui attend de la place."""
        def stop_at(full):
            _, units, tail = split_stream(full)
            return len(full) - len(tail), len(units[-1]) % 512
        return self.to_the_end_of(raster(self.PAGE), stop_at, uri)

    def test_a_blocked_epilogue_fails_after_the_closing_bound_without_a_signal(self):
        r, full, upto, t_last = self.to_the_epilogue()
        te = r.exit_time(timeout=10)
        self.assertIsNotNone(te, "l'épilogue bloqué n'est jamais abandonné : " + r.stderr())
        self.assertTrue(0.6 - 0.3 <= te - t_last <= 0.6 + 0.4, f"sorti {te - t_last:.2f} s après le dernier octet accepté (T_CLOSE_MS = 0,6 s)")
        r.release()
        err = self.assert_clean_exit(r, 1)  # 1, et pas -14 (SIGALRM) : aucun signal n'a tué le filtre
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante n'a pas accepté la fin du travail en 600 ms : éteignez puis rallumez l'imprimante", errors[0])
        self.assertNotIn("le flux est coupé", err, "rien de l'épilogue n'est parti : le flux n'est pas au milieu d'un élément")
        self.assertEqual(r.stdout(), full[:upto], "pas un octet de l'épilogue, pas un de plus")

    def test_a_reading_backend_lets_the_epilogue_through(self):
        """TÉMOIN du précédent : même mise en place, le backend reprend sa lecture avant l'échéance : le travail finit."""
        r, full, upto, t_last = self.to_the_epilogue()
        # Le filtre compte T_CLOSE_MS (0,6 s) depuis le dernier octet accepté (t_last), pas depuis le retour de la mise en place, qui a
        # déjà consommé ~0,3 s (0,15 s de patience + 0,15 s de repos). Un `sleep(0,25)` fixe plaçait le contrôle à ~0,55 s après t_last :
        # 50 ms de marge, qu'une gigue d'ordonnancement suffit à perdre (mesuré à charge 5 : contrôle à 0,63-0,70 s alors que le filtre,
        # C comme Rust, sort à 0,603-0,616 s : « 1 is not None » sans que le filtre ait failli). On se cale sur t_last, au tiers de la
        # fenêtre : 0,3 s de marge avant l'échéance au lieu de 50 ms.
        time.sleep(max(0.0, t_last + 0.3 - time.monotonic()))
        self.assertIsNone(r.p.poll(), r.stderr())
        r.release()
        t = r.wait_epilogue()
        self.assertIsNotNone(t, r.stderr())
        r.say(0.2, job_end())
        err = self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), full)
        self.assertNotIn("ERROR:", err)

    def test_every_destination_bounds_the_epilogue(self):
        """Hors `usb:` / `socket:` (aucune sonde, aucune borne mi-tampon), l'épilogue est borné quand même : le signal d'horloge
        d'avant l'était pour toutes les destinations."""
        r, full, upto, t_last = self.to_the_epilogue(uri="ipp://imprimante.local/ipp/print")
        te = r.exit_time(timeout=10)
        self.assertIsNotNone(te, "l'épilogue bloqué n'est jamais abandonné : " + r.stderr())
        self.assertTrue(0.6 - 0.3 <= te - t_last <= 0.6 + 0.4, f"sorti {te - t_last:.2f} s après le dernier octet accepté")
        r.release()
        err = self.assert_clean_exit(r, 1)
        self.assertIn("l'imprimante n'a pas accepté la fin du travail en 600 ms", err)
        self.assertEqual(r.stdout(), full[:upto])

    def test_a_page_that_cannot_start_ends_the_job_without_trying_the_epilogue(self):
        """La borne mi-tampon expire sur un morceau dont AUCUN octet n'est parti (le flux n'est pas coupé au milieu d'un élément) : le
        filtre n'essaie pas d'écrire l'épilogue, qui attendrait T_CLOSE_MS de plus pour échouer. Sortie à T_ATTENTION_MID_MS."""
        ras = raster(self.PAGE, self.PAGE)

        def end_of_page_1(full):
            head, units, _ = split_stream(full)
            return len(head) + len(units[0]), len(units[0]) % 512

        r, full, upto, t_last = self.to_the_end_of_with(ras, end_of_page_1, {"M12W_T_ATTENTION_MID_MS": "1500"})
        te = r.exit_time(timeout=10)
        self.assertIsNotNone(te, r.stderr())
        self.assertTrue(1.5 - 0.25 <= te - t_last <= 1.5 + 0.25, f"sorti {te - t_last:.2f} s après le dernier octet accepté (borne 1,5 s)")
        r.release()
        err = self.assert_clean_exit(r, 1)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante n'accepte plus de données", errors[0])
        self.assertNotIn("le flux est coupé", err, "aucun octet de la page 2 n'est parti : le flux est au bout d'une page, pas au milieu")
        self.assertEqual(r.stdout(), full[:upto], "ni la page 2 ni l'épilogue")

    def to_the_end_of_with(self, ras, stop_at, env):
        saved = self.ENV
        self.ENV = dict(saved, **env)
        try:
            return self.to_the_end_of(ras, stop_at)
        finally:
            self.ENV = saved


class Frontier(Printing):
    """Une frontière du travail (entre deux pages) : un état récupérable (papier, porte) fait ATTENDRE avant d'écrire la page
    suivante, au plus T_ATTENTION_MID_MS ; une panne fatale refuse la page. La page 2 n'arrive qu'après la page 1 : le test
    choisit l'instant (Rig(feed=False))."""
    ENV = {"M12W_T_ATTENTION_MID_MS": "1500", "M12W_T_ATTENTION_PRE_MS": "4000", "M12W_T_JOBEND_MS": "300"}

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        one = "300x300:pattern=blocks"
        two = "300x300:pattern=grad"
        cls.page1 = raster(one)
        both = raster(one, two)
        assert both.startswith(cls.page1)
        cls.page2 = both[len(cls.page1):]  # l'en-tête du flux n'est qu'au début : le reste est la page 2 seule
        rc, cls.ref2, err = run(both)
        assert rc == 0, err

    def first_page_out(self, **kw):
        r = Rig(None, env=dict(self.ENV, **kw.pop("env", {})), feed=False, **kw)
        self.rigs.append(r)
        self.addCleanup(r.close)
        r.send(self.page1)
        r.tok = r.token()
        self.assertIsNotNone(r.tok, r.stderr())
        r.say(echo(r.tok))
        end = time.monotonic() + 10
        while "PAGE: 1 1" not in r.stderr():
            self.assertLess(time.monotonic(), end, "la page 1 n'est jamais partie : " + r.stderr())
            time.sleep(0.005)
        return r

    def test_ready_state_lets_the_second_page_through(self):
        """TÉMOIN des suivants : un état prêt à la frontière, la page 2 part tout de suite."""
        r = self.first_page_out()
        r.say(frame(10001, "TRUE"))
        time.sleep(0.15)
        r.send(self.page2, last=True)
        self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), with_echo(self.ref2, r.tok))

    def test_an_intervention_pending_holds_the_page_until_it_is_done(self):
        r = self.first_page_out()
        r.say(frame(41102))
        time.sleep(0.2)
        before = r.stdout()
        t1 = time.monotonic()
        r.send(self.page2, last=True)
        time.sleep(0.9)
        self.assertIsNone(r.p.poll(), "le filtre est parti alors que l'intervention n'est pas faite")
        self.assertEqual(r.stdout(), before, "pas un octet de la page 2 tant que l'intervention manque")
        self.assertNotIn("PAGE: 2", r.stderr())
        r.say(frame(10023, "TRUE"))
        self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), with_echo(self.ref2, r.tok))
        self.assertLess(time.monotonic() - t1, 3.0)
        lines = own(r.stderr())
        self.assertIn("STATE: +media-needed-error", lines)
        self.assertIn("STATE: -media-needed-error", lines)

    def test_an_intervention_not_done_in_time_closes_the_job_cleanly(self):
        r = self.first_page_out()
        r.say(frame(41102))
        time.sleep(0.2)
        t1 = time.monotonic()
        r.send(self.page2, last=True)
        te = r.exit_time(timeout=6)
        self.assertIsNotNone(te, r.stderr())
        self.assertTrue(1.5 - TOL <= te - t1 <= 1.5 + TOL, f"sorti à {te - t1:.2f} s, attendu 1,5 s")
        err = self.assert_clean_exit(r, 1)
        self.assert_closed_after_one_page(1, r.stdout(), err)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("intervention non faite après", errors[0])
        self.assertIn(EN_41102, errors[0])
        self.assertIn("le travail est clos là où il en est", errors[0])
        lines = own(err)
        self.assertIn("STATE: -media-needed-error", lines)
        self.assertEqual(lines[-1], "INFO:")

    def test_a_fatal_state_refuses_the_next_page(self):
        r = self.first_page_out()
        r.say(frame(50005))
        time.sleep(0.2)
        r.send(self.page2, last=True)
        err = self.assert_clean_exit(r, 1)
        self.assert_closed_after_one_page(1, r.stdout(), err)
        errors = self.errors(err)
        self.assertEqual(len(errors), 1, err)
        self.assertIn("l'imprimante signale une panne qu'attendre ne règle pas", errors[0])
        self.assertIn("Internal printer error: turn it off, then on again.", errors[0])

    def test_sigterm_while_waiting_at_the_frontier(self):
        r = self.first_page_out(env={"M12W_T_ATTENTION_MID_MS": "30000"})
        r.say(frame(41102))
        time.sleep(0.2)
        r.send(self.page2, last=True)
        time.sleep(0.5)
        self.assertIsNone(r.p.poll())
        t1 = time.monotonic()
        r.p.send_signal(signal.SIGTERM)
        te = r.exit_time(timeout=5)
        self.assertIsNotNone(te, r.stderr())
        self.assertLess(te - t1, 1.5)
        err = self.assert_clean_exit(r, 1)
        self.assertIn("arrêt demandé : le travail est interrompu pendant l'attente de l'imprimante", err)
        self.assertFalse(self.errors(err), "un arrêt de cupsd n'est pas une faute")
        self.assert_closed_after_one_page(1, r.stdout(), err)
        self.assertIn("STATE: -media-needed-error", own(err))

    def test_other_destinations_do_not_wait_at_the_frontier(self):
        """Hors `usb:` / `socket:` (aucune sonde), un canal retour vivant n'arrête rien : les deux pages partent sans attendre
        l'état récupérable. TÉMOIN : test_an_intervention_pending_holds_the_page_until_it_is_done."""
        r = Rig(None, env=dict(self.ENV), uri="ipp://imprimante.local/ipp/print", feed=False)
        self.rigs.append(r)
        self.addCleanup(r.close)
        r.say(frame(41102))
        r.send(self.page1)
        time.sleep(0.2)
        r.send(self.page2, last=True)
        self.assert_clean_exit(r, 0)
        self.assertEqual(r.stdout(), self.ref2)
        self.assertLess(r.elapsed(), 3.0)


if __name__ == "__main__":
    unittest.main()
