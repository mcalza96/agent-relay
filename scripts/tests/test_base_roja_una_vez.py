"""BASE-ROJA-UNA-VEZ: un rojo de main se detecta y se avisa una vez por SHA.

Candados con dobles de git, de la re-corrida y del buzón: ni suite, ni git, ni
procesos reales. Sin el fix no existe `dw.base_roja` y cada choque con el mismo
rojo de main re-descubre y re-avisa; con el fix una detección por SHA, un
[encargo] a urgencias, un [aviso] por PM y otro cuando el arreglo entra.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import frontera  # noqa: E402
import gate_cola  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
from dw import base_roja, entrega as dw_entrega, frontera_pr as dw_frontera_pr  # noqa: E402
from dw import gate as dw_gate, repite  # noqa: E402

MAIN1 = "1" * 40
MAIN2 = "2" * 40
HEAD = "b" * 40
BASE = "a" * 40
TREE = "c" * 40
A, B, C, D, E = (f"test_x.Caso > test_{n}" for n in "abcde")
CONFIG = '[roles.po]\nbuzon = "PO-x"\n[roles.urgencias]\nbuzon = "PM-urgencias"\n'
SIN_URGENCIAS = '[roles.po]\nbuzon = "PO-x"\n'


class BaseRojaTest(unittest.TestCase):
    config = CONFIG

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".agent-relay"))
        os.makedirs(os.path.join(self.gestion, "inbox"))
        Path(self.gestion, ".agent-relay", "proyecto.toml").write_text(self.config, encoding="utf-8")
        self.project = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(self.project, "scripts"))
        Path(self.project, "scripts", "frontera.txt").write_text("# sin deuda\n", encoding="utf-8")
        self.main = MAIN1
        self.mensajes: list = []
        self.recorridas: list = []
        self.main_rojos = [A, B, C, D, E]  # lo que la re-corrida ve fallar en main
        self.filas: list = []
        self.blame = "f" * 40 + " 1 1 1\n"
        self.parchear(gestion, "raiz_gestion", side_effect=lambda _p: self.gestion)
        self.parchear(inbox, "send", side_effect=self.enviar)
        self.parchear(inbox.proyectos, "suelto")
        self.parchear(dw_gate, "git", side_effect=self.git)
        self.parchear(dw_gate, "_filas_gate", side_effect=lambda _p: list(self.filas))
        self.parchear(dw_gate, "_fallos_en_destino", side_effect=self.rerun)
        self.parchear(repite, "rojo_en_arbol", return_value=None)

    def parchear(self, obj, nombre, **kw):
        p = patch.object(obj, nombre, **kw)
        m = p.start()
        self.addCleanup(p.stop)
        return m

    def git(self, _repo, *args):
        if args == ("rev-parse", dw_gate.MAIN):
            return self.main
        if args == ("rev-parse", f"{self.main}^{{tree}}"):
            return TREE
        if args[:1] == ("blame",):
            return self.blame
        raise ValueError(f"git inesperado: {args}")

    def rerun(self, _project, head, fallos):
        self.recorridas.append((head, list(fallos)))
        return {"nombres": [n for n in fallos if n in self.main_rojos]}

    def enviar(self, _root, para, de, texto, when=None):
        self.mensajes.append((para, de, texto))
        return f"M-{len(self.mensajes)}"

    def a(self, para):
        return [m for m in self.mensajes if m[0] == para]

    def pedido(self, quien="PM-a", tipo="registro", sha=HEAD):
        return {"id": "G-1", "project": self.project, "sha": sha, "quien": quien, "tipo": tipo,
                "ticket": "T-1", "pr": 7, "inicio": "2020-01-01T00:00:00+00:00"}

    def fila_roja(self, fallos, sha=HEAD):
        fila = {"sha": sha, "resultado": "rojo", "modo": "completa", "tests": {"tests": 9},
                "fallos": list(fallos), "inicio": "2026-11-27T22:00:00+00:00"}
        self.filas.append(fila)
        return fila

    def registro(self):
        return json.loads(Path(self.gestion, ".sesiones", base_roja.REGISTRO).read_text(encoding="utf-8"))


class DeteccionTest(BaseRojaTest):
    def test_fallo_que_tambien_falla_en_main_es_rojo_base(self):
        self.fila_roja([A, B])
        self.assertEqual(base_roja.clasificar("rojo", self.pedido()), "rojo-base")
        self.assertEqual(base_roja.clasificar("ok", self.pedido()), "ok")

    def test_fallo_nuevo_mezclado_sigue_rojo_y_lo_nombra(self):
        self.main_rojos = [A]
        self.fila_roja([A, B])
        self.assertEqual(base_roja.clasificar("rojo", self.pedido()), "rojo")
        de = base_roja.de_base(self.project, [A, B], quien="PM-a", ref="x")
        self.assertEqual(de["nombres"], [A])  # B no está en main: lo nombra el texto de hoy
        nuevos = [n for n in (A, B) if n not in de["nombres"]]
        self.assertEqual(nuevos, [B])

    def test_sin_dato_de_main_es_rojo_normal_y_no_escribe_registro(self):
        self.parchear(dw_gate, "_fallos_en_destino", return_value=None)
        self.fila_roja([A])
        self.assertIsNone(base_roja.de_base(self.project, [A], quien="PM-a", ref="x"))
        self.assertEqual(base_roja.clasificar("rojo", self.pedido()), "rojo")
        self.assertFalse(Path(self.gestion, ".sesiones", base_roja.REGISTRO).exists())
        self.assertEqual(self.mensajes, [])
        self.main = None  # main ilegible
        self.assertIsNone(base_roja.de_base(self.project, [A], quien="PM-a", ref="x"))

    def test_seis_choques_mismo_sha_una_recorrida_y_un_aviso_a_urgencias(self):
        for i in range(6):
            de = base_roja.de_base(self.project, [A, B, C, D, E], quien=f"PM-{i}", ref=f"entregar T-{i}")
            self.assertEqual(de["nombres"], [A, B, C, D, E])
        self.assertEqual(len(self.recorridas), 1)
        urgencias = self.a("PM-urgencias")
        self.assertEqual(len(urgencias), 1)
        self.assertEqual(urgencias[0][1], "base-roja")
        self.assertTrue(urgencias[0][2].startswith(f"[encargo] base roja de main {MAIN1[:12]}:"))
        for nombre in (A, B, C, D, E):
            self.assertIn(nombre, urgencias[0][2])
        self.assertEqual(self.a("PO-x"), [])
        self.assertEqual(len(self.registro()["shas"][MAIN1]["esperando"]), 6)

    def test_lista_crece_un_aviso_de_actualizacion(self):
        base_roja.de_base(self.project, [A], quien="PM-a", ref="x")
        base_roja.de_base(self.project, [A], quien="PM-b", ref="y")
        self.assertEqual(len(self.a("PM-urgencias")), 1)
        base_roja.de_base(self.project, [A, B], quien="PM-b", ref="y")
        self.assertEqual(len(self.a("PM-urgencias")), 2)
        self.assertIn(B, self.a("PM-urgencias")[1][2])
        base_roja.de_base(self.project, [A, B], quien="PM-c", ref="z")
        self.assertEqual(len(self.a("PM-urgencias")), 2)

    def test_pm_avisado_una_vez_por_sha(self):
        self.fila_roja([A])
        for _ in range(3):
            self.assertEqual(base_roja.clasificar("rojo", self.pedido()), "rojo-base")
            gate_cola._avisar(self.gestion, self.pedido(), "rojo-base", HEAD)
        pm = self.a("PM-a")
        self.assertEqual(len(pm), 1)
        self.assertIn("espera el arreglo; te aviso cuando entre", pm[0][2])
        self.assertTrue(pm[0][2].startswith("[aviso] base roja de main"))
        self.assertEqual(len(self.a("PM-urgencias")), 1)

    def test_arreglo_en_main_avisa_una_vez_a_los_que_esperaban(self):
        base_roja.de_base(self.project, [A], quien="PM-a", ref="entregar T-1")
        base_roja.de_base(self.project, [A], quien="PM-b", ref="registrar-pr 7")
        self.main, self.main_rojos = MAIN2, []
        base_roja.revisar(self.gestion)
        base_roja.revisar(self.gestion)
        self.assertEqual(self.a("PM-a")[-1][2].removesuffix(" {clase:resultado}"),
                         f"[aviso] base roja {MAIN1[:12]} resuelta en {MAIN2[:12]}: repite entregar T-1")
        self.assertEqual(len([m for m in self.a("PM-a")]), 1)
        self.assertEqual(len(self.a("PM-b")), 1)
        self.assertEqual(len(self.a("PM-urgencias")), 2)  # el encargo y la resolución
        self.assertIn("resuelta en", self.a("PM-urgencias")[1][2])

    def test_sin_rol_urgencias_avisa_al_po(self):
        Path(self.gestion, ".agent-relay", "proyecto.toml").write_text(SIN_URGENCIAS, encoding="utf-8")
        base_roja.de_base(self.project, [A], quien="PM-a", ref="x")
        self.assertEqual(len(self.a("PO-x")), 1)
        self.assertEqual(self.a("PM-urgencias"), [])

    def test_commit_que_introdujo_por_blame_en_frontera(self):
        viol = {("R5", "scripts/x.py", "1200")}
        nombre = "violación sin deuda R5 scripts/x.py:1200"
        with patch.object(dw_frontera_pr, "_frontera_en", return_value=("t", viol, {}, [])):
            de = base_roja.de_base(self.project, [nombre], quien="PM-a", ref=None, frontera=True)
        self.assertEqual(de["commit"][nombre], "f" * 12)
        self.assertIn(f"(commit {'f' * 12})", self.a("PM-urgencias")[0][2])

    def test_rojo_heredado_delega_en_la_primitiva(self):
        self.fila_roja([A], sha="probado1234567")
        with patch.object(base_roja, "en_destino", return_value=[A]) as primitiva:
            estado, detalle, heredados = dw_gate._rojo_heredado(
                self.project, dw_gate.MAIN, "probado1234567", ValueError("rojo"))
        primitiva.assert_called_once_with(self.project, dw_gate.MAIN, [A])
        self.assertEqual((estado, heredados), ("ok", [A]))
        self.assertEqual(self.recorridas, [])  # la comparación no se repite en el punto de llamada

    def test_remitente_base_roja_en_sistema(self):
        self.assertIn(base_roja.REMITENTE, inbox.SISTEMA)
        self.assertEqual(base_roja.REMITENTE, "base-roja")


class FronteraTest(BaseRojaTest):
    def setUp(self):
        super().setUp()
        self.viol_head = {("R5", "scripts/x.py", "1200")}
        self.viol_main = {("R5", "scripts/x.py", "1200")}

    def frontera_en(self, _project, head, _base):
        return ("t", self.viol_main if head == MAIN1 else self.viol_head, {}, [])

    def entregar(self, quien="PM-a"):
        entry = {"project": self.project, "base": BASE, "directory": self.tmp.name, "pm": quien}
        with patch.object(dw_entrega, "pedido_vivo", return_value=entry), \
             patch.object(dw_entrega, "_commit", return_value=HEAD), \
             patch.object(dw_entrega, "git", side_effect=lambda _d, *a: HEAD if a == ("rev-parse", "HEAD") else ""), \
             patch.object(dw_entrega, "_clean"), \
             patch.object(dw_entrega, "_sin_copias_de_gestion"), \
             patch.object(dw_entrega, "_reporte_cita"), \
             patch.object(dw_frontera_pr, "_frontera_en", side_effect=self.frontera_en):
            return dw_entrega._validar_entrega(self.gestion, "T-1--PM-a--001", HEAD, self.tmp.name)

    def test_frontera_de_base_en_entregar_dice_rojo_de_base(self):
        with self.assertRaises(ValueError) as ctx:
            self.entregar()
        texto = str(ctx.exception)
        self.assertIn(f"rojo de base de main {MAIN1[:12]}, ya avisado a urgencias; no escales", texto)
        self.assertIn("violación sin deuda R5 scripts/x.py:1200", texto)
        self.assertEqual(len(self.a("PM-urgencias")), 1)
        with self.assertRaises(ValueError):  # un segundo PM choca: sin segundo encargo
            self.entregar(quien="PM-b")
        self.assertEqual(len(self.a("PM-urgencias")), 1)
        self.assertEqual({e["quien"] for e in self.registro()["shas"][MAIN1]["esperando"]}, {"PM-a", "PM-b"})

    def test_frontera_solo_del_head_texto_de_hoy(self):
        self.viol_main = set()  # main está limpio: la violación es del head
        with self.assertRaises(ValueError) as ctx:
            self.entregar()
        texto = str(ctx.exception)
        self.assertNotIn("rojo de base", texto)
        self.assertIn("no se corre el gate", texto)
        self.assertEqual(self.mensajes, [])
        self.assertEqual(frontera.conciliar({}, self.viol_head)[0][0][:2], ("R5", "scripts/x.py"))


if __name__ == "__main__":
    unittest.main()
