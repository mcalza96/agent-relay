"""ANCLA-UNA-VEZ: el despertar antepone el ancla solo una vez por sesión.

Una sola regla en el núcleo (`despertar._debe_traer_ancla`): el aviso trae
el ancla solo si (a) el sid no la recibió todavía, (b) su huella cambió, o
(c) el puerto informa compactación posterior. Sin el fix, `_con_ancla` la
anteponía sin condición en cada aviso (~3,4k tokens por wake).
"""
import json
import os
import sqlite3
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "..", "..", "adapters")
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402

PROJECT = """# Focus of project

objetivo-del-proyecto

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-1 | objective | project | objetivo-del-proyecto | 2026-11-23 | in force |

## Archived
texto-archivado-que-no-debe-aparecer
"""

LINEA = """# Mandato de mando

**PM:** PM-mando

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-2 | objective | line | ancla-de-la-linea-mando | 2026-11-23 | in force |
"""


class Doble:
    """Puerto en memoria con `compacto_desde` configurable."""

    def __init__(self, sid="sid-1"):
        self.sid = sid
        self.enviados = []
        self.compacto = None
        self.vistos_compacto = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True

    def compacto_desde(self, sid, ts):
        self.vistos_compacto.append((sid, ts))
        if callable(self.compacto):
            return self.compacto(sid, ts)
        return self.compacto


class SinPregunta:
    """Puerto sin `compacto_desde`: (c) no aplica."""

    def __init__(self, sid="sid-1"):
        self.sid = sid
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class AnclaUnaVezTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = self.tmp.name
        self.root = os.path.join(self.base, "inbox")
        os.makedirs(self.root)
        foco = os.path.join(self.base, "focus")
        os.makedirs(os.path.join(foco, "lines"))
        with open(os.path.join(foco, "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write(PROJECT)
        with open(os.path.join(foco, "lines", "mando.md"), "w", encoding="utf-8") as f:
            f.write(LINEA)
        self.doble = Doble()
        self.previo = {k: os.environ.get(k) for k in ("AGENT_RELAY_BUZON", "PM_LINE")}
        self.addCleanup(self._restaura_entorno)

    def _restaura_entorno(self):
        for clave, valor in self.previo.items():
            if valor is None:
                os.environ.pop(clave, None)
            else:
                os.environ[clave] = valor

    def registra(self):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records["PM-mando"] = {"harness": "doble", "id": "sid-1"}
            pm_sessions.save(self.root, records)

    def despierta(self, puerto_doble=None):
        return despertar.despertar(
            self.root, "PM-mando",
            crear=lambda h, r: puerto_doble or self.doble)

    def estado(self):
        try:
            with open(os.path.join(self.root, despertar.ANCLA_ESTADO),
                      encoding="utf-8") as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    def test_sesion_nueva_trae_el_ancla(self):
        self.registra()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(len(self.doble.enviados), 1)
        texto = self.doble.enviados[0][1]
        self.assertIn("objetivo-del-proyecto", texto)
        self.assertIn("ancla-de-la-linea-mando", texto)
        self.assertNotIn("texto-archivado-que-no-debe-aparecer", texto)
        anotado = self.estado().get("PM-mando", {}).get("sid-1", {})
        os.environ["AGENT_RELAY_BUZON"] = "PM-mando"
        os.environ.pop("PM_LINE", None)
        try:
            esperada = despertar._huella_ancla(despertar._texto_ancla(
                os.path.join(self.base, "focus")))
        finally:
            self._restaura_entorno()
        self.assertEqual(anotado.get("huella"), esperada)

    def test_segundo_aviso_sin_cambios_no_trae_el_ancla(self):
        self.registra()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        self.despierta()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-2 haz Y")
        rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(len(self.doble.enviados), 2)
        segundo = self.doble.enviados[1][1]
        self.assertNotIn("objetivo-del-proyecto", segundo)
        self.assertNotIn("ancla-de-la-linea-mando", segundo)
        self.assertIn("M-2", segundo)

    def test_ancla_cambiada_vuelve(self):
        self.registra()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        self.despierta()
        proyecto = os.path.join(self.base, "focus", "PROJECT.md")
        with open(proyecto, encoding="utf-8") as f:
            contenido = f.read()
        with open(proyecto, "w", encoding="utf-8") as f:
            f.write(contenido.replace("## Archived", "objetivo-nuevo\n\n## Archived"))
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-2 haz Y")
        self.despierta()
        self.assertEqual(len(self.doble.enviados), 2)
        segundo = self.doble.enviados[1][1]
        self.assertIn("objetivo-nuevo", segundo)

    def test_compactacion_posterior_trae_el_ancla(self):
        self.registra()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        self.despierta()
        self.doble.compacto = True
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-2 haz Y")
        self.despierta()
        self.assertEqual(len(self.doble.enviados), 2)
        self.assertIn("objetivo-del-proyecto", self.doble.enviados[1][1])
        self.assertEqual(len(self.doble.vistos_compacto), 1)
        self.assertEqual(self.doble.vistos_compacto[0][0], "sid-1")

    def test_compacto_none_no_trae_el_ancla(self):
        self.registra()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        self.despierta()
        self.doble.compacto = None
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-2 haz Y")
        self.despierta()
        self.assertEqual(len(self.doble.enviados), 2)
        self.assertNotIn("objetivo-del-proyecto", self.doble.enviados[1][1])

    def test_puerto_sin_pregunta_no_trae_el_ancla_ni_falla(self):
        self.registra()
        simple = SinPregunta()
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        rc, _ = self.despierta(simple)
        self.assertEqual(rc, 0)
        self.assertIn("objetivo-del-proyecto", simple.enviados[0][1])
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-2 haz Y")
        rc, _ = self.despierta(simple)
        self.assertEqual(rc, 0)
        self.assertEqual(len(simple.enviados), 2)
        self.assertNotIn("objetivo-del-proyecto", simple.enviados[1][1])

    def test_base_no_sabe_compactar(self):
        # Sin método base: el núcleo lo trata con `getattr(..., None)` como
        # "no aplica" (igual que un None). Solo existe donde se observa.
        with tempfile.TemporaryDirectory() as root:
            self.assertIsNone(getattr(puerto.Harness(root), "compacto_desde", None))

    def test_opencode_responde_compactacion_de_la_base(self):
        mod = puerto.cargar(ADAPTERS, "opencode")
        db_path = os.path.join(self.base, "opencode.db")
        db = sqlite3.connect(db_path)
        db.execute("create table session_message (session_id text, type text,"
                   " time_created real, data text)")
        db.execute("insert into session_message values ('s1', 'compaction', 2000, '{}')")
        db.execute("insert into session_message values ('s2', 'user', 3000, '{}')")
        db.commit()
        db.close()
        with tempfile.TemporaryDirectory() as root:
            h = mod.crear(root, db_path=db_path)
            self.assertTrue(h.compacto_desde("s1", 1000))
            self.assertFalse(h.compacto_desde("s1", 3000))
            self.assertFalse(h.compacto_desde("s2", 1000))
            self.assertIsNone(h.compacto_desde("s1", "no-numero"))


if __name__ == "__main__":
    unittest.main()
