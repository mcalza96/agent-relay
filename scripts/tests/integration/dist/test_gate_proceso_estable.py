#!/usr/bin/env python3
"""GATE-PROCESO-ESTABLE: candados del hijo sobre skill fija y de la señal medida.

Rojo sobre el main de hoy:
  1. (P1) La skill se reescribe entre dos importaciones del hijo y le rompe
     (caso G-907: `cannot import name`). Con la instantánea el hijo corre sobre
     el SHA fijo y termina ok.
  2. (P0) Un hijo que muere por SIGTERM no deja rastro: hoy la fila dice solo
     «sin veredicto». Con el fix queda `señal 15` en `detalle` (REGISTRO-MINIMO: sin
     log de señales aparte).
  3. (P1) Fail-open: sin HEAD de skill (no es checkout), el hijo corre desde
     `__file__` como hoy. Este ya pasa en main.

1 y 2 son de integración (git real y procesos reales); 3 es unitario con doble
de `Popen`. Sin sets ocultos, sin login y sin suite completa.
"""
import contextlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from core import paths as _core_paths

HERE = Path(__file__).resolve().parents[2]
SCRIPTS = HERE.parent

import gate.queue as gate_cola  # noqa: E402
from dist import install  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], check=True,
                          capture_output=True, text=True).stdout.strip()


def _esperar(ruta, segundos=8):
    """Espera acotada a que el hijo deje una marca; sin `sleep N` en bucle."""
    fin = time.monotonic() + segundos
    while time.monotonic() < fin:
        if os.path.exists(ruta):
            return True
        time.sleep(0.01)
    return False


def _hijo_inyectado(ruta):
    """Inyecta el hijo antes y después del move: `__file__` y `ruta_vieja` apuntan al mismo fixture."""
    real = _core_paths.ruta_vieja
    def ruta_vieja(nombre):
        return Path(ruta) if nombre == "gate_cola" else real(nombre)
    return mock.patch.object(_core_paths, "ruta_vieja", ruta_vieja)


class _Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gest = str(base / "gestion")
        os.makedirs(os.path.join(self.gest, "inbox"))
        self.project = str(base / "app")
        os.makedirs(self.project)
        config_local(self.project).write_text(
            f'gestion = "{self.gest}"\n', encoding="utf-8")
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def encolo(self):
        return gate_cola.encolar(self.project, sha="a" * 40, tipo="entrega",
                                 etapa="entrega")

    def sesion(self):
        return Path(gate_cola._sesiones(self.gest))


@integracion
@lento("git real con merge --ff-only y un hijo de Python: mide la reescritura")
class SkillReescritaTest(_Base):
    """Candado 1: A sin m2; el hijo importa m1, la skill avanza a B y m2
    importa `NUEVO` de m1. Sin instantánea el m1 cacheado (A) convive con el
    m2 de B => ImportError. Con instantánea no ve B y termina ok."""

    def _skill(self, base):
        skill = base / "skill"
        scripts = skill / "scripts"
        scripts.mkdir(parents=True)
        _git(skill, "init", "-q", "-b", "main")
        _git(skill, "config", "user.email", "fixture@example.test")
        _git(skill, "config", "user.name", "Fixture")
        # El hijo de prueba se llama gate_cola.py para que `_correr_hijo` lo
        # lance igual que al real (cambiando `__file__` en el test).
        (scripts / "gate_cola.py").write_text('''\
import json, os, sys, time
ses = os.path.join(sys.argv[2], ".sesiones")
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import m1
with open(os.path.join(ses, "listo"), "w"):
    pass
while not os.path.exists(os.path.join(ses, "continuar")):
    time.sleep(0.01)
try:
    import m2
    estado, detalle = "ok", "m2 disponible en la instantanea"
except ImportError as exc:
    # m2 no existe en A: no verlo es precisamente estar a salvo de la reescritura.
    estado = "ok" if "No module named 'm2'" in str(exc) else "error"
    detalle = str(exc)
ruta = os.path.join(ses, "gate-cola.jsonl")
with open(ruta) as f:
    filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
for fila in filas:
    if fila["id"] == sys.argv[3]:
        fila["veredicto"] = {"estado": estado, "detalle": detalle, "ts": time.time()}
with open(ruta, "w") as f:
    f.write("".join(json.dumps(fila) + "\\n" for fila in filas))
''', encoding="utf-8")
        (scripts / "m1.py").write_text("VIEJO = 1\n", encoding="utf-8")
        _git(skill, "add", ".")
        _git(skill, "commit", "-qm", "A")
        sha_a = _git(skill, "rev-parse", "HEAD")
        _git(skill, "checkout", "-qb", "nueva")
        (scripts / "m1.py").write_text("NUEVO = 2\n", encoding="utf-8")
        (scripts / "m2.py").write_text("from m1 import NUEVO\n", encoding="utf-8")
        _git(skill, "add", ".")
        _git(skill, "commit", "-qm", "B")
        _git(skill, "checkout", "-q", "main")
        return skill, scripts, sha_a

    def _avanzar(self, skill):
        """Helper no-test: el merge --ff-only lo hace el fixture, no el test."""
        _git(skill, "merge", "--ff-only", "nueva")

    def test_reescribir_la_skill_no_rompe_al_hijo_en_curso(self):
        skill, scripts, sha_a = self._skill(Path(self.tmp.name))
        pedido = self.encolo()
        ses = self.sesion()
        visto = {}

        def correr():
            visto["v"] = gate_cola._correr_hijo(self.gest, pedido)

        # El hijo corre sobre un repo git de verdad; esa es la skill que ve
        # `instantanea`, no la de tests/__init__.py (que no es checkout).
        with mock.patch.object(gate_cola, "__file__", str(scripts / "gate/queue.py")), \
             _hijo_inyectado(scripts / "gate/queue.py"), \
             mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", sha_a), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: sha_a), \
             mock.patch.object(skill_al_dia, "_skill_dir", return_value=str(skill)):
            hilo = threading.Thread(target=correr)
            hilo.start()
            self.assertTrue(_esperar(str(ses / "listo")), "el hijo no importó m1")
            # m1 ya está en sys.modules del hijo; ahora la skill avanza a B.
            self._avanzar(skill)
            (ses / "continuar").write_text("ya", encoding="utf-8")
            hilo.join(timeout=10)
        self.assertFalse(hilo.is_alive())
        estado, detalle = visto["v"]
        self.assertEqual(estado, "ok", detalle)


