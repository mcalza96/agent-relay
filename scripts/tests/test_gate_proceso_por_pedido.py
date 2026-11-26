#!/usr/bin/env python3
"""GATE-PROCESO-POR-PEDIDO: cada gate corre en su propio proceso.

Candados: drenaje continuo (sin lote que retenga el aviso), subprocess por
pedido, `dueno`/turno con el pid del hijo, aviso al PM del interrumpido final,
`inicio` al tomar el turno y disparo del drenaje al encolar. Sin suite real
ajena: las suites se doblan en el lanzador o en un hijo de prueba.
"""
import ast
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

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

import gate_cola  # noqa: E402
import inbox  # noqa: E402
import umbrales  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _correr_hijo_falso(script: Path, pedido_id: str) -> None:
    subprocess.run([sys.executable, str(script), pedido_id], check=True)


def _dormir() -> None:
    time.sleep(0.05)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gest = str(base / "gestion")
        os.makedirs(os.path.join(self.gest, "inbox"))
        self.project = str(base / "app")
        os.makedirs(self.project)
        Path(self.project, ".scrum.toml").write_text(
            f'gestion = "{self.gest}"\n', encoding="utf-8")
        self._turnos = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(base / "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        self._despertar_real = gate_cola._despertar
        self._despierta = mock.patch.object(
            gate_cola, "_despertar", side_effect=lambda g: None)
        self._despierta_mock = self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def encolo(self, sha, **carga):
        return gate_cola.encolar(self.project, sha=sha, tipo="entrega",
                                 etapa="entrega", **carga)


class ProcesoPorPedidoTest(Base):
    def test_estructura_sin_hilos_de_suite_ni_bucle_de_lote(self):
        fuente = Path(gate_cola.__file__).read_text(encoding="utf-8")
        arbol = ast.parse(fuente)
        funciones = {n.name: n for n in arbol.body if isinstance(n, ast.FunctionDef)}
        with_suite = {nombre for nombre, nodo in funciones.items()
                      if any(isinstance(n, ast.Call) and isinstance(n.func, ast.Name)
                             and n.func.id == "_ejecutar" for n in ast.walk(nodo))}
        self.assertTrue(with_suite <= {"_ejecutar_hijo", "_ejecutar_medido"})
        self.assertNotIn("_correr", funciones)
        self.assertNotIn("_reclamar_lote", funciones)
        self.assertNotIn("_ejecutar_con_turno", funciones)
        self.assertNotIn("_RECURSOS", fuente)
        self.assertNotIn("zip(lote, resultados)", fuente)
        self.assertIn("subprocess.Popen", fuente)

    @lento('dos hijos de Python reales: mide cpu_ms por proceso, no por hilo')
    @integracion
    def test_cada_hijo_tiene_su_salida_y_su_cpu_ms(self):
        """Rojo sin el fix: dos pedidos en paralelo compartían `cpu_ms`."""
        hijo = Path(self.tmp.name) / "hijo.py"
        hijo.write_text(f'''\
import sys
sys.path.insert(0, {str(SCRIPTS)!r})
import gestion
from dw import origen
origen._origen_registrado = lambda *a, **k: (True, "")
gestion.raiz_gestion = lambda p: {self.gest!r}
import gate_cola

def falso(pedido):
    import subprocess
    subprocess.run([sys.executable, "-c",
                    "s=0\\nfor i in range(" + str(pedido["n"]) + "): s+=i*i\\n"],
                   check=True)
    origen._registrar_gate(pedido["project"], {{
        "inicio": "2026-11-26T03:00:00-03:00", "proyecto": "app",
        "sha": pedido["sha"], "resultado": "ok", "duracion_s": 1,
        "salida": pedido["salida"]}})
    return "ok", ""

gate_cola._ejecutar = falso
gate_cola.main(["ejecutar", {self.gest!r}, sys.argv[1]])
''', encoding="utf-8")

        def lanzar(g, pedido):
            _correr_hijo_falso(hijo, pedido["id"])
            return "ok", ""

        self.encolo("a" * 40, n=1000, salida="salida-A")
        self.encolo("b" * 40, n=900000, salida="salida-B")
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=2), \
                mock.patch.object(gate_cola, "_correr_hijo", side_effect=lanzar):
            hechos = gate_cola.avanzar(self.gest)
        self.assertEqual([e for _, e in hechos], ["ok", "ok"],
                         (hechos, gate_cola._leer(self.gest)))
        filas = [json.loads(l) for l in
                 Path(self.gest, ".sesiones", "gates.jsonl").read_text(
                     encoding="utf-8").splitlines() if l.strip()]
        self.assertEqual(sorted(f["salida"] for f in filas),
                         ["salida-A", "salida-B"])
        cpus = sorted(f["cpu_ms"] for f in filas)
        self.assertGreater(cpus[1], cpus[0] * 3, filas)


