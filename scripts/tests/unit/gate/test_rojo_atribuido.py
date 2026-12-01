"""ROJO-ATRIBUIDO · un rojo de merge dice si es de main o de la PR.

Cinco criterios, sin suite ni subprocesos: el runner de atribución, el ruteo y
el libro de fallos de main se doblan en el chokepoint real. Nunca se mergea.
"""
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]
ROOT = SCRIPTS.parent

import gate.boundary as frontera  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones; from gate import runner as dw_gate; from worktree import state as nucleo  # noqa: E402

HEAD = "f" * 40
MAIN = "a" * 40
PR = 890
DETALLE = ("gate rechazado (1); se conserva el worktree; "
           "tests fallidos: mod.XTest > test_roto")
TEST = "mod.XTest.test_roto"


class AtribucionBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = str(Path(self.tmp.name) / "inbox")
        Path(self.root).mkdir()
        self.avisos, self.esperas = [], []
        dobles = (
            (ruteo, "enviar", self._enviar),
            (ruteo, "_leer_hechos", lambda root: []),
            (ruteo, "_escribir_hechos", lambda root, cambio: None),
            (gate_cola, "linea_estado", lambda root, pedido: "gate rojo"),
            (gate_cola, "poner_en_espera",
             lambda gest, pid, sha, tests: self.esperas.append((pid, sha, tests))),
            (nucleo, "git", lambda project, *args: MAIN),
        )
        for objetivo, nombre, doble in dobles:
            parche = mock.patch.object(objetivo, nombre, doble)
            parche.start()
            self.addCleanup(parche.stop)

    def _enviar(self, root, clase, remitente, texto, **kw):
        self.avisos.append((clase, texto, kw))
        return "M-1"

    def pedido(self):
        return {"project": "/p", "pr": PR, "head": HEAD, "quien": "PM-x",
                "id": "G-7", "ticket": "T-1", "detalle": DETALLE}

    def alarma(self, veredicto, razon=""):
        with mock.patch.object(dw_gate, "atribuir_rojo",
                               return_value=(veredicto, razon)) as corrida:
            texto = aprobaciones.alarma_merge_rojo(
                self.root, self.pedido(), "rojo", DETALLE)
        return texto, corrida

    def clases(self):
        return [clase for clase, _texto, _kw in self.avisos]


class AtribuirTest(AtribucionBase):
    # Criterio 1
    def test_main_rojo_avisa_al_po_sin_pm_y_deja_la_fila_en_espera(self):
        texto, corrida = self.alarma("main-rojo", "mod.XTest > test_roto")
        self.assertIn("main rojo", texto)
        self.assertIn(f"main {MAIN[:12]} ya falla esos tests", texto)
        self.assertNotIn("último merge", texto)
        self.assertIn("estado", self.clases())
        self.assertNotIn("tecnico", self.clases())
        self.assertNotIn("resultado", self.clases())
        self.assertEqual(self.esperas, [("G-7", MAIN, [TEST])])
        self.assertLessEqual(len(corrida.call_args.args[2]), 3)
        self.assertEqual(corrida.call_args.args[1], MAIN)

    # Criterio 2
    def test_rojo_de_la_pr_avisa_al_pm_con_la_frase_del_ticket(self):
        texto, _corrida = self.alarma("pr-rojo")
        self.assertIn("falla solo con tu PR", texto)
        self.assertIn("tecnico", self.clases())
        pm = [t for clase, t, _kw in self.avisos if clase == "tecnico"]
        self.assertTrue(all("falla solo con tu PR" in t for t in pm))
        self.assertEqual(self.esperas, [])

    # Criterio 3
    def test_runner_que_falla_deja_el_aviso_de_hoy_y_no_concluyente(self):
        texto, _corrida = self.alarma("no-concluyente", "tope del runner")
        self.assertIn(f"merge del PR #{PR}", texto)
        self.assertIn("atribución: no concluyente", texto)
        self.assertIn("tecnico", self.clases())
        self.assertEqual(self.esperas, [])


class EsperaTest(AtribucionBase):
    def _fila(self, sha=MAIN, fallos=()):
        gest = str(Path(self.tmp.name) / "gestion")
        Path(gest, ".sesiones").mkdir(parents=True, exist_ok=True)
        fila = {**self.pedido(), "tipo": "merge", "sha": HEAD, "estado": "espera",
                "espera_main_sha": sha, "espera_tests": [TEST]}
        parches = (
            mock.patch.object(gate_cola.nucleo, "git", return_value=MAIN),
            mock.patch.object(gate_cola.evidencia, "fallos_de_main",
                              return_value=list(fallos)),
            mock.patch.object(gate_cola, "_despertar", lambda g: None),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        def escribir(pedidos):
            pedidos.append(fila)
            return [fila["id"]]
        gate_cola.actualizar(gest, escribir)  # API pública: sin _bloqueo/_escribir en el test
        return gest

    # Criterio 4: mismo sha de main
    def test_mismo_sha_de_main_no_reencola(self):
        gest = self._fila(MAIN)
        self.assertEqual(aprobaciones.reencolar_espera(gest), [])
        self.assertEqual(gate_cola._leer(gest)[0]["estado"], "espera")

    # Criterio 4: main avanza con el gate de esos tests en verde
    def test_main_avanza_y_pasa_reencola_la_fila(self):
        gest = self._fila(MAIN)
        with mock.patch.object(gate_cola.nucleo, "git", return_value="b" * 40):
            self.assertEqual(aprobaciones.reencolar_espera(gest), ["G-7"])
        fila = gate_cola._leer(gest)[0]
        self.assertEqual(fila["estado"], "encolado")
        self.assertNotIn("espera_main_sha", fila)
        self.assertNotIn("espera_tests", fila)

    # Criterio 4: main avanza pero sigue rojo en ese test
    def test_main_avanza_sin_arreglar_el_test_no_reencola(self):
        gest = self._fila(MAIN, fallos=[TEST])
        with mock.patch.object(gate_cola.nucleo, "git", return_value="b" * 40):
            self.assertEqual(aprobaciones.reencolar_espera(gest), [])
        self.assertEqual(gate_cola._leer(gest)[0]["estado"], "espera")

    # Devolución M-2478 punto 3: sin gate de main, reencola una sola vez por sha
    def test_main_cambia_sin_gate_reencola_una_sola_vez_por_sha(self):
        gest = self._fila(MAIN)  # sin fallos: no hay gate de main para el sha nuevo
        with mock.patch.object(gate_cola.nucleo, "git", return_value="c" * 40):
            self.assertEqual(aprobaciones.reencolar_espera(gest), ["G-7"])
            self.assertEqual(aprobaciones.reencolar_espera(gest), [])
        filas = gate_cola._leer(gest)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["estado"], "encolado")


class FronteraTest(unittest.TestCase):
    # Criterio 5: ningún archivo del ticket pasa su tope R5
    def test_archivos_del_ticket_caben_en_su_tope(self):
        texto = (SCRIPTS / "frontera.txt").read_text(encoding="utf-8")
        topes = {ruta: int(detalle) for regla, ruta, detalle in frontera.parse_deuda(texto)
                 if regla == "R5"}
        for rel in ("scripts/worktree/approvals.py", "scripts/gate/runner.py",
                    "scripts/gate/queue.py"):
            lineas = frontera.lineas_de(ROOT, rel)
            self.assertLessEqual(lineas, topes.get(rel, frontera.TOPE_NUCLEO),
                                 f"{rel}: {lineas} líneas de código")


if __name__ == "__main__":
    unittest.main()
