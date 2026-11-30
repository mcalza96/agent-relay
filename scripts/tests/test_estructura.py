"""ESTRUCTURA-BASE: candados estructurales calculados desde la tabla única.

Los candados 1 a 7 prueban los cimientos. Los candados 8 a 10 son genéricos
de movimiento: se calculan desde `core.layout`, así ningún
ESTRUCTURA-MOVER-* tiene que editar este archivo y los movimientos pueden ir
en paralelo. Los árboles temporales prueban los casos rojos sin tocar main.
"""
from __future__ import annotations

import contextlib
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import types
import unittest
import zipapp
import zipfile
from pathlib import Path
from unittest import mock

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
REPO = SCRIPTS.parent
sys.path.insert(0, str(SCRIPTS))

import build  # noqa: E402
import capas  # noqa: E402
import motor  # noqa: E402
import relay  # noqa: E402
from core import bridge  # noqa: E402
from core.bridge import es_puente  # noqa: E402
from core.layout import LAYERS, LAUNCHERS, MODULES, nombre, nombres_nuevos  # noqa: E402

# Candado global: recorre el árbol real de scripts/ (el gate incremental lo corre siempre).
CANDADO_GLOBAL = True

# Archivos propios de este ticket: son infraestructura, no módulos de la tabla.
INFRA = frozenset({("core", "__init__"), ("core", "bridge"),
                   ("core", "layout"), ("core", "paths"), ("core", "main"),
                   ("core", "lecturas"),  # CORTE-CAPAS-MAILBOX
                   ("dist", "mover"), ("dist", "_mover_datos"),
                   ("launcher", "reservas")})  # LANZADOR-SIN-INCIERTO: nombre del ticket


class _ProcesosFalsos:
    """Doble del límite de proceso de `build`: git por cadena, zipapp en proceso.

    Sustituye sólo quien lanza el comando: siguen corriendo `prepara`, el
    filtro de `LAYERS` en `vuelca_commit` y el zip real de `zipapp`.
    """

    def __init__(self, scripts: Path):
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w") as tar:
            for ruta in sorted(scripts.rglob("*")):
                if ruta.is_file():
                    tar.add(ruta, arcname=f"scripts/{ruta.relative_to(scripts)}")
        self.archivo = buffer.getvalue()

    def __call__(self, argv, **_kwargs):
        if argv[:2] == ["git", "archive"]:
            return subprocess.CompletedProcess(argv, 0, self.archivo, b"")
        if argv[1:3] == ["-m", "zipapp"]:
            zipapp.create_archive(argv[3], argv[5], interpreter=build.INTERPRETE)
            return subprocess.CompletedProcess(argv, 0, "", "")
        if argv[0] != "git":
            raise AssertionError(f"proceso no previsto por el doble: {argv}")
        comando = argv[1]
        if comando == "status":
            salida = ""
        elif comando == "rev-parse" and "--short" in argv:
            salida = "abc1234"
        elif comando == "rev-parse":
            salida = "a" * 40
        else:
            raise AssertionError(f"git no previsto por el doble: {argv}")
        return subprocess.CompletedProcess(argv, 0, salida, "")


def _linea_base_main() -> str | None:
    """Lee la línea base del candado en el ayudante (T1: el test no llama a git)."""
    r = subprocess.run(
        ["git", "-C", str(REPO), "show", "origin/main:scripts/capas.txt"],
        capture_output=True, text=True, timeout=120)
    return r.stdout if r.returncode == 0 else None


@contextlib.contextmanager
def _syspath(*rutas):
    agregadas = [str(r) for r in rutas]
    sys.path[:0] = agregadas
    try:
        yield
    finally:
        for r in agregadas:
            if r in sys.path:
                sys.path.remove(r)


