"""WAKES-LOG-RELEVOS: relevos acreditados sin releer config por línea.

Sin subprocess, red ni sesiones reales: log sintético y dobles del registro,
de `roles.config` y de los puertos. `CANDADO_GLOBAL` no aplica: este módulo no
recorre el árbol.
"""
import datetime
import glob
import os
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.expanduser("~/.claude/skills/scrum-kanban-agents/scripts"))
sys.path.insert(0, os.path.join(HERE, ".."))  # scripts/ gana: es el módulo bajo prueba
ADAPTERS = os.path.join(HERE, "..", "..", "adapters")

import messaging.recipient as destino_valido  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.records as core_records  # noqa: E402
import messaging.identity as identity  # noqa: E402
import messaging.launch_queue as launch_queue  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.roles as roles  # noqa: E402
from integracion import integracion  # RUST-30 R10: the 50k-log send goes through the outbox bridge (G-2728)
from worktree_fixture import lento  # RUST-30 R10: frontera T3 reads integration via @lento (same as R8/R9)

NOW = datetime.datetime(2026, 11, 29, 12, 0).astimezone()
MOD = puerto.cargar(ADAPTERS, "opencode")


def stamp(dias=0):
    return (NOW - datetime.timedelta(days=dias)).strftime(inbox.FMT)


def relevo(vieja, buzon="PM-x", nueva="ses_nueva", dias=0):
    return f"{stamp(dias)} {buzon} relevo {vieja} -> {nueva}"


def woke(n):
    return f"{stamp()} PM-x woke ses_{n} for M-{n}"


class WakesLogRelevosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.inbox = self.tmp.name  # `root` de la CLI ES el directorio inbox
        self.log = os.path.join(self.inbox, ".wakes.log")
        self.viejo_extra = getattr(MOD, "_EXTRA", None)
        self.ctx()

    def tearDown(self):
        MOD._EXTRA = self.viejo_extra
        self.tmp.cleanup()

    def ctx(self, managed=None):
        """Contexto del adapter: solo lo que `_relevos_acreditados` consulta."""
        MOD._EXTRA = {
            "nucleo": SimpleNamespace(log_path=lambda root: os.path.join(root, ".wakes.log")),
            "pm_sessions": SimpleNamespace(managed=managed or pm_sessions.managed),
            "roles": roles,
        }

    def escribir(self, lineas):
        with open(self.log, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    # -- criterio 1 ------------------------------------------------------
    def test_forma_antes_de_managed(self):
        lineas = [woke(n) for n in range(10000)]
        esperadas = {"v-1": "PM-a", "v-2": "PM-b", "v-3": "PM-c"}
        for vieja, buzon in esperadas.items():
            lineas.append(relevo(vieja, buzon=buzon))
        self.escribir(lineas)

        vistos = []

        def falso_managed(pm):
            vistos.append(pm)
            return True

        self.ctx(managed=falso_managed)
        self.assertEqual(MOD._relevos_acreditados(self.inbox), esperadas)
        # `managed` se llama una vez por buzón distinto; el orden sale de un set.
        self.assertEqual(sorted(vistos), ["PM-a", "PM-b", "PM-c"])

    # -- criterio 1 (R2): una llamada por buzón distinto ------------------
    def test_managed_una_vez_por_buzon_distinto(self):
        lineas = [woke(n) for n in range(10000)]
        lineas.append(relevo("v-1", buzon="PM-a"))
        lineas.append(relevo("v-2", buzon="PM-a"))
        lineas.append(relevo("v-3", buzon="PM-b"))
        self.escribir(lineas)

        vistos = []

        def falso_managed(pm):
            vistos.append(pm)
            return True

        self.ctx(managed=falso_managed)
        self.assertEqual(MOD._relevos_acreditados(self.inbox),
                         {"v-1": "PM-a", "v-2": "PM-a", "v-3": "PM-b"})
        self.assertEqual(len(vistos), 2)
        self.assertEqual(sorted(vistos), ["PM-a", "PM-b"])
        print(f"R2: 3 relevos / 2 buzones, managed() {len(vistos)} veces: {sorted(vistos)}")

    # -- criterio 2 ------------------------------------------------------
    def test_config_una_vez_por_llamada(self):
        self.escribir([relevo(f"v-{n}") for n in range(2000)])
        lecturas = []
        real = roles.config

        def config_contada(base=None):
            lecturas.append(base)
            return real(base)

        with mock.patch.object(roles, "config", config_contada):
            self.ctx()
            out = MOD._relevos_acreditados(self.inbox)

        self.assertEqual(lecturas, [None])
        self.assertEqual(len(out), 2000)

    # -- criterio 3 ------------------------------------------------------
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_send_dev_con_log_de_50k_termina_y_id_monotono(self):
        self.escribir([woke(n) for n in range(50000)] + [relevo("v-viva")])

        vistos = []

        def managed_contado(pm):
            vistos.append(pm)
            return True

        self.ctx(managed=managed_contado)  # doble de puertos, `_relevos_acreditados` real

        def sesiones(root):
            MOD._relevos_acreditados(root)
            return [{"id": "ses-viva", "buzon": "dev-T"}]

        with mock.patch.object(identity, "sesiones_puerto", sesiones), \
             mock.patch.object(launch_queue, "devs_procesados", lambda root: set()), \
             mock.patch.object(core_records, "launch_records", lambda root: [
                 {"session": "ses-viva", "ticket": "T-1", "status": "running"}]), \
             mock.patch.object(identity, "estado_puerto", lambda root, sid: "ocupada"):
            destino_valido.validar_cli(self.inbox, "dev-T")
            primero = inbox.send(self.inbox, "dev-T", "PM-x", "[aviso] prueba de rendimiento")
            segundo = inbox.send(self.inbox, "dev-T", "PM-x", "[aviso] segunda prueba")

        # Cota lógica: `managed()` solo se alcanza al terminar la lectura del
        # log de 50001 líneas (la hace `validar_cli`); los dos `send` terminan
        # después con IDs monótonos. Sin reloj real ni cota de segundos.
        self.assertEqual(vistos, ["PM-x"])
        self.assertEqual((primero, segundo), ("M-1", "M-2"))
        with open(os.path.join(self.inbox, "dev-T.md"), encoding="utf-8") as f:
            cuerpo = f.read()
        self.assertIn("| M-1 |", cuerpo)
        self.assertIn("| M-2 |", cuerpo)

    # -- criterio 4 ------------------------------------------------------
    def test_rotacion_archiva_y_no_pierde_relevo_vigente(self):
        vieja = f"{stamp(10)} PM-x woke ses_vieja for M-1"
        self.escribir([vieja] * 6000 + [relevo("v-vigente")])
        self.assertTrue(os.path.getsize(self.log) > 256 * 1024)

        with mock.patch.object(identity, "sesiones_puerto", lambda root: [
                 {"id": "ses-viva", "buzon": "dev-T"}]), \
             mock.patch.object(launch_queue, "devs_procesados", lambda root: set()), \
             mock.patch.object(core_records, "launch_records", lambda root: [
                 {"session": "ses-viva", "ticket": "T-1", "status": "running"}]), \
             mock.patch.object(identity, "estado_puerto", lambda root, sid: "ocupada"):
            self.assertTrue(inbox._dev_buzon_vivo(self.inbox, "dev-T"))

        archivados = glob.glob(os.path.join(self.inbox, "archivo", "wakes-*.log"))
        self.assertTrue(archivados, archivados)
        with open(archivados[0], encoding="utf-8") as f:
            self.assertIn(vieja, f.read())
        with open(self.log, encoding="utf-8") as f:
            self.assertNotIn(vieja, f.read())

        self.ctx()
        self.assertEqual(MOD._relevos_acreditados(self.inbox),
                         {"v-vigente": "PM-x"})


if __name__ == "__main__":
    unittest.main()
