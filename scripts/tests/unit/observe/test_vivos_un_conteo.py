"""VIVOS-UN-CONTEO: un numero para el cupo, PULSO y el lanzador.

Enmienda 1 de ESTADO-UNA-LECTURA: `wake_nucleo.vivos_en` es el unico conteo de
devs vivos; se borran `lanzables._activos` y `lanzar._active_counts`. Un pedido
en cola (`.json` sin reclamar) NO cuenta: solo reservan los `.json.claim`.
Candado estatico: fuera del nucleo nadie combina `launch_records` con
`*.json.claim` para contar. Candado funcional: con 2 devs vivos, 1 `.claim` y
3 `.json` en cola, PULSO y el lanzador reportan el mismo numero (3).
Tests unitarios: dobles del puerto y de `puede_lanzar`, sin processes reales.
"""
import ast
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = Path(HERE).resolve().parents[1]
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import launcher.launch as lanzar  # noqa: E402
import observe.pulse as pulso  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

AHORA = datetime.datetime(2026, 11, 26, 12, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


class UnConteoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(self.qdir)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.vivas = {"ses-0", "ses-1"}
        self.puerto = mock.Mock()
        self.puerto.activas.side_effect = (
            lambda _root, entradas: [e for e in entradas
                                     if e.get("session") in self.vivas])
        parche = mock.patch.object(lanzar, "_puerto", return_value=self.puerto)
        parche.start()
        self.addCleanup(parche.stop)
        for i in range(2):  # 2 devs vivos
            self._log({"id": f"p{i}", "session": f"ses-{i}", "ticket": f"T-{i}",
                       "pm": "PM-a", "status": "launching", "harness": "falso"})
        self._claim("reserva", "PM-a")
        for i in range(3):  # 3 pedidos en cola, sin reclamar: NO son vivos
            self._json(f"q{i}", "PM-a")

    def _log(self, entry):
        with open(os.path.join(self.qdir, "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")

    def _claim(self, pid, pm):
        with open(os.path.join(self.qdir, pid + ".json.claim"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": "T-" + pid, "pm": pm}, f)

    def _json(self, pid, pm):
        with open(os.path.join(self.qdir, pid + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": "T-" + pid, "pm": pm}, f)

    def test_nucleo_cuenta_tres_y_la_cola_no_cuenta(self):
        total, activos = wake_nucleo.vivos_en(self.root)
        self.assertEqual(total, 3)
        self.assertEqual({e["id"] for e in activos}, {"p0", "p1", "reserva"})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pulso_y_lanzador_reportan_el_mismo_numero(self):
        total, _ = wake_nucleo.vivos_en(self.root)
        devs_pulso = pulso.foto(self.gestion, ahora=AHORA)["ahora"]["carga"]["devs"]
        self.assertEqual(devs_pulso, total)

        reconciliar = mock.patch.object(lanzar, "_reconcile_claims",
                                        return_value=None, create=True)
        puede = mock.patch.object(wake_nucleo, "puede_lanzar",
                                  return_value=(False, "sin cupo"))
        reconciliar.start()
        self.addCleanup(reconciliar.stop)
        puede_mock = puede.start()
        self.addCleanup(puede.stop)
        self.assertIsNone(lanzar.try_launch_one(self.root))
        self.assertEqual(puede_mock.call_args.kwargs["vivos_local"], total)


class EstructuraTest(unittest.TestCase):
    def _cuerpo(self, nodo, lineas):
        return "\n".join(lineas[nodo.lineno - 1:nodo.end_lineno])

    def test_fuera_del_nucleo_naide_combina_log_y_claims_para_contar(self):
        # `inbox.lanzar` mira claims y log para deduplicar un TICKET, no para
        # contar devs: no es el conteo del cupo y queda fuera de este candado.
        for nombre in (script("lanzables"), script("lanzar"), script("pulso"), script("carga"),
                       script("barrido")):
            texto = (RAIZ / "scripts" / nombre).read_text(encoding="utf-8")
            lineas = texto.splitlines()
            for nodo in ast.walk(ast.parse(texto)):
                if not isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                cuerpo = self._cuerpo(nodo, lineas)
                self.assertFalse(
                    "launch_records(" in cuerpo and "*.json.claim" in cuerpo,
                    f"{nombre}:{nodo.name} cuenta combinando log y claims")

    def test_las_dos_copias_del_conteo_ya_no_existen(self):
        for nombre, funcion in ((script("lanzables"), "_activos"),
                                (script("lanzar"), "_active_counts")):
            arbol = ast.parse((RAIZ / "scripts" / nombre).read_text(encoding="utf-8"))
            definidas = {n.name for n in ast.walk(arbol)
                         if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
            self.assertNotIn(funcion, definidas, f"{nombre}:{funcion} sigue vivo")

    def test_el_nucleo_es_el_unico_lugar_que_combina_ambas_fuentes(self):
        # CORTE-CAPAS-BOARD: el candado sigue al predicado a core.records (M-5731).
        fuentes = (script("wake_nucleo"), RAIZ / "scripts" / "core" / "records.py")
        combinan = set()
        for ruta in fuentes:
            texto = ruta.read_text(encoding="utf-8")
            lineas = texto.splitlines()
            for nodo in ast.walk(ast.parse(texto)):
                if not isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                cuerpo = self._cuerpo(nodo, lineas)
                if "launch_records(" in cuerpo and "*.json.claim" in cuerpo:
                    combinan.add(nodo.name)
        self.assertEqual(combinan, {"vivos_en"})


if __name__ == "__main__":
    unittest.main()
