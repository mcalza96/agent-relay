"""CUOTA-AGOTADA: seis candados sobre el puerto, el aviso único y la pausa.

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
import unittest.mock  # noqa: F401 (doble de la confirmación de arranque)
from pathlib import Path

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402 -- destinos del aviso desde la config
import core.roles as roles  # noqa: E402 -- el PO se resuelve al avisar, no al importar
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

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
        # ASISTENTE-DUENO: el aviso va al asistente (default `claude`) y al PO
        self.assertEqual(len(enviados), 2)
        self.assertEqual({to for to, _, _ in enviados},
                         {al_dueno.asistente(self.root), roles.po()})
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
        original_bin, original_home = modulo._codex_bin, modulo._codex_home
        self.addCleanup(setattr, modulo, "_codex_bin", original_bin)
        self.addCleanup(setattr, modulo, "_codex_home", original_home)
        modulo._codex_bin = lambda: "/falso/codex"
        modulo._codex_home = lambda: self.home

        corridos = []

        def correr(cmd, *args, **kwargs):
            corridos.append(cmd)

        doble = DobleEntrega()

        def crear(harness, root):
            if harness == "codex":
                return self.codex_mod.crear(root, home=self.home, correr=correr)
            return doble

        # Control: sin marca, el despertar de codex sí invoca su runner.
        # WAKE-ARRANQUE: `correr` es un doble que no crea turno real, así que
        # `estado()` no confirmaría el arranque; se dobla esa confirmación.
        with unittest.mock.patch.object(despertar, "esperar_arranque",
                                        return_value=True):
            despertar.despertar(self.root, "PM-c", crear=crear)
        self.assertTrue(corridos, "el control debe invocar el runner de codex")

        inbox.send(self.root, "PM-c", "PO", "[encargo] M-3 haz Z")
        self.marca("codex", datetime.datetime.now(UTC) + datetime.timedelta(hours=1))
        antes = len(corridos)
        despertar.despertar(self.root, "PM-c", crear=crear)
        self.assertEqual(len(corridos), antes, "no debe invocar el binario de codex")
        self.assertIn("cuota codex agotada", self.wakes())

        rc, _ = despertar.despertar(self.root, "PM-a", crear=crear)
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
        for nombre in (script("harness"), script("umbrales"),
                       script("wake_nucleo"), script("lanzar")):
            texto = (nucleo / nombre).read_text(encoding="utf-8").lower()
            self.assertNotIn("usage limit", texto, nombre)
        self.assertIn("usage limit", (nucleo / ".." / "adapters" / "codex" /
                                      "harness.py").read_text(encoding="utf-8").lower())
        self.assertIn("usage limit reached", (nucleo / ".." / "adapters" / "opencode" /
                                              "harness.py").read_text(encoding="utf-8").lower())

    # -- candado 6 (R2, M-3103) ------------------------------------------
    def test_solo_el_dev_vivo_al_agotarse_aparece_y_se_reencola(self):
        """Un registro terminal o ya procesado por el reap no revive (R2).

        Sobre el head base (0cbad7ef) `devs_sin_entregar` toma todo registro
        con `session` y sin `.delivery`: el aviso decia 3 y la reanudacion
        reencolaba 3 (vivo, cerrado y reap). Con el fix solo queda el vivo.
        """
        self.pedido_lanzado("ped-vivo", "sid-v")
        self.pedido_lanzado("ped-cerrado", "sid-c")
        self.pedido_lanzado("ped-reap", "sid-r")
        self.pedido_lanzado("ped-recibo", "sid-d")

        ruta_log = os.path.join(self.root, ".lanzar", "log")
        with open(ruta_log, encoding="utf-8") as f:
            registros = [json.loads(line) for line in f if line.strip()]
        for reg in registros:
            if reg["id"] == "ped-cerrado":
                reg["status"] = "closed"  # ENTREGA_TERMINAL de lanzables
        with open(ruta_log, "w", encoding="utf-8") as f:
            for reg in registros:
                f.write(json.dumps(reg) + "\n")

        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "w", encoding="utf-8") as f:
            f.write("sid-r\n")  # devs_procesados: ya lo proceso el reap
        with open(os.path.join(self.root, ".lanzar", "ped-recibo.delivery"), "w", encoding="utf-8") as f:
            json.dump({"status": "closed"}, f)  # recibo terminal

        enviados = []

        def enviar(root, to, sender, texto):
            enviados.append((to, texto))

        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=UTC)
        hasta = ahora + datetime.timedelta(hours=1)
        # Sin `sesiones`: atender_cuota debe CALCULAR quién estaba vivo.
        self.assertTrue(wake_nucleo.atender_cuota(
            self.root, "codex", hasta, enviar=enviar))

        marca = json.loads(Path(wake_nucleo.ruta_cuota(self.root, "codex")).read_text(encoding="utf-8"))
        self.assertEqual(marca["sesiones"], ["sid-v"])
        texto = enviados[0][1]
        self.assertIn("1 devs murieron sin entregar: sid-v", texto)
        for no_vivo in ("sid-c", "sid-r", "sid-d"):
            self.assertNotIn(no_vivo, texto)

        # reanudar_cuota usa SOLO la marca: ni ped-cerrado, ni ped-reap, ni
        # ped-recibo vuelven a la cola, y el vivo exactamente una vez.
        self.assertEqual(wake_nucleo.reanudar_cuota(self.root, "codex", hasta), ["ped-vivo"])
        pedidos = [json.loads(p.read_text(encoding="utf-8")) for p in
                   map(Path, glob.glob(os.path.join(self.root, ".lanzar", "*.json")))]
        self.assertEqual(len(pedidos), 1)
        self.assertEqual(pedidos[0]["cuota_reencolado"], "ped-vivo")
        self.assertEqual(wake_nucleo.reanudar_cuota(self.root, "codex", hasta), [])
    # -- candado 7 (FRONTERA-CERO-PUERTO) ---------------------------------
    def test_el_nucleo_decide_saltar_y_pausar_el_adapter_solo_informa(self):
        """El adapter entrega la hora y el CLI; saltar/atender los decide el nucleo."""
        hasta = datetime.datetime.now(UTC) + datetime.timedelta(hours=1)
        entregas = []
        informes = []

        def informar(salida):
            informes.append(salida)
            return hasta if "usage limit" in salida else None

        # Sin marca: el nucleo entrega y el adapter informa el texto del proveedor.
        self.assertTrue(wake_nucleo.enviar_con_cuota(
            self.root, "PM-c", "codex", "sid-c", "aviso",
            lambda sid, texto: entregas.append((sid, texto)) or True, informar))
        self.assertEqual(entregas, [("sid-c", "aviso")])
        self.assertEqual(informes, [])

        # El adapter informa; el nucleo escribe la marca y no reintenta.
        def falla():
            raise RuntimeError("You've hit your usage limit")

        self.assertFalse(wake_nucleo.enviar_con_cuota(
            self.root, "PM-c", "codex", "sid-c", "aviso", lambda *_a: falla(), informar))
        self.assertTrue(os.path.exists(wake_nucleo.ruta_cuota(self.root, "codex")))
        self.assertEqual(len(informes), 1)

        # Con marca vigente: el nucleo salta SIN llamar al adapter.
        antes = len(entregas)
        self.assertFalse(wake_nucleo.enviar_con_cuota(
            self.root, "PM-c", "codex", "sid-c", "aviso",
            lambda *_a: entregas.append("no debio correr"), informar))
        self.assertEqual(len(entregas), antes)
        self.assertIn("cuota codex agotada", self.wakes())


if __name__ == "__main__":
    unittest.main()
