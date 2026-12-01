"""DESPERTAR-INTERACTIVO: sesión interactiva no es muerta y no la despierta el CLI.

Candados 2-4 del ticket (el 1 vive en `test_puerto_adapters.py`). Doble del
puerto en memoria: sin procesos y sin CLI real; la `estado()` del doble trae
la clave `despertable` que el adapter claude informa para un transcript de app.
"""
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402


class FalsoInteractivo:
    """Sesión viva pero no despertable por CLI: `enviar` reproduce `SesionMuerta`."""

    def __init__(self, sid, despertable=False):
        self.sid = sid
        self.despertable = despertable
        self.lecturas = []
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        self.lecturas.append(sid)
        est = {"estado": "inactiva", "desde": ""}
        if not self.despertable:
            est["despertable"] = False
        return est

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        raise puerto.SesionMuerta(f"sesion muerta {sid!r}")


class DespertarInteractivoTest(unittest.TestCase):
    BUZON = "PM-i"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.falso = FalsoInteractivo("ses-app")

    def crear(self, harness, root):
        return self.falso

    def registrar(self, sid, buzon=None):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon or self.BUZON] = {"harness": "claude", "id": sid}
            pm_sessions.save(self.root, records)

    def despierta(self, buzon=None):
        return despertar.despertar(self.root, buzon or self.BUZON, crear=self.crear)

    def log(self):
        try:
            with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def test_tres_despertares_una_sola_linea_y_sin_enviar(self):
        """Candado 2: una marca, ningún `wake failed`, ningún `enviar`."""
        self.registrar("ses-app")
        inbox.send(self.root, self.BUZON, "PO", "[encargo] M-1 haz X")
        vistos = [self.despierta() for _ in range(3)]
        lineas = [l for l in self.log().splitlines() if "no despertable" in l]
        self.assertEqual(len(lineas), 1)
        self.assertIn("skipped: ses-app no despertable por CLI (sesión interactiva)",
                      lineas[0])
        self.assertNotIn("wake failed", self.log())
        self.assertEqual(self.falso.enviados, [])
        # Sin segunda lectura del puerto: la misma `estado()` sirve a los dos.
        self.assertEqual(len(self.falso.lecturas), 1)
        for rc, linea in vistos:
            self.assertEqual(rc, 0)
            self.assertTrue(linea.startswith("skipped: ses-app no despertable"))

    def test_sid_nuevo_por_relevo_se_evalua_y_deja_su_linea(self):
        """Candado 3: la marca es por (buzón, sid); un relevo vuelve a evaluar."""
        self.registrar("ses-app")
        inbox.send(self.root, self.BUZON, "PO", "[encargo] M-1 haz X")
        self.despierta()
        self.falso.sid = "ses-relevo"
        self.registrar("ses-relevo")
        inbox.send(self.root, self.BUZON, "PO", "[encargo] M-2 haz Y")
        self.despierta()
        lineas = [l for l in self.log().splitlines() if "no despertable" in l]
        self.assertEqual(len(lineas), 2)
        self.assertIn("skipped: ses-app no despertable", lineas[0])
        self.assertIn("skipped: ses-relevo no despertable", lineas[1])

    def test_skipped_sigue_contando_como_atasco(self):
        """Candado 4: con correo viejo, `skipped:` sigue marcando ATASCO."""
        linea = ("2026-11-20 09:00 +0000 PM-i skipped: ses-app no despertable "
                 "por CLI (sesión interactiva)\n")
        self.assertTrue(inbox._despertar_falla(linea))


class PluginBuzonRelayTest(unittest.TestCase):
    """Candado 6 del ticket: plugin revive en main y valida con la build instalada."""

    RAIZ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))))
    PLUGIN = os.path.join(RAIZ, "adapters", "claude", "buzon-relay")

    def test_archivos_y_sin_rutas_relativas(self):
        for rel in (".claude-plugin/plugin.json", "hooks/hooks.json", "hooks/register.ts",
                    "tests/register.test.ts", "types/index.d.ts"):
            self.assertTrue(os.path.isfile(os.path.join(self.PLUGIN, rel)), rel)
        self.assertTrue(os.path.isfile(os.path.join(
            self.RAIZ, ".claude-plugin", "marketplace.json")))
        with open(os.path.join(self.PLUGIN, "hooks", "register.ts"), encoding="utf-8") as f:
            codigo = f.read()
        # El argv llega en AGENT_RELAY_RELAY: el plugin no arma rutas al relay.
        self.assertNotIn("../../../", codigo)
        self.assertNotIn("relay.py", codigo)


if __name__ == "__main__":
    unittest.main()
