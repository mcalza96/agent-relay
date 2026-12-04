"""RUST-25B-READ-PATH: el lector vive junto al puente (`request show`).

El recibo se lee por el puente (`messaging.store.mostrar_recibo` via
`rust_puente.llamar("request show", ...)`), no del archivo; `state_store.py`
queda borrado y ningún módulo vivo lo importa. Todo con aserción sobre el
resultado esperado: en main falla el `assert`, no el import.
"""
import json
import os
import re
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[2]
RAIZ = SCRIPTS.parent

import messaging.store as tienda  # noqa: E402

PID = "P-25B--PM-a--001"

IMPORT_RE = re.compile(
    r"^\s*(?:from\s+worktree\s+import\s+state_store|"
    r"from\s+worktree\.state_store\s+import|"
    r"import\s+worktree\.state_store)\b")


class CaminoLecturaTest(unittest.TestCase):
    def test_lector_borrado(self):
        self.assertFalse((SCRIPTS / "worktree" / "state_store.py").exists(),
                         "state_store.py sigue vivo")

    def test_ningun_importador_vivo(self):
        vivos = []
        for ruta in sorted(SCRIPTS.rglob("*.py")):
            if "tests" in ruta.relative_to(SCRIPTS).parts:
                continue
            if "__pycache__" in ruta.parts:
                continue
            try:
                texto = ruta.read_text(encoding="utf-8")
            except OSError:
                continue
            if any(IMPORT_RE.match(linea) for linea in texto.splitlines()):
                vivos.append(str(ruta.relative_to(SCRIPTS)))
        self.assertEqual(vivos, [], "quedan importadores vivos de state_store")

    def test_lectura_por_el_puente(self):
        fuente = (SCRIPTS / "messaging" / "store.py").read_text(encoding="utf-8")
        self.assertIn('llamar("request show"', fuente)
        self.assertTrue(callable(getattr(tienda, "mostrar_recibo", None)),
                        "mostrar_recibo falta en messaging.store")
        for nombre in ("estado", "abierto", "retirar_huerfanos", "MemoLectura",
                       "ESTADOS", "TERMINALES", "CON_RECIBO"):
            self.assertTrue(hasattr(tienda, nombre), f"{nombre} falta en el motor")

    def test_puente_rust_con_show(self):
        fuente = (RAIZ / "crates" / "relay-cli" / "src" / "cmd" / "payload.rs").read_text(
            encoding="utf-8")
        self.assertIn("fn mostrar", fuente)
        self.assertIn("mostrar_recibo", fuente)


class MostrarReciboTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = os.path.join(tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))

    def test_mostrar_lee_lo_proyectado(self):
        tienda.proyectar_recibo(self.root, PID, "encolado", ticket="T-25B")
        visto = tienda.mostrar_recibo(self.root, PID)
        self.assertIsInstance(visto, dict)
        self.assertEqual(visto.get("id"), PID)
        self.assertEqual(visto.get("status"), "encolado")

    def test_mostrar_sin_recibo_da_none(self):
        self.assertIsNone(tienda.mostrar_recibo(self.root, "NADIE--PM-a--999"))

    def test_recibo_manual_se_lee_igual(self):
        ruta = os.path.join(self.root, ".lanzar", PID + ".delivery")
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump({"id": PID, "ticket": "T-25B", "status": "delivered"}, f)
        visto = tienda.mostrar_recibo(self.root, PID)
        self.assertIsInstance(visto, dict)
        self.assertEqual(visto.get("status"), "delivered")


if __name__ == "__main__":
    unittest.main()
