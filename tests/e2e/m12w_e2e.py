"""Aides partagées des tests de bout en bout : le VRAI binaire, lancé comme cupsd le lance (argv, PPD en environnement,
raster sur stdin, flux ZjStream sur stdout, messages sur stderr). Les rasters viennent de build/genras (l'API d'écriture
de libcups)."""
import fcntl
import os
import pathlib
import struct
import subprocess
import threading
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
BUILD = ROOT / os.environ.get("M12W_BUILD", "build")
FILTER = BUILD / "rastertom12w"
GENRAS = BUILD / "genras"
PPD = ROOT / "tests" / "fixtures" / "m12w-min.ppd"

UEL = b"\x1b%-12345X"
PREAMBLE_HEAD = UEL + b"@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n@PJL INFO STATUS\r\n"
ENTER = b"@PJL ENTER LANGUAGE=ZJS\r\n"
EPILOGUE = UEL + b"@PJL EOJ\r\n" + UEL
START_DOC, END_DOC, START_PAGE, END_PAGE, BIH, BID, END_JBIG, PAUSE = 0, 1, 2, 3, 4, 5, 6, 11


def raster(*pages, cut=None, mode=None):
    """Flux raster des `pages` ; mode « ras2 » = lignes compressées (RLE), sinon brut (RaS3). `cut` tronque à cet octet."""
    cmd = [str(GENRAS)] + (["-m", mode] if mode else []) + list(pages)
    out = subprocess.run(cmd, capture_output=True, check=True).stdout
    return out if cut is None else out[:cut]


def run(stdin, options="", title="essai", copies="1", env=None, argv=None, ppd=PPD, timeout=60):
    e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "DEVICE_URI": "usb://HP/LaserJet%20Pro%20M12w"}
    if ppd is not None:
        e["PPD"] = str(ppd)
    if env:
        e.update(env)
    cmd = argv if argv is not None else [str(FILTER), "42", "sam", title, copies, options]
    p = subprocess.run(cmd, input=stdin, capture_output=True, env=e, timeout=timeout)
    return p.returncode, p.stdout, p.stderr.decode("utf-8", "replace")


def chunks(stream):
    """Types de chunk du flux, après le préambule PJL et la signature JZJZ ; rend (préambule, types, épilogue, items)."""
    i = stream.index(ENTER) + len(ENTER)
    assert stream[i:i + 4] == b"JZJZ", "signature JZJZ absente"
    head = stream[:i]
    pos = i + 4
    types, items = [], []
    while pos < len(stream) and stream[pos:pos + len(UEL)] != UEL:
        size, typ, nitems, itembytes = struct.unpack(">IIIH", stream[pos:pos + 14])
        assert stream[pos + 14:pos + 16] == b"ZZ", "chunk sans ZZ"
        assert itembytes == 12 * nitems and size >= 16 + itembytes
        its = [struct.unpack(">IHHI", stream[pos + 16 + 12 * k:pos + 28 + 12 * k]) for k in range(nitems)]
        types.append(typ)
        items.append(its)
        pos += size
    return head, types, stream[pos:], items


PAUSE_CHUNK = struct.pack(">IIIH", 16, PAUSE, 0, 0) + b"ZZ"


def split_stream(stream):
    """Découpe un flux en octets : (tête jusqu'à START_DOC inclus, [unités], queue END_DOC + épilogue). Une unité est une
    page entière (START_PAGE..END_PAGE, en octets) ou PAUSE_CHUNK. Sert à comparer deux flux page par page sans les décoder."""
    i = stream.index(ENTER) + len(ENTER) + 4  # après la signature JZJZ
    pos, units, page, head_end = i, [], None, None
    while pos < len(stream) and stream[pos:pos + len(UEL)] != UEL:
        size, typ = struct.unpack(">II", stream[pos:pos + 8])
        raw = stream[pos:pos + size]
        pos += size
        if typ == START_DOC:
            head_end = pos
        elif typ == START_PAGE:
            page = bytearray(raw)
        elif typ == END_PAGE:
            units.append(bytes(page + raw))
            page = None
        elif typ == PAUSE:
            assert page is None, "PAUSE au milieu d'une page"
            units.append(raw)
        elif typ == END_DOC:
            return stream[:head_end], units, stream[pos - size:]
        else:
            page += raw
    raise AssertionError("flux sans END_DOC")


