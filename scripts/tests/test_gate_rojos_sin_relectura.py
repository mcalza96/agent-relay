"""GATE-ROJOS-SIN-RELECTURA: clasificar N rojos no relee el libro del gate N veces.

El 2026-11-28 un gate de selección terminó sus tests en 132 s y luego giró 40 min
al 100 % de CPU bajo el candado de base roja: `de_base` llamaba a `_introdujo`
por cada rojo (121), cada uno leía todas las filas del libro y llamaba a
`verde()` por fila, y `verde()` re-parseaba el libro entero (111 MB) para ver
cruces. Candados: el libro se parsea una vez por versión, un append obliga a
releerlo, y `de_base` calcula el rango de tests una sola vez por llamada.
Con dobles: ni suite, ni git real, ni procesos.
"""
from __future__ import annotations

import builtins
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import gestion  # noqa: E402
import inbox  # noqa: E402
from dw import base_roja, rojo  # noqa: E402
from dw import gate as dw_gate, repite  # noqa: E402

MAIN = "1" * 40
TREE = "c" * 40
VERDE_TREE = "d" * 40


def fila(sha, inicio, dur=60, **extra):
    return {"proyecto": "app", "sha": sha, "modo": "completa", "resultado": "ok",
            "inicio": inicio, "duracion_s": dur, "espera_s": 0, "tests": {"tests": 9}, **extra}


class LibroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = self.tmp.name
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.ruta = os.path.join(self.gestion, ".sesiones", dw_gate.GATES)
        cache = getattr(rojo, "_COMPLETAS", {})  # sin el fix no existe: el candado falla por conducta
        cache.clear()
        self.addCleanup(cache.clear)

    def escribir(self, filas, modo="w"):
        with open(self.ruta, modo, encoding="utf-8") as f:
            for x in filas:
                f.write(json.dumps(x) + "\n")

    def contar_aperturas(self):
        abiertos = []
        real = builtins.open

        def espia(ruta, *a, **k):
            if os.fspath(ruta) == self.ruta:
                abiertos.append(ruta)
            return real(ruta, *a, **k)
        p = patch("builtins.open", side_effect=espia)
        p.start()
        self.addCleanup(p.stop)
        return abiertos


class CruceUnaLecturaTest(LibroTest):
    def test_muchas_filas_un_solo_parseo_del_libro(self):
        filas = [fila(f"{i:040x}", f"2026-11-0{1 + i % 9}T0{i % 10}:00:00+00:00", gestion=self.gestion)
                 for i in range(200)]
        self.escribir(filas)
        abiertos = self.contar_aperturas()
        for f in filas:
            dw_gate.verde(f)
        self.assertEqual(len(abiertos), 1, "verde() por fila no debe re-parsear el libro")

    def test_append_cambia_la_version_y_se_relee(self):
        a = fila("a" * 40, "2026-11-01T00:00:00+00:00", gestion=self.gestion)
        self.escribir([a])
        self.assertTrue(dw_gate.verde(a), "sola, no cruza a nadie")
        self.escribir([fila("b" * 40, "2026-11-01T00:00:30+00:00")], modo="a")
        self.assertFalse(dw_gate.verde(a), "tras el append ve la completa que la cruza")

    def test_la_propia_corrida_no_cuenta_como_cruce(self):
        a = fila("a" * 40, "2026-11-01T00:00:00+00:00", gestion=self.gestion)
        lejos = fila("b" * 40, "2026-11-05T00:00:00+00:00")
        self.escribir([a, lejos])
        self.assertTrue(dw_gate.verde(a))

    def test_con_salida_por_hilo_no_lee_el_libro(self):
        a = fila("a" * 40, "2026-11-01T00:00:00+00:00", gestion=self.gestion, salida_por_hilo=True)
        self.escribir([a, fila("b" * 40, "2026-11-01T00:00:30+00:00")])
        abiertos = self.contar_aperturas()
        self.assertTrue(dw_gate.verde(a))
        self.assertEqual(abiertos, [])

    def test_libro_ilegible_falla_hacia_no_cruce_como_antes(self):
        a = fila("a" * 40, "2026-11-01T00:00:00+00:00", gestion=self.gestion)
        Path(self.ruta).write_text("{no es json\n", encoding="utf-8")
        self.assertTrue(dw_gate.verde(a))


class DeBaseUnRangoTest(LibroTest):
    def setUp(self):
        super().setUp()
        os.makedirs(os.path.join(self.gestion, "inbox"))
        os.makedirs(os.path.join(self.gestion, ".agent-relay"))
        Path(self.gestion, ".agent-relay", "proyecto.toml").write_text(
            '[roles.po]\nbuzon = "PO-x"\n[roles.urgencias]\nbuzon = "PM-urgencias"\n', encoding="utf-8")
        self.project = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(self.project, "scripts"))
        self.nombres = [f"test_x.Caso > test_{i}" for i in range(50)]
        self.lecturas = 0
        self.logs = 0
        for obj, nombre, kw in (
                (gestion, "raiz_gestion", {"side_effect": lambda _p: self.gestion}),
                (inbox, "send", {"return_value": "M-1"}),
                (inbox.proyectos, "suelto", {}),
                (dw_gate, "git", {"side_effect": self.git}),
                (dw_gate, "_filas_gate", {"side_effect": self.filas_gate}),
                (dw_gate, "_fallos_en_destino", {"side_effect": lambda _p, _h, n: {"nombres": list(n)}}),
                (repite, "rojo_en_arbol", {"return_value": None})):
            p = patch.object(obj, nombre, **kw)
            p.start()
            self.addCleanup(p.stop)

    def filas_gate(self, _p):
        self.lecturas += 1
        return [dict(fila("e" * 40, "2026-11-01T00:00:00+00:00"), tree=VERDE_TREE)]

    def git(self, _repo, *args):
        if args == ("rev-parse", dw_gate.MAIN):
            return MAIN
        if args == ("rev-parse", f"{MAIN}^{{tree}}"):
            return TREE
        if args[:1] == ("log",):
            self.logs += 1
            return f"{MAIN} {TREE}\n{'2' * 40} {VERDE_TREE}\n"
        raise ValueError(f"git inesperado: {args}")

    def test_cincuenta_rojos_leen_el_libro_y_el_log_una_vez(self):
        r = base_roja.de_base(self.project, self.nombres, quien="PM-a", ref="G-1")
        self.assertEqual(sorted(r["nombres"]), sorted(self.nombres))
        self.assertEqual(self.lecturas, 1, "el libro se lee una vez por de_base, no una por rojo")
        self.assertEqual(self.logs, 1)

    def test_todos_los_rojos_llevan_el_mismo_rango(self):
        r = base_roja.de_base(self.project, self.nombres, quien="PM-a", ref="G-1")
        self.assertEqual(set(r["commit"].values()), {MAIN[:12]})

    def test_rango_compartido_entre_llamadas(self):
        rango: dict = {}
        if "_rango" not in base_roja._introdujo.__code__.co_varnames:
            self.fail("_introdujo no acepta un rango compartido")
        base_roja._introdujo(self.project, MAIN, "a", False, rango)
        base_roja._introdujo(self.project, MAIN, "b", False, rango)
        self.assertEqual(self.lecturas, 1)
        self.assertEqual(rango, {MAIN: MAIN[:12]})


if __name__ == "__main__":
    unittest.main()
