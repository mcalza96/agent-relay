#!/usr/bin/env python3
"""RAIZ-ABSOLUTA-CONSUMIDOR: la raíz del evento es absoluta y existe.

Incidente del 2026-11-28 (tras PR 596): los PMs citan la raíz relativa `inbox`
desde la gestión; el argv del hijo llevaba `inbox` y `asegurar` lanzaba con
`cwd=inbox`, así que el hijo (`motor.py inbox`; hoy cualquier consumidor) resolvía
`gestion/inbox/inbox`. `ruta`
fabricaba los ancestros con `makedirs` y la raíz falsa empezó a existir.

Candados (rojos sobre `025c0b25`, salvo los dos marcados verdes):

1. `suelto` pasa la raíz absoluta (realpath) en el argv y en el cwd.
2. El hijo, con ese argv y ese cwd, no crea `inbox/inbox`.
3. El mismo hueco en `lanzar` y en `despertar`: argv con raíz absoluta.
4. `asegurar` con raíz inexistente falla cerrado: sin `Popen` y sin crear nada.
5. `correr` con raíz inexistente devuelve `None` y no crea nada.
6. La generación que sube el evento es la que lee el hijo (`tomó g=1`).
7. VERDE: el drenador sigue lanzando sin `.sesiones` previa.
8. ESTRUCTURAL y VERDE: solo dos puertas a `asegurar` en producción.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.consumer as consumidor  # noqa: E402
from core.paths import script  # noqa: E402 -- nombre real del módulo movido
import gate.queue as drenaje_fondo  # noqa: E402
import core.config as gestion  # noqa: E402
import harness  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402

CANDADO_GLOBAL = True  # recorre `scripts/` para contar las puertas a `asegurar`


class RaizAbsolutaConsumidorTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.gestion = base / "gestion"
        self.buzon = self.gestion / "inbox"
        self.buzon.mkdir(parents=True)
        anterior = os.getcwd()
        os.chdir(self.gestion)  # el llamador corre desde la gestión con raíz relativa
        self.addCleanup(os.chdir, anterior)

    def _suelto(self, modulo, *args):
        """Captura el argv y el cwd que `asegurar` le pasa al hijo, sin lanzarlo."""
        vistos = []
        with mock.patch.object(gestion, "en_suite", return_value=False):
            proyectos.suelto(modulo, *args,
                             lanzar=lambda argv, **kw: vistos.append((argv, kw)))
        self.assertEqual(len(vistos), 1)
        return vistos[0]

    def test_suelto_pasa_raiz_absoluta_en_argv_y_cwd(self):
        argv, kw = self._suelto("lanzar", "inbox")
        esperado = os.path.realpath(str(self.buzon))
        self.assertEqual(argv, relay.invoca("lanzar", esperado))
        self.assertEqual(argv[-1], esperado)
        self.assertTrue(os.path.isabs(argv[-1]))
        self.assertEqual(kw["cwd"], esperado)

    def test_hijo_no_crea_inbox_anidado(self):
        argv, kw = self._suelto("lanzar", "inbox")
        anidado = self.buzon / "inbox"
        os.chdir(kw["cwd"])
        # El motor Python se fue a Rust (RUST-65): el hijo es la primitiva común.
        consumidor.correr("lanzar", argv[-1], lambda: None, relanzar=lambda: None)
        self.assertFalse(anidado.exists(), f"el hijo creó la raíz falsa: {anidado}")

    def test_mismo_hueco_en_lanzar_y_despertar(self):
        argv_lanzar, kw_lanzar = self._suelto("lanzar", "inbox")
        argv_despertar, kw_despertar = self._suelto("despertar", "inbox", "PM-x")
        esperado = os.path.realpath(str(self.buzon))
        self.assertEqual(argv_lanzar[-1], esperado)
        self.assertEqual(argv_despertar[-2], esperado)
        self.assertEqual(argv_despertar[-1], "PM-x")
        self.assertEqual(kw_lanzar["cwd"], esperado)
        self.assertEqual(kw_despertar["cwd"], esperado)

    def test_raiz_inexistente_falla_cerrado(self):
        raiz = str(Path(self.temp.name) / "no-existe" / "inbox")
        lanzados = []
        err = io.StringIO()
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(consumidor.subprocess, "Popen",
                               side_effect=lambda a, **k: lanzados.append(a)), \
             contextlib.redirect_stderr(err):
            consumidor.asegurar("motor", raiz, ["cmd"])
        self.assertEqual(lanzados, [])
        self.assertFalse((Path(self.temp.name) / "no-existe").exists())
        self.assertEqual(err.getvalue(),
                         f"consumidor motor: raíz inválida {raiz}\n")

    def test_correr_raiz_inexistente_no_crea_nada(self):
        raiz = str(Path(self.temp.name) / "x" / "inbox")
        resultado = consumidor.correr("motor", raiz, lambda: None,
                                      relanzar=lambda: None)
        self.assertIsNone(resultado)
        self.assertFalse((Path(self.temp.name) / "x").exists())

    def test_generacion_la_lee_el_hijo(self):
        argv, kw = self._suelto("lanzar", "inbox")
        os.chdir(kw["cwd"])  # el hijo arranca en el cwd que le pasó el evento
        log = self.gestion / "hijo.log"
        consumidor.correr("lanzar", argv[-1], lambda: None,
                          relanzar=lambda: None, log=str(log))
        self.assertIn("tomó g=1", log.read_text(encoding="utf-8"))

    def test_drenador_sigue_lanzando_sin_sesiones_previas(self):
        """VERDE sobre la base: el drenador no se apaga con la nueva regla."""
        sesiones = self.gestion / ".sesiones"
        self.assertFalse(sesiones.exists())
        lanzados = []
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(harness, "sesion_actual", return_value=None), \
             mock.patch.object(consumidor.subprocess, "Popen",
                               side_effect=lambda a, **k: lanzados.append((a, k))):
            drenaje_fondo.despertar(str(self.gestion))
        self.assertEqual(len(lanzados), 1)

    def test_solo_dos_puertas_a_asegurar(self):
        """ESTRUCTURAL y VERDE: un consumidor nuevo entra por `suelto`."""
        scripts = Path(__file__).resolve().parents[3]
        puertas = set()
        for ruta in scripts.rglob("*.py"):
            if "tests" in ruta.relative_to(scripts).parts:
                continue
            if "consumidor.asegurar(" in ruta.read_text(encoding="utf-8"):
                puertas.add(ruta.name)
        self.assertEqual(puertas, {script("proyectos").name, "drain.py"})


if __name__ == "__main__":
    unittest.main()
