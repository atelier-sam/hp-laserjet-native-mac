"""tools/build-linux.sh : les bornes du conteneur jetable (P7), éprouvées contre un faux ssh et un faux curl.

Ce que ces tests verrouillent, parce qu'un défaut ici couche l'hôte Docker (30/09 et 01/10) : chaque conteneur porte
--memory ET --memory-swap égaux, --cpus, --pids-limit, --init, --name, --rm ; aucun volume, port, réseau hôte ni mode
privilégié ; toute valeur est validée avant d'atteindre une ligne de commande distante ; la mémoire de l'hôte est lue
avant de lancer ; trois échecs de la sonde arrêtent NOTRE conteneur, par son nom.
"""

import os
import pathlib
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest

RACINE = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = RACINE / "tools" / "build-linux.sh"

# Faux ssh : journalise la commande distante, répond à la lecture de mémoire, simule `docker run` (lit l'archive sur
# l'entrée standard) et `docker stop` (qui débloque un `docker run` « bloqué »).
FAUX_SSH = r"""#!/bin/bash
cmd="${!#}"
printf '%s\n' "$cmd" >> "$FAUX_JOURNAL"
case "$cmd" in
*MemAvailable*) echo "${FAUX_MEMOIRE:-20000}" ;;
"docker stop"*) : > "$FAUX_ARRET" ;;
"docker run"*)
    if [ -n "${FAUX_MODIFIE:-}" ]; then
        # Le conteneur « installe ses paquets » : pendant ce temps, un fichier du projet change sur le disque.
        sleep 1
        printf 'Z' | dd of="$FAUX_MODIFIE" bs=1 seek=1500000 conv=notrunc 2> /dev/null
    fi
    cat > "$FAUX_ARCHIVE"
    if [ -n "${FAUX_BLOQUE:-}" ]; then
        until [ -e "$FAUX_ARRET" ]; do sleep 0.1; done
        exit 137
    fi
    if [ -n "${FAUX_SANS_FIN:-}" ]; then
        # Un conteneur qui sort en 0 sans être allé au bout (cible échouée, script coupé, arrêt) : jamais un vert.
        echo "== make e2e-rust"
        echo "make: *** [Makefile:250: e2e-rust] Error 1"
        exit 0
    fi
    echo "== TOUT VERT (faux)"
    exit "${FAUX_CODE:-0}"
    ;;
esac
"""

FAUX_CURL = r"""#!/bin/bash
[ -z "${FAUX_SONDE_KO:-}" ]
"""


def lancer(args, env_plus=None, cwd=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("FAUX_", "M12W_"))}
    env.update(env_plus or {})
    env.setdefault("M12W_SONDE_URL", "http://192.0.2.1:3000/")  # la sonde n'a pas de défaut : une chaîne vide la retire (test dédié)
    return subprocess.run(
        ["bash", str(SCRIPT), *args], capture_output=True, text=True, env=env, cwd=cwd, timeout=60
    )


