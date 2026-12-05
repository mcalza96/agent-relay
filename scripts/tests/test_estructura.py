"""ESTRUCTURA-BASE: candados estructurales calculados desde la tabla única.

Los candados 1 a 7 prueban los cimientos. Los candados 8 a 10 son genéricos
de movimiento: se calculan desde `core.layout`, así ningún
ESTRUCTURA-MOVER-* tiene que editar este archivo y los movimientos pueden ir
en paralelo. Los árboles temporales prueban los casos rojos sin tocar main.
"""
from __future__ import annotations

import ast
import contextlib
import io
import json
import os
import plistlib
import re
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
import indice_arbol  # noqa: E402 — SUITE-RAPIDA-A: índice único del árbol real

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
REPO = SCRIPTS.parent
sys.path.insert(0, str(SCRIPTS))

import dist.build as build  # noqa: E402
import capas  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import worktree.engine as motor  # noqa: E402
import cli.relay as relay  # noqa: E402
from core import bridge  # noqa: E402
from core import turn  # noqa: E402 -- CORTE-CAPAS-ENTRADAS: descubrimiento mudado
from core.bridge import es_puente  # noqa: E402
from core.layout import ENTRADAS, LAYERS, LAUNCHERS, MODULES, nombre, nombres_nuevos  # noqa: E402

# Candado global: recorre el árbol real de scripts/ (el gate incremental lo corre siempre).
CANDADO_GLOBAL = True

