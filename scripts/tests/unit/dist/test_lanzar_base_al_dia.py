"""Candados LANZAR-BASE-AL-DIA (CUELLOS.md 2026-11-21, ticket M-1582).

1. `prepare` rechaza un pedido en línea atrás de origin/main, con el comando
   que la actualiza (`dev_worktree.py linea sincronizar`).
2. The pre-delivery exit is `relay dev_worktree descartar` (native,
   `crates/relay-cli/tests/descartar_cli.rs`).

Unitarios con dobles (protocolo M-231/M-233): ningún git real; la ascendencia
se inyecta con `_ancestor`.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parents[2]

from worktree import delivery as dw_entrega  # noqa: E402
from worktree import delivery as _lc_entrega  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS

MAIN = "m" * 40
TIP_LINEA = "t" * 40


class LineaAlDiaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        self.entry = {"id": "T-9--PM-test--001", "project": os.path.join(self.tmp.name, "app"),
                      "ticket": "T-9", "pm": "PM-test", "session": "ses_x", "linea": "linea-x",
                      "gestion": self.tmp.name, "directory": os.path.join(self.tmp.name, "wt"),
                      "branch": "dev/T-9--PM-test--001", "base": "b" * 40}

    def tearDown(self):
        self.tmp.cleanup()

    def test_exigir_linea_al_dia_sincroniza_linea_atrasada(self):
        with mock.patch.object(dw_entrega, "line", return_value={"branch": "pm/linea-x", "directory": "/wt/linea-x"}), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA) as git_mock, \
             mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
             mock.patch.object(_lc_entrega, "sync_line") as sync:
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, self.entry, self.entry["project"], MAIN))
        # Solo se consulta el SHA de la línea: la prelectura de MERGE_HEAD se retiró
        # porque el aborto vive en sync_line, bajo el launch_lock que inició el merge.
        git_mock.assert_called_once_with(self.entry["project"], "rev-parse", "refs/heads/pm/linea-x^{commit}")
        sync.assert_called_once_with(self.root, "linea-x", abort_on_conflict=True)

    def test_exigir_linea_al_dia_acepta_linea_que_contiene_main(self):
        with mock.patch.object(dw_entrega, "line", return_value={"branch": "pm/linea-x"}), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA), \
             mock.patch.object(dw_entrega, "_ancestor", return_value=True):
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, self.entry, self.entry["project"], MAIN))

    def test_exigir_linea_al_dia_sin_linea_no_mira_git(self):
        entry = dict(self.entry)
        del entry["linea"]
        with mock.patch.object(dw_entrega, "git") as git_mock:
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, entry, entry["project"], MAIN))
        git_mock.assert_not_called()

    def test_linea_atrasada_no_bloquea_preparacion_por_estar_atrasada(self):
        ln = {"branch": "pm/linea-x", "directory": "/wt/linea-x",
              "project": self.entry["project"], "pm": self.entry["pm"]}
        gitdir = Path(self.tmp.name) / "gitdir"
        gitdir.mkdir()
        with mock.patch.object(dw_entrega, "_binding", return_value=self.entry["project"]), \
             mock.patch.object(installation, "instalar", return_value=[]), \
             mock.patch.object(installation, "modo_auto_hospedado", return_value=False), \
             mock.patch.object(dw_entrega, "_main_fresco", return_value=MAIN), \
             mock.patch.object(dw_entrega, "_validar_base_consumidor", return_value=None), \
             mock.patch.object(dw_entrega, "_exigir_lanzable", return_value=None), \
             mock.patch.object(dw_entrega, "_location", return_value=(self.entry["directory"], self.entry["branch"])), \
             mock.patch.object(dw_entrega, "line", return_value=ln), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA), \
             mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
             mock.patch.object(_lc_entrega, "sync_line") as sync, \
             mock.patch.object(dw_entrega, "_gitdir", return_value=gitdir):
            resultado = dw_entrega.prepare(self.root, dict(self.entry))
        self.assertEqual(resultado["base"], TIP_LINEA)
        sync.assert_called_once_with(self.root, "linea-x", abort_on_conflict=True)

    def test_linea_de_otro_pm_o_proyecto_se_rechaza_antes_de_sincronizar(self):
        for campo, valor in (("pm", "PM-otro"), ("project", "/otro/app")):
            with self.subTest(campo=campo):
                ln = {"branch": "pm/linea-x", "directory": "/wt/linea-x",
                      "project": self.entry["project"], "pm": self.entry["pm"]}
                ln[campo] = valor
                with mock.patch.object(dw_entrega, "_binding", return_value=self.entry["project"]), \
                     mock.patch.object(installation, "instalar", return_value=[]), \
                     mock.patch.object(installation, "modo_auto_hospedado", return_value=False), \
                     mock.patch.object(dw_entrega, "_main_fresco", return_value=MAIN), \
                     mock.patch.object(dw_entrega, "_validar_base_consumidor", return_value=None), \
             mock.patch.object(dw_entrega, "_exigir_lanzable", return_value=None), \
                     mock.patch.object(dw_entrega, "_location", return_value=(self.entry["directory"], self.entry["branch"])), \
                     mock.patch.object(dw_entrega, "line", return_value=ln), \
                     mock.patch.object(dw_entrega, "git") as git_mock, \
                     mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
                     mock.patch.object(_lc_entrega, "sync_line") as sync, \
                     mock.patch.object(dw_entrega, "_gitdir", return_value=Path(self.tmp.name)):
                    with self.assertRaisesRegex(ValueError, "es de otro PM o proyecto"):
                        dw_entrega.prepare(self.root, dict(self.entry))
                sync.assert_not_called()
                git_mock.assert_not_called()  # ni se lee ni se muta la rama de la línea


if __name__ == "__main__":
    unittest.main()