class DrenajeContinuoTest(Base):
    def test_aviso_del_corto_y_su_cupo_antes_de_que_terminale_el_largo(self):
        corto = self.encolo("c" * 40, root="/r", quien="PM-x")
        largo = self.encolo("d" * 40, root="/r", quien="PM-x")
        avisos, fin = {}, {}
        dentro_corto = threading.Event()
        dentro_largo = threading.Event()
        dentro_tercero = threading.Event()
        liberar_largo = threading.Event()

        def falso(g, pedido):
            if pedido["id"] == corto["id"]:
                dentro_corto.set()
            elif pedido["id"] == largo["id"]:
                dentro_largo.set()
                liberar_largo.wait(5)
                fin[largo["id"]] = time.monotonic()
            else:
                dentro_tercero.set()
            return "ok", ""

        def avisar(root, pedido, estado, sha, causa=""):
            avisos[pedido["id"]] = time.monotonic()
            return None

        def encolar_tercero():
            self.assertTrue(dentro_corto.wait(5))
            self.encolo("e" * 40, root="/r", quien="PM-x")

        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=2), \
                mock.patch.object(gate_cola, "_correr_hijo", side_effect=falso), \
                mock.patch.object(gate_cola, "_avisar", side_effect=avisar):
            hilo = threading.Thread(target=lambda: gate_cola.drenar([self.gest]))
            hilo.start()
            try:
                self.assertTrue(dentro_largo.wait(5))
                encolar_tercero()
                self.assertTrue(dentro_tercero.wait(5))
                self.assertIn(corto["id"], avisos)
                self.assertNotIn(largo["id"], fin)
                self.assertLess(avisos[corto["id"]], fin.get(largo["id"], time.monotonic() + 1))
            finally:
                liberar_largo.set()
                hilo.join(timeout=5)
        self.assertFalse(hilo.is_alive())
        self.assertIn(corto["id"], avisos)


class EncolarDespiertaTest(Base):
    def test_encolar_llama_al_drenador_desacoplado(self):
        self.encolo("f" * 40)
        self._despierta_mock.assert_called_once_with(self.gest)

    def test_drenador_vivo_no_arranca_segundo(self):
        llamado = []
        with gate_cola._drenador(self.gest) as dueno:
            self.assertIsNotNone(dueno)
            with mock.patch.object(gate_cola, "avanzar",
                                   side_effect=lambda g: llamado.append(g)):
                self._despertar_real(self.gest)
        self.assertEqual(llamado, [])

    def test_despertar_arranca_avanzar_en_un_hilo(self):
        listo = threading.Event()
        with mock.patch.object(gate_cola, "avanzar",
                               side_effect=lambda g: listo.set()):
            self._despertar_real(self.gest)
        self.assertTrue(listo.wait(2), "no se lanzó `avanzar` desacoplado")


class HuerfanoFinalTest(Base):
    def test_ultimo_reintento_muerto_avisa_al_pm_con_id_y_causa(self):
        pedido = self.encolo("2" * 40, quien="PM-x", root="/r")
        with gate_cola._bloqueo(self.gest):
            filas = gate_cola._leer(self.gest)
            filas[0].update(estado="corriendo", dueno=99999999,
                            reencolado=True, reintentos=1,
                            motivo="worker muerto a mitad de corrida")
            gate_cola._escribir(self.gest, filas)
        with mock.patch("pid_vivo.pid_vivo", return_value=False), \
                mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            hechos = gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(hechos, [(pedido["id"], "interrumpido")])
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[aviso] gate {pedido['id']} interrumpido", texto)
        self.assertIn("worker muerto a mitad de corrida", texto)
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)


class InicioAlTomarTurnoTest(Base):
    def test_inicio_es_posterior_a_la_toma_del_turno(self):
        pedido = self.encolo("3" * 40)
        with gate_cola._bloqueo(self.gest):
            filas = gate_cola._leer(self.gest)
            filas[0].update(estado="corriendo", dueno=os.getpid(),
                            encolado_ts=time.time() - 7)
            gate_cola._escribir(self.gest, filas)
        tomado, visto = [], []

        @contextlib.contextmanager
        def falso_turno():
            _dormir()
            tomado.append(time.time())
            yield 0.0

        def mira(pedido):
            fila = next(p for p in gate_cola._leer(self.gest)
                        if p["id"] == pedido["id"])
            visto.append(fila)
            return "ok", ""

        with mock.patch.object(gate_cola, "con_turno", falso_turno), \
                mock.patch.object(gate_cola, "_ejecutar", side_effect=mira):
            gate_cola._ejecutar_hijo(self.gest, pedido["id"])
        self.assertEqual(len(visto), 1)
        self.assertGreaterEqual(visto[0]["inicio_ts"], tomado[0])
        self.assertGreaterEqual(visto[0]["espera_s"], 6.9)
        self.assertTrue(visto[0]["inicio"])


if __name__ == "__main__":
    unittest.main()
