"""CUOTA-AGOTADA: cinco candados sobre el puerto, el aviso único y la pausa.

Sin binarios reales: los adapters se cargan por ruta y reciben dobles
(`home`/`correr`, `db_path`/`ejecutar`). La salida de los proveedor es texto
falso; el núcleo nunca la interpreta.
"""
import datetime
import glob
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import despertar  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "adapters"))
UTC = datetime.timezone.utc
SALIDA_CODEX = ("You've hit your usage limit on your current plan. "
                "Try again at Nov 22nd, 2026 1:12 AM")
SALIDA_OPENCODE = "OpenCode Go weekly usage limit reached"


class DobleEntrega:
    """Puerto mínimo para el harness que NO está pausado."""

    def __init__(self, sid="ses-a"):
        self.sid = sid
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class CuotaAgotadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        self.home = os.path.join(self.tmp.name, "codex-home")
        os.makedirs(self.root)
        os.makedirs(self.home)
        self.codex_mod = puerto.cargar(ADAPTERS, "codex")
        self.opencode_mod = puerto.cargar(ADAPTERS, "opencode")
        wake_nucleo._CUOTA_ANOTADA.clear()

    # -- helpers ---------------------------------------------------------
    def registrar(self, buzon, harness, sid):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)

    def marca(self, harness, hasta, sesiones=()):
        return wake_nucleo.atender_cuota(
            self.root, harness, hasta, sesiones,
            enviar=lambda root, to, sender, texto: None)

    def pedido_lanzado(self, pid, sid, harness="codex", linea="linea-a"):
        qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        with open(os.path.join(qdir, "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "session": sid, "ticket": "T-1",
                                "pm": "PM-c", "harness": harness, "linea": linea,
                                "prompt": "/tmp/prompt-T-1", "project": "/tmp/app",
                                "status": "launching"}) + "\n")

    def wakes(self):
        try:
            with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    # -- candado 1 -------------------------------------------------------
    def test_codex_lee_la_hora_y_opencode_cae_al_umbral(self):
        codex = self.codex_mod.crear(self.root)
        hora = codex.cuota_agotada(SALIDA_CODEX)
        self.assertIsNotNone(hora)
        self.assertIsNotNone(hora.tzinfo)
        self.assertEqual((hora.year, hora.month, hora.day, hora.hour, hora.minute),
                         (2026, 11, 22, 1, 12))
        self.assertIsNone(codex.cuota_agotada("sin problema"))

        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=UTC)
        opencode = self.opencode_mod.crear(self.root)
        minutos = umbrales.cuota_reanudar
        self.assertEqual(opencode.cuota_agotada(SALIDA_OPENCODE, ahora),
                         ahora + datetime.timedelta(minutes=minutos))
        self.assertIsNone(opencode.cuota_agotada("sin problema", ahora))

    # -- candado 2 -------------------------------------------------------
    def test_dos_turnos_fallidos_producen_un_solo_aviso(self):
        enviados = []

        def enviar(root, to, sender, texto):
            enviados.append((to, sender, texto))

        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=UTC)
        hasta = ahora + datetime.timedelta(hours=1)
        primero = wake_nucleo.atender_cuota(
            self.root, "codex", hasta, ["sid-1"], ahora=ahora, enviar=enviar)
        segundo = wake_nucleo.atender_cuota(
            self.root, "codex", hasta, ["sid-1"], ahora=ahora, enviar=enviar)
        self.assertTrue(primero)
        self.assertFalse(segundo)  # dos turnos fallidos, una sola marca y aviso
        self.assertEqual(len(enviados), len(wake_nucleo.CUOTA_DESTINATARIOS))
        self.assertEqual({to for to, _, _ in enviados},
                         set(wake_nucleo.CUOTA_DESTINATARIOS))
        self.assertEqual(len({texto for _, _, texto in enviados}), 1)
        self.assertIn("[aviso] cuota de codex agotada", enviados[0][2])
        self.assertIn("1 devs murieron sin entregar: sid-1", enviados[0][2])

    # -- candado 3 -------------------------------------------------------
    def test_cuota_codex_omite_su_binario_y_otro_harness_sigue(self):
        self.registrar("PM-c", "codex", "sid-c")
        self.registrar("PM-a", "opencode", "ses-a")
        inbox.send(self.root, "PM-c", "PO", "[encargo] M-1 haz X")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-2 haz Y")

        modulo = self.codex_mod._wake()
        original_bin, original_home = modulo.codex_bin, modulo.codex_home
        self.addCleanup(setattr, modulo, "codex_bin", original_bin)
        self.addCleanup(setattr, modulo, "codex_home", original_home)
        modulo.codex_bin = lambda: "/falso/codex"
        modulo.codex_home = lambda: self.home

        corridos = []

        def correr(cmd, *args, **kwargs):
            corridos.append(cmd)

        doble = DobleEntrega()

        def crear(harness, root):
            if harness == "codex":
                return self.codex_mod.crear(root, home=self.home, correr=correr)
            return doble

        # Control: sin marca, el despertar de codex sí invoca su runner.
        despertar.despertar(self.root, "PM-c", crear=crear, espera=0, intervalo=0)
        self.assertTrue(corridos, "el control debe invocar el runner de codex")

        inbox.send(self.root, "PM-c", "PO", "[encargo] M-3 haz Z")
        self.marca("codex", datetime.datetime.now(UTC) + datetime.timedelta(hours=1))
        antes = len(corridos)
        despertar.despertar(self.root, "PM-c", crear=crear, espera=0, intervalo=0)
        self.assertEqual(len(corridos), antes, "no debe invocar el binario de codex")
        self.assertIn("cuota codex agotada", self.wakes())

        rc, _ = despertar.despertar(self.root, "PM-a", crear=crear,
                                    espera=0, intervalo=0)
        self.assertEqual(rc, 0)
        self.assertEqual([sid for sid, _ in doble.enviados], ["ses-a"])

    # -- candado 4 -------------------------------------------------------
    def test_reanudar_reencola_un_dev_muerto_una_sola_vez(self):
        self.pedido_lanzado("ped-1", "sid-1")
        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=UTC)
        hasta = ahora + datetime.timedelta(hours=1)
        self.marca("codex", hasta, ["sid-1"])

        self.assertEqual(wake_nucleo.reanudar_cuota(self.root, "codex", ahora), [])
        self.assertTrue(os.path.exists(wake_nucleo.ruta_cuota(self.root, "codex")))

        reencolados = wake_nucleo.reanudar_cuota(self.root, "codex", hasta)
        self.assertEqual(reencolados, ["ped-1"])
        self.assertFalse(os.path.exists(wake_nucleo.ruta_cuota(self.root, "codex")))
        pedidos = [json.loads(p.read_text(encoding="utf-8")) for p in
                   map(Path, glob.glob(os.path.join(self.root, ".lanzar", "*.json")))]
        self.assertEqual(len(pedidos), 1)
        self.assertEqual(pedidos[0]["prompt"], "/tmp/prompt-T-1")
        self.assertEqual(pedidos[0]["linea"], "linea-a")
        self.assertEqual(pedidos[0]["cuota_reencolado"], "ped-1")
        self.assertNotIn("session", pedidos[0])
        self.assertEqual(wake_nucleo.reanudar_cuota(self.root, "codex", hasta), [])
        self.assertEqual(len(glob.glob(os.path.join(self.root, ".lanzar", "*.json"))), 1)

    # -- candado 5 -------------------------------------------------------
    def test_texto_de_proveedor_solo_en_el_adapter(self):
        nucleo = Path(HERE).parent
        for nombre in ("harness.py", "umbrales.py", "wake_nucleo.py", "lanzar.py"):
            texto = (nucleo / nombre).read_text(encoding="utf-8").lower()
            self.assertNotIn("usage limit", texto, nombre)
        self.assertIn("usage limit", (nucleo / ".." / "adapters" / "codex" /
                                      "harness.py").read_text(encoding="utf-8").lower())
        self.assertIn("usage limit reached", (nucleo / ".." / "adapters" / "opencode" /
                                              "harness.py").read_text(encoding="utf-8").lower())


if __name__ == "__main__":
    unittest.main()
