"""MERGE-COLA-ANTICIPADA · cada PR se prueba una sola vez, contra main más las PRs que van delante.

Un test por cada criterio §1–4 del ticket, cada uno en rojo sobre main
(sin `mergear_cadena` no hay cadena que probar). Todo con dobles
(protocolo-tests M-49): ni git ni gh ni suites reales. Reales son
`fila_merge.armar_cadena` y `cierre.mergear_cadena`.
"""
import concurrent.futures
import contextlib
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from worktree import close as dw_cierre; from gate import merge_row as fila_merge  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.config as modulo_gestion  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HEADS = {1: "h1", 2: "h2", 3: "h3"}
VISTAS = {n: {"state": "OPEN", "headRefOid": h} for n, h in HEADS.items()}


def _pasos(*numeros):
    return [(n, HEADS[n], dict(VISTAS[n])) for n in numeros]


class CadenaDoble:
    """Fila falsa: `main` mutable, fusiones como texto, puerta y empuje observables."""

    def __init__(self, verdes=None, tope=4, avanza_fuera=0):
        self.main = "M0"
        self.verdes = dict(verdes) if verdes else {}
        self.avanza_fuera = avanza_fuera  # empujes que alzan MainAvanzo antes de dejar pasar
        self.log = []  # ("fusion"|"puerta"|"empujar"|"candado", ...)
        self.fusiones = []
        self.puertas = []
        self.empujes = []
        self.tope = tope

    def fusion(self, project, base, head, number, vista):
        self.log.append(("fusion", number))
        self.fusiones.append((base, head, number))
        return f"F{number}({base}+{head})"

    def puerta(self, fusion_sha, base, number):
        self.log.append(("puerta", number))
        self.puertas.append(fusion_sha)
        if not self.verdes.get(fusion_sha, True):
            raise ValueError(f"eco > juntas en {fusion_sha}")
        return None

    def empujar(self, project, fusion_sha, base):
        if self.avanza_fuera > 0:
            self.avanza_fuera -= 1
            self.main = "Mx"  # alguien empujó por fuera mientras se probaba
            raise fila_merge.MainAvanzo("origin/main avanzó")
        self.log.append(("empujar", fusion_sha))
        self.empujes.append((fusion_sha, base))
        self.main = fusion_sha

    @contextlib.contextmanager
    def candado(self, project):
        self.log.append(("candado-in",))
        try:
            yield
        finally:
            self.log.append(("candado-out",))

    def parches(self, test):
        p = [mock.patch.object(fila_merge, "fusion", side_effect=self.fusion),
             mock.patch.object(fila_merge, "traer_main", side_effect=lambda project: self.main),
             mock.patch.object(fila_merge, "empujar", side_effect=self.empujar),
             mock.patch.object(fila_merge, "candado", side_effect=self.candado),
             mock.patch.object(gate_cola, "concurrencia", return_value=self.tope)]
        for parche in p:
            parche.start()
            test.addCleanup(parche.stop)

    def correr(self, *numeros, **kw):
        return dw_cierre.mergear_cadena(
            "proyecto", _pasos(*numeros), ticket="T-1",
            _puerta=self.puerta,
            _vista=lambda project, number: {"headRefOid": HEADS[number]},
            **kw)


class CadenaTresVerdesTest(unittest.TestCase):
    """Criterio 1: tres PRs independientes → 3 suites, ninguna repetida, main = árbol de F_3."""

    def test_tres_pr_verdes_una_sola_suite_cada_una_y_main_es_f3(self):
        doble = CadenaDoble()
        doble.parches(self)
        empujados, rojos = doble.correr(1, 2, 3)
        self.assertEqual(rojos, {})
        self.assertEqual([n for n, _ in empujados], [1, 2, 3])
        self.assertEqual(sorted(doble.puertas), sorted(f for _, f in empujados))  # se probó lo que entró
        self.assertEqual(len(doble.puertas), 3)  # exactamente 3 suites, ninguna repetida
        self.assertEqual(len(set(doble.puertas)), 3)
        self.assertEqual(doble.main, empujados[-1][1])  # main es el árbol de F_3
        # Cada F_k desciende de F_{k-1}: la base de cada fusión es la anterior.
        self.assertEqual(doble.fusiones[0][0], "M0")
        self.assertEqual(doble.fusiones[1][0], "F1(M0+h1)")
        self.assertEqual(doble.fusiones[2][0], "F2(F1(M0+h1)+h2)")


