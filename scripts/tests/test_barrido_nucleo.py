"""Candados del barrido del núcleo: delega en despertar, pausa e intervalo."""
import importlib.util
import os
import plistlib
import sys
import tempfile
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
import despertar  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import vigilar  # noqa: E402
import wake_nucleo  # noqa: E402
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
    """El barrido enruta el despertar al núcleo, sin reimplementarlo."""

    def setUp(self):
        self.registros = {
            "PM-a": {"id": "a", "harness": "alpha"},
            "PM-b": {"id": "b", "harness": "beta"},
            "PM-c": {"id": "c", "harness": "alpha"},
        }
        self.ciclos = []
        self.despiertes = []

        class Fake:
            def __init__(inner, nombre):
                inner.nombre = nombre

        def cargar(_adapters, nombre):
            return types.SimpleNamespace(crear=lambda _root: Fake(nombre))

        def despertar_fake(root, pm):
            self.despiertes.append((root, pm))
            return 0, f"woke {pm}"

        self.patchers = [
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value="/mail"),
            mock.patch.object(pm_sessions, "registry", return_value=self.registros),
            mock.patch.object(inbox, "messages", side_effect=lambda _r, pm:
                              [types.SimpleNamespace(id="M-1", unread=(pm != "PM-c"))]),
            mock.patch.object(inbox, "pause", return_value=None),
            mock.patch.object(barrido.harness, "cargar", side_effect=cargar),
            mock.patch.object(despertar, "despertar", side_effect=despertar_fake),
            mock.patch.object(vigilar, "ciclo", side_effect=lambda h, root, **kw:
                              self.ciclos.append(h.nombre)),
        ]
        for p in self.patchers:
            p.start()
            self.addCleanup(p.stop)

    def test_despierta_buzones_libres_con_sin_leer_una_vez(self):
        barrido.barrer("/repo")
        self.assertEqual([pm for _, pm in self.despiertes], ["PM-a", "PM-b"])

    def test_no_despierta_buzon_sin_sin_leer(self):
        barrido.barrer("/repo")
        self.assertNotIn("PM-c", [pm for _, pm in self.despiertes])

    def test_vigila_una_vez_por_harness(self):
        barrido.barrer("/repo")
        self.assertCountEqual(self.ciclos, ["alpha", "beta"])

    def test_pausa_con_dueno_solo_despierta_al_dueno_y_al_po(self):
        self.registros.update({"PM-x": {"id": "x", "harness": "alpha"},
                               "PO": {"id": "po", "harness": "beta"}})
        pausa = {"owner": "PM-x", "ticket": "T"}
        with mock.patch.object(inbox, "pause", return_value=pausa):
            barrido.barrer("/repo")
        self.assertEqual(sorted(pm for _, pm in self.despiertes), ["PM-x", "PO"])

    def test_un_solo_envio_por_buzon_con_ambos_caminos_activos(self):
        modulo = _opencode()
        self.assertEqual([nombre for nombre, _ in modulo.propios_barrido("/repo")],
                         ["reap", "pty"])
        sweep_llamadas = []
        wake_doble = types.SimpleNamespace(
            reap=lambda repo: ["reap"],
            sweep=lambda repo: sweep_llamadas.append(True),
        )

        def ciclo(h, root, propios=(), **kw):
            for _etiqueta, paso in propios:
                paso()
            self.ciclos.append("opencode")

        with (mock.patch.object(modulo, "crear", return_value=object()),
              mock.patch.object(modulo, "_wake", return_value=wake_doble),
              mock.patch.object(modulo, "vigilar_pty", lambda repo: ["pty"]),
              mock.patch.object(barrido.harness, "cargar", return_value=modulo),
              mock.patch.object(vigilar, "ciclo", side_effect=ciclo)):
            barrido.barrer("/repo")
        self.assertEqual(sorted(pm for _, pm in self.despiertes), ["PM-a", "PM-b"])
        self.assertEqual(sweep_llamadas, [])

    def test_intervalo_del_nucleo_igual_al_del_plist(self):
        import proyectos
        texto = proyectos.texto_plist_fondo(python="/usr/bin/python3")
        datos = plistlib.loads(texto.encode("utf-8"))
        self.assertEqual(umbrales.barrido_intervalo_s, 120)
        self.assertEqual(datos["StartInterval"], umbrales.barrido_intervalo_s)
        self.assertNotIn("adapters/", texto)


class DespertarUnicoTest(unittest.TestCase):
    """Kick y barrido comparten la línea `woke` del log: un solo envío."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = self.tmp.name
        self.registros = {"PM-a": {"id": "ses-a", "harness": "alpha"}}
        mensaje = types.SimpleNamespace(id="M-1", unread=True, sent=0)
        self.enviados = []

        class FakePuerto:
            def encontrar(inner, root, buzon):
                return "ses-a"

            def estado(inner, sid):
                return {"estado": "inactiva"}

            def enviar(inner, sid, texto):
                self.enviados.append((sid, texto))
                return True

        self.patchers = [
            mock.patch.object(pm_sessions, "registry", return_value=self.registros),
            mock.patch.object(inbox, "messages", return_value=[mensaje]),
            mock.patch.object(inbox, "pause", return_value=None),
            mock.patch.object(despertar, "_crear_puerto", return_value=FakePuerto()),
            mock.patch.object(wake_nucleo, "_stale_bloqueos"),
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value=self.root),
            mock.patch.object(barrido.harness, "cargar",
                              return_value=types.SimpleNamespace(crear=lambda _root: object())),
            mock.patch.object(vigilar, "ciclo"),
        ]
        for p in self.patchers:
            p.start()
            self.addCleanup(p.stop)

    def _woke(self):
        with open(wake_nucleo.log_path(self.root), encoding="utf-8") as f:
            return [linea for linea in f if " woke " in linea]

    def test_dos_pasadas_sin_mensajes_nuevos_despiertan_una_vez(self):
        barrido.barrer("/repo")
        barrido.barrer("/repo")
        self.assertEqual([sid for sid, _ in self.enviados], ["ses-a"])
        self.assertEqual(len(self._woke()), 1)

    def test_kick_y_barrido_despiertan_una_sola_vez(self):
        despertar.despertar(self.root, "PM-a")  # el kick ya dejó su línea woke
        barrido.barrer("/repo")
        self.assertEqual([sid for sid, _ in self.enviados], ["ses-a"])
        self.assertEqual(len(self._woke()), 1)


if __name__ == "__main__":
    unittest.main()