class TestArguments(unittest.TestCase):
    """Rien n'atteint ssh sans avoir été validé : tous ces essais sortent en 64 avant toute commande distante."""

    def refus(self, *args):
        r = lancer(["--a-blanc", *args])
        self.assertEqual(r.returncode, 64, f"{args}: {r.stdout}{r.stderr}")
        self.assertNotIn("docker run", r.stdout)

    def test_hotes_dangereux(self):
        # « -v », « -J » passent un filtre de caractères seul : ssh les lirait comme des options.
        for h in ["-oProxyCommand=x", "-v", "-J", "a b", "h;x", "$(x)", "h`x`", ""]:
            self.refus("--hote", h)

    def test_images_dangereuses(self):
        for i in ["$(x)", "a b", "-v", "Debian", "i;x", ""]:
            self.refus("--image", i)

    def test_memoires_invalides(self):
        for m in ["0g", "3", "abc", "03g", "3gg", "g", "-3g", "1.5g", "7g", "6145m", ""]:
            self.refus("--memoire", m)

    def test_cpus_invalides(self):
        for c in ["0", "5", "x", "10", "-1", ""]:
            self.refus("--cpus", c)

    def test_cibles_inconnues_ou_piegees(self):
        for c in ["rm", "test; rm -rf /", "test $(id)", "fuzz", "", "test\nsanitize"]:
            self.refus("--cibles", c)

    def test_la_cible_rust_sans_suffixe_n_existe_pas(self):
        # Les cibles Rust portent le NOM de la cible du Makefile qu'elles lancent : « rust » seul n'en est pas une, et un mélange
        # avec une cible piégée est refusé en entier.
        for c in ["rust", "test-rust; id", "test-rust $(id)", "e2e-rust\ngolden-rust", "cargo", "test-rust xtask"]:
            self.refus("--cibles", c)

    def test_sondes_invalides(self):
        for u in ["ftp://x", "x", "http://x;y", "http://x y", "http://x?a=b", "http://$(x)"]:
            self.refus("--sonde", u)

    def test_sonde_obligatoire(self):
        """Sans `--sonde` ni M12W_SONDE_URL : refus (64), jamais une sonde par défaut qui viserait un hôte qui n'est pas le vôtre."""
        r = lancer(["--a-blanc"], {"M12W_SONDE_URL": ""})
        self.assertEqual(r.returncode, 64, r.stdout + r.stderr)
        self.assertIn("sonde obligatoire", r.stderr)
        self.assertNotIn("docker run", r.stdout)
        # et `--sonde` la donne, même sans la variable
        r = lancer(["--a-blanc", "--sonde", "http://192.0.2.1:3000/"], {"M12W_SONDE_URL": ""})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_argument_inconnu_et_valeur_manquante(self):
        self.refus("--bidon")
        self.refus("--memoire")

    def test_periode_de_sonde_invalide(self):
        for v in ["0", "x", "-1", "1.5"]:
            r = lancer(["--a-blanc"], {"M12W_SONDE_PERIODE": v})
            self.assertEqual(r.returncode, 64, v)


class TestCommande(unittest.TestCase):
    """La commande distante porte toutes les bornes, et aucune ouverture sur l'hôte."""

    @classmethod
    def setUpClass(cls):
        r = lancer(["--a-blanc"])
        assert r.returncode == 0, r.stderr
        cls.sortie = r.stdout

    def test_toutes_les_bornes(self):
        ligne = next(x for x in self.sortie.splitlines() if x.startswith("commande distante :"))
        for borne in ["--rm", "-i", "--init", "--memory 3g", "--memory-swap 3g", "--cpus 2", "--pids-limit 1024"]:
            self.assertRegex(ligne, rf"(^|\s){re.escape(borne)}(\s|$)", borne)
        self.assertRegex(ligne, r"--name m12w-linux-\d{8}-\d{6}-\d+\s")

    def test_aucune_ouverture_sur_l_hote(self):
        ligne = next(x for x in self.sortie.splitlines() if x.startswith("commande distante :"))
        for interdit in ["--privileged", "-v", "--volume", "--mount", "--net", "--network", "-p", "--publish", "--cap-add",
                         "--pid", "--ipc", "--uts", "--userns", "--device", "--security-opt"]:
            self.assertIsNone(re.search(rf"(^|\s){re.escape(interdit)}(\s|=|$)", ligne), interdit)
        self.assertNotIn("docker.sock", self.sortie)

    def test_les_tests_ne_tournent_pas_en_root(self):
        self.assertIn("runuser -u build -- nice -n 10 make", self.sortie)

    def test_le_garde_memoire_a_son_ps_dans_le_conteneur(self):
        # Mesuré le 11/11 : sans `ps` (absent des images « slim »), tools/garde-memoire.py est AVEUGLE et tue la commande dès la
        # première seconde. Le paquet qui le porte (procps) doit être installé par le script, pas supposé dans l'image.
        apt = next(x for x in self.sortie.splitlines() if x.startswith("apt-get install"))
        self.assertRegex(apt, r"(^|\s)procps(\s|$)")

    def test_les_cibles_rust_ne_recoivent_pas_de_jobserver_make(self):
        # `make -jN` passe à la recette un jobserver dont les descripteurs 3 et 4 ne sont pas ouverts : cargo l'annonce à chaque
        # appel. Les cibles Rust tournent en `-j1` (cargo règle seul son parallélisme), les cibles C gardent `-j$M12W_CPUS`.
        self.assertIn('jobs=$M12W_CPUS', self.sortie)
        self.assertRegex(self.sortie, r'\[ "\$cible" = test-rust \].*jobs=1')
        self.assertIn('make -k -j"$jobs" "$cible"', self.sortie)

    def test_apt_ne_lit_pas_l_archive(self):
        for ligne in self.sortie.splitlines():
            if ligne.startswith("apt-get"):
                self.assertIn("</dev/null", ligne)

    def test_a_blanc_n_ouvre_aucune_connexion(self):
        with tempfile.TemporaryDirectory() as d:
            for nom in ("ssh", "curl"):
                f = pathlib.Path(d, nom)
                f.write_text(f"#!/bin/bash\necho {nom} >> {d}/appels\nexit 1\n")
                f.chmod(0o755)
            r = lancer(["--a-blanc"], {"PATH": f"{d}:{os.environ['PATH']}"})
            self.assertEqual(r.returncode, 0)
            self.assertFalse(pathlib.Path(d, "appels").exists(), "ssh/curl appelé par --a-blanc")


