#!/usr/bin/env python3
"""LIBRO-GATE-INDEXADO: filas livianas, detalle aparte, lectura memoizada.

Libro y gestión en un tmp; sin procesos, sin `sleep` y sin tocar la gestión
real. Los 17 candados del ticket: el escritor separa, `_filas_gate` no se
repite y la migración no pierde nada.
"""
from __future__ import annotations

import builtins
import contextlib
import datetime
import fcntl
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

import archivar  # noqa: E402
import umbrales  # noqa: E402
from dw import base_roja, gate as dw_gate, origen as dw_origen  # noqa: E402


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

    def con_avios(self, n=3):
        filas = [self.fila(ticket=f"T-{i}", avisos=self.avisos_t4(n), junit=self.junit())
                 for i in range(n)]
        self.escribir_libro(filas)
        return filas

    # 1-7: el escritor separa el detalle.

    def test_fila_con_muchos_avisos_queda_liviana(self):
        self.registrar(self.fila(avisos=self.avisos_t4(2000), junit=self.junit()))
        self.assertLess(len(self.libro().read_bytes()), 8000)

    def test_detalle_completo_va_al_archivo_aparte(self):
        avisos, junit = self.avisos_t4(2000), self.junit(4)
        self.registrar(self.fila(avisos=avisos, junit=junit))
        fila = self.leer_libro()[0]
        detalle = dw_origen.detalle_gate(fila, str(self.gr))
        self.assertEqual(detalle["avisos"], avisos)
        for clave in ("nombres", "errores_mensajes", "lentos"):
            self.assertEqual(detalle[clave], junit[clave])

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
        self.assertNotIn("20", (SCRIPTS / "dw" / "origen.py").read_text(encoding="utf-8"))

    def test_falla_el_detalle_y_la_fila_se_escribe_entera(self):
        if hasattr(os, "geteuid") and os.geteuid() == 0:
            self.skipTest("root escribe aunque el directorio no tenga permiso")
        detalle_dir = self.gr / ".sesiones" / "gate-detalle"
        detalle_dir.mkdir()
        detalle_dir.chmod(0o500)
        self.addCleanup(detalle_dir.chmod, 0o700)
        avisos = self.avisos_t4(2000)
        self.registrar(self.fila(avisos=avisos, junit=self.junit()))
        fila = self.leer_libro()[0]
        self.assertEqual(fila["avisos"], avisos)
        self.assertNotIn("detalle", fila)

    def test_detalle_gate_lee_fila_nueva_y_fila_antigua(self):
        avisos, junit = self.avisos_t4(5), self.junit(2)
        self.registrar(self.fila(avisos=avisos, junit=junit))
        nueva = self.leer_libro()[0]
        self.assertEqual(dw_origen.detalle_gate(nueva, str(self.gr)),
                         dw_origen.detalle_gate(self.fila(avisos=avisos, junit=junit),
                                                str(self.gr)))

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

    def test_introdujo_con_cien_rojos_lee_el_libro_una_vez(self):
        self.escribir_libro([self.fila()])
        nombres = [f"tests/test_x.py::t{i}" for i in range(100)]
        aperturas = []
        real = builtins.open

        def abrir(path, *args, **kwargs):
            if str(path) == str(self.libro()):
                aperturas.append(path)
            return real(path, *args, **kwargs)

        with mock.patch("builtins.open", abrir), \
             mock.patch.object(dw_gate, "git", return_value=""), \
             mock.patch.object(base_roja, "_main", return_value=("main", "tree")), \
             mock.patch.object(base_roja, "_rojos_de",
                               side_effect=lambda _p, _m, _t, ns, _f: set(ns)), \
             mock.patch.object(base_roja, "_avisar_urgencias"), \
             mock.patch.object(base_roja, "_enviar", return_value=True):
            resultado = base_roja.de_base(self.project, nombres, quien=None, ref=None)
        self.assertEqual(len(resultado["nombres"]), 100)
        self.assertEqual(len(aperturas), 1)

    # 14-17: la migración del libro actual.

    def test_migracion_no_pierde_filas(self):
        # Una fila real ya trae `detalle` con otro significado: no se lo pisa.
        originales = self.con_avios(2)
        originales.append(self.fila(ticket="T-DET", detalle="aviso viejo de estado",
                                    avisos=self.avisos_t4(50), junit=self.junit()))
        self.escribir_libro(originales)
        self.assertEqual(dw_origen.migrar_libro(str(self.gr)), "migradas 3 filas")
        nuevas = self.leer_libro()
        self.assertEqual(len(nuevas), len(originales))
        for original, nueva in zip(originales, nuevas):
            detalle = dw_origen.detalle_gate(nueva, str(self.gr))
            self.assertEqual(dw_origen._reconstruir(nueva, detalle), original)

    def test_migracion_conserva_lineas_invalidas_byte_a_byte(self):
        manga = "{ esto no es json\n"
        self.libro().write_text(
            json.dumps(self.fila(ticket="OK"), ensure_ascii=False) + "\n" + manga,
            encoding="utf-8")
        dw_origen.migrar_libro(str(self.gr))
        lineas = self.libro().read_text(encoding="utf-8").splitlines(keepends=True)
        self.assertEqual(len(lineas), 2)
        self.assertEqual(lineas[1], manga)
        self.assertEqual(json.loads(lineas[0])["ticket"], "OK")

    def test_migracion_es_idempotente_y_no_pisa_el_respaldo(self):
        self.con_avios(2)
        dw_origen.migrar_libro(str(self.gr))
        libro = self.libro().read_bytes()
        respaldo = self.libro().with_name("gates.jsonl.pre-migracion")
        copia, mtime = respaldo.read_bytes(), respaldo.stat().st_mtime_ns
        self.assertIn("ya migrado", dw_origen.migrar_libro(str(self.gr)))
        self.assertEqual(self.libro().read_bytes(), libro)
        self.assertEqual(respaldo.read_bytes(), copia)
        self.assertEqual(respaldo.stat().st_mtime_ns, mtime)

    def test_migracion_se_niega_con_drenador_vivo(self):
        self.con_avios(2)
        antes = self.libro().read_bytes()
        candado = self.gr / ".sesiones" / "gate-drenador.lock"
        with open(candado, "a+") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with self.assertRaises(dw_origen.DrenadorVivo):
                dw_origen.migrar_libro(str(self.gr))
            self.assertEqual(self.libro().read_bytes(), antes)
            fcntl.flock(f, fcntl.LOCK_UN)

    # Poda del detalle: no crece sin tope y la fila sigue legible sin él.

    def test_poda_borra_detalle_viejo_y_deja_el_reciente(self):
        self.registrar(self.fila(ticket="VIEJO", avisos=self.avisos_t4(30), junit=self.junit()))
        self.registrar(self.fila(ticket="NUEVO", inicio="2026-11-28T11:00:00-03:00",
                                 sha="fedcba9876543210", avisos=self.avisos_t4(30),
                                 junit=self.junit()))
        viejo, nuevo = [self.gr / d for d in (r["detalle"] for r in self.leer_libro())]
        ahora = datetime.datetime.now().astimezone()
        antes = (ahora - datetime.timedelta(days=archivar.RETENCION_DIAS + 1)).timestamp()
        os.utime(viejo, (antes, antes))
        hechos = archivar._poda_detalle(str(self.gr), ahora, dry=False)
        self.assertEqual(len(hechos), 1)
        self.assertFalse(viejo.exists())
        self.assertTrue(nuevo.exists())

    def test_fila_sigue_legible_tras_la_poda(self):
        self.registrar(self.fila(avisos=self.avisos_t4(30), junit=self.junit(), fallos=["t0.test > caso0"]))
        fila = self.leer_libro()[0]
        ahora = datetime.datetime.now().astimezone() + datetime.timedelta(days=archivar.RETENCION_DIAS + 1)
        archivar._poda_detalle(str(self.gr), ahora, dry=False)
        self.assertFalse((self.gr / fila["detalle"]).exists())
        detalle = dw_origen.detalle_gate(fila, str(self.gr))
        self.assertEqual(len(detalle["avisos"]), len(fila["avisos"]))
        self.assertEqual(fila["fallos"], ["t0.test > caso0"])
        self.assertEqual(fila["junit"]["tests"], 10)
        self.assertEqual(fila["avisos_n"], 30)


if __name__ == "__main__":
    unittest.main()
