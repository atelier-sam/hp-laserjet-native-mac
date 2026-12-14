"""Tests de triple_bilan.py : le bilan du triple HP = C = Rust ne doit PAS passer pour vert un banc qui n'a rien prouvé.

Chaque test construit des rapports à la main (aucun processus, aucun filtre) : ils coûtent quelques millisecondes.
"""
import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout

import triple_bilan


def rapport(n=600, graine=1, stats=None, ecarts=None):
    return {"graine": graine, "n": n, "stats": stats if stats is not None else {"IDENTIQUE": n}, "ecarts": ecarts or []}


class Bilan(unittest.TestCase):
    def test_deux_passes_identiques_tiennent(self):
        self.assertEqual(triple_bilan.bilan(rapport(), rapport(), 600), [])

    def test_une_autre_graine_n_est_pas_le_meme_triple(self):
        raisons = triple_bilan.bilan(rapport(graine=1), rapport(graine=2), 600)
        self.assertTrue(any("graines différentes" in r for r in raisons), raisons)

    def test_moins_de_cas_que_le_minimum_ne_tient_pas(self):
        raisons = triple_bilan.bilan(rapport(n=599), rapport(n=599), 600)
        self.assertEqual(len(raisons), 2, raisons)

    def test_un_ecart_cote_rust_est_nomme(self):
        rust = rapport(stats={"IDENTIQUE": 599, "ECART": 1}, ecarts=[{"nom": "banc-1-0042"}])
        raisons = triple_bilan.bilan(rapport(), rust, 600)
        self.assertTrue(any("banc-1-0042" in r for r in raisons), raisons)
        self.assertTrue(any("599/600" in r for r in raisons), raisons)

    def test_un_compte_incoherent_ne_passe_pas(self):
        # 599 identiques sur 600 sans aucun autre état : un cas a disparu, ce n'est pas un vert.
        raisons = triple_bilan.bilan(rapport(), rapport(stats={"IDENTIQUE": 599}), 600)
        self.assertTrue(any("compte incohérent" in r for r in raisons), raisons)


class Temoin(unittest.TestCase):
    def test_tout_rouge_pour_la_bonne_raison(self):
        self.assertEqual(triple_bilan.temoin(rapport(n=40, stats={"ECART": 40})), [])

    def test_un_cas_vert_est_un_banc_aveugle(self):
        raisons = triple_bilan.temoin(rapport(n=40, stats={"ECART": 39, "IDENTIQUE": 1}))
        self.assertTrue(any("39/40" in r for r in raisons), raisons)

    def test_rouge_pour_une_autre_raison_ne_prouve_rien(self):
        raisons = triple_bilan.temoin(rapport(n=40, stats={"ECART": 38, "HP_ECHEC": 2}))
        self.assertTrue(any("HP_ECHEC" in r for r in raisons), raisons)

    def test_aucun_cas_joue_ne_prouve_rien(self):
        self.assertTrue(triple_bilan.temoin(rapport(n=0, stats={})))


class Ligne_de_commande(unittest.TestCase):
    def ecrire(self, dossier, nom, contenu):
        chemin = os.path.join(dossier, nom)
        with open(chemin, "w", encoding="utf-8") as f:
            json.dump(contenu, f)
        return chemin

    def jouer(self, *argv):
        sortie = io.StringIO()
        with redirect_stdout(sortie):
            code = triple_bilan.main(list(argv))
        return code, sortie.getvalue()

    def test_codes_de_sortie(self):
        with tempfile.TemporaryDirectory() as d:
            c = self.ecrire(d, "c.json", rapport())
            r = self.ecrire(d, "r.json", rapport())
            mauvais = self.ecrire(d, "m.json", rapport(stats={"IDENTIQUE": 599, "ECART": 1}, ecarts=[{"nom": "x"}]))
            t = self.ecrire(d, "t.json", rapport(n=40, stats={"ECART": 40}))
            code, texte = self.jouer("bilan", c, r)
            self.assertEqual(code, 0)
            self.assertIn("600/600", texte)
            self.assertEqual(self.jouer("bilan", c, mauvais)[0], 1)
            self.assertEqual(self.jouer("temoin", t)[0], 0)
            self.assertEqual(self.jouer("temoin", c)[0], 1)  # un rapport tout vert n'est PAS un témoin rouge

    def test_un_rapport_absent_ou_tronque_est_une_erreur_nette(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(SystemExit):
                triple_bilan.lire(os.path.join(d, "absent.json"))
            tronque = self.ecrire(d, "t.json", {"graine": 1})
            with self.assertRaises(SystemExit):
                triple_bilan.lire(tronque)


if __name__ == "__main__":
    unittest.main()
