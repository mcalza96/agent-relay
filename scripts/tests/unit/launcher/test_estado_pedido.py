"""ESTADO-PEDIDO: un predicado de vida, una politica fail-closed y un solo tope."""
import ast
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# Nucleo primero, con scripts/ al frente: con adapters/opencode antepuesto,
# `import lanzar` daria el adapter (sin propio ni _puerto) y el proceso entero
# lo heredaria. El adapter ya no inyecta nada en el nucleo desde R1.
import launcher.launch as lanzar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

HARNESS = "falso"


class EstadoPedidoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        self.qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(self.qdir)
        self.vivos, self.sin_responder = set(), set()
        self.puerto = mock.Mock()
        self.puerto.activas.side_effect = self._activas
        for parche in (mock.patch.object(lanzar, "propio", return_value=HARNESS),
                       mock.patch.object(lanzar, "_puerto", return_value=self.puerto)):
            parche.start()
            self.addCleanup(parche.stop)

    def _activas(self, root, entradas):
        out = []
        for entry in entradas:
            sid = entry.get("session")
            if sid in self.sin_responder:
                raise RuntimeError("harness no responde")
            if sid in self.vivos:
                out.append(entry)
        return out

    def registro(self, pid, sid, *, harness=HARNESS, status="launching", delivery=None):
        entry = {"id": pid, "session": sid, "ticket": "T-" + pid,
                 "pm": "PM-a", "harness": harness, "status": status, "title": "dev T"}
        with open(os.path.join(self.qdir, "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        if delivery:
            with open(os.path.join(self.qdir, pid + ".delivery"), "w", encoding="utf-8") as f:
                json.dump({"id": pid, "status": delivery}, f)
        return entry

    def test_cupo_y_reencolado_ignoran_viejos_y_toman_solo_el_vivo(self):
        self.registro("viejo-delivery", "ses-d", delivery="closed")
        self.registro("viejo-recibo", "ses-r", status="closed")
        self.registro("muerto", "ses-m")
        self.registro("sin-harness", "ses-n", harness=None)
        self.registro("vivo", "ses-v")
        self.vivos = {"ses-d", "ses-r", "ses-v"}  # el puerto ve vivos a los viejos
        total, activos = wake_nucleo.vivos_en(self.root)
        self.assertEqual(total, 1)
        self.assertEqual([e["id"] for e in activos], ["vivo"])
        vivos = wake_nucleo.devs_sin_entregar(self.root, HARNESS)
        self.assertEqual([e["id"] for e in vivos], ["vivo"])

    def test_harness_no_responde_cuenta_cupo_y_no_se_reencola(self):
        self.registro("sin-responder", "ses-x")
        self.registro("vivo", "ses-v")
        self.sin_responder = {"ses-x"}
        self.vivos = {"ses-v"}
        self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 2)
        vivos = wake_nucleo.devs_sin_entregar(self.root, HARNESS)
        self.assertEqual([e["id"] for e in vivos], ["vivo"])

    def _snapshot(self):
        """Contenido de cada archivo/directorio bajo .lanzar: detecta write/rename/unlink."""
        snap = {}
        for base, dirs, files in os.walk(self.qdir):
            for name in dirs:
                snap[os.path.relpath(os.path.join(base, name), self.qdir) + "/"] = b""
            for name in files:
                path = os.path.join(base, name)
                with open(path, "rb") as f:
                    snap[os.path.relpath(path, self.qdir)] = f.read()
        return snap

    def test_predicado_puro_tolera_linea_rota_y_no_archiva(self):
        entry = self.registro("entregado", "ses-e", delivery="closed")
        log = os.path.join(self.qdir, "log")
        with open(log, "a", encoding="utf-8") as f:
            f.write("{ json partido\n")  # línea rota: el predicado no debe reventar
        antes = self._snapshot()

        self.assertEqual(wake_nucleo.estado_pedido(entry, self.root), "terminal")

        # Ninguna llamada a write/rename/unlink en el camino del predicado.
        self.assertEqual(self._snapshot(), antes)
        self.assertFalse(os.path.exists(os.path.join(self.qdir, "archivo")))
        # El entregado sigue en .lanzar/log: los seis consumidores lo ven.
        self.assertIn(json.dumps(entry), Path(log).read_text(encoding="utf-8").splitlines())

    def test_un_solo_tope(self):
        raiz = Path(__file__).resolve().parents[3]
        lanzables = (raiz / script("lanzables")).read_text(encoding="utf-8")
        self.assertNotIn("CUPO_TOPE_DEV", lanzables)
        self.assertIn("MAX_GLOBAL", lanzables)

    def test_candado_estructural(self):
        raiz = Path(__file__).resolve().parents[3]
        archivos = [raiz / n for n in (script("lanzar"), script("lanzables"), script("wake_nucleo"))]
        # CORTE-CAPAS-BOARD: el predicado bajó a core.records; el envoltorio de
        # wake_loop ya no trae el filtro. El candado lee la casa donde vive.
        archivos.append(raiz / "core" / "records.py")
        self.assertGreater(len(archivos), 0)  # PID-ZOMBIE: revisar mas de 0 archivos
        consumidores = {(script("wake_nucleo").name, "vivos_en"),
                        (script("wake_nucleo").name, "devs_sin_entregar")}
        vistos, predicado = set(), ""
        for archivo in archivos:
            texto = archivo.read_text(encoding="utf-8")
            lineas = texto.splitlines()
            for nodo in ast.walk(ast.parse(texto)):
                if not isinstance(nodo, ast.FunctionDef):
                    continue
                cuerpo = "\n".join(lineas[nodo.lineno - 1:nodo.end_lineno])
                if (archivo.name, nodo.name) in consumidores:
                    vistos.add((archivo.name, nodo.name))
                    self.assertIsNone(re.search(r"\.delivery|ENTREGA_TERMINAL", cuerpo),
                                      f"{archivo.name}:{nodo.name} filtra por su cuenta")
                if nodo.name == "estado_pedido":
                    predicado = cuerpo
        self.assertEqual(vistos, consumidores)
        self.assertIsNotNone(re.search(r"\.delivery|ENTREGA_TERMINAL", predicado))
        # M-3215: sin archivado en este ticket (va en el suyo propio).
        self.assertNotIn("def _archivar", script("wake_nucleo").read_text(encoding="utf-8"))
        self.assertNotIn('os.path.join("archivo", "log")',
                         (raiz / script("lanzables")).read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