# Archivos propios de este ticket: son infraestructura, no módulos de la tabla.
INFRA = frozenset({("core", "__init__"), ("core", "bridge"),
                   ("core", "layout"), ("core", "paths"), ("core", "main"),
                   ("core", "lecturas"),  # CORTE-CAPAS-MAILBOX
                   ("core", "reposo"),  # RELOJ-SIN-REPOSO: reloj común de capa 0
                   ("core", "recibos_indice"),  # RECIBOS-SIN-BARRIDO-CUADRATICO R2
                   ("core", "worktree_marker"), ("core", "adapters_dir"),  # CORTE-CAPAS-CORE
                   ("messaging", "unregistered"),  # CORTE-CAPAS-CORE
                   ("messaging", "reposo_macos"),  # RELOJ-SIN-REPOSO R3: adaptador, fuera del núcleo
                   ("gate", "comando_rojo"),  # CORTE-CAPAS-CORE R3: fuera del núcleo
                   ("gate", "queue_exec"),  # RUST-42 (M-6513): recibe `ejecutar`/`_avisar` de queue.py, movidos sin cambios
                   # ESTRUCTURA-CORTE-INBOX: particiones de messaging/mailbox.py
                   ("messaging", "store"), ("messaging", "identity"),
                   ("messaging", "launch_queue"), ("messaging", "watch"),
                   ("messaging", "opportunities"),
                   ("launcher", "reservas"),  # LANZADOR-SIN-INCIERTO: nombre del ticket
                   ("messaging", "resuelto"),  # AVISO-OBSOLETO-SE-CIERRA: módulo nuevo
                    ("messaging", "in_progress"),  # AVISOS-SOLO-CON-ACCION: módulo nuevo
                    ("messaging", "vigil_alarms"),  # VIGIA-MECANICO: módulo nuevo (inglés)
                    ("core", "hash_tree"),  # VIGIA-MECANICO R3 (M-2366): hash único (inglés)
                    ("sweep", "bug_hunt"),  # CAZA-BUGS-MUSE: módulo nuevo (inglés)
                   ("observe", "metricas"),  # METRICAS-SINCERAS: módulo propio del ticket
                   ("sweep", "lineas_vivas"),  # RELOJ-SIN-REPOSO R7: línea viva y clave estable
                    ("board", "brake_state"),  # REGISTRO-FRENO-CON-SALIDA: veredicto único del freno
                    ("worktree", "branch_guard"),  # WORKTREE-RAMA-AJENA: guarda nueva (M-2124)
                    ("worktree", "prune_orphans"),  # WORKTREE-RAMA-AJENA: mantención (M-2124)
                   ("worktree", "prefirma"),  # PREFIRMA-MECANICA: módulo nuevo
                   ("worktree", "early_rules"),  # REGLAS-EN-ENTREGAR: módulo nuevo (inglés)
                   ("core", "turn"), ("core", "installation"),
                   ("core", "rust_puente"),  # RUST-00: puente temporal Python↔Rust; se retira al cerrar la migración (PLAN §6.0)
                   ("core", "sweep_primitives"),  # CORTE-CAPAS-FONDO R3: primitivas sin estado
                   ("core", "session_archive"),  # R3: archivero de capa 0
                   # ESTRUCTURA-ENTRADA-UNICA: los tres módulos que quedaban en
                   # `dw/` se mueven a su paquete con nombre inglés, pero NO
                   # entran en la tabla: `core.records` y `board.launchable`
                   # los llaman de forma perezosa y declararlos crearía dos
                   # aristas nuevas en capas.txt (la deuda solo puede bajar).
                   ("worktree", "state_store"), ("worktree", "evidence"),
                   ("gate", "merge_row"),
                   ("gate", "drain"),  # RUST-42 R3: `despertar` vuelve a su puerta (asegurar solo en proyectos+drain)
                   ("gate", "warm_worktree")})  # GATE-TIBIO R2 (M-2803): renombre de gate/tibio.py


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
    """Línea base del candado: capas.txt en el merge-base de HEAD con origin/main.

    El merge prueba el árbol fusionado: una rama atrasada que no agrega aristas
    no hereda los cortes que entraron en main después de bifurcar. Sin
    merge-base (sin origin/main o repo superficial) se conserva el
    comportamiento anterior: leer la punta de origin/main.
    """
    mb = subprocess.run(
        ["git", "-C", str(REPO), "merge-base", "HEAD", "origin/main"],
        capture_output=True, text=True, timeout=120)
    sha = mb.stdout.strip() if mb.returncode == 0 else ""
    ref = f"{sha}:scripts/capas.txt" if sha else "origin/main:scripts/capas.txt"
    r = subprocess.run(
        ["git", "-C", str(REPO), "show", ref],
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


def _estado_clave(scripts: Path, clave: str) -> str:
    """Estado del par en un árbol: `b` (puente), `r` (retirado), `a` o `?`."""
    vieja, nueva = _vieja(scripts, clave), _nueva(scripts, clave)
    vieja_es_puente = vieja.is_file() and es_puente(
        vieja.read_text(encoding="utf-8"))
    nueva_es_codigo = nueva.is_file() and not es_puente(
        nueva.read_text(encoding="utf-8"))
    if vieja_es_puente and nueva_es_codigo:
        return "b"
    if not vieja.exists() and nueva_es_codigo:
        return "r"
    if vieja.is_file() and not vieja_es_puente and not nueva.exists():
        return "a"
    return "?"


def _retirados(scripts: Path) -> set[str]:
    return {clave for clave in MODULES if _estado_clave(scripts, clave) == "r"}


def _chequear_retiro(scripts: Path) -> None:
    """Un paquete está entero en `b` o entero en `r`; nunca a medio retirar."""
    fijas = set(LAUNCHERS) | set(ENTRADAS)
    for paquete in sorted(LAYERS):
        if paquete == "harness":
            continue
        claves = [c for c, (p, _n) in MODULES.items()
                  if p == paquete and c not in fijas]
        estados = {_estado_clave(scripts, c) for c in claves
                   if _vieja(scripts, c).exists() or _nueva(scripts, c).exists()}
        if not estados:
            continue
        assert estados <= {"b"} or estados <= {"r"}, (
            f"{paquete}: paquete a medio retirar; estados {sorted(estados)}")


def _importadores_de_retirados(raiz: Path, retirados: set[str]) -> list[str]:
    """Nombres retirados que aún se importan, se parchan por cadena o se cargan."""
    vivos = set(LAUNCHERS) | set(ENTRADAS)
    entradas = {f"{n}.py" for n in LAUNCHERS + ENTRADAS}
    parches = {"mock.patch", "patch.object", "patch",
               "unittest.mock.patch", "unittest.mock.patch.object"}
    dinamicos = {"importlib.import_module", "__import__"}
    vistos = []
    # SUITE-RAPIDA-A: sobre el árbol real se consulta el índice único
    # (mismos archivos, mismo orden y mismo tratamiento de errores que el
    # rglob directo); los temporales se siguen recorriendo directos.
    if Path(raiz) == REPO:
        candidatas = list(indice_arbol.rutas_py())
        base_adapters = raiz / "adapters"
        if base_adapters.is_dir():
            candidatas += sorted(base_adapters.rglob("*.py"))
    else:
        candidatas = []
        for base in (raiz / "scripts", raiz / "adapters"):
            if not base.is_dir():
                continue
            candidatas += sorted(base.rglob("*.py"))
    for ruta in candidatas:
        if "__pycache__" in ruta.parts or ruta.name in entradas:
            continue
        try:
            arbol = indice_arbol.arbol_de(ruta) if Path(raiz) == REPO \
                else ast.parse(ruta.read_text(encoding="utf-8"))
        except (OSError, SyntaxError, ValueError):
            continue
        for nodo in ast.walk(arbol):
                if isinstance(nodo, ast.Import):
                    for alias in nodo.names:
                        # `install` sigue siendo nombre vivo (relay install):
                        # cambió de ruta, no de identidad.
                        if alias.name in retirados and alias.name not in vivos:
                            vistos.append(
                                f"{ruta.relative_to(raiz)}:{nodo.lineno} {alias.name}")
                elif isinstance(nodo, ast.ImportFrom) and nodo.level == 0 \
                        and nodo.module:
                    if nodo.module in retirados and nodo.module not in vivos:
                        vistos.append(
                            f"{ruta.relative_to(raiz)}:{nodo.lineno} {nodo.module}")
                    elif nodo.module == "dw":
                        for alias in nodo.names:
                            if "dw." + alias.name in retirados \
                                    and alias.name not in vivos:
                                vistos.append(
                                    f"{ruta.relative_to(raiz)}:{nodo.lineno} dw.{alias.name}")
                elif isinstance(nodo, ast.Call) and nodo.args:
                    partes = []
                    funcion = nodo.func
                    while isinstance(funcion, ast.Attribute):
                        partes.append(funcion.attr)
                        funcion = funcion.value
                    if isinstance(funcion, ast.Name):
                        partes.append(funcion.id)
                    nombre = ".".join(reversed(partes))
                    arg = nodo.args[0]
                    if not (isinstance(arg, ast.Constant) and isinstance(arg.value, str)):
                        continue
                    valor = arg.value
                    if nombre in parches or nombre.endswith(".patch.object"):
                        if valor.split(".")[0] in vivos:
                            continue
                        for clave in retirados:
                            if valor == clave or (valor.startswith(clave + ".")
                                                  and not valor.startswith(clave + ".py")):
                                vistos.append(
                                    f"{ruta.relative_to(raiz)}:{nodo.lineno} {valor[:50]}")
                                break
                    elif nombre in dinamicos and valor in retirados:
                        vistos.append(
                            f"{ruta.relative_to(raiz)}:{nodo.lineno} {valor}")
    return vistos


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
            if clave == "relay":
                assert puente.is_file() and es_puente(puente.read_text(encoding="utf-8")), (
                    f"{puente}: entrada fija sin puente")
            else:
                # Un paquete retirado no deja puente: basta con que la ruta
                # vieja sea un puente O que ya no exista.
                es_puente_viejo = puente.is_file() and es_puente(
                    puente.read_text(encoding="utf-8"))
                assert not puente.exists() or es_puente_viejo, (
                    f"{puente}: ruta vieja sin puente ni retiro")


class RaizCerrada(unittest.TestCase):
    def test_ningun_py_nuevo_en_la_raiz(self):
        # Tras el retiro pueden faltar claves (paquetes retirados), pero nunca
        # aparecer un nombre nuevo; las entradas fijas siguen siendo raíz.
        permitidos = {c for c in MODULES if "." not in c} | {"capas"}
        actuales = {p.stem for p in SCRIPTS.glob("*.py")}
        self.assertLessEqual(actuales, permitidos)
        # ESTRUCTURA-ENTRADA-UNICA: solo `relay.py` vive en la raíz. Los otros
        # nombres vivos son subcomandos o stubs de proyectos ajenos.
        self.assertLessEqual({"relay"}, actuales)


class NombresEnIngles(unittest.TestCase):
    def test_paquetes_y_modulos_nuevos(self):
        # Solo cuentan los directorios con código: `scripts/inbox/` es datos
        # (.lanzar), no un paquete, y no puede exigir fila en LAYERS.
        # SUITE-RAPIDA-A: el listado sale del índice único (mismo conjunto
        # que iterdir + rglob directos sobre el árbol real).
        rutas = indice_arbol.rutas_py()
        top_con_py = {p.relative_to(SCRIPTS).parts[0] for p in rutas
                      if len(p.relative_to(SCRIPTS).parts) > 1}
        directorios = {p.name for p in SCRIPTS.iterdir()
                       if p.is_dir() and not p.name.startswith(".")
                       and p.name not in ("tests", "hooks", "dw", "__pycache__")
                       and p.name in top_con_py}
        self.assertLessEqual(directorios, set(LAYERS), "directorio fuera de LAYERS")
        por_paquete = {}
        for p in rutas:
            partes = p.relative_to(SCRIPTS).parts
            if len(partes) == 2 and p.suffix == ".py":
                por_paquete.setdefault(partes[0], []).append(p)
        for paquete in sorted(directorios):
            nuevos = nombres_nuevos(paquete)
            for path in sorted(por_paquete.get(paquete, [])):
                stem = path.stem
                if (paquete, stem) in INFRA or stem in nuevos:
                    continue
                texto = indice_arbol.texto_de(path)
                self.assertTrue(es_puente(texto),
                                f"{path.relative_to(REPO)}: nombre viejo y no es puente")


class Capas(unittest.TestCase):
    def test_deuda_exacta(self):
        actual = indice_arbol.deuda_capas()
        guardada = capas.parse((SCRIPTS / "capas.txt").read_text(encoding="utf-8"))
        self.assertEqual(len(actual), 20, "deuda tras RUST-25 debe ser 20 aristas")
        self.assertEqual(actual, guardada, "capas.txt debe ser exactamente la deuda medida")
        faltan, muertas = capas.violaciones(guardada, actual)
        self.assertEqual((faltan, muertas), ([], []))
        self.assertNotIn(("mailbox/mailbox", "launcher/launch", "ESTRUCTURA-BASE"), guardada,
                         "el buzón ya no importa al lanzador")

    def test_deuda_normaliza_nombre_viejo_y_nuevo(self):
        # B2: el codemod escribe `<paquete>.<nuevo>`; la arista sigue siendo la
        # misma, así que se compara siempre en clave canónica de `MODULES`.
        formas = (
            "import observe.pulse as pulso",
            "from observe.pulse import X",
            "from observe import pulse as p",
            "import pulso",
        )
        for forma in formas:
            with self.subTest(forma=forma), tempfile.TemporaryDirectory() as tmp:
                scripts = Path(tmp) / "scripts"
                (scripts / "core").mkdir(parents=True)
                (scripts / "core" / "config.py").write_text(
                    forma + "\n", encoding="utf-8")
                self.assertIn(("gestion", "pulso"), capas.aristas(scripts), forma)
        # `from paquete import modulo` sin alias nombra un símbolo del paquete,
        # no un módulo importado: sigue sin contar como arista.
        with tempfile.TemporaryDirectory() as tmp:
            scripts = Path(tmp) / "scripts"
            (scripts / "core").mkdir(parents=True)
            (scripts / "core" / "config.py").write_text(
                "from observe import pulse\n", encoding="utf-8")
            self.assertNotIn(("gestion", "pulso"), capas.aristas(scripts))

    def test_familia_fondo_en_cero(self):
        """CORTE-CAPAS-FONDO R3 (M-2281): 3 aristas cortadas de verdad; 8 en capas.txt.

        R2 las había invertido con un registro por import en `core.consumer`:
        si el módulo alto no se importaba, invocar devolvía `None` en silencio.
        R3 quita ese hueco: las acciones se llaman directamente y su arista se
        declara en `capas.txt`. Solo bajan a capa 0 el dato sin estado.
        """
        deuda = indice_arbol.deuda_capas()
        quedan = {
            ("wakeup/wake", "observe/role_status", "ESTRUCTURA-BASE"),
            ("worktree/close", "sweep/skill_sync", "ESTRUCTURA-BASE"),
            ("gate/queue", "sweep/sweep", "ESTRUCTURA-BASE"),
            ("gate/queue", "sweep/skill_sync", "ESTRUCTURA-BASE"),
            ("harness/__init__", "wakeup/sessions", "ESTRUCTURA-BASE"),
            ("harness/__init__", "wakeup/wake_loop", "ESTRUCTURA-BASE"),
            ("wakeup/wake_loop", "sweep/sweep", "ESTRUCTURA-BASE"),
            ("wakeup/wake_loop", "sweep/watch", "ESTRUCTURA-BASE"),
        }
        self.assertEqual(quedan <= deuda, True, "las 8 aristas declaradas deben estar en capas.txt")
        cortadas = (
            ("launcher/dev_drainer", "sweep/watch"),
            ("worktree/register", "sweep/sweep"),
            ("wakeup/wake_loop", "sweep/session_archive"),
        )
        for origen, destino in cortadas:
            self.assertNotIn((origen, destino, "ESTRUCTURA-BASE"), deuda,
                             f"{origen} → {destino} volvió al grafo")
        self.assertEqual(len(cortadas), 3)

    def test_fondo_sin_imports_por_cadena(self):
        """M-2272: ningún archivo del corte resuelve módulos por string.

        R3 quitó además el registro por import: no hay `modulo`/`obtener`/
        `invocar`, ni `import_module("literal")`, ni eventos globales.
        """
        import ast
        archivos = ("core/consumer.py", "core/sweep_primitives.py", "core/session_archive.py",
                    "gate/queue.py", "harness.py", "launcher/dev_drainer.py",
                    "wakeup/wake.py", "wakeup/wake_loop.py",
                    "worktree/close.py", "worktree/register.py")
        for relativo in archivos:
            arbol = ast.parse((SCRIPTS / relativo).read_text(encoding="utf-8"))
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.Call):
                    continue
                func = nodo.func
                llamado = func.attr if isinstance(func, ast.Attribute) else (
                    func.id if isinstance(func, ast.Name) else "")
                self.assertNotIn(llamado, ("modulo", "obtener", "invocar"), relativo)
                if llamado in ("import_module", "__import__") and nodo.args:
                    self.assertNotIsInstance(nodo.args[0], ast.Constant, relativo)

    def test_familia_entradas_en_cero(self):
        """CORTE-CAPAS-ENTRADAS: ninguna arista viva de esta familia vuelve al grafo.

        Las 20 de la evidencia del ticket llegan 18 a esta base: las dos de
        `core/projects` ya las cortó CORTE-CAPAS-CORE (14d0d8fb). `costo_fondo`
        → `cli/wake` era el wake.py del adapter, ahora cargado por nombre
        variable (no es la entrada fija de la capa 4).
        """
        deuda = indice_arbol.deuda_capas()
        cortadas = (
            ("launcher/background_cost", "cli/wake"),
            ("wakeup/wake", "cli/relay"),
            ("worktree/close", "dist/install"),
            ("worktree/delivery", "dist/install"),
            ("worktree/lines", "cli/relay"),
            ("worktree/engine_register", "cli/relay"),
            ("worktree/state", "dist/install"),
            ("board/focus", "cli/relay"),
            ("gate/queue", "dist/install"),
            ("board/launchable", "cli/relay"),
            ("launcher/launch", "cli/dev_worktree"),
            ("launcher/launch", "cli/relay"),
            ("worktree/engine", "cli/relay"),
            ("worktree/pr_watch", "cli/relay"),
            ("sweep/skill_sync", "dist/install"),
            ("sweep/skill_sync", "cli/relay"),
            ("sweep/stale_worktrees", "cli/dev_worktree"),
        )
        for origen, destino in cortadas:
            self.assertNotIn((origen, destino, "ESTRUCTURA-BASE"), deuda,
                             f"{origen} → {destino} volvió al grafo")
        for _origen, destino, _ticket in deuda:
            self.assertNotIn(destino, ("cli/relay", "cli/dev_worktree", "cli/wake",
                                       "dist/install"), destino)

    def test_familia_mailbox_en_cero(self):
        """R3: verificamos solo las aristas cortadas de verdad (core/records + core/lecturas).

        Las seis aristas que volvían por el service locator (`puertos`) se
        reincorporaron a capas.txt y ya no son parte del corte; este candado
        cubre únicamente lo que sí se bajó a capa 0.
        """
        deuda = indice_arbol.deuda_capas()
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
        """CORTE-CAPAS-BOARD R5: ninguna de las 10 aristas cortadas vuelve al grafo.

        Las 8 aristas que siguen en capas.txt están reportadas por Alcance 3
        (no caben en los destinos 1–3 sin un cambio de arquitectura); este
        candado bloquea exactamente lo que sí se bajó de capa.
        """
        deuda = indice_arbol.deuda_capas()
        cortadas = (
            ("board/archive", "worktree/state"),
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


class CorteFondoComportamiento(unittest.TestCase):
    """CORTE-CAPAS-FONDO R3: las primitivas mudadas son UNA sola definición.

    No hay copia: las casas viejas reexportan el objeto de
    `core.sweep_primitives` y el archivero bajó a `core.session_archive`.
    No hay eventos globales ni registro por import (M-2281).
    """

    def test_primitivas_bajas_son_el_mismo_objeto(self):
        import core.session_archive as archivo_sesiones
        import sweep.sweep as barrido
        import sweep.watch as vigilar
        from core import session_archive
        from core import sweep_primitives as fondo

        self.assertIs(vigilar._iso_a_ms, fondo.iso_a_ms)
        self.assertIs(vigilar.CANDIDATAS_REAP, fondo.CANDIDATAS_REAP)
        self.assertIs(barrido.CANDIDATAS_REAP, fondo.CANDIDATAS_REAP)
        self.assertIs(barrido.linea_aviso_pr, fondo.linea_aviso_pr)
        self.assertIs(archivo_sesiones, session_archive)

    def test_conducta_de_las_primitivas_mudadas(self):
        import sweep.skill_sync as skill_al_dia
        from core import sweep_primitives as fondo

        self.assertEqual(fondo.iso_a_ms("2026-01-01T00:00:00Z"), 1767225600000)
        self.assertIsNone(fondo.iso_a_ms(None))
        self.assertIsNone(fondo.iso_a_ms("no-es-fecha"))
        self.assertEqual(fondo.ruta_vigia("/g"), "/g/.sesiones/vigia.jsonl")
        self.assertEqual(skill_al_dia.huerfano, fondo.huerfano)
        self.assertEqual(set(fondo.huerfano({"inicio_ts": 0})),
                         {"detectado_por", "wt_en_disco"})

    def test_consumidor_sin_registro_por_import(self):
        """M-2281: sin huecos que devuelvan None cuando el alto no se importó."""
        from core import consumer as consumidor

        for nombre in ("modulo", "obtener", "invocar", "_evento",
                       "registrar_linea_salud", "linea_salud",
                       "registrar_sincronizar_skill", "sincronizar_skill",
                       "registrar_instantanea_skill", "instantanea_skill",
                       "registrar_muestrear", "muestrear",
                       "registrar_avisar_reap_lento", "avisar_reap_lento",
                       "registrar_avisar_terminados", "avisar_terminados",
                       "registrar_registro_sesiones", "registro_sesiones",
                       "registrar_guardar_sesiones", "guardar_sesiones",
                       "registrar_sesion_de", "sesion_de",
                       "registrar_candado_sesiones", "candado_sesiones"):
            self.assertFalse(hasattr(consumidor, nombre), nombre)
        # La conducta de `estado.linea_salud` se prueba en su propio módulo:
        # aquí solo se verifica que el registro por import desapareció.


class CorteMailboxComportamiento(unittest.TestCase):
    """CORTE-CAPAS-MAILBOX: cada primitiva mudada conserva su comportamiento.

    Las identidades prueban que no hay segunda copia; las llamadas sobre un
    árbol temporal prueban que la casa nueva hace lo mismo que la vieja.
    """

    def test_lectores_de_la_cola_en_core(self):
        from worktree import state as nucleo
        from core import records
        for nombre in ("line", "launch_records", "recibos", "FINAL", "LANZAR_DIR"):
            self.assertIs(getattr(nucleo, nombre), getattr(records, nombre), nombre)
        from core.records import pedidos_de_pr
        from worktree import register as registro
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
        import sweep.sweep as barrido
        import wakeup.sessions as pm_sessions
        import wakeup.fresh_service as servicio_fresco
        import wakeup.wake_loop as wake_nucleo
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
        import board.archive as archivar
        import worktree.state_store as motor
        import gate.boundary as frontera
        import gate.boundary as boundary
        import gate.queue as gate_cola
        import board.pending as pendientes
        import wakeup.sessions as pm_sessions
        import wakeup.wake_loop as wake_nucleo
        import worktree.freeze as congelamiento
        import worktree.lines as lineas
        import worktree.pr_watch as pr_watch
        import worktree.review as revision
        from core import records

        pares = (
            (motor.vivo, records.vivo), (revision.deriva_returned, records.deriva_returned),
            (frontera.indices_ventana_duraciones, boundary.indices_ventana_duraciones),
            (archivar.frontera.indices_ventana_duraciones, boundary.indices_ventana_duraciones),
            (gate_cola._leer, records.gate_leer), (pendientes.gate_leer, records.gate_leer),
            (congelamiento._congelado, records.congelado),
            (lineas.line_requests, records.line_requests),
            (wake_nucleo._estado_pedido_base, records.estado_pedido),
            (wake_nucleo._vivo_para_base, records.vivo_para),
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
        rel = fachada.relative_to(REPO).as_posix()
        lineas = frontera.lineas_de(REPO, rel)
        self.assertLessEqual(lineas, frontera.tope_de(REPO, rel),
                             f"{rel}: {lineas} líneas de código, tope R5")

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
        with mock.patch.object(turn, "_fuentes",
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
                import core.config as gestion
                import core.config as nuevo
                self.assertIs(gestion, nuevo, "import viejo es import nuevo")
                self.assertEqual(nuevo.VALOR, 9)


class Retirado(unittest.TestCase):
    """Candados para cualquier mezcla de paquetes retirados y sin retirar."""

    def _arbol_board(self, raiz: Path, *, con_puentes=()) -> Path:
        scripts = raiz / "scripts"
        for clave, (paquete, nuevo) in MODULES.items():
            if paquete != "board":
                continue
            nombre = "__init__" if nuevo == "__init__" else nuevo
            destino = scripts / paquete / (nombre + ".py")
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text("VALOR = 1\n", encoding="utf-8")
            if clave in con_puentes:
                _vieja(scripts, clave).write_text(
                    "from core.bridge import alias\nalias(__name__)\n",
                    encoding="utf-8")
        return scripts

    def test_paquete_entero_o_nada(self):
        _chequear_retiro(SCRIPTS)  # verde sobre el árbol real
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            # `status` sigue siendo puente y `archivar` ya se retiró: mezcla.
            self._arbol_board(raiz, con_puentes=("status",))
            with self.assertRaises(AssertionError):
                _chequear_retiro(raiz / "scripts")

    def test_nadie_importa_un_nombre_retirado(self):
        self.assertEqual(_importadores_de_retirados(REPO, _retirados(SCRIPTS)), [])
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            self._arbol_board(raiz)  # board retirado completo
            _chequear_retiro(raiz / "scripts")
            cliente = raiz / "scripts" / "cliente.py"
            cliente.write_text("import status\n", encoding="utf-8")
            self.assertNotEqual(
                _importadores_de_retirados(raiz, _retirados(raiz / "scripts")), [])
            cliente.write_text("import os\n", encoding="utf-8")
            self.assertEqual(
                _importadores_de_retirados(raiz, _retirados(raiz / "scripts")), [])


class Motor(unittest.TestCase):
    # Canónico: nombre nuevo de la tabla, estable aunque MOVER-WORKTREE cambie
    # el descubrimiento de `dw.motor_*` a `worktree.engine_*`.
    ESPERADOS = ["worktree/engine_integrate", "worktree/engine_reconcile",
                 "worktree/engine_register", "worktree/engine_resume"]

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


class Entradas(unittest.TestCase):
    """ESTRUCTURA-ENTRADAS-RELAY: el relay es la única forma de arrancar un módulo.

    Las citas que NOMBRAN un archivo (docstrings, `compartidos`, `_REGLA`, los
    manifiestos históricos de `scripts/estructura/`) no son entradas: cambiarlas
    rompería la carga por ruta o la reproducibilidad de los movimientos. Lo que
    aquí se prohíbe es la forma EJECUTABLE: `python3 … scripts/<viejo>.py` y
    `` `scripts/<viejo>.py <comando>` ``.
    """

    # (invocación por python, invocación citada en texto) — el mismo par de
    # patrones que se usa en el reporte con `git grep`.
    # El segundo patrón exige un VERBO de comando real (no un verbo de prosa
    # como "automates" o "archiva": esas citas nombran el archivo, no lo ejecutan).
    VERBOS = frozenset({
        "send", "read", "ack", "lanzar", "alta", "marcar", "depende", "hook",
        "claim", "check", "suite", "list", "registrar-preview", "mergear",
        "<repo>", "<list>", "<log>", "<directory>",
    })
    PATRONES = (
        re.compile(r"python3?\s+[^\n]*?scripts/([A-Za-z_][A-Za-z0-9_]*)\.py\s+([A-Za-z_][A-Za-z0-9_-]*|<[^>]+>|\[[^\]]+\])"),
        re.compile(r"`scripts/([A-Za-z_][A-Za-z0-9_]*)\.py\s+([A-Za-z_][A-Za-z0-9_-]*|<[^>]+>)"),
    )
    FIJAS = frozenset({"relay"})

    def _versionados(self):
        # Sin subproceso: el árbol de trabajo del gate está limpio, así que
        # recorrerlo equivale a `git ls-files` y el test sigue siendo unitario.
        # SUITE-RAPIDA-A: el recorrido sale del índice único (mismo criterio).
        return indice_arbol.versionados()

    @staticmethod
    def _texto_versionado(relativo):
        # Los versionados binarios no son texto; el parsing del candado vive
        # fuera del test para que ningún `except` trague un fallo en él.
        # SUITE-RAPIDA-A: la lectura sale del índice único (mismo criterio).
        return indice_arbol.texto_versionado(relativo)

    def test_nadie_ejecuta_un_puente(self):
        # Control positivo: el candado no está vacío.
        for patron in self.PATRONES:
            self.assertIsNotNone(patron.search(
                "python3 scripts/procesos.py list x" if patron is self.PATRONES[0]
                else "`scripts/procesos.py list x`"))
        vistos = []
        for relativo in self._versionados():
            texto = self._texto_versionado(relativo)
            if texto is None:
                continue
            for indice, patron in enumerate(self.PATRONES):
                for m in patron.finditer(texto):
                    if m.group(1) in self.FIJAS:
                        continue
                    verbo = m.group(2)
                    if indice == 0 and (verbo.startswith(("<", "[")) or verbo not in self.VERBOS):
                        # `python3 scripts/dream.py <cmd>` documenta el USO;
                        # no es una orden que alguien ejecuta.
                        continue
                    if indice == 1 and verbo not in self.VERBOS:
                        continue
                    linea = texto.count("\n", 0, m.start()) + 1
                    vistos.append(f"{relativo}:{linea} scripts/{m.group(1)}.py")
        self.assertEqual(vistos, [], "ninguna entrada puede ejecutar un puente por ruta")

    def test_plist_instalado_usa_relay(self):
        import core.projects as proyectos
        from core import paths as _paths

        with tempfile.TemporaryDirectory() as tmp:
            casa = Path(tmp) / "casa"
            casa.mkdir()
            texto = proyectos.texto_plist_fondo(casa=str(casa))
            argv = plistlib.loads(texto.encode("utf-8"))["ProgramArguments"]
            self.assertEqual(argv[1], str(_paths.ruta_vieja("relay")), argv)
            self.assertEqual(argv[2:], ["barrido", "--fondo"], argv)

            # Alcance 4: una instalación temporal existente se regenera sola.
            skill = Path(tmp) / "skill"
            (skill / "scripts").mkdir(parents=True)
            relay_dest = skill / "scripts" / "relay.py"
            relay_dest.write_text("# relay de la skill temporal\n")
            agentes = Path(tmp) / "LaunchAgents"
            agentes.mkdir()
            fuente = skill / "scripts" / "proyectos.py"
            fuente.write_text("")
            destino = None
            with (mock.patch.dict(os.environ, {"SCRUM_SKILL": str(skill)}),
                  mock.patch.object(_paths, "SCRIPTS", fuente.parent)):
                # CORTE-CAPAS-ENTRADAS: la ruta la da core.paths, no install.
                with mock.patch.object(_paths, "skill_dir", return_value=skill):
                    destino = proyectos.instala_fondo(
                        agentes=str(agentes), ejecuta=lambda argv: None, casa=str(casa))
            datos = plistlib.loads(Path(destino).read_bytes())
            self.assertEqual(datos["ProgramArguments"][2:], ["barrido", "--fondo"])
            self.assertEqual(datos["ProgramArguments"][1], str(relay_dest))

    def test_prompt_dev_cita_rutas_existentes(self):
        from launcher import launch
        from core import paths as _paths

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            skill = base / "skill"
            (skill / "scripts").mkdir(parents=True)
            (skill / "scripts" / "relay.py").write_text("# relay\n")
            (skill / "references").mkdir()
            for relativo in ("SKILL.md", "references/prompts.md", "references/pr-preview.md"):
                (skill / relativo).write_text("# fixture\n")
            gestion = base / "gestion"
            ticket = gestion / "epic-x" / "tickets" / "T-1.md"
            ticket.parent.mkdir(parents=True)
            ticket.write_text("# ticket\n")
            reporte = gestion / "epic-x" / "reports" / "T-1.md"
            reporte.parent.mkdir(parents=True)
            reporte.write_text("# reporte\n")
            with (mock.patch.object(_paths, "REPO", skill),
                  mock.patch.object(_paths, "SCRIPTS", skill / "scripts")):
                ruta = launch._prompt_canonico(
                    str(base / ".lanzar"), str(gestion), "T-1",
                    ["SKILL.md", "references/prompts.md"])
                prompt = Path(ruta).read_text(encoding="utf-8")

                citadas = re.findall(
                    r"(?<![\w/])/(?:[A-Za-z0-9_.~-]+/)*[A-Za-z0-9_.~-]+", prompt)
                self.assertTrue(citadas, "el prompt debe citar rutas absolutas")
                for citada in citadas:
                    # El punto final de la frase no es parte de la ruta.
                    limpia = citada.rstrip(".,;:")
                    self.assertTrue(os.path.exists(limpia),
                                    f"ruta inexistente en el prompt: {limpia}")
                self.assertIn("scripts/relay.py dev_worktree entregar", prompt)
                self.assertNotIn("scripts/cli/dev_worktree.py", prompt)


if __name__ == "__main__":
    unittest.main()
