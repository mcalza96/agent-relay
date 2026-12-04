#!/usr/bin/env python3
"""COSECHA-SIN-HUECO: un cambio de la skill que no toca al drenador no deja turnos ociosos.

2026-11-26 15:34: con 3 turnos solo corrían 2 gates y había 7 encolados. Cada
fast-forward de la skill (PRs 468 y 467) dejaba al drenador sin reclamar hasta
que terminara el gate más largo. Los gates corren en un hijo nuevo que ya carga
el código nuevo; solo importa lo cargado en el proceso del drenador.

Candados:
1. Skill cambiada en un archivo que el drenador no tiene cargado: reclama el siguiente.
2. Cambio en un módulo cargado: cosecha y sale, como hoy.
3. `git diff` falla: cosecha y sale (fail-closed).
"""
import os
import subprocess
import sys
import tempfile
import threading
import types
import unittest
from pathlib import Path
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
from dist import install  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from integracion import integracion  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from worktree_fixture import lento  # noqa: E402


@integracion
@lento('drenar sirve cupo y carril por el binario real, con relevo de skill')
class DrenarSigueTest(ColaBase):
    def test_cambio_ajeno_reclama_el_tercero(self):
        for i in range(3):
            self.encolo(str(i) * 40, "entrega")
        cabeza, corriendo, suelta = ["a" * 40], threading.Barrier(2), threading.Event()

        def hijo(g, pedido):
            if cabeza[0] == "a" * 40:
                corriendo.wait(5)
                cabeza[0] = "b" * 40
                suelta.wait(0.3)
            return "ok", ""

        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", "a" * 40), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: cabeza[0]), \
             mock.patch.object(gate_cola.installation, "cambio_ajeno", return_value=True) as ajeno, \
             mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=2), \
             mock.patch.object(gate_cola, "_concurrencia", return_value=2), \
             mock.patch.object(gate_cola, "_correr_hijo", side_effect=hijo):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(sorted(e for _, e in hechos), ["ok", "ok", "ok"])
        ajeno.assert_called_with("a" * 40, "b" * 40)


def _git(repo, *args):
    return subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", *args],
                          capture_output=True, text=True, check=True).stdout.strip()


@integracion
@lento("repo git temporal como skill instalada")
class CambioAjenoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.skill = tmp.name
        os.makedirs(os.path.join(self.skill, "scripts"))
        self.escribir("scripts/gate_falso.py", "x = 1\n")
        self.escribir("scripts/panel_falso.py", "y = 1\n")
        _git(self.skill, "init", "-q")
        self.viejo = self.commit()
        modulo = types.ModuleType("gate_falso")
        modulo.__file__ = os.path.join(self.skill, "scripts", "gate_falso.py")
        for parche in (mock.patch.dict(os.environ, {"SCRUM_SKILL": self.skill}),
                       mock.patch.dict(sys.modules, {"gate_falso": modulo})):
            parche.start()
            self.addCleanup(parche.stop)

    def escribir(self, rel, texto):
        with open(os.path.join(self.skill, rel), "w", encoding="utf-8") as f:
            f.write(texto)

    def commit(self):
        _git(self.skill, "add", "-A")
        _git(self.skill, "commit", "-q", "-m", "c")
        return _git(self.skill, "rev-parse", "HEAD")

    def test_cambio_en_archivo_no_cargado_es_ajeno(self):
        self.escribir("scripts/panel_falso.py", "y = 2\n")
        self.assertTrue(install.cambio_ajeno(self.viejo, self.commit()))

    def test_cambio_en_modulo_cargado_no_es_ajeno(self):
        self.escribir("scripts/gate_falso.py", "x = 2\n")
        self.assertFalse(install.cambio_ajeno(self.viejo, self.commit()))

    def test_diff_que_falla_no_es_ajeno(self):
        self.assertFalse(install.cambio_ajeno(self.viejo, "f" * 40))


if __name__ == "__main__":
    unittest.main()
