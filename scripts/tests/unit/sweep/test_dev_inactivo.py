"""Candado DEV-INACTIVO: aviso al PM cuando un dev termina sin entregar.

Dobles en memoria (`adapters/ficticio`): sin procesos ni API. Cubre codex
(«inactiva») y opencode (idle -> «inactiva») con la misma logica del nucleo,
sin codigo especifico por harness. Determinista y sin suite completa.
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import messaging.mailbox as inbox  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
from doble_ficticio import con_controles
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_dev_inactivo", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class DobleHarness:
    """Doble minimo del puerto para un harness: delega en el falso y lleva nombre."""

    def __init__(self, nombre, falso):
        self.nombre = nombre
        self._falso = falso

    def sesiones(self, root):
        return self._falso.sesiones(root)

    def estado(self, sid):
        return self._falso.estado(sid)

    def ultimo_turno(self, sid):
        return self._falso.ultimo_turno(sid)


class DevInactivoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        with open(os.path.join(self.root, "PM-t.md"), "w") as f:
            f.write("# PM-t\n")
        self.mod = _cargar_falso()
        self.h = con_controles(self.mod).crear(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def dev(self, ticket="T-1", buzon="PM-t"):
        sid = self.h.lanzar({"buzon": buzon, "rol": "dev", "ticket": ticket,
                             "directorio": "/tmp/wt-1", "prompt": f"haz {ticket}"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": buzon, "id": f"ped-{sid}"}) + "\n")
        return sid

    def avisos(self, buzon="PM-t"):
        return [m.text for m in inbox.messages(self.root, buzon) if m.unread]

    def _idle(self, sid, mensaje="commit 243fcd6 listo, falta el recibo"):
        """Turno con ultimo mensaje y luego sesion idle/inactiva, sin .delivery."""
        self.h.enviar(sid, mensaje)   # abre turno con prompt
        self.h.interrumpir(sid)       # vuelve a inactiva (idle), sin recibo
        self.assertEqual(self.h.estado(sid)["estado"], "inactiva")

    # -- candado 1 --------------------------------------------------------
    def test_inactiva_sin_delivery_avisa_una_vez_con_ultimo_mensaje(self):
        sid = self.dev()
        self._idle(sid)
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn("terminó sin entregar", avisos[0])
        self.assertIn("commit 243fcd6", avisos[0])  # ultimo mensaje del dev
        # no se repite en el barrido siguiente
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(len(self.avisos()), 1)

    # -- candado 2 --------------------------------------------------------
    def test_inactiva_con_recibo_delivery_no_avisa(self):
        sid = self.dev()
        self._idle(sid)
        with open(os.path.join(self.root, ".lanzar", f"ped-{sid}.delivery"), "w") as f:
            f.write("{}")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    def test_inactiva_que_escribio_al_pm_no_avisa(self):
        sid = self.dev()
        self._idle(sid)
        self.h._sesiones[sid]["turno"]["shell"] = ["inbox send --to PM-t entregue"]
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    # -- candado 3 --------------------------------------------------------
    def _doble_sin_delivery_un_aviso(self, nombre):
        falso = con_controles(self.mod).crear(self.root)
        h = DobleHarness(nombre, falso)
        sid = falso.lanzar({"buzon": "PM-t", "rol": "dev", "ticket": "T-1",
                            "directorio": "/tmp/wt-1", "prompt": "haz T-1"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": "PM-t", "id": f"ped-{sid}"}) + "\n")
        falso.enviar(sid, f"idle {nombre} sin recibo")
        falso.interrumpir(sid)  # codex 'inactiva' / opencode idle -> 'inactiva'
        self.assertEqual(h.estado(sid)["estado"], "inactiva")
        lines = vigilar.avisar_terminados(h, self.root)
        self.assertEqual(len(lines), 1, lines)
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn(f"idle {nombre} sin recibo", avisos[0])
        self.assertEqual(vigilar.avisar_terminados(h, self.root), [])
        self.assertEqual(len(self.avisos()), 1)
        return avisos

    def test_doble_codex_inactiva_sin_delivery_un_aviso(self):
        avisos = self._doble_sin_delivery_un_aviso("codex")
        self.assertIn("codex", avisos[0])

    def test_doble_opencode_idle_sin_delivery_un_aviso(self):
        avisos = self._doble_sin_delivery_un_aviso("opencode")
        self.assertIn("opencode", avisos[0])

    # -- regresiones del caso muerta / ocupada -----------------------------
    def test_muerta_sigue_avizando(self):
        sid = self.dev()
        self.h.enviar(sid, "trabajo")
        self.h.terminar(sid)
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(len(self.avisos()), 1)

    def test_ocupada_no_avisa(self):
        sid = self.dev()
        self.h.enviar(sid, "trabajando")
        self.assertEqual(self.h.estado(sid)["estado"], "ocupada")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    def test_inactiva_sin_turno_no_avisa(self):
        # recien lanzado, nunca arranco un turno: no hay ultimo mensaje que avisar
        sid = self.dev()
        self.assertEqual(self.h.estado(sid)["estado"], "inactiva")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])


if __name__ == "__main__":
    unittest.main()