@integracion
@lento("hijo real que se mata con SIGTERM y drenador con candado de archivo")
class SenalTest(_Base):
    """Candado 2: el hijo muere por SIGTERM; el returncode negativo llega a la
    fila como `señal 15` aunque no haya veredicto."""

    def setUp(self):
        super().setUp()
        self.ses = self.sesion()
        self.hijo = Path(self.tmp.name) / "hijo_senal.py"
        self.hijo.write_text('''\
import os, signal, sys, time
sys.path.insert(0, %r)
ses = os.path.join(sys.argv[2], ".sesiones")
with open(os.path.join(ses, "listo"), "w"):
    pass
while not os.path.exists(os.path.join(ses, "continuar")):
    time.sleep(0.01)
os.kill(os.getpid(), signal.SIGTERM)
''' % str(SCRIPTS), encoding="utf-8")
        (self.ses / "continuar").write_text("ya", encoding="utf-8")

    def test_senal_queda_registrada_en_la_fila(self):
        pedido = self.encolo()
        # Sin HEAD de skill (fail-open) el hijo corre desde `__file__`; con el
        # HEAD real de la máquina correría desde una instantánea sin `hijo_senal.py`.
        with mock.patch.object(gate_cola, "__file__", str(self.hijo)), \
             _hijo_inyectado(self.hijo), \
             mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: None):
            gate_cola.avanzar(self.gest)
        fila = next(p for p in gate_cola._leer(self.gest) if p["id"] == pedido["id"])
        self.assertIn("señal 15", fila.get("detalle", ""), fila)
        self.assertFalse((self.ses / "gate-senales.log").exists())
        self.assertNotIn("señal", (self.ses / "gate-drenador.log").read_text(
            encoding="utf-8") if (self.ses / "gate-drenador.log").exists() else "")


@integracion
@lento("hijo real que escribe stderr y drenador con candado de archivo: bajo el runner")
class StderrHijoTest(_Base):
    """VEREDICTO-PERDIDO: el stderr del hijo va al log del gate para que
    «sin veredicto» nombre su causa en lugar de culpar a la infraestructura.

    Bajo el runner, `tests/__init__` cambia HOME, la gestión y SCRUM_SKILL, y el
    paralelo fija DW_PARALELO_ACTIVO. Gestión e hijo son propios de este test:
    ninguna de esas variables decide su cola ni su veredicto. Lanza un proceso
    real, por eso va marcado como integración (protocolo-tests).
    """

    def setUp(self):
        super().setUp()
        self.ses = self.sesion()
        self.hijo = Path(self.tmp.name) / "hijo_stderr.py"
        self.hijo.write_text('''\
import json, os, sys, time
ruta = os.path.join(sys.argv[2], ".sesiones", "gate-cola.jsonl")
with open(ruta) as f:
    filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
for fila in filas:
    if fila["id"] == sys.argv[3]:
        fila["inicio_ts"] = time.time()
with open(ruta, "w") as f:
    f.write("".join(json.dumps(fila) + "\\n" for fila in filas))
sys.stderr.write("causa-del-hijo: modulo roto\\n")
''', encoding="utf-8")

    def test_stderr_del_hijo_queda_en_el_log_y_nombra_la_causa(self):
        pedido = self.encolo()
        with mock.patch.object(gate_cola, "__file__", str(self.hijo)), \
             _hijo_inyectado(self.hijo), \
             mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: None):
            gate_cola.avanzar(self.gest)
        logs = list((self.ses / "gate-logs").glob("*.log"))
        self.assertEqual(len(logs), 1, logs)
        self.assertIn("causa-del-hijo: modulo roto", logs[0].read_text(encoding="utf-8"))
        fila = next(p for p in gate_cola._leer(self.gest) if p["id"] == pedido["id"])
        self.assertEqual(fila["estado"], "interrumpido")
        self.assertIn(gate_cola.SIN_VEREDICTO, fila["detalle"])
        self.assertIn(logs[0].name, fila["detalle"])