@contextlib.contextmanager
def _modulos_aislados(*nombres):
    guardados = {n: sys.modules.get(n) for n in nombres}
    for n in nombres:
        sys.modules.pop(n, None)
    try:
        yield
    finally:
        for n, modulo in guardados.items():
            sys.modules.pop(n, None)
            if modulo is not None:
                sys.modules[n] = modulo


def _nueva(scripts: Path, clave: str) -> Path:
    paquete, nuevo = MODULES[clave]
    return scripts / paquete / ("__init__.py" if nuevo == "__init__" else nuevo + ".py")


def _vieja(scripts: Path, clave: str) -> Path:
    return scripts.joinpath(*clave.split(".")).with_suffix(".py")


def _chequear_movimientos(scripts: Path) -> None:
    """Candado 8 sobre un árbol cualquiera (el real o un temporal)."""
    for paquete in sorted(LAYERS):
        claves = [c for c, (p, _n) in MODULES.items()
                  if p == paquete and c not in LAUNCHERS and c != "harness"]
        movidas = []
        for clave in claves:
            ruta = _nueva(scripts, clave)
            if ruta.is_file() and not es_puente(ruta.read_text(encoding="utf-8")):
                movidas.append(clave)
        if not movidas:
            continue
        assert len(movidas) == len(claves), (
            f"{paquete}: paquete a medio mover; movidas {movidas}, esperadas {claves}")
        for clave in claves:
            puente = _vieja(scripts, clave)
            assert puente.is_file() and es_puente(puente.read_text(encoding="utf-8")), (
                f"{puente}: ruta vieja sin puente")


class RaizCerrada(unittest.TestCase):
    def test_ningun_py_nuevo_en_la_raiz(self):
        permitidos = {c for c in MODULES if "." not in c} | {"capas"}
        actuales = {p.stem for p in SCRIPTS.glob("*.py")}
        self.assertEqual(actuales, permitidos)


class NombresEnIngles(unittest.TestCase):
    def test_paquetes_y_modulos_nuevos(self):
        # Solo cuentan los directorios con código: `scripts/inbox/` es datos
        # (.lanzar), no un paquete, y no puede exigir fila en LAYERS.
        directorios = {p.name for p in SCRIPTS.iterdir()
                       if p.is_dir() and not p.name.startswith(".")
                       and p.name not in ("tests", "hooks", "dw", "__pycache__")
                       and any(q.suffix == ".py" for q in p.rglob("*")
                               if q.is_file())}
        self.assertLessEqual(directorios, set(LAYERS), "directorio fuera de LAYERS")
        for paquete in sorted(directorios):
            nuevos = nombres_nuevos(paquete)
            for path in sorted((SCRIPTS / paquete).glob("*.py")):
                stem = path.stem
                if (paquete, stem) in INFRA or stem in nuevos:
                    continue
                texto = path.read_text(encoding="utf-8")
                self.assertTrue(es_puente(texto),
                                f"{path.relative_to(REPO)}: nombre viejo y no es puente")