class CadenaRojoEnMedioTest(unittest.TestCase):
    """Criterio 2: la PR del medio sale roja → solo se repite la última, sin ella."""

    def test_rojo_en_el_medio_repite_solo_la_ultima_y_atribuye_el_rojo(self):
        doble = CadenaDoble()
        doble.parches(self)
        # Toda F que incluya h2 sale roja; al rearmar sin la PR 2, F_3' sale verde.
        real = doble.puerta
        vistas = []

        def puerta(fusion_sha, base, number):
            vistas.append(fusion_sha)
            if "h2" in fusion_sha:
                raise ValueError(f"eco > juntas en {fusion_sha}")
            return real(fusion_sha, base, number)

        with mock.patch.object(doble, "puerta", side_effect=puerta):
            empujados, rojos = dw_cierre.mergear_cadena(
                "proyecto", _pasos(1, 2, 3), ticket="T-1",
                _puerta=doble.puerta,
                _vista=lambda project, number: {"headRefOid": HEADS[number]})
        self.assertEqual(list(rojos), [2])  # el rojo se le atribuye solo a la PR 2
        self.assertIn("juntas", rojos[2])
        self.assertEqual([n for n, _ in empujados], [1, 3])  # las otras dos entran
        self.assertEqual(len(vistas), 4)  # F_1, F_2, F_3 y solo se repite F_3'
        self.assertEqual(vistas.count("F1(M0+h1)"), 1)  # F_1 no se repite
        self.assertEqual(doble.main, empujados[-1][1])
        self.assertNotIn("h2", doble.main)  # main final ya no incluye la PR 2


class CadenaMainAvanzaFueraTest(unittest.TestCase):
    """Criterio 3: main avanza por fuera → la cadena se rearma desde la primera F."""

    def test_avance_externo_rearma_desde_la_primera_y_nada_roto_llega_a_main(self):
        doble = CadenaDoble(avanza_fuera=1)
        doble.parches(self)
        empujados, rojos = doble.correr(1, 2, 3)
        self.assertEqual(rojos, {})
        self.assertEqual([n for n, _ in empujados], [1, 2, 3])
        # La primera ronda (sobre M0) no empujó nada: el avance externo la invalidó.
        primeras = [f for b, h, n in doble.fusiones for f in [f"F{n}({b}+{h})"] if b == "M0" or "M0" in b]
        self.assertEqual(len(primeras), 3)
        # Todo lo empujado desciende de Mx, el main que avanzó por fuera.
        self.assertTrue(all("Mx" in f for _, f in empujados))
        self.assertEqual(doble.main, empujados[-1][1])
        # Nada roto llega a main: lo empujado es exactamente lo probado en verde.
        self.assertEqual(doble.empujes, [(f, b) for (f, b) in doble.empujes])
        for fusion_sha, _ in doble.empujes:
            self.assertIn(fusion_sha, doble.puertas)