class TestCiblesRust(unittest.TestCase):
    """Les cibles du filtre Rust (`test-rust`, `e2e-rust`, `golden-rust`) : l'image qui porte cargo, jamais un script différent."""

    IMAGE_RUST = "rust:1.99.1-slim-bookworm"

    def blanc(self, *args):
        r = lancer(["--a-blanc", *args])
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        ligne = next(x for x in r.stdout.splitlines() if x.startswith("commande distante :"))
        return r.stdout, ligne

    def test_une_cible_rust_prend_l_image_rust(self):
        for cible in ("test-rust", "e2e-rust", "golden-rust", "test-rust e2e-rust golden-rust"):
            _, ligne = self.blanc("--cibles", cible)
            self.assertIn(f" {self.IMAGE_RUST} bash -c ", ligne, cible)
            self.assertIn(f"M12W_CIBLES='{cible}'", ligne)

    def test_une_cible_c_garde_l_image_debian(self):
        for cible in ("all", "test sanitize", "golden", "e2e", "fuzz-smoke"):
            _, ligne = self.blanc("--cibles", cible)
            self.assertIn(" debian:12-slim bash -c ", ligne, cible)

    def test_un_melange_c_et_rust_prend_l_image_rust(self):
        # L'image Rust est une Debian 12 : gcc, libcups et python3 y sont installés par le script, comme dans l'image de base.
        _, ligne = self.blanc("--cibles", "all test-rust")
        self.assertIn(f" {self.IMAGE_RUST} bash -c ", ligne)

    def test_une_image_donnee_est_respectee(self):
        # `--image` est le choix de l'appelant : même pour une cible Rust, rien ne le remplace en silence (le script, lui, refuse
        # dans le conteneur une image sans la bonne version de rustc, code 70).
        _, ligne = self.blanc("--cibles", "test-rust", "--image", "debian:12-slim")
        self.assertIn(" debian:12-slim bash -c ", ligne)
        _, ligne = self.blanc("--cibles", "test-rust", "--image", "rust:1.99.1-bookworm")
        self.assertIn(" rust:1.99.1-bookworm bash -c ", ligne)

    def test_le_script_ne_depend_pas_des_cibles(self):
        # Les cibles voyagent par la variable M12W_CIBLES, jamais dans le texte du script : ce qu'on relit à blanc est ce qui
        # tourne, quelle que soit la liste.
        a, _ = self.blanc("--cibles", "all")
        b, _ = self.blanc("--cibles", "test-rust e2e-rust golden-rust")
        script = lambda sortie: sortie.split("---\n", 1)[1]  # noqa: E731
        self.assertEqual(script(a), script(b))

    def test_la_version_de_rustc_est_exigee_dans_le_conteneur(self):
        sortie, _ = self.blanc("--cibles", "test-rust")
        self.assertIn("rust/rust-toolchain.toml", sortie)
        self.assertIn("exit 70", sortie)
        self.assertIn('RUSTUP_TOOLCHAIN="$voulu"', sortie)


