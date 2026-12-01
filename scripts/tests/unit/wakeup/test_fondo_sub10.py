#!/usr/bin/env python3
"""Candados FONDO-SUB10: decidir no hacer nada cuesta < 10 ms y no lanza nada.

1-2. `debe_despertar`: un buzón con no-leídos YA anunciados a esa sesión no
   es trabajo; la tabla de casos fija la regla (el espejo JS se borró con
   DESPERTAR-POR-EVENTO).
3. `_decisiones_pendientes` con 3.000 mensajes y 100 bloqueos hace un número
   de búsquedas lineal en mensajes (contador en el doble), no 300.000.
4. `_conteo_wakes` con un log de 100.000 líneas y un corte de 1 h lee solo
   las líneas del corte (doble de archivo que cuenta bytes leídos).
El quinto candado (cierre en producción, 30 min) se mide en el reporte.
"""
import datetime
import json
import os
import re
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402

UTC = datetime.timezone.utc


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def registra(self, buzon, sid, plano=None):
        ruta = os.path.join(self.root, ".pm-sessions.json")
        try:
            with open(ruta, encoding="utf-8") as f:
                reg = json.load(f)
        except (OSError, ValueError):
            reg = {}
        reg[buzon] = {"harness": "opencode", "id": sid}
        if plano:
            reg[buzon]["harness"] = plano
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(reg, f)

    def escribe_md(self, buzon, ids, estado="unread"):
        filas = [f"| {i} | PO | 2026-11-24 20:00 +0000 | [encargo] hola | {estado} |"
                 for i in ids]
        with open(os.path.join(self.root, f"{buzon}.md"), "w", encoding="utf-8") as f:
            f.write("\n".join(filas) + "\n")

    def escribe_wake(self, buzon, sid, ids, stamp="2026-11-24 20:29 +0000"):
        with open(os.path.join(self.root, ".wakes.log"), "a", encoding="utf-8") as f:
            f.write(f"{stamp} {buzon} woke {sid} for {' '.join(ids)}\n")


class ReglaUnicaTest(Base):
    """Candado 1 y 2: ya-anunciados no hace nada; la tabla fija la regla."""

    def test_ya_anunciado_no_despierta(self):
        self.registra("PM-a", "ses-a")
        self.escribe_md("PM-a", ["M-1"])
        self.escribe_wake("PM-a", "ses-a", ["M-1"])
        self.assertFalse(despertar.debe_despertar(self.root, "PM-a"))

    def test_nuevo_no_leido_si_despierta(self):
        self.registra("PM-a", "ses-a")
        self.escribe_md("PM-a", ["M-1", "M-2"])
        self.escribe_wake("PM-a", "ses-a", ["M-1"])
        self.assertTrue(despertar.debe_despertar(self.root, "PM-a"))

    def test_tabla_de_casos(self):
        casos = []
        self.escribe_md("PM-nadie", ["M-1"])  # sin sesión
        casos.append("PM-nadie")
        self.registra("PM-nuevo", "ses-nuevo")
        self.escribe_md("PM-nuevo", ["M-2"])
        casos.append("PM-nuevo")
        self.registra("PM-leido", "ses-leido")
        self.escribe_md("PM-leido", ["M-3"], estado="read")
        casos.append("PM-leido")
        self.registra("PM-ya", "ses-ya")
        self.escribe_md("PM-ya", ["M-4"])
        self.escribe_wake("PM-ya", "ses-ya", ["M-4"])
        casos.append("PM-ya")
        self.registra("PM-otra", "ses-otra")
        self.escribe_md("PM-otra", ["M-5"])
        self.escribe_wake("PM-otra", "ses-distinta", ["M-5"])
        casos.append("PM-otra")
        self.registra("PM-mixto", "ses-mixto")
        self.escribe_md("PM-mixto", ["M-6", "M-7"])
        self.escribe_wake("PM-mixto", "ses-mixto", ["M-6"])
        casos.append("PM-mixto")
        self.registra("PM-fantasma", "ses-fantasma")  # sesión sin .md
        casos.append("PM-fantasma")
        esperado = {"PM-nadie": False, "PM-nuevo": True, "PM-leido": False, "PM-ya": False,
                    "PM-otra": True, "PM-mixto": True, "PM-fantasma": False}
        self.assertEqual({b: despertar.debe_despertar(self.root, b) for b in casos}, esperado)


