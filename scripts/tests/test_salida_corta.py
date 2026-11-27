"""Candados SALIDA-CORTA: dev_worktree imprime un resumen <=2 KB; --completo, el objeto entero."""
import contextlib
import io
import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import aprobaciones as dw_aprobaciones
from dw import cierre as dw_cierre
from dw import entrega as dw_entrega
from dw import preview as dw_preview
from dw import registro as dw_registro
import dev_worktree as dw

CANDADO_GLOBAL = True

INBOX = "/tmp/inbox-salida-corta"
PEDIDO = "T-1--PM-test--001"
SHA = "a" * 40
HEAD = "b" * 40


def _recibo(entregado=True, **extra):
    base = {"id": PEDIDO, "status": "delivered" if entregado else "closed",
            "project": "/tmp/app", "branch": "dev/T-1", "base": "c" * 40,
            "gestion": "/tmp/gestion", "directory": "/tmp/wt", "session": "ses_x",
            "commit": SHA, "ticket": "T-1",
            "rojo": {"base": "c" * 40, "head": HEAD},
            "cupo_despliegues": {"cerca": False},
            "gate_log": "x" * 50000}
    base.update(extra)
    return base


class SalidaCortaTest(unittest.TestCase):
    def _cli(self, argv):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            self.assertEqual(dw.main(argv), 0)
        return salida.getvalue()

    def test_registrar_pr_doble_de_50kb_imprime_2kb(self):
        grande = _recibo(pr=7, pr_head=HEAD, preview={"pid": 1, "puerto": 3100,
                                                     "sha": HEAD, "cwd": "/tmp/wt"})
        self.assertGreater(len(json.dumps(grande).encode("utf-8")), 50000)
        with patch.object(dw_registro, "register_pr", return_value=grande):
            linea = self._cli(["registrar-pr", INBOX, "--pedido", PEDIDO,
                               "--pr", "7", "--sha", HEAD])
        self.assertLessEqual(len(linea.encode("utf-8")), 2048)
        corto = json.loads(linea)
        self.assertEqual(corto["id"], PEDIDO)
        self.assertEqual(corto["status"], "delivered")
        self.assertEqual(corto["estado"], "delivered")
        self.assertEqual(corto["pr"], 7)
        self.assertEqual(corto["head"], HEAD)
        self.assertEqual(corto["pr_head"], HEAD)
        self.assertEqual(corto["commit"], SHA)
        self.assertTrue(corto["recibo"].endswith(f".lanzar/{PEDIDO}.delivery"))
        self.assertNotIn("gate_log", corto)

    def test_completo_imprime_el_objeto_entero(self):
        grande = _recibo(pr=7, pr_head=HEAD)
        with patch.object(dw_registro, "register_pr", return_value=grande):
            linea = self._cli(["registrar-pr", INBOX, "--completo", "--pedido", PEDIDO,
                               "--pr", "7", "--sha", HEAD])
        self.assertEqual(json.loads(linea), grande)

    def test_cada_consumidor_parsea_la_salida_corta(self):
        casos = [
            # (consumidor, subcomando, backend, resultado, campos que lee)
            ("dev entregar", ["entregar", INBOX, "--pedido", PEDIDO, "--commit", SHA],
             (dw_entrega, "deliver"), _recibo(),
             ["id", "status", "commit", "recibo"]),
            ("dev entregar encolado", ["entregar", INBOX, "--pedido", PEDIDO, "--commit", SHA],
             (dw_entrega, "deliver"),
             {"id": PEDIDO, "status": "gate-encolado", "gate_pedido": "g-1", "sha": SHA},
             ["id", "status", "gate_pedido", "sha", "recibo"]),
            ("PM registrar-pr", ["registrar-pr", INBOX, "--pedido", PEDIDO, "--pr", "7", "--sha", HEAD],
             (dw_registro, "register_pr"), _recibo(pr=7, pr_head=HEAD),
             ["id", "status", "pr", "head", "commit", "recibo"]),
            ("PO preview", ["preview", INBOX, "--pedido", PEDIDO],
             (dw_preview, "preview"),
             dict(_recibo(pr=7, pr_head=HEAD), accion="arrancado",
                  url="http://localhost:3100", estado_portada=200, log="/tmp/x.preview.log"),
             ["id", "status", "pr", "head", "accion", "url", "estado_portada", "log", "recibo"]),
            ("PO mergear", ["mergear", INBOX, "--pedido", PEDIDO],
             (dw_aprobaciones, "_mergear_encolado"),
             _recibo(entregado=False, pr=7, pr_head=HEAD, integrado="d" * 40,
                     despliegue={"estado": "publicado"}),
             ["id", "status", "pr", "head", "integrado", "despliegue", "recibo"]),
            ("PO cerrar", ["cerrar", INBOX, "--pedido", PEDIDO, "--integrado", "d" * 40],
             (dw_cierre, "close"),
             _recibo(entregado=False, despliegue={"estado": "publicado"}),
             ["id", "status", "despliegue", "recibo"]),
            ("PO aprobar+merge-auto", ["aprobar", INBOX, "--pr", "7", "--sha", HEAD],
             (dw_aprobaciones, "aprobar"),
             {"pr": 7, "sha": HEAD, "por": "po", "fecha": "2026-11-24T10:00:00+00:00",
              "merge_auto": {"estado": "bloqueo", "aviso": "repite cerrar"}},
             ["pr", "sha", "por", "merge_auto"]),
        ]
        for consumidor, argv, (modulo, nombre), resultado, campos in casos:
            with self.subTest(consumidor=consumidor):
                with patch.object(modulo, nombre, return_value=resultado):
                    linea = self._cli(argv)
                self.assertLessEqual(len(linea.encode("utf-8")), 2048, consumidor)
                corto = json.loads(linea)
                for campo in campos:
                    self.assertIn(campo, corto, f"{consumidor}: falta {campo}")


if __name__ == "__main__":
    unittest.main()