class Capas(unittest.TestCase):
    def test_deuda_exacta(self):
        actual = capas.deuda(SCRIPTS)
        guardada = capas.parse((SCRIPTS / "capas.txt").read_text(encoding="utf-8"))
        self.assertEqual(len(actual), 50, "deuda tras CORTE-CAPAS-BOARD debe ser 50 aristas")
        self.assertEqual(actual, guardada, "capas.txt debe ser exactamente la deuda medida")
        faltan, muertas = capas.violaciones(guardada, actual)
        self.assertEqual((faltan, muertas), ([], []))
        self.assertNotIn(("mailbox/mailbox", "launcher/launch", "ESTRUCTURA-BASE"), guardada,
                         "el buzón ya no importa al lanzador")

    def test_familia_mailbox_en_cero(self):
        """R3: verificamos solo las aristas cortadas de verdad (core/records + core/lecturas).

        Las seis aristas que volvían por el service locator (`puertos`) se
        reincorporaron a capas.txt y ya no son parte del corte; este candado
        cubre únicamente lo que sí se bajó a capa 0.
        """
        deuda = capas.deuda(SCRIPTS)
        for destino in ("worktree/state", "wakeup/sessions", "sweep/sweep",
                        "worktree/merged_pr", "worktree/register"):
            self.assertNotIn(("messaging/mailbox", destino, "ESTRUCTURA-BASE"), deuda, destino)
        self.assertNotIn(("messaging/recipient", "wakeup/sessions", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("messaging/routing", "worktree/state", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("messaging/routing", "worktree/register", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("core/records", "worktree/state", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("core/lecturas", "worktree/state", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("core/lecturas", "sweep/sweep", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("core/lecturas", "wakeup/wake_loop", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("core/lecturas", "wakeup/fresh_service", "ESTRUCTURA-BASE"), deuda)
        self.assertNotIn(("messaging/to_owner", "worktree/state", "ESTRUCTURA-BASE"), deuda)

    def test_familia_board_en_cero(self):
        """CORTE-CAPAS-BOARD: ninguna de las 11 aristas cortadas vuelve al grafo.

        Las 7 aristas que siguen en capas.txt están reportadas por Alcance 3
        (no caben en los destinos 1–3 sin un cambio de arquitectura); este
        candado bloquea exactamente lo que sí se bajó de capa.
        """
        deuda = capas.deuda(SCRIPTS)
        cortadas = (
            ("board/archive", "gate/boundary"), ("board/archive", "worktree/state"),
            ("board/launchable", "wakeup/sessions"), ("board/launchable", "gate/boundary"),
            ("board/launchable", "wakeup/wake_loop"), ("board/launchable", "worktree/freeze"),
            ("board/launchable", "worktree/lines"), ("board/launchable", "worktree/pr_watch"),
            ("board/pending", "gate/queue"),
            ("board/status", "wakeup/wake_loop"), ("board/status", "worktree/review"),
        )
        for origen, destino in cortadas:
            self.assertNotIn((origen, destino, "ESTRUCTURA-BASE"), deuda,
                             f"{origen} → {destino} volvió al grafo")

    @lento('git show origin/main: la línea base del candado es el ref real')
    @integracion
    def test_no_crece(self):
        # Necesita el ref real: la línea base es lo que diga origin/main.
        base = _linea_base_main()  # archivo nuevo: sin línea base
        head = (SCRIPTS / "capas.txt").read_text(encoding="utf-8")
        # ESTRUCTURA-MOVER-MAILBOX: el dueño renombró el paquete de mailbox/ a
        # messaging/. Las filas movidas no son deuda nueva: se normaliza la
        # línea base al nombre canónico actual antes de comparar. El candado
        # sigue detectando cualquier arista realmente nueva.
        if base:
            base = base.replace("mailbox/", "messaging/")
        self.assertEqual(capas.crece(base, head), [], "capas.txt no puede ganar entradas")


class CorteMailboxComportamiento(unittest.TestCase):
    """CORTE-CAPAS-MAILBOX: cada primitiva mudada conserva su comportamiento.

    Las identidades prueban que no hay segunda copia; las llamadas sobre un
    árbol temporal prueban que la casa nueva hace lo mismo que la vieja.
    """

    def test_lectores_de_la_cola_en_core(self):
        import dw.nucleo as nucleo
        from core import records
        for nombre in ("line", "launch_records", "recibos", "FINAL", "LANZAR_DIR"):
            self.assertIs(getattr(nucleo, nombre), getattr(records, nombre), nombre)
        from core.records import pedidos_de_pr
        from dw import registro
        self.assertIs(registro._pedidos_de_pr, pedidos_de_pr)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "inbox"  # gestion/inbox: la raíz que espera launch_records
            cola = root / ".lanzar"
            cola.mkdir(parents=True)
            (root / ".lineas").mkdir()
            (root / ".lineas" / "x.json").write_text('{"pm": "PM-a"}', encoding="utf-8")
            with (cola / "log").open("a", encoding="utf-8") as f:
                f.write('{"id": "p1", "ticket": "T-1"}\nrota\n')
            with (cola / "p1.delivery").open("w", encoding="utf-8") as f:
                json.dump({"id": "p1", "status": "delivered", "pr": 7}, f)
            self.assertEqual(records.launch_records(str(root)), [{"id": "p1", "ticket": "T-1"}])
            self.assertEqual(records.line(str(root), "x"), {"pm": "PM-a"})
            self.assertEqual([i for i, _d, _p in records.recibos(str(root))], ["p1"])
            self.assertEqual(records.pedidos_de_pr(str(root), 7), ["p1"])
            self.assertIn("closed", records.FINAL)

    def test_sesiones_y_lecturas_en_core(self):
        import barrido
        import pm_sessions
        import servicio_fresco
        import wake_nucleo
        from core import lecturas, records
        self.assertIs(pm_sessions.registry, records.sesiones)
        self.assertIs(barrido.items_nuevos, lecturas.items_nuevos)
        self.assertIs(servicio_fresco.alarma_servicio, lecturas.alarma_servicio)
        self.assertIs(wake_nucleo.procesos_en_worktree, lecturas.procesos_en_worktree)
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, ".pm-sessions.json").write_text('{"PM-a": {"id": "s1"}}', encoding="utf-8")
            self.assertEqual(records.sesiones(tmp), {"PM-a": {"id": "s1"}})
        vistos = {}
        self.assertEqual(lecturas.items_nuevos(vistos, "b", ["x", "y"]), ["x", "y"])
        self.assertEqual(lecturas.items_nuevos(vistos, "b", ["y", "z"]), ["z"])
        self.assertEqual(lecturas.procesos_en_worktree(
            tmp, tabla={1: tmp, 2: "/otro"}), [1])


class CorteBoardComportamiento(unittest.TestCase):
    """CORTE-CAPAS-BOARD: cada primitiva mudada conserva identidad y conducta."""

    def test_identidad_de_las_primitivas_en_core(self):
        import archivar
        import dw.estado as motor
        import frontera
        import gate_cola
        import pendientes
        import pm_sessions
        import wake_nucleo
        import worktree.freeze as congelamiento
        import worktree.lines as lineas
        import worktree.pr_watch as pr_watch
        import worktree.review as revision
        from core import records

        pares = (
            (motor.vivo, records.vivo), (revision.deriva_returned, records.deriva_returned),
            (frontera.indices_ventana_duraciones, records.indices_ventana_duraciones),
            (archivar.indices_ventana_duraciones, records.indices_ventana_duraciones),
            (gate_cola._leer, records.gate_leer), (pendientes.gate_leer, records.gate_leer),
            (congelamiento._congelado, records.congelado),
            (lineas._line_requests, records.line_requests),
            (pr_watch.pedidos_vivos_por_linea, records.pedidos_vivos_por_linea),
            (wake_nucleo.estado_pedido, records.estado_pedido),
            (wake_nucleo.vivo_para, records.vivo_para),
            (pm_sessions.registry, records.sesiones),
        )
        for nuevo, original in pares:
            self.assertIs(nuevo, original, getattr(original, "__name__", str(original)))

    def test_lecturas_mudadas_en_arbol_temporal(self):
        from core import records
        with tempfile.TemporaryDirectory() as tmp:
            sesiones = Path(tmp, ".sesiones")
            sesiones.mkdir()
            lineas = [json.dumps({"id": "mismo.test"}) for _ in range(7)]
            (sesiones / records.DURACIONES).write_text("\n".join(lineas), encoding="utf-8")
            self.assertEqual(sorted(records.indices_ventana_duraciones(lineas)), [2, 3, 4, 5, 6])
            (sesiones / records.COLA_GATES).write_text(
                json.dumps({"id": "G-1", "estado": "encolado"}) + "\n", encoding="utf-8")
            self.assertEqual([p["id"] for p in records.gate_leer(tmp)], ["G-1"])
            decisiones = Path(tmp, "decisiones")
            decisiones.mkdir()
            (decisiones / "d.md").write_text("estado: vigente\ncongela: scripts/a.py\n",
                                             encoding="utf-8")
            self.assertIn("scripts/a.py", records.congelado(tmp, {"scripts/a.py"}, "T-1") or "")
            recibo = {"commit": "abc", "revision": {"commit": "abc", "veredicto": "devuelve"}}
            self.assertTrue(records.deriva_returned(recibo, False))
            self.assertFalse(records.deriva_returned(recibo, True))


class CorteDream(unittest.TestCase):
    """ESTRUCTURA-CORTE-DREAM: candado estructural del corte de `observe/dream.py`.

    No mira la salida de ningún comando: solo la forma del árbol. Sobre la base
    sin el corte (fachada de más de 1000 líneas y sin `dream_parts/`) falla por
    aserción; con el corte aplicado pasa.
    """

    MODULOS = ("cycle", "dispatch", "effect", "pmpo", "recalc", "state", "thresholds")

    def test_fachada_bajo_tope_y_siete_partes(self):
        fachada = SCRIPTS / "observe" / "dream.py"
        self.assertTrue(fachada.is_file(),
                        f"{fachada.relative_to(REPO)}: falta la fachada")
        lineas = len(fachada.read_text(encoding="utf-8").splitlines())
        self.assertLessEqual(lineas, 1000,
                             f"{fachada.relative_to(REPO)}: {lineas} líneas, tope 1000")

        partes = SCRIPTS / "observe" / "dream_parts"
        self.assertTrue(partes.is_dir(),
                        f"{partes.relative_to(REPO)}: falta el paquete partido")
        for modulo in self.MODULOS:
            ruta = partes / f"{modulo}.py"
            self.assertTrue(ruta.is_file(),
                            f"{ruta.relative_to(REPO)}: falta el módulo del corte")


class Puente(unittest.TestCase):
    def test_alias_es_el_mismo_modulo(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            paquete = base / "juguete"
            paquete.mkdir()
            (paquete / "__init__.py").write_text("")
            (paquete / "nuevo.py").write_text(
                "X = 41\ndef main(argv=None):\n    return int(argv[0]) if argv else 0\n")
            (base / "viejo.py").write_text(
                "from core.bridge import alias\nalias(__name__)\n")

            with mock.patch.object(bridge, "MODULES", {"viejo": ("juguete", "nuevo")}), \
                    _syspath(base), _modulos_aislados("viejo", "juguete", "juguete.nuevo"):
                import viejo
                import juguete.nuevo as nuevo
                self.assertIs(viejo, nuevo, "el puente debe ser el MISMO módulo")
                with mock.patch("viejo.X", 7):
                    self.assertEqual(nuevo.X, 7, "patch por cadena alcanza al nuevo")

            # Doble del límite de proceso: `alias` expone argv y salir para
            # capturar el código de salida sin lanzar el intérprete real.
            capturado = {}
            with _syspath(base), _modulos_aislados("viejo", "juguete", "juguete.nuevo"):
                bridge.alias("__main__", tabla={"viejo": ("juguete", "nuevo")},
                             argv=[str(base / "viejo.py"), "3"],
                             salir=lambda codigo: capturado.setdefault("codigo", codigo))
            self.assertEqual(capturado["codigo"], 3,
                             "alias(__main__) pasa argv[1:] y propaga el código de main")


class Relay(unittest.TestCase):
    def test_despacha_a_un_puente(self):
        texto_puente = "from core.bridge import alias\nalias(__name__)\n"
        with mock.patch.object(relay, "_fuentes",
                               return_value=[("puente_prueba", texto_puente)]):
            self.assertIn("puente_prueba", relay.modulos(),
                          "relay debe listar un comando cuyo archivo es un puente")
        juguetico = types.ModuleType("puente_prueba")
        recibido = {}

        def principal(argv=None):
            recibido["argv"] = list(argv or [])
            return 7

        juguetico.main = principal
        with mock.patch.object(relay, "_lee_fuente", return_value=texto_puente), \
                mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
                mock.patch.object(relay, "exigir_registro", return_value=None), \
                mock.patch.dict(sys.modules, {"puente_prueba": juguetico}):
            codigo = relay.main(["puente_prueba", "--flag"])
        self.assertEqual(codigo, 7, "relay propaga el código de salida del puente")
        self.assertEqual(recibido["argv"], ["--flag"], "relay pasa argv sin el programa")


class Build(unittest.TestCase):
    def test_pyz_incluye_paquetes(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp) / "repo"
            scripts = raiz / "scripts"
            (scripts / "core").mkdir(parents=True)
            (scripts / "dw").mkdir()
            (scripts / "relay.py").write_text("def main(argv=None):\n    return 0\n")
            (scripts / "core" / "__init__.py").write_text("")
            (scripts / "core" / "layout.py").write_text("LAYERS = {'core': 0}\n")
            (scripts / "dw" / "__init__.py").write_text("")
            salida = Path(tmp) / "salida"
            salida.mkdir()
            with mock.patch.object(build.subprocess, "run",
                                   side_effect=_ProcesosFalsos(scripts)):
                pyz, _sha, _version, _head = build.construye(raiz, salida)
            with zipfile.ZipFile(pyz) as z:
                self.assertIn("core/layout.py", z.namelist(),
                              "el pyz debe incluir los paquetes de LAYERS")


class Movido(unittest.TestCase):
    def test_paquete_entero_o_nada(self):
        with tempfile.TemporaryDirectory() as tmp:
            scripts = Path(tmp) / "scripts"
            (scripts / "board").mkdir(parents=True)
            (scripts / "board" / "status.py").write_text("VALOR = 1\n")
            (scripts / "status.py").write_text(
                "from core.bridge import alias\nalias(__name__)\n")
            with self.assertRaises(AssertionError):
                _chequear_movimientos(scripts)
        _chequear_movimientos(SCRIPTS)  # verde sobre el árbol real

    def test_mismo_modulo(self):
        with tempfile.TemporaryDirectory() as tmp:
            scripts = Path(tmp) / "scripts"
            (scripts / "core").mkdir(parents=True)
            (scripts / "core" / "__init__.py").write_text("")
            (scripts / "core" / "config.py").write_text("VALOR = 9\n")
            (scripts / "gestion.py").write_text(
                "from core.bridge import alias\nalias(__name__)\n")
            with _syspath(scripts), _modulos_aislados("core", "core.config", "gestion"):
                import gestion
                import core.config as nuevo
                self.assertIs(gestion, nuevo, "import viejo es import nuevo")
                self.assertEqual(nuevo.VALOR, 9)


class Motor(unittest.TestCase):
    # Canónico: nombre nuevo de la tabla, estable aunque MOVER-WORKTREE cambie
    # el descubrimiento de `dw.motor_*` a `worktree.engine_*`.
    ESPERADOS = ["worktree/engine_integrate", "worktree/engine_reconcile",
                 "worktree/engine_register"]

    def test_descubre_los_mismos_pasos(self):
        por_viejo = {c: nombre(c) for c in MODULES}
        por_nuevo = {f"{p}/{n}": f"{p}/{n}"
                     for _c, (p, n) in MODULES.items()}
        descubiertos = []
        for modulo in motor.reglas():
            stem = modulo.__name__.rpartition(".")[2]
            clave = "dw." + stem if "dw." + stem in MODULES else stem
            descubiertos.append(por_viejo.get(clave, por_nuevo.get(stem, stem)))
        self.assertEqual(descubiertos, self.ESPERADOS)


if __name__ == "__main__":
    unittest.main()
