"""FIRMA-ROLES-UNIDOS: un buzón que ocupa po y técnica firma una vez y cubre ambos.

Candados del ticket:

- Rojo sin el fix: con `po() == tecnica() == "claude"`, una firma `po` de claude
  (la de la PR 322) la acepta `exigir` sin UI. Hoy falla con «faltan aprobaciones
  tecnica» y no hay camino al merge sin volver a firmar.
- `aprobar` sobre un PR sin UI registra una sola firma del buzón y `exigir` la
  acepta; con UI asumida (fail closed) la firma `po` también basta sin UI.
- Con roles distintos una firma `po` NO cubre `tecnica`: los tests actuales de
  aprobaciones siguen verdes sin cambiar asserts.
- `_rechazar_doble_firma` no cambia: un mismo actor no firma dos veces el mismo
  PR y SHA.

Unitarios puros: dobles del puerto y del registro, sin procesos reales.
"""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import tests  # noqa: E402,F401 — protocolo de tests y aislamiento
from worktree import approvals as aprobaciones  # noqa: E402
import core.roles as roles  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
SHA = "a" * 40


class FirmaRolesUnidosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        self.root.mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")

    def unir_roles(self):
        """Configura el buzón claude para po y técnica (caso de producción)."""
        conf = self.root / ".agent-relay"
        conf.mkdir(exist_ok=True)
        (conf / "proyecto.toml").write_text(
            '[roles.po]\nbuzon = "claude"\n[roles.tecnica]\nbuzon = "claude"\n',
            encoding="utf-8")

    def fila(self, por, sha=SHA, sesion=None):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        registro = {"pr": 7, "sha": sha, "por": por}
        if sesion is not None:
            registro.update(harness="opencode", sesion=sesion)
        with path.open("a", encoding="utf-8") as archivo:
            archivo.write(json.dumps(registro) + "\n")
        return path

    def filas(self):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        if not path.is_file():
            return []
        return [json.loads(linea) for linea in path.read_text(encoding="utf-8").splitlines()]

    def aprobar(self, ui):
        """Firma real por el buzón claude, con la PR con/sin UI decidida."""
        with patch("inbox.launch_records",
                   return_value=[{"project": str(self.project)}]), \
                patch("gestion.raiz_gestion", return_value=str(self.gestion)), \
                patch.object(aprobaciones, "_ui_de_pr", return_value=ui), \
                patch("worktree.register._pedidos_de_pr", return_value=[]), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}):
            return aprobaciones.aprobar(str(self.root), 7, SHA)

    def test_identidad_es_el_conjunto_de_roles_del_buzon(self):
        self.unir_roles()
        self.assertEqual(roles.po(str(self.root)), "claude")
        self.assertEqual(roles.tecnica(str(self.root)), "claude")
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}):
            self.assertEqual(aprobaciones._identidad(str(self.root)),
                             frozenset({"po", "tecnica"}))
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "otro"}):
            with self.assertRaisesRegex(ValueError, "sin identidad válida"):
                aprobaciones._identidad(str(self.root))

    def test_rojo_sin_fix_firma_po_antigua_cubre_tecnica_sin_ui(self):
        # Repro de la PR 322: la firma quedó como "po" antes de registrar el
        # --sin-preview. Sin el fix, exigir dice «faltan aprobaciones tecnica».
        self.unir_roles()
        self.fila("po")
        usadas = aprobaciones.exigir(str(self.project), str(self.root), 7, SHA, ui=False)
        self.assertEqual([f["por"] for f in usadas], ["po"])
        self.assertIn("cubre tecnica", usadas[0]["cubre"])

    def test_una_firma_sin_ui_cubre_ambos_roles(self):
        self.unir_roles()
        fila = self.aprobar(ui=False)
        self.assertEqual(len(self.filas()), 1)
        self.assertEqual(fila["por"], "tecnica")
        usadas = aprobaciones.exigir(str(self.project), str(self.root), 7, SHA, ui=False)
        self.assertEqual([f["por"] for f in usadas], ["tecnica"])

    def test_firma_con_ui_asumida_tambien_cubre_sin_ui(self):
        self.unir_roles()
        fila = self.aprobar(ui=True)
        self.assertEqual(fila["por"], "po")
        usadas = aprobaciones.exigir(str(self.project), str(self.root), 7, SHA, ui=False)
        self.assertEqual([f["por"] for f in usadas], ["po"])
        self.assertIn("cubre tecnica", usadas[0]["cubre"])

    def test_roles_distintos_po_no_cubre_tecnica(self):
        self.assertEqual(roles.po(str(self.root)), "PO")
        self.assertEqual(roles.tecnica(str(self.root)), "claude")
        self.fila("po")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica"):
            aprobaciones.exigir(str(self.project), str(self.root), 7, SHA, ui=False)
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica"):
            aprobaciones.exigir(str(self.project), str(self.root), 7, SHA, ui=True)

    def test_doble_firma_del_mismo_actor_sigue_rechazada(self):
        self.unir_roles()
        self.fila("po", sesion="ses-1")
        with self.assertRaisesRegex(ValueError, "nunca dos firmas"):
            aprobaciones._rechazar_doble_firma(
                str(self.root), str(self.project), 7, SHA, "tecnica", ("opencode", "ses-1"))
        aprobaciones._rechazar_doble_firma(
            str(self.root), str(self.project), 7, SHA, "tecnica", ("opencode", "otra"))


if __name__ == "__main__":
    unittest.main()
