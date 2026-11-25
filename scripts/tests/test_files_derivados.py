"""Candados FILES-DERIVADOS: un test fuera de Files que importa un módulo de Files entra sin enmienda.

Se prueba el chokepoint `_exigir_files_en_diff` con doble de `git` y que
`register_pr` escribe los derivados en el recibo bajo `files_derivados`.
Sin procesos reales (protocolo-tests): `show <sha>:<ruta>` se dobla para leer
el blob del head. Ningún aserto existente se reescribió: estos son nuevos.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dw import nucleo as dw_nucleo  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402

MAIN = "c" * 40
HEAD = "b" * 40


class FilesDerivadosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / "archivo").mkdir()
        self.proyecto = str(base / "app")
        Path(self.proyecto).mkdir()
        self.entry = {"id": "T-FD--PM-test--001", "project": self.proyecto,
                      "ticket": "T-FD", "gestion": str(self.gestion),
                      "branch": "dev/T-FD", "base": MAIN,
                      "directory": str(base / "wt"), "session": "ses_T-FD"}

    def _ticket(self, lineas, nombre="T-FD"):
        ruta = self.gestion / "epic-x" / "tickets" / f"{nombre}.md"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(f"# {nombre}\n\n## Files\n\n" + "\n".join(lineas) + "\n",
                        encoding="utf-8")

    def _git(self, cambios, blobs=None):
        blobs = blobs or {}

        def falso(project, *args):
            if args[:2] == ("diff", "--name-only"):
                return "\n".join(cambios)
            if args[:2] == ("fetch", "origin"):
                return ""
            if args[:1] == ("rev-parse",) and args[1] == "refs/remotes/origin/main":
                return MAIN
            if args[:1] == ("show",) and ":" in args[1]:
                sha, ruta = args[1].split(":", 1)
                if sha == HEAD:
                    if ruta not in blobs:
                        raise ValueError(f"sin blob: {ruta}")
                    return blobs[ruta]
                raise ValueError(f"sha inesperado: {sha}")
            raise AssertionError(f"git inesperado: {args}")
        return falso

    def _exigir(self, cambios, blobs=None):
        derivados = []
        with mock.patch.object(dw_registro, "git", side_effect=self._git(cambios, blobs)):
            dw_registro._exigir_files_en_diff([self.entry], str(self.root),
                                             self.proyecto, MAIN, HEAD,
                                             derivados_out=derivados)
        return derivados

    def test_test_que_importa_modulo_de_files_pasa_y_se_lista_derivado(self):
        # Rojo sin el fix: este diff se rechazaba aunque gate_cola esté en Files.
        self._ticket(["- `scripts/gate_cola.py`"])
        derivados = self._exigir(
            ["scripts/tests/test_x.py"],
            {"scripts/tests/test_x.py": "from gate_cola import encolar\n"})
        self.assertEqual(derivados, ["scripts/tests/test_x.py"])

    def test_import_de_paquete_declarado_como_carpeta(self):
        self._ticket(["- `scripts/dw/`"])
        derivados = self._exigir(
            ["scripts/tests/test_x.py"],
            {"scripts/tests/test_x.py": "from dw import registro\n"})
        self.assertEqual(derivados, ["scripts/tests/test_x.py"])

    def test_import_de_modulo_con_ruta_declarada(self):
        self._ticket(["- `scripts/dw/registro.py`"])
        derivados = self._exigir(
            ["scripts/tests/test_x.py"],
            {"scripts/tests/test_x.py": "import dw.registro as r\n"})
        self.assertEqual(derivados, ["scripts/tests/test_x.py"])

    def test_test_sin_import_de_files_sigue_rechazado(self):
        self._ticket(["- `scripts/gate_cola.py`"])
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tests/test_y.py"],
                         {"scripts/tests/test_y.py": "import os\n"})
        self.assertIn("scripts/tests/test_y.py", str(ctx.exception))

    def test_archivo_no_test_fuera_de_files_sigue_rechazado(self):
        self._ticket(["- `scripts/gate_cola.py`"])
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/otro.py"],
                         {"scripts/otro.py": "import gate_cola\n"})
        self.assertIn("scripts/otro.py", str(ctx.exception))

    def test_blob_ilegible_no_exime(self):
        self._ticket(["- `scripts/gate_cola.py`"])
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tests/test_x.py"], {})
        self.assertIn("scripts/tests/test_x.py", str(ctx.exception))

    def test_sintaxis_invalida_no_exime(self):
        self._ticket(["- `scripts/gate_cola.py`"])
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tests/test_x.py"],
                         {"scripts/tests/test_x.py": "from gate_cola import (\n"})
        self.assertIn("scripts/tests/test_x.py", str(ctx.exception))

    def test_test_ya_declarado_en_files_no_se_lista_como_derivado(self):
        self._ticket(["- `scripts/gate_cola.py`", "- `scripts/tests/test_x.py`"])
        self.assertEqual(self._exigir(
            ["scripts/tests/test_x.py"],
            {"scripts/tests/test_x.py": "from gate_cola import encolar\n"}), [])

    def test_recibo_del_registro_lista_el_derivado(self):
        self._ticket(["- `scripts/gate_cola.py`"])
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(status="delivered", commit=MAIN)
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.entry["id"])), datos)
        observado = {"pr": 7, "pr_repo": "owner/app", "pr_branch": "pm/n",
                     "pr_head": HEAD}
        blob = {"scripts/tests/test_x.py": "from gate_cola import encolar\n"}
        with mock.patch.object(dw_registro, "_entry", return_value=self.entry), \
             mock.patch.object(dw_registro, "_pedidos_de_pr", return_value=[]), \
             mock.patch.object(dw_registro, "_pr_registration", return_value=observado), \
             mock.patch.object(dw_registro, "git", side_effect=self._git(
                 ["scripts/tests/test_x.py"], blob)), \
             mock.patch.object(dw_registro, "_traer_revision", return_value=None), \
             mock.patch.object(dw_registro, "_exigir_adapters_en_files", return_value=False), \
             mock.patch.object(dw_registro, "_rechazo_congela", return_value=None), \
             mock.patch.object(dw_registro, "_exigir_frontera", return_value=None), \
             mock.patch.object(dw_registro, "_ancestor", return_value=True), \
             mock.patch.object(dw_registro, "_solapado_con_otro_pr", return_value=None), \
             mock.patch.object(dw_registro, "_rojo_sin_fix", return_value=None), \
             mock.patch.object(dw_registro, "_gate_reutilizado", return_value={
                 "resultado": "cache", "motivo": "sin-regate"}), \
             mock.patch.object(dw_registro, "_registrar_gate", return_value=None), \
             mock.patch("gate_cola.encolar", return_value={"id": "G-9"}), \
             mock.patch("despliegue.cupo", return_value=1), \
             mock.patch("despliegue.aviso", return_value=""), \
             mock.patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}), \
             mock.patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             mock.patch.object(dw_registro, "_mover_fila_reported", return_value=None), \
             mock.patch.object(dw_registro, "_avisar_pr_al_po", return_value=None):
            recibo = dw_registro.register_pr(str(self.root), self.entry["id"], 7, HEAD)
        self.assertEqual(recibo["files_derivados"], ["scripts/tests/test_x.py"])
        guardado = json.loads(dw_nucleo.receipt(self.root, self.entry["id"]).read_text())
        self.assertEqual(guardado["files_derivados"], ["scripts/tests/test_x.py"])


if __name__ == "__main__":
    unittest.main()