@integracion
@lento("hijo real que escribe veredicto y sale rc 0: sin suite ni reintentos")
class VeredictoEscritoTest(_Base):
    """VEREDICTO-PERDIDO R1: un hijo que dejó veredicto no es «interrumpido».

    G-1650/G-1652/G-1654 terminaron `interrumpido` aunque la fila traía el
    veredicto: el drenador leyó antes de que existiera (o en una copia sin él).
    El doble es un proceso real, sin la suite, que fija `inicio_ts`, escribe el
    veredicto `ok` y sale rc 0. `_veredicto_hijo` se fuerza a None para
    reproducir esa lectura temprana: la fila, bajo `_bloqueo`, debe mandar.
    """

    def setUp(self):
        super().setUp()
        self.ses = self.sesion()
        self.hijo = Path(self.tmp.name) / "hijo_veredicto.py"
        self.hijo.write_text('''\
import json, os, sys, time
ruta = os.path.join(sys.argv[2], ".sesiones", "gate-cola.jsonl")

def volcar(filas):
    with open(ruta, "w") as f:
        f.write("".join(json.dumps(x) + "\\n" for x in filas))

with open(ruta) as f:
    filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
for fila in filas:
    if fila["id"] == sys.argv[3]:
        fila["inicio_ts"] = time.time()
volcar(filas)
sys.stderr.write("causa-del-hijo: veredicto escrito\\n")
time.sleep(0.05)
with open(ruta) as f:
    filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
for fila in filas:
    if fila["id"] == sys.argv[3]:
        fila["veredicto"] = {"estado": "ok", "detalle": "", "ts": time.time()}
volcar(filas)
''', encoding="utf-8")

    def _avanzar(self, terminar=None):
        pedido = self.encolo()
        parches = [
            mock.patch.object(gate_cola, "__file__", str(self.hijo)),
            _hijo_inyectado(self.hijo),
            mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None),
            mock.patch.object(gate_cola, "_head_skill_instalada", lambda: None),
            mock.patch.object(gate_cola, "_veredicto_hijo", return_value=None),
        ]
        if terminar is not None:
            parches.append(mock.patch.object(gate_cola, "_terminar", terminar))
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            hechos = gate_cola.avanzar(self.gest)
        fila = next(p for p in gate_cola._leer(self.gest) if p["id"] == pedido["id"])
        return pedido, hechos, fila

    def test_veredicto_de_la_fila_gana_a_la_lectura_sin_candado(self):
        pedido, hechos, fila = self._avanzar()
        self.assertEqual(hechos, [(pedido["id"], "ok")], hechos)
        self.assertEqual(fila["estado"], "ok", fila)
        self.assertNotIn(gate_cola.SIN_VEREDICTO, fila.get("detalle") or "", fila)
        logs = list((self.ses / "gate-logs").glob("*.log"))
        self.assertEqual(len(logs), 1, logs)
        self.assertIn("causa-del-hijo: veredicto escrito", logs[0].read_text(encoding="utf-8"))

    def test_el_terminar_anterior_si_daba_interrumpido_con_el_mismo_hijo(self):
        """Reproducción: sin la lectura de la fila, el doble termina interrumpido."""
        def anterior(gestion, pedido_id, estado, extra=None):
            with gate_cola._bloqueo(gestion):
                pedidos = gate_cola._leer(gestion)
                for fila in pedidos:
                    if fila.get("id") == pedido_id:
                        if estado == "error" and gate_cola.SIN_VEREDICTO in ((extra or {}).get("detalle") or ""):
                            estado = "interrumpido"
                        fila["estado"], fila["fin"] = estado, gate_cola._ahora_iso()
                        if extra:
                            fila.update(extra)
                gate_cola._escribir(gestion, pedidos)

        pedido, hechos, fila = self._avanzar(anterior)
        self.assertEqual(hechos, [(pedido["id"], "error")], hechos)
        self.assertEqual(fila["estado"], "interrumpido", fila)
        self.assertEqual(fila["veredicto"]["estado"], "ok", fila)


class FailOpenTest(unittest.TestCase):
    """Candado 3: sin HEAD de skill el hijo corre desde `__file__` como hoy."""

    def test_sin_head_de_skill_corre_desde___file__(self):
        with tempfile.TemporaryDirectory() as gest, \
             mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             mock.patch.object(install, "skill_dir",
                               return_value=Path(gest) / "no-git"), \
             mock.patch.object(gate_cola.subprocess, "Popen") as popen:
            popen.return_value.pid = 4242
            popen.return_value.wait.return_value = 0
            gate_cola._correr_hijo(gest, {"id": "G-1"})
        argv = popen.call_args.args[0]
        self.assertEqual(argv[1], str(_core_paths.ruta_vieja("gate_cola")))


if __name__ == "__main__":
    unittest.main()
