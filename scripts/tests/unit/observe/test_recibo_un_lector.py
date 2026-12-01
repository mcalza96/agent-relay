#!/usr/bin/env python3
"""RECIBO-UN-LECTOR: los 6 lectores a mano usan `dw.nucleo.recibos`.

Candado AST, rojo sin el fix: ninguno de los 6 Files guarda el literal
`.delivery` (el lector único es el dueño del formato). Funcional: observa y
panel cuentan lo mismo que el lector único — archivo PODA-LANZAR incluido y
recibos rotos contados una sola vez — y las lecturas puntuales ven el recibo
archivado que antes parecía inexistente.
"""
from __future__ import annotations

import ast
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parents[2]
RAIZ = HERE.parent

import observe.dream as dream  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import observe.observe as observa  # noqa: E402
import observe.observe_devs as observa_devs  # noqa: E402
import observe.panel as panel  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import state as nucleo  # noqa: E402

FICHEROS = ("worktree/pr_watch.py", "observe/observe.py", "observe/panel.py", "observe/observe_devs.py",
            "messaging/mailbox.py", "observe/dream.py")
# Deuda R7 congelada por LANZAR-LECTOR-CANDADO (paso 4): solo puede achicar.
CONGELADA = {"pr_watch.py": 1, "observe/observe.py": 4, "observe/panel.py": 2,
             "observe/observe_devs.py": 4, "messaging/mailbox.py": 8, "observe/dream.py": 1}


def _literales_delivery():
    hallados = []
    for nombre in FICHEROS:
        arbol = ast.parse((RAIZ / nombre).read_text(encoding="utf-8"))
        for n in ast.walk(arbol):
            if (isinstance(n, ast.Constant) and isinstance(n.value, str)
                    and ".delivery" in n.value):
                hallados.append(f"{nombre}:{n.lineno}")
    return hallados


class CandadoLectorTest(unittest.TestCase):
    def test_seis_lectores_sin_formato_de_recibo_a_mano(self):
        self.assertEqual(_literales_delivery(), [])

    def test_deuda_r7_de_los_seis_solo_achica(self):
        deuda = {}
        for linea in (RAIZ / "frontera.txt").read_text(encoding="utf-8").splitlines():
            m = re.match(r"R7 scripts/(\S+):(\d+)\s+#", linea)
            if m:
                deuda[m.group(1)] = int(m.group(2))
        for nombre, tope in CONGELADA.items():
            self.assertLessEqual(deuda.get(nombre, 0), tope, nombre)


class ReciboUnLectorTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.proj = os.path.join(tmp.name, "proj")
        os.makedirs(self.proj)

    def recibo(self, pid, datos=None, *, archivo=False, crudo=None):
        base = os.path.join(self.root, ".lanzar")
        if archivo:
            base = os.path.join(base, "archivo", "2026-11")
            os.makedirs(base, exist_ok=True)
        texto = crudo if crudo is not None else json.dumps(
            {"id": pid, **(datos or {})})
        with open(os.path.join(base, pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            f.write(texto)

    def test_observa_y_panel_cuentan_como_el_lector_unico(self):
        self.recibo("T--vivo", {"status": "delivered", "pr": 10,
                                "despliegue": {"estado": "sin_estado"}})
        self.recibo("T--archivado", {"status": "delivered", "pr": 11,
                                     "despliegue": {"estado": "desplegado"}},
                    archivo=True)
        self.recibo("T--roto", crudo="{no json")

        ilegibles = []
        legibles = list(nucleo.recibos(self.root, ilegibles))
        self.assertEqual(len(legibles), 2)
        self.assertEqual(len(ilegibles), 1)

        foto = observa.observa_entregas(self.gestion)
        self.assertEqual(foto["total"], len(legibles))
        self.assertEqual(foto["no_parsean"], len(ilegibles))
        self.assertEqual(foto["con_pr"], 2)
        self.assertEqual(panel._prs_en_espera(self.gestion), 2)

    def test_lectores_puntuales_ven_el_recibo_archivado(self):
        pid = "T--archivado"
        sha = "a" * 40
        self.recibo(pid, {"status": "verified", "project": self.proj,
                          "verified": sha}, archivo=True)

        self.assertEqual(inbox.status_recibo(self.root, pid), "verified")
        self.assertEqual(observa_devs._dev_recibo(self.root, pid), "verified")
        ciclo = dream._ciclo_recibos(self.gestion)
        self.assertIn(pid, ciclo)
        self.assertEqual(ciclo[pid][1], "verified")
        self.assertEqual(ciclo[pid][2], sha)
        self.assertEqual(ciclo[pid][3], self.proj)

    def test_pr_watch_descarta_recibo_final_archivado(self):
        pid = "T--cerrado"
        self.recibo(pid, {"status": "closed", "linea": "x", "ticket": "T"},
                    archivo=True)
        entrada = {"id": pid, "ticket": "T", "linea": "x", "session": "ses-T"}
        with mock.patch.object(inbox, "launch_records", return_value=[entrada]), \
             mock.patch("wakeup.wake_loop.estado_pedido", return_value="vivo"), \
             mock.patch("wakeup.wake_loop.vivo_para", return_value=True):
            self.assertEqual(pr_watch.pedidos_vivos_por_linea(self.root), {})


if __name__ == "__main__":
    unittest.main()
