"""LINEA-QUIETA-DEV-VIVO: el check no descarta una línea cuyo dev sigue vivo.

Candado 1 (rojo sin el fix): pedido vivo en `x`, sesión `inactiva` en el
puerto y proceso de dev vivo (doble): `lineas_quietas` no devuelve `x`.
Candado 2: con el proceso muerto la línea sigue quieta y el aviso sigue
diciendo «descarta la línea».
Candado 3 (se corre aparte): siguen verdes LINEA-QUIETA-POR-LINEA y
LINEA-QUIETA-CON-PR.
"""
import contextlib
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(__file__)
import messaging.mailbox as inbox  # noqa: E402
import core.lecturas as lecturas  # noqa: E402
import messaging.launch_queue as launch_queue  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

HOY = datetime.datetime(2026, 11, 26, 12, 0,
                        tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
PEDIDO = "DEVVIVO--PM-tests--20261125120000-1"
TICKET = "DEVVIVO"


class LineaQuietaDevVivoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        self.worktree = self.base / "wt"
        self.worktree.mkdir()
        (self.root / ".lineas" / "devvivo.json").write_text(json.dumps({
            "linea": "devvivo", "pm": "PM-tests", "branch": "pm/devvivo",
            "status": "open", "fecha": self.hace(45)}), encoding="utf-8")
        (self.root / ".lanzar" / "log").write_text(json.dumps({
            "id": PEDIDO, "pm": "PM-tests", "ticket": TICKET,
            "session": "ses-devvivo", "directory": str(self.worktree),
            "linea": "devvivo", "status": "running"}) + "\n", encoding="utf-8")
        recibo = self.root / ".lanzar" / (PEDIDO + ".delivery")
        recibo.write_text(json.dumps({
            "id": PEDIDO, "linea": "devvivo", "ticket": TICKET,
            "status": "delivered"}), encoding="utf-8")
        viejo = (HOY - datetime.timedelta(minutes=45)).timestamp()
        os.utime(recibo, (viejo, viejo))

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    @contextlib.contextmanager
    def dev(self, estado="inactiva", pids=(4242,)):
        """Dobles del puerto, de los procesos y de las líneas: ningún test lanza lsof/ps ni relay."""
        # RUST-66 3a: active lines come from `relay request line`; a unit test
        # reads the record it wrote instead of launching the binary.
        linea = json.loads((self.root / ".lineas" / "devvivo.json").read_text(encoding="utf-8"))
        with mock.patch.object(launch_queue, "estado_puerto", return_value=estado), \
                mock.patch.object(lecturas, "procesos_en_worktree",
                                  return_value=list(pids)), \
                mock.patch.object(inbox, "_lineas_abiertas", return_value=[linea]):
            yield

    def quietas(self):
        return pr_watch.lineas_quietas(str(self.root), HOY, None, [])

    def avisos(self):
        items, _ = pr_watch.oportunidades_lineas_quietas(str(self.root), HOY, None, [])
        return [texto for texto, _clave, _pm in items]

    # --- candado 1: rojo sin el fix ---

    def test_sesion_inactiva_con_proceso_vivo_no_es_linea_quieta(self):
        with self.dev("inactiva", [4242]):
            self.assertEqual(self.quietas(), [])
            self.assertEqual(self.avisos(), [])

    def test_devs_corriendo_incluye_al_dev_vivo_aunque_el_puerto_diga_inactiva(self):
        with self.dev("inactiva", [4242]):
            self.assertEqual(inbox._devs_corriendo(str(self.root)),
                             {"PM-tests": [TICKET]})

    # --- candado 2: el dev muerto sigue siendo línea quieta ---

    def test_sesion_inactiva_con_proceso_muerto_sigue_quieta_y_dice_descarta(self):
        with self.dev("inactiva", []):
            self.assertEqual([q[0] for q in self.quietas()], ["devvivo"])
            avisos = self.avisos()
            self.assertEqual(len(avisos), 1)
            self.assertIn("revisa la línea", avisos[0])

    def test_devs_corriendo_no_incluye_al_dev_muerto(self):
        with self.dev("inactiva", []):
            self.assertEqual(inbox._devs_corriendo(str(self.root)), {})

    # --- no regresión: el puerto ocupado sigue bastando ---

    def test_sesion_ocupada_sigue_contando_como_dev_vivo(self):
        with self.dev("ocupada", []):
            self.assertEqual(inbox._devs_corriendo(str(self.root)),
                             {"PM-tests": [TICKET]})
            self.assertEqual(self.quietas(), [])


if __name__ == "__main__":
    unittest.main()
