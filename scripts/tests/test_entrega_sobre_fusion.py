"""Candados ENTREGA-SOBRE-FUSION: la entrega se prueba fusionada con origin/main.

2026-11-26: la PR 461 bajó un trinquete global en main y las entregas con base
anterior (G-707, G-709, G-710) cayeron rojas sin culpa del dev; cada una pidió
sincronizar y re-entregar. El gate de entrega prueba ahora el mismo árbol que
probará mergear (MERGE-FUSION); el recibo sigue en el commit del dev.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import gate_cola  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _git(repo, *args):
    return subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", *args],
                          capture_output=True, text=True, check=True).stdout.strip()


@integracion
@lento("repos git temporales con fusión real")
class EntregaSobreFusionTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = tmp.name
        _git(self.repo, "init", "-q", "-b", "main")
        self.escribir("comun.txt", "base\n")
        self.base = self.commit("base")

    def escribir(self, nombre, texto):
        with open(os.path.join(self.repo, nombre), "w", encoding="utf-8") as f:
            f.write(texto)

    def commit(self, mensaje):
        _git(self.repo, "add", "-A")
        _git(self.repo, "commit", "-q", "-m", mensaje)
        return _git(self.repo, "rev-parse", "HEAD")

    def main_en(self, sha):
        _git(self.repo, "update-ref", "refs/remotes/origin/main", sha)

    def rama_dev(self, nombre, texto):
        _git(self.repo, "checkout", "-q", "-b", "dev", self.base)
        self.escribir(nombre, texto)
        return self.commit("dev")

    def avanzar_main(self, nombre, texto):
        _git(self.repo, "checkout", "-q", "main")
        self.escribir(nombre, texto)
        return self.commit("main avanza")

    def rama_desde(self, nombre, desde, archivo, texto):
        _git(self.repo, "checkout", "-q", "-b", nombre, desde)
        self.escribir(archivo, texto)
        return self.commit(nombre)

    def avanzar_rama(self, nombre, archivo, texto):
        _git(self.repo, "checkout", "-q", nombre)
        self.escribir(archivo, texto)
        return self.commit(f"{nombre} avanza")

    def padres(self, sha):
        return _git(self.repo, "rev-list", "--parents", "-n1", sha).split()[1:]

    def archivos(self, sha):
        return set(_git(self.repo, "ls-tree", "--name-only", sha).splitlines())

    def test_entrega_atrasada_se_prueba_con_main(self):
        dev = self.rama_dev("dev.txt", "cambio\n")
        main = self.avanzar_main("main.txt", "nuevo\n")
        self.main_en(main)
        probado = dw_gate.con_main(self.repo, dev)
        self.assertNotEqual(probado, dev)
        self.assertEqual(self.archivos(probado), {"comun.txt", "dev.txt", "main.txt"})
        self.assertEqual(self.padres(probado), [main, dev])

    def test_entrega_que_contiene_main_se_prueba_tal_cual(self):
        dev = self.rama_dev("dev.txt", "cambio\n")
        self.main_en(self.base)
        self.assertEqual(dw_gate.con_main(self.repo, dev), dev)

    def test_conflicto_prueba_el_commit_del_dev(self):
        dev = self.rama_dev("comun.txt", "del dev\n")
        main = self.avanzar_main("comun.txt", "de main\n")
        self.main_en(main)
        self.assertEqual(dw_gate.con_main(self.repo, dev), dev)

    def test_sin_main_local_prueba_el_commit_del_dev(self):
        dev = self.rama_dev("dev.txt", "cambio\n")
        self.assertEqual(dw_gate.con_main(self.repo, dev), dev)

    def test_entrega_de_linea_se_prueba_con_el_head_de_la_linea_no_main(self):
        # Rojo sin el fix: con_main siempre fusionaba con origin/main, así que
        # el gate probaba main+sha y no el árbol que integrar produce (línea+sha).
        linea = self.rama_desde("pm/x", self.base, "linea.txt", "de la línea\n")
        dev = self.rama_desde("dev", linea, "dev.txt", "cambio\n")
        linea = self.avanzar_rama("pm/x", "linea2.txt", "otro ticket\n")
        main = self.avanzar_main("main.txt", "nuevo\n")
        self.main_en(main)
        probado = dw_gate.con_main(self.repo, dev, "refs/heads/pm/x")
        self.assertEqual(self.padres(probado), [linea, dev])
        self.assertEqual(self.archivos(probado),
                         {"comun.txt", "linea.txt", "linea2.txt", "dev.txt"})
        self.assertNotIn("main.txt", self.archivos(probado))

    def test_la_cola_gatea_la_fusion_y_el_recibo_queda_en_el_commit(self):
        dev = self.rama_dev("dev.txt", "cambio\n")
        main = self.avanzar_main("main.txt", "nuevo\n")
        self.main_en(main)
        pedido = {"project": self.repo, "sha": dev, "root": "/r", "request_id": "R-1", "ticket": "T"}
        with mock.patch("dw.entrega.pedido_vivo", return_value={}), \
                mock.patch("dw.entrega.completar") as completar, \
                mock.patch.object(dw_gate, "_gate_registro") as gate:
            self.assertEqual(gate_cola._ejecutar_entrega(pedido), ("ok", ""))
        probado = gate.call_args.args[1]
        self.assertEqual(self.archivos(probado), {"comun.txt", "dev.txt", "main.txt"})
        completar.assert_called_once_with("/r", "R-1", dev)


if __name__ == "__main__":
    unittest.main()