@unittest.skipUnless(shutil.which("git"), "git absent (outil du poste de développement, pas du conteneur Linux)")
class TestExecution(unittest.TestCase):
    """Le chemin réel contre un faux ssh, dans un petit dépôt git à part (le journal va dans son build/)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        d = pathlib.Path(self.tmp.name)
        self.depot = d / "depot"
        self.depot.mkdir()
        self.bin = d / "bin"
        self.bin.mkdir()
        for nom, texte in (("ssh", FAUX_SSH), ("curl", FAUX_CURL)):
            f = self.bin / nom
            f.write_text(texte)
            f.chmod(0o755)
        self.env = {
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "FAUX_JOURNAL": str(d / "appels-ssh"),
            "FAUX_ARRET": str(d / "arret"),
            "FAUX_ARCHIVE": str(d / "archive.tar"),
            "M12W_SONDE_PERIODE": "1",
        }
        git = ["git", "-C", str(self.depot), "-c", "user.name=t", "-c", "user.email=t@t"]
        subprocess.run([*git, "init", "-q"], check=True)
        (self.depot / "a.txt").write_text("suivi\n")
        (self.depot / ".gitignore").write_text("ignore.txt\nbuild/\n")
        subprocess.run([*git, "add", "a.txt", ".gitignore"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "x"], check=True)
        (self.depot / "ignore.txt").write_text("ignoré\n")
        (self.depot / "neuf.txt").write_text("non suivi\n")

    def appels(self):
        p = pathlib.Path(self.env["FAUX_JOURNAL"])
        return p.read_text().splitlines() if p.exists() else []

    def membres(self):
        # tarfile et non `tar -t` : le tar du Mac masque les entrées « ._* » à la lecture.
        with tarfile.open(self.env["FAUX_ARCHIVE"]) as t:
            return sorted(m.name for m in t if not m.isdir())

    def test_nominal_envoie_l_arbre_du_disque_sans_les_fichiers_ignores(self):
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("TOUT VERT", r.stdout)
        self.assertIn("arbre SALE", r.stdout)
        self.assertEqual(self.membres(), [".gitignore", "a.txt", "neuf.txt"])
        journaux = list((self.depot / "build").glob("linux-*.log"))
        self.assertEqual(len(journaux), 1)
        self.assertIn("TOUT VERT", journaux[0].read_text())

    def test_commit_envoie_le_dernier_commit_seulement(self):
        r = lancer(["--commit"], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.membres(), [".gitignore", "a.txt"])
        self.assertIn("propre", r.stdout)

    def test_la_commande_lancee_porte_les_bornes(self):
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stderr)
        run = [x for x in self.appels() if x.startswith("docker run")]
        self.assertEqual(len(run), 1)
        for borne in ["--rm", "--init", "--memory 3g", "--memory-swap 3g", "--cpus 2", "--pids-limit 1024", "--name m12w-linux-"]:
            self.assertIn(borne, run[0])

    def test_le_script_envoye_est_celui_montre_a_blanc(self):
        # Ce que `bash -c 'eval "$(echo B64 | base64 -d)"'` exécute dans le conteneur est exactement le script qu'on lit
        # à blanc : ce qu'on relit est ce qui tourne.
        blanc = lancer(["--a-blanc"]).stdout
        montre = blanc.split("---\n", 1)[1].rstrip("\n")
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stderr)
        run = next(x for x in self.appels() if x.startswith("docker run"))
        b64 = re.search(r"echo ([A-Za-z0-9+/=]+) \| base64 -d", run).group(1)
        decode = subprocess.run(["base64", "-d"], input=b64, capture_output=True, text=True, check=True).stdout
        self.assertEqual(decode.rstrip("\n"), montre)

    def test_un_fichier_appledouble_dans_l_arbre_n_est_pas_envoye(self):
        # Suivi de force (le gitignore global de la machine ignore souvent « ._* ») et envoyé par `--commit` : `git archive`
        # n'enlève rien, c'est la garde du script qui doit refuser. (En mode arbre, le tar du Mac écarte déjà ces fichiers.)
        (self.depot / "._intrus").write_text("x")
        git = ["git", "-C", str(self.depot), "-c", "user.name=t", "-c", "user.email=t@t"]
        subprocess.run([*git, "add", "-f", "._intrus"], check=True)
        subprocess.run([*git, "commit", "-q", "-m", "intrus"], check=True)
        r = lancer(["--commit"], self.env, self.depot)
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertIn("AppleDouble", r.stderr)
        self.assertEqual([x for x in self.appels() if x.startswith("docker")], [])

    @unittest.skipUnless(shutil.which("xattr"), "xattr absent (macOS seulement)")
    def test_les_attributs_etendus_ne_deviennent_pas_des_fichiers_appledouble(self):
        # Le tar du Mac ajoute « ._a.txt » pour tout fichier à attribut étendu : l'archive envoyée n'en porte aucun.
        subprocess.run(["xattr", "-w", "com.exemple.test", "valeur", str(self.depot / "a.txt")], check=True)
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.membres(), [".gitignore", "a.txt", "neuf.txt"])

    def test_l_archive_est_complete_avant_l_envoi(self):
        # Un fichier modifié pendant que le conteneur installe ses paquets ne doit pas entrer dans l'envoi : on prend la
        # photographie avant. Le faux `docker run` attend, modifie le fichier, puis lit : l'archive reçue est l'ancienne.
        grand = self.depot / "a.txt"
        grand.write_bytes(b"a" * 2_000_000)
        r = lancer([], {**self.env, "FAUX_MODIFIE": str(grand)}, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(grand.read_bytes()[1_500_000:1_500_001], b"Z", "le faux conteneur n'a pas modifié le fichier")
        with tempfile.TemporaryDirectory() as d:
            subprocess.run(["tar", "-xf", self.env["FAUX_ARCHIVE"], "-C", d, "a.txt"], check=True)
            recu = pathlib.Path(d, "a.txt").read_bytes()
        self.assertEqual(recu, b"a" * 2_000_000, "l'archive reçue contient une modification faite après son départ")

    def test_code_du_conteneur_transmis(self):
        r = lancer([], {**self.env, "FAUX_CODE": "3"}, self.depot)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)

    def test_un_zero_sans_le_marqueur_de_fin_n_est_pas_un_vert(self):
        # Mesuré le 11/11 : un run a rendu 0 après l'échec d'une cible, la suivante jamais lancée. Le 0 ne vaut vert que si le
        # script du conteneur a imprimé « == TOUT VERT » (il est en dernière ligne, après la dernière cible).
        r = lancer([], {**self.env, "FAUX_SANS_FIN": "1"}, self.depot)
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertIn("SANS avoir fini", r.stdout + r.stderr)

    def test_un_vrai_vert_garde_son_zero(self):
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("SANS avoir fini", r.stdout + r.stderr)

    def test_hote_sans_marge_rien_n_est_lance(self):
        r = lancer([], {**self.env, "FAUX_MEMOIRE": "6143"}, self.depot)
        self.assertEqual(r.returncode, 75, r.stdout + r.stderr)
        self.assertEqual([x for x in self.appels() if x.startswith("docker")], [])

    def test_marge_juste_suffisante(self):
        r = lancer([], {**self.env, "FAUX_MEMOIRE": "6144"}, self.depot)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_memoire_illisible_rien_n_est_lance(self):
        r = lancer([], {**self.env, "FAUX_MEMOIRE": "beaucoup"}, self.depot)
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertEqual([x for x in self.appels() if x.startswith("docker")], [])

    def test_sonde_en_echec_arrete_notre_conteneur_par_son_nom(self):
        r = lancer([], {**self.env, "FAUX_BLOQUE": "1", "FAUX_SONDE_KO": "1"}, self.depot)
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        run = next(x for x in self.appels() if x.startswith("docker run"))
        nom = re.search(r"--name (\S+)", run).group(1)
        arrets = [x for x in self.appels() if x.startswith("docker stop")]
        self.assertTrue(arrets, "aucun docker stop")
        for a in arrets:
            self.assertEqual(a.split()[-1], nom, f"arrêt d'un autre conteneur : {a}")
        self.assertIn("sonde en échec", r.stdout + r.stderr)

    def test_sonde_saine_ne_stoppe_rien_avant_la_fin(self):
        r = lancer([], self.env, self.depot)
        self.assertEqual(r.returncode, 0)
        # Le seul `docker stop` est le nettoyage de sortie, sur notre nom, après `docker run`.
        lignes = self.appels()
        i_run = next(i for i, x in enumerate(lignes) if x.startswith("docker run"))
        self.assertTrue(all(not x.startswith("docker stop") for x in lignes[: i_run + 1]))


if __name__ == "__main__":
    unittest.main()