ONE_PAGE = [START_DOC, START_PAGE, BIH, BID, END_JBIG, END_PAGE, END_DOC]


def filter_env(extra=None):
    e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "DEVICE_URI": "usb://HP/LaserJet%20Pro%20M12w", "PPD": str(PPD)}
    if extra:
        e.update(extra)
    return e


def pipe_high():
    """Un tuyau dont les deux bouts sont au-delà du descripteur 3, que spawn() doit pouvoir occuper pour le filtre."""
    low = os.pipe()
    high = tuple(fcntl.fcntl(fd, fcntl.F_DUPFD, 10) for fd in low)
    for fd in low:
        os.close(fd)
    return high


_live = []  # filtres lancés par le test en cours : FilterCase.tearDown tue ceux qu'une assertion ratée a laissés vivants


def spawn(stdin=subprocess.PIPE, pass_fd3=None, options="", env=None):
    """Lance le filtre comme cupsd. `pass_fd3` : descripteur (lecture) à exposer au filtre comme canal retour, fd 3."""
    p = _spawn(stdin, pass_fd3, options, env)
    _live.append(p)
    return p


def _spawn(stdin, pass_fd3, options, env=None):
    cmd = [str(FILTER), "7", "sam", "essai", "1", options]
    if pass_fd3 is None:
        return subprocess.Popen(cmd, stdin=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=filter_env(env))
    try:
        os.fstat(3)
    except OSError:
        pass
    else:
        raise unittest.SkipTest("le descripteur 3 du processus de test est déjà pris")
    os.dup2(pass_fd3, 3)
    try:
        return subprocess.Popen(cmd, stdin=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=filter_env(env),
                                pass_fds=(3,))
    finally:
        os.close(3)


def feed(p, data, piece=None, pause=0.0):
    """Écrit `data` sur le stdin du filtre dans un fil à part (le test lit pendant ce temps), puis le ferme."""

    def go():
        try:
            if piece is None:
                p.stdin.write(data)
            else:
                for i in range(0, len(data), piece):
                    p.stdin.write(data[i:i + piece])
                    p.stdin.flush()
                    if pause:
                        time.sleep(pause)
            p.stdin.close()
        except (BrokenPipeError, ValueError, OSError):
            pass  # le filtre est parti avant la fin de l'entrée : c'est ce que certains tests provoquent

    t = threading.Thread(target=go, daemon=True)
    t.start()
    return t


def drain(p, piece=65536, pause=0.0):
    """Lit toute la sortie du filtre, par morceaux de `piece` octets ; rend (sortie, stderr, code)."""
    out = bytearray()
    while True:
        b = p.stdout.read(piece)
        if not b:
            break
        out += b
        if pause:
            time.sleep(pause)
    err = p.stderr.read().decode("utf-8", "replace")
    p.stdout.close()
    p.stderr.close()
    p.wait(timeout=30)
    return bytes(out), err, p.returncode


class FilterCase(unittest.TestCase):
    """Socle des tests qui lancent le vrai filtre : le binaire doit exister, et un filtre resté vivant est tué à la fin."""
    @classmethod
    def setUpClass(cls):
        for f in (FILTER, GENRAS):
            if not f.exists():
                raise unittest.SkipTest(f"{f} absent : lancer `make` d'abord")

    def tearDown(self):
        # Un filtre qui ne répond plus (le défaut que ces tests cherchent) ne doit pas survivre au test qui l'a vu.
        while _live:
            p = _live.pop()
            if p.poll() is None:
                p.kill()
                p.wait()
            for f in (p.stdin, p.stdout, p.stderr):
                if f is not None and not f.closed:
                    try:
                        f.close()
                    except OSError:
                        pass  # stdin déjà cassé par un filtre parti : rien à fermer

    def assert_closed_after_one_page(self, rc, out, err):
        self.assertEqual(rc, 1, err)
        head, types, tail, _ = chunks(out)
        self.assertEqual(types, ONE_PAGE)
        self.assertEqual(tail, EPILOGUE)
        self.assertEqual(err.count("PAGE: "), 1)
