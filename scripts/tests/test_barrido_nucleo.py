"""Candados del barrido del núcleo: despertar único, pausa e intervalo."""
import importlib.util
import os
import plistlib
import sys
import types
import unittest
from unittest import mock

_TESTS = os.path.dirname(os.path.abspath(__file__))
_SCRIPTS = os.path.dirname(_TESTS)
for _ruta in (_SCRIPTS, _TESTS):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)
# El gate incremental importa módulos planos y puede cambiar el cwd en hijos.
_previo = os.environ.get("PYTHONPATH", "").split(os.pathsep)
os.environ["PYTHONPATH"] = os.pathsep.join(
    dict.fromkeys([_TESTS, _SCRIPTS, *(p for p in _previo if p)]))

import barrido  # noqa: E402
import umbrales  # noqa: E402


def _opencode():
    """El adapter real, cargado por ruta (sin pasar por el `cargar` mockeado)."""
    ruta = os.path.abspath(os.path.join(_SCRIPTS, "../adapters/opencode/harness.py"))
    nombre = "puerto_opencode_barrido_candado"
    spec = importlib.util.spec_from_file_location(nombre, ruta)
    modulo = importlib.util.module_from_spec(spec)
    sys.modules[nombre] = modulo
    spec.loader.exec_module(modulo)
    return modulo


class BarridoNucleoTest(unittest.TestCase):
    def setUp(self):
        self.registros = {
            "PM-a": {"id": "a", "harness": "alpha"},
            "PM-b": {"id": "b", "harness": "beta"},
            "PM-c": {"id": "c", "harness": "alpha"},
        }
        self.estado = {"a": "inactiva", "b": "inactiva", "c": "ocupada"}
        self.enviados = []
        self.ciclos = []

        class Fake:
            def __init__(inner, nombre):
                inner.nombre = nombre

            def estado(inner, sid):
                return {"estado": self.estado[sid]}

            def enviar(inner, sid, texto):
                self.enviados.append((sid, texto))

        def cargar(_adapters, nombre):
            return types.SimpleNamespace(crear=lambda _root: Fake(nombre))

        self.patchers = [
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value="/mail"),
            mock.patch.object(barrido.pm_sessions, "registry", return_value=self.registros),
            mock.patch.object(barrido.inbox, "messages", side_effect=lambda _r, pm:
                              [types.SimpleNamespace(unread=(pm != "PM-c"))]),
            mock.patch.object(barrido.harness, "cargar", side_effect=cargar),
            mock.patch.object(barrido.wake_nucleo, "log"),
            mock.patch.object(barrido.vigilar, "ciclo", side_effect=lambda h, root, **kw:
                              self.ciclos.append(h.nombre)),
        ]
        for p in self.patchers:
            p.start()
            self.addCleanup(p.stop)

    def test_despierta_buzones_libres_con_sin_leer_una_vez(self):
        barrido.barrer("/repo")
        self.assertEqual([sid for sid, _ in self.enviados], ["a", "b"])

    def test_no_envia_a_ocupada_ni_sin_sin_leer(self):
        barrido.barrer("/repo")
        self.assertNotIn("c", [sid for sid, _ in self.enviados])

    def test_vigila_una_vez_por_harness(self):
        barrido.barrer("/repo")
        self.assertCountEqual(self.ciclos, ["alpha", "beta"])

    def test_pausa_con_dueno_solo_despierta_al_dueno_y_al_po(self):
        self.registros.update({"PM-x": {"id": "x", "harness": "alpha"},
                               "PO": {"id": "po", "harness": "beta"}})
        self.estado.update({"x": "inactiva", "po": "inactiva"})
        pausa = {"owner": "PM-x", "ticket": "T"}
        with mock.patch.object(barrido.inbox, "pause", return_value=pausa):
            barrido.barrer("/repo")
        self.assertEqual(sorted(sid for sid, _ in self.enviados), ["po", "x"])

    def test_un_solo_envio_por_buzon_con_ambos_caminos_activos(self):
        modulo = _opencode()
        self.assertEqual([nombre for nombre, _ in modulo.propios_barrido("/repo")],
                         ["reap", "pty"])
        duplicados = []
        wake_doble = types.SimpleNamespace(
            reap=lambda repo: ["reap"],
            sweep=lambda repo: duplicados.append(True),
        )

        class FakeOpencode:
            def estado(inner, sid):
                return {"estado": self.estado[sid]}

            def enviar(inner, sid, texto):
                self.enviados.append((sid, texto))

        def ciclo(h, root, propios=(), **kw):
            for _etiqueta, paso in propios:
                paso()
            self.ciclos.append("opencode")

        with (mock.patch.object(modulo, "crear", return_value=FakeOpencode()),
              mock.patch.object(modulo, "_wake", return_value=wake_doble),
              mock.patch.object(modulo, "vigilar_pty", lambda repo: ["pty"]),
              mock.patch.object(barrido.harness, "cargar", return_value=modulo),
              mock.patch.object(barrido.vigilar, "ciclo", side_effect=ciclo)):
            barrido.barrer("/repo")
        self.assertEqual([sid for sid, _ in self.enviados], ["a", "b"])
        self.assertEqual(duplicados, [])

    def test_intervalo_del_nucleo_igual_al_del_plist(self):
        texto = _opencode().texto_plist_barrido("/tmp/demo", python="/usr/bin/python3")
        intervalo = plistlib.loads(texto.encode("utf-8"))["StartInterval"]
        self.assertEqual(umbrales.barrido_intervalo_s, 120)
        self.assertEqual(intervalo, umbrales.barrido_intervalo_s)


if __name__ == "__main__":
    unittest.main()