class PatronContado:
    """Envuelve un patrón y cuenta sus `.search`."""

    def __init__(self, real, contador):
        self._real, self._c = real, contador

    def search(self, texto, *a, **k):
        self._c[0] += 1
        return self._real.search(texto, *a, **k)


class ReContado:
    """Doble de `re` que cuenta búsquedas sobre el texto de los mensajes."""

    def __init__(self):
        import re as real
        self._real = real
        self.I = real.I
        self.busquedas = [0]

    def compile(self, *a, **k):
        return PatronContado(self._real.compile(*a, **k), self.busquedas)

    def findall(self, *a, **k):
        self.busquedas[0] += 1
        return self._real.findall(*a, **k)

    def match(self, *a, **k):
        self.busquedas[0] += 1
        return self._real.match(*a, **k)

    def escape(self, *a, **k):
        return self._real.escape(*a, **k)


class DecisionesLinealTest(Base):
    """Candado 3: 3.000 mensajes y 100 bloqueos no son 300.000 búsquedas."""

    def test_busquedas_son_lineales_y_resultado_igual(self):
        filas = []
        for n in range(1, 3001):
            texto = ("[bloqueo] espero decisión" if n <= 100
                     else f"[aviso] mensaje {n} cita M-9999")
            sender = "PM-a" if n <= 100 else "externo"
            filas.append(inbox.Message(f"M-{n}", sender,
                                       "2026-11-24 20:00 +0000", texto, "read").row())
        with open(os.path.join(self.root, "PM-b.md"), "w", encoding="utf-8") as f:
            f.write("\n".join(filas) + "\n")
        corte = datetime.datetime(2026, 11, 24, 0, 0, tzinfo=UTC)
        esperado = inbox._decisiones_pendientes(self.root, corte)
        self.assertEqual(len(esperado), 100)

        # La caché de la corrida se limpia para medir la función, no el atajo.
        inbox._CACHE_DECISIONES.clear()
        doble = ReContado()
        with mock.patch.object(inbox, "re", doble):
            obtenido = inbox._decisiones_pendientes(self.root, corte)
        self.assertEqual([m.id for _, m in obtenido], [m.id for _, m in esperado])
        # Antes: 100 exigentes × ~3.000 mensajes = ~300.000 `.search`.
        # Ahora: ~3.000 `findall` del índice + ~100 del `[respuesta]` +
        # los candidatos citados (pocos).
        self.assertLess(doble.busquedas[0], 10_000,
                        f"búsquedas={doble.busquedas[0]}: sigue siendo cuadrático")


class ArchivoContado:
    """Envuelve un archivo y cuenta los bytes que se leen de él."""

    def __init__(self, real, contador):
        self._real, self._c = real, contador

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return self._real.__exit__(*a)

    def read(self, n=-1):
        datos = self._real.read(n)
        self._c[0] += len(datos)
        return datos

    def seek(self, *a, **k):
        return self._real.seek(*a, **k)

    def fileno(self):
        return self._real.fileno()


class ConteoWakesCorteTest(Base):
    """Candado 4: con un corte de 1 h se lee solo el trozo del corte."""

    def test_lee_solo_las_lineas_del_corte(self):
        ruta = os.path.join(self.root, ".wakes.log")
        with open(ruta, "w", encoding="utf-8") as f:
            for n in range(1, 99_951):
                f.write(f"2026-11-24 19:00 +0000 PM-a woke ses-a for M-viejo-{n}\n")
            f.write("2026-11-24 20:30 +0000 PM-a woke ses-a for M-1\n")
        total = os.path.getsize(ruta)
        corte = datetime.datetime(2026, 11, 24, 20, 0, tzinfo=UTC)

        leidos = [0]
        abrir = open

        def contado(ruta_o_fd, *a, **k):
            return ArchivoContado(abrir(ruta_o_fd, *a, **k), leidos)

        with mock.patch("builtins.open", side_effect=contado):
            conteo = inbox._conteo_wakes(self.root, "PM-a", ["M-1"], corte)
        self.assertEqual(conteo, {"M-1": 1})
        self.assertLess(leidos[0], total // 10,
                        f"leyó {leidos[0]} de {total} bytes: no respetó el corte")


if __name__ == "__main__":
    unittest.main()
