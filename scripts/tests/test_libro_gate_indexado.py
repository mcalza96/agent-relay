#!/usr/bin/env python3
"""LIBRO-GATE-INDEXADO: filas livianas (sin detalle aparte, REGISTRO-MINIMO), lectura memoizada.

Libro y gestión en un tmp; sin procesos, sin `sleep` y sin tocar la gestión
real. Candados que sobreviven: el escritor recorta y `_filas_gate` no se repite.
"""
from __future__ import annotations

import builtins
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

import core.thresholds as umbrales  # noqa: E402
from gate import runner as dw_gate; from worktree import origin as dw_origen  # noqa: E402


class LibroGateTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gr = Path(self.tmp.name) / "gestion"
        (self.gr / ".sesiones").mkdir(parents=True)
        (self.gr / "inbox").mkdir()
        self.project = str(self.gr)  # sin git: `_origen_registrado` escribe best-effort
        self.nombre = self.gr.name

    def libro(self) -> Path:
        return self.gr / ".sesiones" / "gates.jsonl"

    def escribir_libro(self, filas) -> Path:
        path = self.libro()
        path.write_text("".join(json.dumps(f, ensure_ascii=False) + "\n" for f in filas),
                        encoding="utf-8")
        return path

    def leer_libro(self) -> list:
        return [json.loads(l) for l in self.libro().read_text(encoding="utf-8").splitlines()
                if l.strip()]

    def avisos_t4(self, n: int) -> list:
        return [f"tests/test_x.py::t{i}: mediana {300 + i} ms en 5 corridas sobre 10 ms"
                for i in range(n)]

    def junit(self, n: int = 2) -> dict:
        return {"tests": 10, "fallos": 2, "fallidos": 2, "errores": 0,
                "saltados": 1, "flaky": 0,
                "nombres": [f"t{i}.test > caso{i}" for i in range(n)],
                "conocidos": [], "errores_mensajes": [f"msg{i}" for i in range(n)],
                "lentos": [{"nombre": f"t{i}", "segundos": 1.0} for i in range(n)]}

    def fila(self, **cambios) -> dict:
        fila = {"inicio": "2026-11-28T10:00:00-03:00", "proyecto": self.nombre,
                "sha": "abcdef1234567890", "resultado": "ok", "modo": "completa",
                "ticket": "T-1", "fallos": []}
        fila.update(cambios)
        return fila

    def registrar(self, fila):
        with contextlib.redirect_stderr(io.StringIO()):
            dw_origen._registrar_gate(self.project, fila)

    @contextlib.contextmanager
    def espiar(self, ruta):
        """Cuenta los bytes leídos del libro (y deja escribir/flush/fileno)."""
        leidos = []
        real = builtins.open

        class Spy:
            def __init__(self, f):
                self.f = f

            def __enter__(self):
                return self

            def __exit__(self, *args):
                self.f.close()

            def seek(self, *args):
                return self.f.seek(*args)

            def read(self, n=-1):
                dato = self.f.read(n)
                leidos.append(len(dato))
                return dato

            def write(self, dato):
                return self.f.write(dato)

            def flush(self):
                return self.f.flush()

            def fileno(self):
                return self.f.fileno()

        def abrir(path, *args, **kwargs):
            f = real(path, *args, **kwargs)
            return Spy(f) if str(path) == str(ruta) else f

        with mock.patch("builtins.open", abrir):
            yield leidos


    # 1-7: el escritor separa el detalle.

    def test_fila_con_muchos_avisos_queda_liviana(self):
        self.registrar(self.fila(avisos=self.avisos_t4(2000), junit=self.junit()))
        self.assertLess(len(self.libro().read_bytes()), 8000)

    def test_el_detalle_no_se_escribe_en_ningun_archivo_aparte(self):
        self.registrar(self.fila(avisos=self.avisos_t4(2000), junit=self.junit(4)))
        fila = self.leer_libro()[0]
        self.assertNotIn("detalle", fila)
        self.assertFalse((self.gr / ".sesiones" / "gate-detalle").exists())
        self.assertNotIn("nombres", fila["junit"])

    def test_fila_conserva_contadores_y_fallos(self):
        junit, fallos = self.junit(), ["t0.test > caso0"]
        self.registrar(self.fila(avisos=self.avisos_t4(2000), junit=junit, fallos=fallos))
        fila = self.leer_libro()[0]
        self.assertEqual(fila["fallos"], fallos)
        for clave in ("tests", "fallos", "fallidos", "errores", "saltados", "flaky"):
            self.assertEqual(fila["junit"][clave], junit[clave])
        self.assertEqual(fila["avisos_n"], 2000)

    def test_sin_reporte_sigue_en_los_avisos_de_la_fila(self):
        sin_reporte = "gate sin reporte de tests: declara junit"
        self.registrar(self.fila(avisos=self.avisos_t4(2000) + [sin_reporte],
                                 junit=self.junit()))
        avisos = self.leer_libro()[0]["avisos"]
        self.assertIn(sin_reporte, avisos)
        # el sin-reporte + K de tiempo + una línea de resumen (`fallos.para_libro`)
        self.assertEqual(len(avisos), 1 + umbrales.libro_gate_avisos_k + 1)

    def test_k_sale_de_umbrales(self):
        self.assertEqual(umbrales.libro_gate_avisos_k, 20)
        self.assertNotIn("20", (SCRIPTS / "worktree/origin.py").read_text(encoding="utf-8"))

    # 8-13: `_filas_gate` no se repite.

    def test_filas_gate_sin_cambios_no_abre_el_archivo(self):
        self.escribir_libro([self.fila(ticket="T-1"), self.fila(ticket="T-2")])
        tamano = len(self.libro().read_bytes())
        with self.espiar(self.libro()) as leidos:
            primera = dw_gate._filas_gate(self.project)
            self.assertEqual(sum(leidos), tamano)
            leidos.clear()
            segunda = dw_gate._filas_gate(self.project)
        self.assertEqual(len(primera), 2)
        self.assertEqual(primera, segunda)
        self.assertEqual(leidos, [])

    def test_filas_gate_lee_solo_lo_agregado(self):
        self.escribir_libro([self.fila(ticket="T-1")])
        tamano = len(self.libro().read_bytes())
        agregada = json.dumps(self.fila(ticket="T-2"), ensure_ascii=False) + "\n"
        with self.espiar(self.libro()) as leidos:
            self.assertEqual(len(dw_gate._filas_gate(self.project)), 1)
            self.assertEqual(leidos, [tamano])
            leidos.clear()
            with open(self.libro(), "a", encoding="utf-8") as f:
                f.write(agregada)
            filas = dw_gate._filas_gate(self.project)
        self.assertEqual([f["ticket"] for f in filas], ["T-1", "T-2"])
        self.assertEqual(leidos, [len(agregada.encode("utf-8"))])

    def test_filas_gate_relee_si_el_archivo_fue_reemplazado(self):
        self.escribir_libro([self.fila(ticket="VIEJA")])
        self.assertEqual([f["ticket"] for f in dw_gate._filas_gate(self.project)], ["VIEJA"])
        nuevo = self.libro().with_suffix(".jsonl.nuevo")
        nuevo.write_text(json.dumps(self.fila(ticket="NUEVA")) + "\n", encoding="utf-8")
        os.replace(nuevo, self.libro())
        self.assertEqual([f["ticket"] for f in dw_gate._filas_gate(self.project)], ["NUEVA"])

    def test_filas_gate_devuelve_copias(self):
        self.escribir_libro([self.fila(junit=self.junit(2))])
        primera = dw_gate._filas_gate(self.project)
        primera[0]["resultado"] = "rojo"
        primera[0]["junit"]["nombres"].append("intruso")
        segunda = dw_gate._filas_gate(self.project)
        self.assertEqual(segunda[0]["resultado"], "ok")
        self.assertNotIn("intruso", segunda[0]["junit"]["nombres"])

    def test_filas_gate_filtra_por_proyecto_y_pone_gestion(self):
        self.escribir_libro([self.fila(ticket="MIA"), self.fila(proyecto="otro")])
        filas = dw_gate._filas_gate(self.project)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "MIA")
        self.assertEqual(filas[0]["gestion"], str(self.gr))


if __name__ == "__main__":
    unittest.main()