class CadenaEstructuraTest(unittest.TestCase):
    """Criterio 4 (punto 6 + topes): sin reintento ni F dentro del candado, sin tope nuevo."""

    def test_sin_intentos_sin_segunda_fusion_y_sin_tope_nuevo(self):
        # Lo retirado en el punto 6 no existe: ni INTENTOS ni reintento por MainAvanzo.
        self.assertFalse(hasattr(fila_merge, "INTENTOS"))
        # Punto 1: la cadena reutiliza `fusion`, sin segunda implementación.
        doble = CadenaDoble()
        doble.parches(self)
        self.assertEqual(fila_merge.armar_cadena("proyecto", "M0", _pasos(1, 2, 3)),
                         ["F1(M0+h1)", "F2(F1(M0+h1)+h2)", "F3(F2(F1(M0+h1)+h2)+h3)"])
        # Punto 2: el tope de suites es `queue.concurrencia`, sin otro tope.
        with mock.patch.object(gate_cola, "concurrencia", return_value=2) as tope:
            doble.correr(1, 2, 3)
            self.assertTrue(tope.called)
        # Punto 6: el candado solo protege el empuje; fusión y suite van fuera.
        doble2 = CadenaDoble()
        doble2.parches(self)
        doble2.correr(1)
        log = doble2.log
        dentro = [i for i, e in enumerate(log) if e == ("candado-in",)]
        fuera = [i for i, e in enumerate(log) if e == ("candado-out",)]
        self.assertEqual(len(dentro), 1)
        for i, evento in enumerate(log):
            if evento[0] in ("fusion", "puerta"):
                self.assertFalse(any(a < i < b for a, b in zip(dentro, fuera)),
                                 f"{evento} dentro del candado")


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class ColaTresMergesTest(unittest.TestCase):
    """Integración: tres merges por la cola real, con las suites solapadas.

    Reales son la cola, `continuar_merge`, `close._ejecutar_merge` y
    `mergear_cadena`; dobles, el gate (mide cuántas suites corren a la vez) y
    el git (fusión, main y empuje). La F se publica en la fila antes de la
    suite, como en producción.
    """

    T = 0.05  # duración del gate doble; fracción de segundo (protocolo-tests)

    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="cola-tres-")
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\ngate = "doble"\n', encoding="utf-8")
        self.main, self.fusiones, self.suites, self.empujes = "M0", [], [], []
        self.activas, self.pico, self.anticipacion = 0, 0, []
        self.cerrojo, self.juntas = threading.Lock(), threading.Event()

        def fusion(project, base, head, number, vista):
            self.fusiones.append((base, head, number))
            return f"F{number}({base}+{head})"

        def puerta(project, fusion_sha, *, ticket=None, pr=None, gate_base=None, **kw):
            with self.cerrojo:
                self.activas += 1
                self.pico = max(self.pico, self.activas)
                if self.activas >= 2:
                    self.juntas.set()  # prueba determinista de que dos suites se solapan
            anterior = {1: None, 2: "G-1", 3: "G-2"}[pr]
            self.anticipacion.append(anterior is None or any(
                p["id"] == anterior and p.get("fusion")
                for p in gate_cola._leer(str(self.gestion))))
            if not self.juntas.wait(1.0):
                raise AssertionError("las suites no corrieron en paralelo")
            time.sleep(0.05)  # T literal: el detector de sleeps exige duración constante
            with self.cerrojo:
                self.activas -= 1
            self.suites.append(fusion_sha)

        def empujar(project, fusion_sha, base):
            self.empujes.append((fusion_sha, base))
            self.main = fusion_sha

        @contextlib.contextmanager
        def candado(project):
            yield

        def traer_main(project):
            return self.main

        def vista_pr(project, number):
            return {"state": "OPEN", "headRefOid": HEADS[number]}

        def mergear(root, request_id, pr, **kw):
            pedido = kw["_pedido"]
            return dw_cierre._ejecutar_merge(
                str(self.project), pr, pedido["sha"], ticket=f"T-{pr}",
                _pedido=pedido, vista=vista_pr(str(self.project), pr))

        parches = [
            mock.patch.object(gate_cola, "_despertar", lambda g: None),
            mock.patch.object(gate_cola, "_avisar", lambda *a, **k: None),
            mock.patch.object(gate_cola, "concurrencia", return_value=3),
            mock.patch.object(umbrales, "leer", return_value={"gate_tope_s": 0.2}),
            mock.patch.object(dw_cierre, "mergear", side_effect=mergear),
            mock.patch.object(dw_cierre, "_candados_borrados", return_value=None),
            mock.patch.object(dw_cierre, "_exigir_frontera", return_value=None),
            mock.patch.object(dw_cierre, "gate", side_effect=puerta),
            mock.patch.object(dw_cierre.pr_mergeada, "_vista_pr", side_effect=vista_pr),
            mock.patch.object(fila_merge, "fusion", side_effect=fusion),
            mock.patch.object(fila_merge, "traer_main", side_effect=traer_main),
            mock.patch.object(fila_merge, "empujar", side_effect=empujar),
            mock.patch.object(fila_merge, "candado", side_effect=candado),
            mock.patch.object(fila_merge, "confirmar", return_value=None),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_tres_pedidos_en_paralelo_con_tres_suites_y_cada_f_sobre_la_anterior(self):
        for n in (1, 2, 3):
            gate_cola.encolar(
                str(self.project), sha=HEADS[n], tipo="merge", pr=n, ticket=f"T-{n}",
                root=str(self.root), db_path="", head=HEADS[n], merge_auto=False,
                origen={"request_id": f"r{n}", "pr": n})
        pedidos = [gate_cola._reclamar(str(self.gestion)) for _ in range(3)]  # turno del drenador
        self.assertNotIn(None, pedidos, "sin F anticipada el drenador no reclama los tres pedidos")

        def correr(pedido):
            estado, detalle = gate_cola._ejecutar(pedido)
            gate_cola._terminar(str(self.gestion), pedido["id"], estado)  # turno del drenador
            return estado, detalle

        inicio = time.perf_counter()
        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
            resultados = list(pool.map(correr, pedidos))
        total = time.perf_counter() - inicio
        print(f"[paralelismo] T={self.T:.3f}s total={total:.3f}s pico={self.pico}")

        self.assertEqual([e for e, _ in resultados], ["ok"] * 3, [d for _, d in resultados])
        self.assertGreaterEqual(self.pico, 2)  # dos suites a la vez, no una detrás de otra
        self.assertTrue(all(self.anticipacion), self.anticipacion)  # F publicada antes de la suite
        self.assertEqual(len(self.suites), 3)  # exactamente 3 suites, ninguna repetida
        self.assertEqual(len(set(self.suites)), 3)
        esperadas = ["F1(M0+h1)", "F2(F1(M0+h1)+h2)", "F3(F2(F1(M0+h1)+h2)+h3)"]
        self.assertEqual(sorted(self.suites), sorted(esperadas))
        self.assertEqual([b for b, _, _ in self.fusiones], ["M0", esperadas[0], esperadas[1]])
        filas = {p["id"]: p for p in gate_cola._leer(str(self.gestion))}
        self.assertEqual([filas[p["id"]]["fusion"] for p in pedidos], esperadas)
        self.assertEqual([f for f, _ in self.empujes], esperadas)  # empuje en orden
        self.assertEqual(self.main, esperadas[-1])


class CadenaSolape(CadenaDoble):
    """Fusión que conflictúa solo contra las bases dadas (G-2295: la F de adelante)."""

    def __init__(self, *conflictivas):
        super().__init__()
        self.conflictivas = conflictivas

    def fusion(self, project, base, head, number, vista):
        self.log.append(("fusion", number))
        self.fusiones.append((base, head, number))
        if base in self.conflictivas:
            raise fila_merge.Conflicto(
                f"el PR #{number} atrasa origin/main con conflictos de texto: no se tocó main")
        return f"F{number}({base}+{head})"


class CadenaSolapeAdelanteTest(unittest.TestCase):
    """G-2295: solape con la F de adelante no rechaza; contra main sí se prueba."""

    def test_solape_con_adelante_sin_mergear_entra_con_la_prueba_sobre_main(self):
        adelante = "F1(M0+h1)"
        doble = CadenaSolape(adelante)
        doble.parches(self)
        # La de adelante cae en rojo: `turno_fila` devuelve su base (main).
        listo = lambda actual: "M0" if actual == adelante else None
        # Sobre la base sin fix el Conflicto se convierte en aserción (FAIL),
        # no en error de ejecución: un test que no corre no prueba nada.
        try:
            empujados, rojos = dw_cierre.mergear_cadena(
                "proyecto", _pasos(2), ticket="T-2", _puerta=doble.puerta,
                _vista=lambda project, number: {"headRefOid": HEADS[number]},
                _base=adelante, _listo=listo)
        except fila_merge.Conflicto as conflicto:
            self.fail(f"sin fix: el solape con la de adelante rechazó la PR: {conflicto}")
        self.assertEqual(rojos, {})
        self.assertEqual([n for n, _ in empujados], [2])
        self.assertEqual(empujados[0][1], "F2(M0+h2)")
        self.assertEqual(doble.empujes, [("F2(M0+h2)", "M0")])
        self.assertTrue(doble.puertas, "la PR se prueba antes de entrar")
        self.assertTrue(all("M0" in f and "h1" not in f for f in doble.puertas))
        self.assertEqual([b for b, _, _ in doble.fusiones], [adelante, "M0", "M0"])

    def test_conflicto_real_contra_main_sigue_rechazando_sin_suite(self):
        doble = CadenaSolape("M0")
        doble.parches(self)
        with self.assertRaisesRegex(fila_merge.Conflicto, "conflictos de texto"):
            dw_cierre.mergear_cadena(
                "proyecto", _pasos(2), ticket="T-2", _puerta=doble.puerta,
                _vista=lambda project, number: {"headRefOid": HEADS[number]}, _base="M0")
        self.assertEqual(doble.empujes, [])
        self.assertEqual(doble.puertas, [])


class TurnoAcotadoTest(unittest.TestCase):
    """La espera a la fila de adelante tiene tope de umbrales, no gira sin fin."""

    def test_fila_sin_cambio_en_el_plazo_se_trata_como_roja(self):
        with tempfile.TemporaryDirectory(prefix="turno-tope-") as gestion:
            gate_cola._escribir(gestion, [
                {"id": "G-1", "tipo": "merge", "estado": "corriendo", "base": "M0",
                 "encolado_ts": 1, "seq": 1},
                {"id": "G-2", "tipo": "merge", "estado": "corriendo", "encolado_ts": 2, "seq": 2},
            ])
            pedido = {"id": "G-2", "project": "proyecto"}
            with mock.patch.object(modulo_gestion, "raiz_gestion", return_value=gestion), \
                 mock.patch.object(umbrales, "leer", return_value={"gate_tope_s": 0.1}):
                self.assertEqual(dw_cierre.turno_fila(pedido), "M0")
                self.assertEqual(dw_cierre.turno_fila(pedido, "F1(M0+h1)"), "M0")

    def test_adelante_rojo_devuelve_main_no_su_base_ni_su_f(self):
        with tempfile.TemporaryDirectory(prefix="turno-rojo-") as gestion:
            gate_cola._escribir(gestion, [
                {"id": "G-1", "tipo": "merge", "estado": "rojo", "base": "M0",
                 "fusion": "F1(M0+h1)", "encolado_ts": 1, "seq": 1},
                {"id": "G-2", "tipo": "merge", "estado": "corriendo", "encolado_ts": 2, "seq": 2},
            ])
            pedido = {"id": "G-2", "project": "proyecto"}
            with mock.patch.object(modulo_gestion, "raiz_gestion", return_value=gestion):
                # Sin base propia: main actual (None), nunca la base de la fila roja.
                self.assertIsNone(dw_cierre.turno_fila(pedido))
                self.assertEqual(dw_cierre.turno_fila(pedido, "F1(M0+h1)"), "M0")

    def test_adelante_rojo_con_base_muerta_no_se_hereda(self):
        """Caso real 2026-11-30 (G-2296/G-2300): la fila roja de adelante tenía de
        base la F de otra PR roja; heredarla rechazó #909 por conflictos con #898."""
        with tempfile.TemporaryDirectory(prefix="turno-muerta-") as gestion:
            gate_cola._escribir(gestion, [
                {"id": "G-1", "tipo": "merge", "estado": "rojo", "base": "F0(M0+h0)",
                 "fusion": "F1(F0+h1)", "encolado_ts": 1, "seq": 1},
                {"id": "G-2", "tipo": "merge", "estado": "corriendo", "encolado_ts": 2, "seq": 2},
            ])
            pedido = {"id": "G-2", "project": "proyecto"}
            with mock.patch.object(modulo_gestion, "raiz_gestion", return_value=gestion):
                self.assertIsNone(dw_cierre.turno_fila(pedido))


if __name__ == "__main__":
    unittest.main()
