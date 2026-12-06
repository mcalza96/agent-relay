"""Gate de verificación (candado, rojo-sin-fix, selección incremental).

Puente (RUST-41): la misma API pública; las decisiones puras viven en
`relay gate --payload-json` (`veredicto.*`, `junit.unir`, `correr.ejecutar`,
`repite.revisar`). La orquestación (fases, temporales, libro, caché) sigue aquí.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths
from pathlib import Path
from datetime import datetime
import contextlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from worktree.state import _ancestor, _commit, _estado, git
from worktree.origin import _registrar_gate  # re-export: los módulos de cierre y registro lo importan de aquí
from gate.red import (_correr_rojo_sin_fix, _cruza_completa_pre_fix, _m_p_compartidos,  # re-export: los tests usan dw_gate.*
                   _responde_cache_rojo, _soltar_candado_rojo, _tomar_candado_rojo,
                   _cachear_rojo, _ruta_cache_rojo)
from core import receipt_contract as _contrato  # GATE-NUCLEO: nombres del ecosistema


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"

MAIN = refmain.REF  # destino de una entrega sin línea (GATE-ENTREGA-EN-LINEA)

# SUITE-AL-MERGEAR: etapa que corre la suite completa; `gate_entrega` se usa en
# el resto. El valor vive aquí para no declarar una etapa nueva en el núcleo.
_ETAPA_MERGEAR = "mergear"


def _llamar(carga: dict, timeout: float = 60) -> dict:
    from core import rust_puente
    return rust_puente.llamar("gate", carga, timeout=timeout)


def verde(fila: dict) -> bool:
    """Único predicado de verde: sin resultados declarados, el conteo del JUnit manda."""
    return bool(_llamar({"op": "veredicto.verde", "resultado": fila.get("resultado"),
                         "sha": fila.get("sha"), "sin": fila.get("sin") or [],
                         "modo": fila.get("modo", "completa"),
                         "tiene_tests": "tests" in fila,
                         "tests_nulo": fila.get("tests") is None,
                         "cruza": _cruza_completa_pre_fix(fila)})["verde"])


def _filas_gate(project: str) -> list:
    """Filas del proyecto en gates.jsonl; único lector (solo lectura).

    Memo por ruta con (inodo, tamaño, mtime): sin cambios no abre; con append
    lee solo lo agregado; si se reemplaza o recorta, relee desde cero. Devuelve
    copias: un llamador que modifica una fila no ensucia el memo.
    """
    import copy
    import core.config as gestion
    import core.records as registros
    nombre = os.path.basename(os.path.abspath(project))
    raiz = gestion.raiz_gestion(project)
    ruta = os.path.join(raiz, ".sesiones", GATES)
    try:
        return [dict(copy.deepcopy(f), gestion=raiz) for f in registros.memoria(raiz, "gates").filas_jsonl()
                if f.get("proyecto") == nombre]
    except (OSError, ValueError):
        return []


def filas_gate(project: str) -> list:
    """Superficie pública de `_filas_gate` para lectores de otras capas."""
    return _filas_gate(project)


class GateRojo(ValueError):
    """Rojo del gate con la lista completa de fallos (el mensaje cita solo tres)."""

    def __init__(self, detalle: str, fallos: list | None = None):
        super().__init__(detalle)
        self.fallos = list(fallos or [])


def tests_del_detalle(detalle: str | None) -> list[str]:
    """Los tests que nombra el aviso de rojo, como máximo tres (costo acotado).

    El JUnit da `modulo.Clase > test` y el cargador quiere puntos: se normaliza
    aquí, en el único lector del aviso, para que el runner reciba selectores.
    """
    lista = str(detalle or "").partition("tests fallidos:")[2]
    return [n.strip().replace(" > ", ".") for n in lista.split(",")
            if n.strip()][:3]


def selectores(project: str, tests: list[str]) -> list[str]:
    """Nombres del JUnit → rutas de archivo de test que la plantilla `rojo` puede correr.

    Pública: `dw.gate` la expone por el alias y los tests la llaman por este
    mismo nombre, sin acceder a un privado del módulo.

    El JUnit nombra los tests relativos a la raíz de `tests_glob`
    (`integration.gate.test_x.Clase > test_y`). El cargador de la plantilla
    (el adapter declarado en el contrato) solo importa rutas de archivo: un
    nombre punteado aunque lleve el prefijo del glob
    (`scripts.tests.integration...`) acaba en un test de importación fallida,
    no en el fallo del test, y la atribución sale `no-concluyente` con código 1
    (G-2446).
    La ruta sale del glob declarado y del módulo del nombre, sin literal de
    lenguaje ni importedores nuevos; la extensión se toma de este archivo.
    """
    raiz = _contrato.tests_glob(project).split(",")[0].strip()
    dirdesc = Path(raiz).parent.as_posix()
    extension = Path(__file__).suffix
    selectores = []
    for test in tests:
        partes = str(test).strip().split(".")
        # La clase es el primer componente con mayúscula: lo anterior es el módulo.
        fin = next((i for i, p in enumerate(partes) if p[:1].isupper()), len(partes))
        modulo = "/".join(partes[:fin])
        selectores.append(f"{dirdesc}/{modulo}{extension}" if modulo else str(test).strip())
    return selectores


def _nombre(test) -> str:
    """`modulo.Clase > test` (JUnit) y `modulo.Clase.test` (selector) son el mismo test."""
    return str(test).strip().replace(" > ", ".")


def _clave(test) -> str:
    """Identidad del test para comparar corridas: `modulo.Clase.test`, sin paquete ni subtest.

    El runner acotado reporta el módulo sin su paquete (`test_x.Clase.t` por
    `integration.cli.test_x.Clase.t`) y el subtest con parámetros
    (`t (comando='x')`): las dos formas nombran el mismo test.
    """
    nombre = re.sub(r"\s*\(.*\)\s*$", "", _nombre(test))
    return ".".join(nombre.split(".")[-3:])


def fallan_en_base(project: str, base: str, tests: list) -> set | None:
    """Rojos que también fallan sobre `base`: la fila completa del árbol (cargo y Python), si no
    solo `tests` (GATE-BASE-SELECCION: la completa duplicaba el merge) y, sin conclusión, el gate."""
    if not [t for t in tests or [] if str(t).strip()]:
        return None
    try:
        arbol = git(project, "rev-parse", f"{_commit(project, base)}^{{tree}}")
        de_base = lambda: [f for f in _filas_gate(project) if f.get("tree") == arbol  # noqa: E731
                           and f.get("modo") == "completa" and isinstance(f.get("fallos"), list)]
        if not (filas := de_base()) and (rojos := _rojos_en(project, base, list(tests))[0]) is not None:
            return rojos
        if not filas:
            with contextlib.suppress(ValueError):
                gate(project, _commit(project, base), etapa=_ETAPA_MERGEAR, gate_base=base)
            filas = de_base()
        return {_clave(n) for f in filas for n in f["fallos"]} if filas else None
    except Exception:
        return None


def rojos_heredados(project: str, base: str, exc: ValueError) -> list | None:
    """Tests rojos que ya fallan igual en la base, o None si hay un rojo nuevo.

    ENTREGA-ROJO-DE-BASE y MERGE-ROJO-DE-BASE: TODOS los rojos de la corrida
    (`GateRojo.fallos`; sin ella, los que nombra el aviso) se corren juntos
    sobre la base. Solo si cada uno falla también ahí son heredados. Un rojo
    nuevo (verde en base o inexistente ahí), una corrida sin resultados o un
    aviso sin tests da None y el llamador rechaza (fail-closed).
    """
    tests = [_nombre(t) for t in (getattr(exc, "fallos", None) or tests_del_detalle(str(exc)))]
    if not tests or not base:
        return None
    en_base = fallan_en_base(project, base, tests)
    if en_base is None or not {_clave(t) for t in tests} <= {_clave(n) for n in en_base}:
        return None
    return tests


def gate_heredando(correr, project: str, fusion: str, base: str, **kwargs) -> None:
    """MERGE-ROJO-DE-BASE (dueño 2026-12-02): la puerta de `mergear` sobre una F.

    Corre el gate de la F con `correr` (el `gate` del llamador); si sale rojo y cada test rojo falla igual sobre la
    base de esa F (`rojos_heredados`), la F pasa: el merge no rompe main, ya
    venía roto. Un rojo nuevo, no concluyente o el tope siguen rechazando.
    """
    try:
        correr(project, fusion, gate_base=base, **kwargs)
    except TopeExcedido:
        raise
    except ValueError as exc:
        if (heredados := rojos_heredados(project, base, exc)) is None:
            raise
        print(f"aviso: rojo heredado de la base {base[:12]}, la F pasa: {', '.join(heredados)}",
              file=sys.stderr)


def atribuir_rojo(project: str, base: str, tests: list[str]) -> tuple[str, str]:
    """Corre solo `tests` (≤3) sobre `base` en el worktree temporal del gate.

    Devuelve (veredicto, detalle) con veredicto `main-rojo` (fallan en main),
    `pr-rojo` (pasan en main) o `no-concluyente`. Usa la plantilla `rojo`
    declarada con selección explícita: nunca corre la suite. Fail-closed: sin
    comando, sin resultados, error de carga/tope o código raro no concluye.
    """
    seleccion = [str(t).strip() for t in (tests or [])[:3] if str(t).strip()]
    if not seleccion:
        return "no-concluyente", "sin tests en el aviso"
    rojos, motivo = _rojos_en(project, base, seleccion)  # el ERROR del mismo test también es rojo de base
    if rojos is None:
        return "no-concluyente", motivo
    return ("main-rojo", ", ".join(sorted(rojos)[:3])) if rojos else ("pr-rojo", "")


def _rojos_en(project: str, base: str, seleccion: list) -> tuple:
    """(rojos sobre `base` | None si no concluye, motivo): solo `seleccion`, plantilla `rojo`."""
    try:
        plantilla = _contrato.rojo(project)
        if not plantilla or "{tests}" not in plantilla:
            return None, "sin comando rojo declarado"
        comando = plantilla.replace(
            "{tests}", " ".join(shlex.quote(t) for t in selectores(project, seleccion)))
        codigo, _salida, politica = _correr_en_temporal(project, _commit(project, base), comando)
        resumen = politica[0] if politica else None
        if resumen is None or not resumen.get("tests"):
            return None, "la corrida no dejó resultados"
        nombres = {_clave(n) for n in resumen.get("nombres") or []}
        if (resumen.get("errores") and not {_clave(t) for t in seleccion} & nombres) or codigo not in (0, 1):
            return None, f"el runner de atribución falló (código {codigo})"  # ERROR ajeno al test
        if resumen.get("fallidos") or resumen.get("errores"):
            return nombres or {_clave(t) for t in seleccion}, ""
        return (set(), "") if codigo == 0 else (None, f"código {codigo} sin fallos declarados")
    except Exception as exc:
        return None, str(exc).strip().splitlines()[0] or type(exc).__name__


class TopeExcedido(ValueError):
    """El gate no terminó antes del tope: ya está muerto y el gate queda rojo."""


def _verdes(project: str, tree: str, marcar: bool = False, *, git=None) -> bool:
    """Caché por árbol con el mismo `verde` que la vía sin regate."""
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    ruta = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    en_arbol = ruta.is_file() and tree in ruta.read_text().split()
    if en_arbol:  # la marca vale si el árbol no tiene filas o su último veredicto real es verde
        from worktree import evidence as evidencia
        propias = [f for f in _filas_gate(project) if f.get("tree") == tree]
        en_arbol = not propias or evidencia.verde_vigente(propias, tree) is not None
    if marcar and not en_arbol:
        with ruta.open("a") as f:
            f.write(tree + "\n")
    return en_arbol


def _binario_gate(sub: str, argv: list) -> tuple:
    """(returncode, stdout, out) of `relay gate <sub> … --out FILE`; ValueError on usage or config."""
    from core import rust_puente
    binario = rust_puente._binario()
    if binario is None:
        raise ValueError(f"relay gate {sub}: binario relay no encontrado")
    with tempfile.TemporaryDirectory(prefix="gd-") as tmp:
        out = os.path.join(tmp, "out.json")
        corrida = subprocess.run([str(binario), "gate", sub, *argv, "--out", out], capture_output=True, text=True)
        if corrida.returncode == 2 or not os.path.isfile(out):
            sys.stdout.write(corrida.stdout)
            raise ValueError(corrida.stderr.strip().removeprefix(f"relay gate {sub}: "))
        with open(out, encoding="utf-8") as f:
            return corrida.returncode, corrida.stdout, json.load(f)


def _opcionales(pares) -> list:
    return [x for flag, valor in pares if valor is not None for x in (flag, str(valor))]


def _veredicto(sub: str, argv: list, head: str) -> str:
    """Runs a native gate and maps its outcome to the exceptions callers know."""
    _codigo, salida, out = _binario_gate(sub, argv)
    sys.stdout.write(salida)
    resultado = out["outcome"]
    if resultado["outcome"] == "red":
        raise GateRojo(resultado["detail"], resultado["failures"])
    if resultado["outcome"] == "timeout":
        raise TopeExcedido(resultado["detail"])
    if resultado["outcome"] == "no_results":
        raise ValueError(resultado["detail"])
    return head


def gate(project: str, sha: str, ticket: str | None = None, pr: int | None = None, *,
         etapa: str | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
         motivo: str | None = None, regate: str | None = None, sha_dev: str | None = None) -> str:
    """The full suite runs native (`relay gate full`, GATE-FULL-NATIVE).

    Green returns the exact SHA; red is GateRojo, timeout TopeExcedido, no
    results or configuration ValueError. A tree already green records a
    `cache` row (with `etapa`) and runs nothing.
    """
    import core.config as gestion
    tip = _commit(project, sha)
    argv = ["--project", project, "--gestion", gestion.raiz_gestion(project), "--head", tip,
            "--class", clase, "--wait", str(espera),
            *_opcionales((("--stage", etapa), ("--gate-base", gate_base), ("--ticket", ticket), ("--pr", pr),
                          ("--reason", motivo), ("--regate", regate), ("--sha-dev", sha_dev)))]
    return _veredicto("full", argv, tip)


# GATE-FAIL-FAST (enmienda 2): la selección vive en el adapter del contrato,
# no aquí. Se re-exporta para los llamadores del núcleo; el núcleo ya no trae
# `ast` ni el descubrimiento, y el módulo baja neto (~130 líneas menos).
import importlib.util as _ilu
import harness as puerto  # CIERRE: única fuente de la ruta de adapters
_ADAPTER = Path(puerto._dir_adapters(), "gate", _contrato.ADAPTER)
_seleccion = None
if _ADAPTER.is_file():  # DIST-BIN: el relay.pyz no trae adapters/ al lado de scripts/
    _esp = _ilu.spec_from_file_location("gate_adapter", _ADAPTER)
    _seleccion = _ilu.module_from_spec(_esp)
    _esp.loader.exec_module(_seleccion)


def _adapter_chokepoint():
    """El adapter consulta el mismo `git` y la misma config que el núcleo.

    Punto único: los tests doblan `dw_gate.git` / `dw.contrato`, no el módulo
    del adapter. Así la mudanza no cambia quién puede interceptar una consulta.
    """
    if _seleccion is None:
        return
    _seleccion._git = git
    from core import receipt_contract as contrato
    _seleccion._compartidos = contrato.compartidos


def _forma_descubrimiento(comando):
    return _seleccion._forma_descubrimiento(comando) if _seleccion else None


def _comando_incremental(comando, modulos):
    return _seleccion._comando_incremental(comando, modulos) if _seleccion else None


def _stems_globales(project, revs, solo_tests_bajo=None):
    _adapter_chokepoint()
    return _seleccion._stems_globales(project, revs, solo_tests_bajo) if _seleccion else set()


def _modulos_afectados(project, base, head, dirdesc):
    """Selección del adapter: nunca escala (SUITE-AL-MERGEAR corre la completa)."""
    _adapter_chokepoint()
    if not _seleccion:
        return (None, "sin adapter")
    return _seleccion._modulos_afectados(project, base, head, dirdesc)


def _gate_entrega(project: str, head: str, base: str | None, ticket: str | None = None,
                  pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
                  sha_dev: str | None = None) -> str:
    """The delivery gate runs native (`relay gate deliver`, GATE-DELIVER-NATIVE).

    Same exceptions as before for the queue worker: GateRojo, TopeExcedido,
    ValueError (no results or configuration).
    """
    import core.config as gestion
    argv = ["--project", project, "--gestion", gestion.raiz_gestion(project), "--head", head,
            "--class", clase, "--wait", str(espera),
            *_opcionales((("--base", base), ("--ticket", ticket), ("--pr", pr),
                          ("--gate-base", gate_base), ("--sha-dev", sha_dev)))]
    return _veredicto("deliver", argv, head)


def _correr_en_temporal(project: str, tip: str, comando: str, extra_env=None, superponer=None) -> tuple:
    """(código, salida, (resumen, avisos)): `comando` in a clean tree of `tip` (`relay gate tree-run`).

    `superponer=(commit, rutas)` writes those files of `commit` over the tree
    first. Past the timeout it raises TopeExcedido.
    """
    import core.config as gestion
    argv = ["--project", project, "--gestion", gestion.raiz_gestion(project), "--head", tip, "--command", comando]
    for k, v in (extra_env or {}).items():
        argv += ["--env", f"{k}={v}"]
    if superponer:
        argv += ["--overlay-from", superponer[0]]
        for ruta in superponer[1]:
            argv += ["--overlay", ruta]
    _codigo, _salida, out = _binario_gate("tree-run", argv)
    if out["timed_out"]:
        cola = "\n".join((out["output"] or "").splitlines()[-20:])
        raise TopeExcedido(f"gate excedio el tope; probable test colgado" + (f"\n{cola}" if cola else ""))
    return out["code"], out["output"], (out["summary"], out["warnings"])


# Dueño 2026-11-17: en costos el PR 118 perdió los sub-tabs que main ya tenía (base vieja) y 121 + 122,
# verdes cada uno por su lado, dejaron tsc rojo en main hasta el arreglo #125. Un head que contiene
# origin/main produce un merge con su mismo árbol: el gate del head es el gate de main.
# QTEST-2 (dueño, 2026-11-18): la debilidad típica del test escrito por IA es pasar aunque el código
# esté mal. Antes del merge, el gate se corre con la producción de la entrega revertida a la base:
# tiene que fallar. Un cambio sin comportamiento nuevo (refactor, docs) se salta con motivo explícito. ROJO-SIN-FIX-INIT: los `__init__` y `conftest` de tests son soporte, cuentan como producción.
# ROJO-POR-CONTRATO: «qué es un test» lo decide el único `tests_glob` de
# dw.contrato; ES_TEST es solo su proyección para lectores sin proyecto.
# Queda el filtro de soporte: `__init__`/`conftest` son el paquete, no tests.
from core.receipt_contract import ES_TEST  # noqa: E402  (re-export; una sola lista)
ES_SOPORTE = re.compile(r"(^|/)(__init__|conftest)\.[^/]+$")
ES_PROSA = re.compile(r"\.md$")  # ROJO-PROSA: la prosa no es producción (un solo punto, junto a ES_TEST).
SOLO_TESTS = "solo tests: sin delta de producción"  # ROJO-SOLO-TESTS: excepción automática, sin OK del dueño.


def _carga_1m():
    """Carga media de 1 min al partir, o None si no se puede leer."""
    try:
        return round(os.getloadavg()[0], 2)
    except OSError:
        return None


def _registrar_total(project: str, ticket: str | None, pr: int | None,
                     inicio: str, carga, etapas: dict,
                     resultado: str = "ok", motivo: str | None = None,
                     regate: str | None = None, globales_reuso: str | None = None) -> None:
    """Fila total de mergear: suma atribuida de sus etapas en `etapas`.

    Sin `duracion_s` a propósito: dream solo mira `duracion_s` (sanos = ok,
    atípicos = tope o sobre el umbral) y el total no es una corrida del gate:
    no debe mover el p90 ni salir atípico. El detalle por etapa va en `etapas`.

    M-132: `resultado` distingue el desenlace (ok | error, antes siempre decía
    "total") y `motivo` dice por qué no completó (punto 4: sin suites en
    mergear, todo rechazo es error/error; el head cambiado se rechaza antes,
    sin fila). En el flujo limpio no va motivo: no cambia ninguna fila sana.
    La llama solo `_merge_pr` (un solo try/finally): cubre todos los caminos.
    MERGE-SIN-REGATE: `regate` (omitido | requerido) y `motivo` (al-dia,
    sin-solapamiento, solapamiento, compartidos, conflicto, sin-gate, error)
    miden cuántos gates se ahorran: omitido solo cuando el head atrasado
    mergeó sin regate.
    """
    redondeo = {k: round(v, 6) for k, v in etapas.items()}
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "mergear-total",
        "resultado": resultado, "total_s": round(sum(redondeo.values()), 6),
        "etapas": redondeo,
        "carga_1m": carga}
    if motivo is not None:
        fila["motivo"] = motivo
    if regate is not None:
        fila["regate"] = regate
    if globales_reuso is not None:
        fila["globales_reuso"] = globales_reuso
    _registrar_gate(project, fila)


def _clasificar_total(exc: BaseException) -> tuple:
    """(resultado, motivo) de la fila mergear-total: siempre error/error (punto 4)."""
    return "error", "error"


def _destino_entrega(root: str, entry: dict) -> str:
    """Ref que recibe la entrega: la línea del pedido o main."""
    from worktree.state import line
    return f"refs/heads/{line(root, entry['linea'])['branch']}" if entry.get("linea") else MAIN


def _previa_fusion(project: str, main: str, head: str) -> tuple:
    """Chequeo previo de la fusión con `git merge-tree` (rescate M-152).

    No toca el índice ni el worktree: segundos, sin correr suites. Devuelve
    (limpia, segundos, archivos_con_conflicto). Punto 4 la usa para clasificar
    el rechazo del PR atrasado en mergear (con conflicto → reubicar; limpio →
    re-registra); punto 7.1 la usa igual en registrar-pr, pero el limpio de
    una línea se auto-sincroniza en vez de rechazarse.
    """
    t0 = time.monotonic()
    proc = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", main, head],
        capture_output=True, text=True)
    duracion = time.monotonic() - t0
    if proc.returncode == 0:
        return True, duracion, []
    if proc.returncode == 1:
        archivos = [l for l in proc.stdout.splitlines()[1:] if l.strip()]
        return False, duracion, archivos
    raise ValueError(f"no se pudo pre-chequear la fusión ({(proc.stderr or '').strip()}); "
                     "no se mergeó")


class HeadMovido(Exception):
    """El head registrado de la PR cambió durante el gate."""


def verificar_head(pedido: dict, *, actual: str | None = None) -> None:
    """Si el PR ya no está en el head registrado, deja fila `reemplazado` y corta.

    `registrado` es el sha gateado del pedido; `actual`, el observado en esta
    fase o el que se pasa tras la suite (sin consultar de nuevo). Solo aplica al
    registro. El cupo lo libera el `con_turno` del llamador; la fila no es rojo
    ni cuenta como devolución en pulso (`etapa: reemplazado` no es entrega).
    La decisión pura vive en `relay gate --payload-json` (`repite.revisar`);
    el `tree`, la fila y el corte siguen aquí.
    """
    registrado = pedido.get("sha") or (pedido.get("observado") or {}).get("pr_head")
    actual = actual or (pedido.get("observado") or {}).get("pr_head")
    pr = pedido.get("pr")
    if pr is None or not registrado or not actual or actual == registrado:
        return
    fila_datos = _llamar({"op": "repite.revisar", "registrado": registrado,
                          "actual": actual, "pr": pr,
                          "tree": git(pedido["project"], "rev-parse", f"{registrado}^{{tree}}")})["fila"]
    if fila_datos is None:
        return
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(pedido["project"])),
            "ticket": pedido.get("ticket"), "pr": pr, **fila_datos}
    _registrar_gate(pedido["project"], fila)
    raise HeadMovido(f"el head del PR #{pr} cambió durante el gate "
                     f"({registrado[:12]} → {actual[:12]}); no se registra")


def _tests_del_pr(project: str, base: str, head: str) -> list:
    """Rutas de test que el PR agrega o modifica y existen en el head.

    `--diff-filter=AM`: un test borrado no se puede correr. `--no-renames`
    para un solo diff neto (igual que `_candados_borrados`).
    """
    from core import receipt_contract as contrato
    diff = git(project, "diff", "--name-only", "--no-renames", "--diff-filter=AM",
               f"{base}...{head}").splitlines()
    candidatos = sorted(p for p in diff
                        if contrato.es_test(project, p) and not ES_SOPORTE.search(p))
    if not candidatos:
        return []
    en_head = set(git(project, "ls-tree", "-r", "--name-only", head).splitlines())
    return [p for p in candidatos if p in en_head]


def _solo_prosa(project: str, base: str, head: str) -> bool:
    """True si el diff base..head solo toca prosa (.md)."""
    cambiados = [l.strip() for l in git(project, "diff", "--name-only", "--no-renames", f"{base}...{head}").splitlines()
                 if l.strip()]
    return bool(cambiados) and all(ES_PROSA.search(p) for p in cambiados)


def _fila_rojo(project: str, ticket: str | None, pr: int | None, inicio: str,
               carga, duracion: float, resultado: str, motivo: str | None = None, *,
               base: str | None = None, head: str | None = None,
               cache: str | None = None) -> None:
    """Fila `rojo-sin-fix`: siempre trae `base`, `head` y `cache` (ROJO-REUSO).

    `cache` es "exacta" (el par ya corrió), "reuso" (veredicto de otro par
    cuyo main avanzó sin tocar el PR) o None (se corrió de verdad).
    """
    fila: dict = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "rojo-sin-fix",
        "duracion_s": round(duracion),
        "resultado": resultado, "carga_1m": carga,
        "base": base, "head": head, "cache": cache}
    if motivo is not None:
        fila["motivo"] = motivo
    _registrar_gate(project, fila)


def _rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                  pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """Rojo acotado en `registrar-pr` (ROJO-EN-REGISTRO): solo tests del PR, sobre la base.

    Con un test que falla sin el fix detecta; caché por (base, head) y un registro
    por head (`.sesiones/rojo-<sha12>.lock`). ROJO-REUSO: (B0,H0) vale para (B1,H1)
    si los tests no cambiaron y main avanzó sin tocar el PR (M ∩ P = ∅).
    Devuelve None (detecta) o el motivo de excepción (--sin-rojo en registrar-pr).
    Sin tests, si nada falla, si no carga o si corrió 0 tests (QTEST-4), rechaza;
    un tope deja fila y rechaza (fail-closed). La prosa no corre el rojo y devuelve
    None sin fila; un PR solo de tests declarados devuelve `SOLO_TESTS`.
    """
    motivo = (sin_rojo or "").strip() or None
    base = _commit(project, base)
    head = _commit(project, head)
    if motivo is None and "tests_glob" in _contrato.leer(project):
        cambiados = [l.strip() for l in git(project, "diff", "--name-only", "--no-renames", f"{base}...{head}").splitlines() if l.strip()]
        if cambiados and all(_contrato.es_test(project, p) for p in cambiados):
            return SOLO_TESTS  # ROJO-SOLO-TESTS: camino de la prosa, sin clasificador nuevo
    listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
    if listo:
        return respuesta
    _tomar_candado_rojo(project, head)
    try:
        listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
        if listo:
            return respuesta
        return _correr_rojo_sin_fix(project, base, head, ticket=ticket, pr=pr, sin_rojo=motivo)
    finally:
        _soltar_candado_rojo(project, head)


def _candados_borrados(project: str, head: str, candados_ok: str | None = None) -> str | None:
    """El diff neto merge-base..head no debe borrar aserciones sin motivo (CANDADOS-GATE, M-344).

    La base la calcula esta función (tres puntos contra origin/main): lo que
    trae la sincronización no cuenta. Sin motivo y con borrados, rechaza.
    El escaneo puro lo sirve `relay gate` (`candado.escanear`,
    `candado.resumir`); la base y el diff siguen aquí.
    """
    motivo = (candados_ok or "").strip()
    main = git(project, "rev-parse", refmain.REF)
    base = git(project, "merge-base", main, _commit(project, head))
    try:
        diff = git(project, "diff", "--unified=3", base, _commit(project, head), "--")
    except Exception:
        diff = ""
    pruebas = _contrato.pruebas_en_diff(diff, project)
    hallados = (_llamar({"op": "candado.escanear", "diff": diff,
                         "referencia": _commit(project, head),
                         "pruebas": pruebas})["hallados"] if pruebas else [])
    borrados = [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]
    if borrados and not motivo:
        texto = _llamar({"op": "candado.resumir",
                         "hallados": [{"referencia": ref, "ruta": ruta, "linea": linea}
                                      for ref, ruta, linea in borrados],
                         "archivos": 3})["texto"]
        raise ValueError(f"candados: el PR borra {texto} sin justificación. "
                         'Si la baja es intencional (refactor, limpieza, cambio de comportamiento), '
                         'repite con --candados-ok "<motivo>" y el motivo queda en el recibo')
    return motivo or None


def _traer_revision(project: str, number: int, head: str) -> None:
    """Si el head no está local, trae pull/N/head (el PR existe en origin aunque este clon no lo tenga)."""
    try:
        _commit(project, head)
    except ValueError:
        git(project, "fetch", "origin", f"pull/{number}/head")

def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
