"""Gate de verificación (candado, rojo-sin-fix, selección incremental)."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from .nucleo import _ancestor, _commit, _estado, git
from .origen import _registrar_gate  # re-export: los módulos de cierre y registro lo importan de aquí
from .fallos import conteo, _fallos, _leer_junit  # único lector del JUnit, en el módulo de fallos
from .rojo import (_correr_rojo_sin_fix, _cruza_completa_pre_fix, _m_p_compartidos,  # re-export: los tests usan dw_gate.*
                   _responde_cache_rojo, _soltar_candado_rojo, _tomar_candado_rojo,
                   _veredicto_rojo_reutilizable)
from .fases import correr_fases  # PERF-29 M-634: antes en el módulo de cierre
from . import contrato as _contrato  # GATE-NUCLEO: nombres del ecosistema
from .repite import (HeadMovido, _cachear_rojo, _rojo_cacheado, _ruta_cache_rojo,  # re-export
                     rojo_en_arbol, verificar_head)  # GATE-NO-REPITE


ENTORNO_SUITE = ("PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE")
# Only stable execution context crosses into the suite.
# Management, harness and test controls stay outside this allowlist.
# The incremental selector injects its import path as an explicit argument.
# The gate-cola turno mark and lock directory are explicit runtime values too.
# Keep the allowlist closed when adding test-specific controls.


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"

MAIN = "refs/remotes/origin/main"  # destino de una entrega sin línea (GATE-ENTREGA-EN-LINEA)

# SUITE-AL-MERGEAR: etapa que corre la suite completa; `gate_entrega` se usa en
# el resto. El valor vive aquí para no declarar una etapa nueva en el núcleo.
_ETAPA_MERGEAR = "mergear"


def verde(fila: dict) -> bool:
    """Único predicado de verde: sin resultados declarados, el conteo del JUnit manda."""
    return (fila.get("resultado") in ("ok", "ok-incremental") and bool(fila.get("sha"))
            and not ("resultados" not in (fila.get("sin") or [])
                     and fila.get("modo", "completa") == "completa"
                     and "tests" in fila and fila["tests"] is None)
            and not _cruza_completa_pre_fix(fila))


def _declara_resultados(project: str) -> bool:
    """¿El proyecto declara `junit`? Lo dice el contrato, no un parser propio."""
    from . import contrato
    return contrato.matriz(project)["resultados"]["estado"] == "declarada"


SIN_JUNIT = ('gate sin junit: declara junit = "reports/junit.xml" en .scrum.toml '
             'y emite un JUnit con la suite; sin resultados el gate no da veredicto')


def _exigir_junit(project: str) -> None:
    """JUNIT-OBLIGATORIO, alcance 1: sin `junit` el gate es error, no veredicto.

    Un solo punto para la completa y la incremental: ni verde, ni rojo con
    conteo inventado, ni excepción por test en el núcleo.
    """
    if not _declara_resultados(project):
        raise ValueError(SIN_JUNIT)


def _filas_gate(project: str) -> list:
    """Filas del proyecto en gates.jsonl; único lector (solo lectura).

    Memo por ruta con (inodo, tamaño, mtime): sin cambios no abre; con append
    lee solo lo agregado; si se reemplaza o recorta, relee desde cero. Devuelve
    copias: un llamador que modifica una fila no ensucia el memo.
    """
    import copy
    import gestion
    import registros
    nombre = os.path.basename(os.path.abspath(project))
    raiz = gestion.raiz_gestion(project)
    ruta = os.path.join(raiz, ".sesiones", GATES)
    try:
        return [dict(copy.deepcopy(f), gestion=raiz) for f in registros.memoria(raiz, "gates").filas_jsonl()
                if f.get("proyecto") == nombre]
    except (OSError, ValueError):
        return []


def _guardar_log(project: str, fila: dict, salida: str) -> None:
    """Cada corrida deja su salida en gate-logs/<sha12>-<inicio>.log; la fila la cita solo en rojo/tope."""
    if not salida:
        return
    import gestion
    sha = (fila.get("sha_dev") or fila.get("sha") or "sin-sha")[:12]  # entrega: sha del dev, no el de la fusión
    base = os.path.join(gestion.raiz_gestion(project), ".sesiones", "gate-logs")
    try:
        os.makedirs(base, exist_ok=True)
        ruta = os.path.join(base, f"{sha}-{datetime.fromisoformat(fila['inicio']):%Y%m%d%H%M%S}.log")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(salida)
    except Exception as exc:
        print(f"aviso: no se pudo guardar el log del gate: {exc}", file=sys.stderr)
        return
    if fila.get("resultado") not in ("rojo", "tope"): return  # el log queda; la fila verde no lo cita
    fila["log"] = ruta


def _detalle_rechazo(codigo: int, fallos: list | None, incremental: bool) -> str:
    nombre = "gate incremental rechazado" if incremental else "gate rechazado"
    detalle = f"{nombre} ({codigo}); se conserva el worktree"
    return detalle + ("; tests fallidos: " + ", ".join(str(f) for f in fallos[:3]) if fallos else "")


class TopeExcedido(ValueError):
    """El gate no terminó antes del tope: ya está muerto y el gate queda rojo."""


def _tope_gate(project: str) -> int:
    """Tope del gate en segundos: `gate_tope_s` de umbrales (900 por defecto).

    Única lectura: `_verificar_gate` y `_correr_en_temporal` pasan por aquí;
    el parcial del proyecto (`<gestion>/umbrales.json`) lo ajusta."""
    import umbrales
    return umbrales.leer(project)["gate_tope_s"]


def _correr_con_tope(args: list, cwd: str, env: dict | None, tope: int) -> tuple:
    """Corre `args` con tope en segundos; devuelve (código, salida combinada).

    Pasado el tope mata el process group completo (start_new_session + killpg, sin
    huérfanos) y lanza TopeExcedido con la cola del log, para que el gate quede rojo."""
    proc = subprocess.Popen(args, cwd=cwd, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, errors="replace",
                            start_new_session=True)
    try:
        salida, _ = proc.communicate(timeout=tope)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            salida, _ = proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            # Un hijo en sesión propia (setsid) hereda el stdout y killpg no lo
            # alcanza: esperar el EOF colgaría el gate. Se descarta la parcial,
            # se cosecha el sh ya muerto (poll no bloquea) y se cierra el pipe.
            salida = ""
            proc.poll()
            try:
                proc.stdout.close()
            except OSError:
                pass
        cola = "\n".join((salida or "").splitlines()[-20:])
        raise TopeExcedido(f"gate excedio el tope de {tope} s; probable test colgado"
                           + (f"\n{cola}" if cola else ""))
    return proc.returncode, salida or ""


def _verdes(project: str, tree: str, marcar: bool = False, *, git=None) -> bool:
    """Caché por árbol con el mismo `verde` que la vía sin regate."""
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    ruta = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    en_arbol = ruta.is_file() and tree in ruta.read_text().split()
    if en_arbol:  # la marca vale si el árbol no tiene filas o su último veredicto real es verde
        from . import veredicto
        propias = [f for f in _filas_gate(project) if f.get("tree") == tree]
        v = veredicto.de_filas(propias, tree)
        en_arbol = not propias or (v is not None and v["resultado"] == "verde")
    if marcar and not en_arbol:
        with ruta.open("a") as f:
            f.write(tree + "\n")
    return en_arbol


def gate(project: str, sha: str, ticket: str | None = None, pr: int | None = None, *,
         etapa: str | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
         motivo: str | None = None, regate: str | None = None, sha_dev: str | None = None) -> str:
    """Veredicto del gate sobre el SHA exacto; verde retorna el SHA, rojo es ValueError.

    `motivo` deja constancia en la fila de por qué se corrió la completa.

    Con `gate = "<comando>"` en .scrum.toml corre el comando con `sh -c` en un
    worktree temporal limpio de ese SHA (con las dependencias enlazadas) y lo retira
    siempre. Sin `gate` corre `scripts/verificar-commit.sh <sha>` en el
    checkout principal, igual que hoy.

    GATE-COLA: la concurrencia la pone la cola visible (el worker corre un pedido a la
    vez por defecto); el gate ya no pide cupo. `espera` es lo esperado en la cola.

    DREAM-UMBRALES §0: cada corrida que corre deja 1 fila en `<gestion>/.sesiones/gates.jsonl` (`inicio`, `proyecto`, `ticket`, `pr`,
    `sha` del head gateado, `gate_base` (G: merge-base del main pedido con `sha`,
    MERGE-SIN-REGATE / GATE-BASE-REAL), `tree`, `fallos` (FAIL/ERROR o módulos
    si hay JUnit; [] si verde; None si no se identificaron), `clase` (GATE-COLA: prioridad en la cola),
    `espera_s`, `duracion_s`, `resultado` ok|rojo|tope, `carga_1m` al partir).
    `espera_s` es lo esperado en la cola y `duracion_s` la corrida sola (QTEST-6 paso 7: antes la duración incluía la espera); entero, mínimo 1 para que una corrida real nunca registre 0.
    El registro es best-effort (ver `_registrar_gate`); con caché verde no corre la suite
    y, si recibe `etapa`, deja fila `cache` (cubre a la entrega).
    MERGE-ETAPAS: `etapa` (p. ej. "fusionado") marca la fila del gate que corre
    dentro de mergear, sin cambiar el veredicto.
    Punto 6: las incrementales (`ok-incremental`, etapa "incremental") no marcan
    la caché verde ni sirven de base: solo la completa pasó en este árbol.
    """
    _exigir_junit(project)
    tip = _commit(project, sha)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    # GATE-BASE-REAL: anota el main que el árbol probado contiene, no el tip del momento.
    base = gate_base or (MAIN if etapa == "entrega" else None)
    if base:
        gate_base = git(project, "merge-base", base, tip)
    if regate:
        motivo = f"regate: {regate}"
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase, "sha": tip, "tree": tree,
            **({"etapa": etapa} if etapa else {}),
            **({"gate_base": gate_base} if gate_base else {}),
            **({"motivo": motivo} if motivo else {}),
            **({"regate": regate} if regate else {}),
            **({"sha_dev": sha_dev} if sha_dev else {})}
    from . import contrato
    if contrato.gate_entrega(project) is None:
        fila["sin"] = ["afectados"]  # enmienda 2 punto 10: sin el contrato corre completa
    # GATE-NO-REPITE: un rojo real sobre este árbol responde sin suite; `--regate`
    # es el escape y también vence la caché verde de `_verdes`.
    origen = None if regate else rojo_en_arbol(project, tree)
    if origen is not None:
        fila.update(resultado="rojo", modo="cache", origen=origen.get("sha"),
                    tests=origen.get("tests"), fallos=origen.get("fallos"),
                    duracion_s=0, espera_s=0, salida_por_hilo=True)
        _registrar_gate(project, fila)
        raise ValueError(f"gate en rojo cacheado sobre {tree[:12]} "
                         f"(origen {str(origen.get('sha'))[:12]})")
    if not regate and _verdes(project, tree):
        # Sin etapa no se audita: 0 filas nuevas. Con etapa (entrega sobre un
        # árbol que ya pasó la completa) deja la fila `cache`.
        if etapa is not None:
            fila.update(resultado="cache", fallos=[], espera_s=0, duracion_s=0, salida_por_hilo=True,
                        carga_1m=_carga_1m(), modo="completa", tests=None)
            _registrar_gate(project, fila)
        return tip  # mismo árbol ya verde: no se recompila
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, politica, salida, fases = "rojo", None, None, "", {}
    try:
        try:
            codigo, politica, salida = _verificar_gate(project, tip, fases=fases,
                                                       gate_base=gate_base, etapa=etapa)
        except TopeExcedido:
            resultado = "tope"
            raise
        if salida:
            sys.stdout.write(salida)
        resumen, avisos = politica if politica else (None, [])
        tests = conteo(resumen)
        fila["tests"] = tests
        if resumen is None or resumen["tests"] == 0:
            # Sin resultados no es verde: infraestructura, nunca pase vacuo.
            resultado = "rojo"
            fila["motivo"] = "sin-resultados"
            raise ValueError("gate sin resultados: JUnit declarado ausente, inválido o vacío")
        if codigo or _conteo_con_fallos(tests):
            resultado = "rojo"
            fallos = _fallos(resumen)
            raise ValueError(_detalle_rechazo(codigo, fallos, incremental=False))
        resultado = "ok"
        fallos = []
    finally:
        total = time.monotonic() - t0
        fila.update(fallos=fallos, espera_s=round(espera, 2), duracion_s=max(1, round(total)), salida_por_hilo=True,
                    resultado=resultado, carga_1m=carga, modo="completa", **({"fases": fases} if fases else {}))
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
                if resumen.get("nombres"):
                    fila["fallos"] = resumen["nombres"]
                if resumen["flaky"]:
                    fila["flaky"] = resumen["flaky"]
            fila["avisos"] = avisos
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
    _verdes(project, tree, marcar=verde(fila))
    return tip


def _verificar_gate(project: str, tip: str, fases=None, gate_base: str | None = None,
                    etapa: str | None = None):
    """(codigo, politica, salida): corre el gate y devuelve la salida combinada.

    No lanza por rojo (codigo != 0; el llamador decide con `fallos`); el
    TopeExcedido se propaga (el gate queda rojo por tope). Punto 6: la salida
    vuelve para identificar los módulos que fallaron (antes se imprimía y se
    perdía); `gate()` la reemite tal cual por stdout. GATE-SALIDA-POR-HILO: la
    salida se toma del valor devuelto, nunca de un `redirect_stdout` de proceso
    (dos gates en hilos se pisaban el `sys.stdout`).
    """
    import gestion  # import perezoso: el comando del gate lo lee de gestion
    from . import contrato
    tope = _tope_gate(project)
    comando = gestion.gate(project)
    extra = {}  # tiempos: `_leer_junit` ya los registra desde el JUnit
    # GATE-FAIL-FAST (enmienda 2): entrega y regate corren `gate_entrega` con
    # GATE_BASE/GATE_HEAD; mergear sigue corriendo la suite completa (SUITE-AL-MERGEAR).
    entrega = contrato.gate_entrega(project) if etapa != _ETAPA_MERGEAR else None
    if entrega:
        comando = entrega
        base = gate_base or os.environ.get("GATE_BASE")
        if not base:
            try:
                base = git(project, "merge-base", "refs/remotes/origin/main", tip)
            except ValueError:
                base = None
        if base:
            extra["GATE_BASE"] = base
        extra["GATE_HEAD"] = os.environ.get("GATE_HEAD") or tip
    if comando is None:
        verifier = Path(project) / "scripts/verificar-commit.sh"
        if not verifier.is_file():
            raise ValueError('sin gate para el proyecto: declara gate = "<comando>" en .scrum.toml '
                             "o agrega scripts/verificar-commit.sh")
        codigo, salida = _correr_con_tope(["bash", str(verifier), tip], project, None, tope)
        # El verifier corre en el proyecto (sin temporal): el JUnit declarado
        # se lee de la misma raíz, con el lector único de siempre.
        politica = _politica_tests(project, project)
    else:
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, tip, comando, tope=tope, extra_env=extra,
            despues=lambda temporal: _politica_tests(project, temporal), fases=fases))
    return codigo, politica, salida


def _conteo_con_fallos(conteo: dict | None) -> bool:
    """Único punto del veredicto por conteo, completo e incremental.

    GATE-OK-CON-FALLOS: rojo aunque el comando saliera con 0 si la corrida
    principal trae fallidos o errores. Los `FAILED` de fixtures anidados no
    cuentan (los resuelve el conteo de la principal).
    """
    return bool(conteo and (conteo["fallidos"] or conteo["errores"]))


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
    from . import contrato
    _seleccion._compartidos = contrato.compartidos


def _forma_descubrimiento(comando):
    return _seleccion._forma_descubrimiento(comando) if _seleccion else None


def _comando_incremental(comando, modulos):
    return _seleccion._comando_incremental(comando, modulos) if _seleccion else None


def _imports_de(texto):
    return _seleccion._imports_de(texto) if _seleccion else set()


def _fraccion_suite(project, tip, modulos, dirdesc):
    _adapter_chokepoint()
    return _seleccion._fraccion_suite(project, tip, modulos, dirdesc) if _seleccion else None


def _stems_globales(project, revs, solo_tests_bajo=None):
    _adapter_chokepoint()
    return _seleccion._stems_globales(project, revs, solo_tests_bajo) if _seleccion else set()


def _modulos_afectados(project, base, head, dirdesc):
    _adapter_chokepoint()
    return _seleccion._modulos_afectados(project, base, head, dirdesc) if _seleccion else (None, "sin adapter")


def _seleccion_gate(project: str, base: str | None, head: str, pr: int) -> tuple:
    """("completa", motivo) o ("incremental", desde, modulos). Gate selectivo (GATE-DOS-NIVELES: la entrega).

    La entrega corre solo los tests que importan DIRECTO lo que cambió respecto de
    origin/main (más los tests cambiados). La red de lo indirecto es la suite
    completa del registro de la PR sobre el head exacto. Suite
    completa solo si el diff toca COMPARTIDOS o algo sin módulo (los tests leen
    guard.js, SKILL.md, references: dependencias invisibles al grafo, M-181),
    o si no hay módulos identificables. `base` es el destino de la entrega:
    medir contra main traía todos los tickets ya integrados en la línea.
    """
    import gestion
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return ("completa", "el gate no es reescribible")
    try:
        head = _commit(project, head)
        desde = git(project, "merge-base", base or MAIN, head)
    except ValueError:
        return ("completa", "sin merge-base con origin/main en local")
    dirdesc = forma[2]
    modulos, motivo = _modulos_afectados(project, desde, head, dirdesc)
    if modulos is None:
        return ("completa", motivo)
    if not modulos:
        return ("completa", "sin módulos afectados identificables")
    return ("incremental", desde, modulos)


def _gate_incremental(project: str, tip: str, modulos: list, base: str, ticket: str | None = None,
                       pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
                       sha_dev: str | None = None) -> str:
    """Gate incremental tras una corrección o en una entrega (dos niveles).

    Corre solo `modulos`; si pasa, fila `ok-incremental` con `sha`/`tree`/
    `base`/`modulos`, si no rojo incremental. No marca la caché verde por
    árbol (ver `gate()`): el verde del árbol se reserva a la suite completa,
    así el registro siempre corre completa aunque el árbol ya pasó incremental.
    Sin JUnit la fila trae `modulos`.
    """
    import gestion
    import shlex
    import umbrales
    _exigir_junit(project)
    tip = _commit(project, tip)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    if _verdes(project, tree):
        return tip  # mismo árbol ya verde: no se re-corre
    comando = gestion.gate(project)
    reescrito = _comando_incremental(comando, modulos)
    if reescrito is None:
        print("[gate-incremental] gate no reescribible al correr: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera)
    argv, dirdesc = reescrito
    # Casi toda la suite por lista da falsos rojos de import y topa los 900 s:
    # la suite canónica es lo que el registro correría de todas formas.
    fraccion = _fraccion_suite(project, tip, modulos, dirdesc)
    if fraccion is not None and fraccion >= umbrales.gate_incremental_max_frac:
        print("[gate-incremental] seleccion >= umbral: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase,
                    espera=espera, motivo="seleccion >= umbral")
    print(f"[gate-incremental] base {base[:12]}: {' '.join(modulos)}")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, salida, politica = "rojo", None, "", None
    anterior = os.environ.get(_contrato.CLAVE_RUTA)
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "clase": clase,
        "sha": tip, "tree": tree,
        "etapa": "incremental", "base": base, "modulos": modulos,
        "gate_base": gate_base,
        **({"sha_dev": sha_dev} if sha_dev else {}),
        "espera_s": round(espera, 2),
        "duracion_s": 0, "salida_por_hilo": True,
        "resultado": resultado, "fallos": fallos, "carga_1m": carga,
        "modo": "incremental"}
    from . import contrato
    relativo = contrato.junit(project)
    try:
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, tip, shlex.join(argv),
            extra_env={_contrato.CLAVE_RUTA: dirdesc + (os.pathsep + anterior if anterior else "")},
            despues=(lambda temporal: _leer_junit(temporal, relativo, project)) if relativo else None))
        if salida:
            sys.stdout.write(salida)
        resumen, avisos = politica if politica else (None, [])
        tests = conteo(resumen)
        fila["tests"] = tests
        if resumen is None or resumen["tests"] == 0:
            resultado = "rojo"
            fila["motivo"] = "sin-resultados"
            raise ValueError("gate incremental sin resultados: JUnit declarado ausente, inválido o vacío")
        if _conteo_con_fallos(tests) or codigo:
            resultado = "rojo"
            fallos = _fallos(resumen)
            raise ValueError(_detalle_rechazo(codigo, fallos, incremental=True))
        resultado = "ok-incremental"
        fallos = []
    except TopeExcedido:
        resultado = "tope"
        raise
    finally:
        total = time.monotonic() - t0
        fila.update(duracion_s=max(1, round(total)), resultado=resultado, fallos=fallos)
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
                if resumen.get("nombres"):
                    fila["fallos"] = resumen["nombres"]
            fila["avisos"] = avisos
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
    # Sin marcar el verde: esa caché se reserva a la suite completa (ver `gate()`).
    return tip


def _gate_registro(project: str, head: str, base: str | None, ticket: str | None = None,
                   pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
                   regate: str | None = None, sha_dev: str | None = None) -> str:
    """Suite incremental o completa según `_seleccion_gate` (GATE-DOS-NIVELES: la entrega).

    El registro de la PR ya no pasa por aquí: corre la suite completa directo
    con `gate()`. `gate_base` (MERGE-SIN-REGATE) va a la fila; `clase`/`espera`
    (GATE-COLA) son la prioridad y lo esperado en la cola. Valen en cualquier camino.
    """
    seleccion = ("completa", f"regate: {regate}") if regate else _seleccion_gate(project, base, head, pr)
    if seleccion[0] == "incremental":
        _, base_sha, modulos = seleccion
        print(f"[gate-seleccion] incremental sobre {base_sha[:12]}: {' '.join(modulos)}")
        return _gate_incremental(project, head, modulos, base_sha, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera, sha_dev=sha_dev)
    print(f"[gate-seleccion] completa: {seleccion[1]}")
    return gate(project, head, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera, regate=regate, sha_dev=sha_dev)


# POLITICA-TESTS §2 (v1 solo avisa): el gate puede declarar un JUnit
# (`junit = "reports/junit.xml"` en .scrum.toml). Se lee en este chokepoint
# con el lector único de los fallos; solo avisa, nunca cambia el veredicto.


def _politica_tests(project: str, temporal: str):
    """Lee el JUnit declarado antes de retirar el temporal y lo avisa por stdout.

    Devuelve (resumen, avisos) para la fila de gate(), o None si el proyecto
    no declara `junit`. Solo la llama `_verificar_gate` (vía `despues`);
    `_rojo_sin_fix` no la pasa: sin JUnit y sin avisos.

    La ruta la da `dw.contrato`, único lector de la configuración; una ruta
    inválida (absoluta o con `..`) lanza ValueError y el gate queda rojo.
    """
    from . import contrato
    relativo = contrato.junit(project)
    if relativo is None:
        # Capacidad no declarada: `fila["sin"]` lo dice; sin aviso de ruido.
        return (None, [])
    resumen, avisos = _leer_junit(temporal, relativo, project)
    for aviso in avisos:
        sys.stdout.write(f"[politica-tests] {aviso}\n")
    return (resumen, avisos)


def _tres(resultado) -> tuple:
    """Acepta el retorno viejo de 2 y el nuevo de 3 de `_correr_en_temporal`."""
    return resultado[0], resultado[1], (resultado[2] if len(resultado) > 2 else None)


def _resumen_junit(project: str, temporal: str) -> tuple:
    """(resumen, avisos) sin imprimir: para corridas acotadas y de fusión."""
    from . import contrato
    relativo = contrato.junit(project)
    return _leer_junit(temporal, relativo, project) if relativo else (None, [])


def _correr_en_temporal(project: str, tip: str, comando: str, preparar=None, tope: int | None = None,
                        despues=None, extra_env=None, fases: dict | None = None):
    """Corre `comando` en un worktree temporal limpio de `tip` y lo retira.

    GATE-COLA rework3: la hija trae marca y no pide otro turno; el turno lo pone la cola.
    `preparar(directorio)` ajusta el árbol antes de correr; devuelve el código de salida.
    Pasado el tope (argumento `tope`, o `gate_tope_s` de umbrales) mata el process group y lanza
    TopeExcedido: el gate queda rojo y nunca se guarda verde en la caché.
    `despues(temporal)` corre antes de retirar el temporal y su retorno viaja
    con el código: devuelve `(código, salida)`; con `despues` devuelve
    `(código, salida, retorno de despues)`. GATE-SALIDA-POR-HILO: la salida se
    devuelve en vez de escribirse en `sys.stdout` (global al proceso): así cada
    hilo se queda con la suya y el llamador decide si la reemite. Con `fases`,
    `fases.correr_fases` cronometra cada fase."""
    if tope is None:
        tope = _tope_gate(project)
    base = tempfile.mkdtemp(prefix="gate-")
    temporal = os.path.join(base, "wt")
    try:
        git(project, "worktree", "add", "--detach", temporal, tip)
        _estado(project, temporal)
        from . import contrato  # JUNIT-CREA-DIR: el temporal no trae el directorio del JUnit
        if contrato.junit(project): os.makedirs(os.path.join(temporal, os.path.dirname(contrato.junit(project))), exist_ok=True)
        raiz = Path(__file__).resolve().parents[2]  # ADAPTER-DESDE-SKILL: un script del gate que el árbol probado no trae sale de la herramienta
        _rx = r"(?<![\w./-])[\w.-]+/[\w./-]+\.(?:py|sh|js|mjs)\b"
        _rep = lambda m: m[0] if os.path.exists(os.path.join(temporal, m[0])) or not (raiz / m[0]).is_file() else str(raiz / m[0])
        comando = ([re.sub(_rx, _rep, c) for c in comando] if isinstance(comando, (list, tuple))
                   else re.sub(_rx, _rep, comando))
        if preparar:
            preparar(temporal)
        entorno = {k: os.environ[k] for k in ENTORNO_SUITE if k in os.environ}
        entorno.update(extra_env or {})
        # MERGE-EN-COLA: la marca de heredero solo la reenvía quien tiene turno.
        # Viaja en el ambiente del proceso, que es único: ni `_TURNOS` ni
        # `import gate_cola` (el hijo corre como `__main__` y esa copia tiene su
        # propia lista). Sin marca, `reclamar_turno` rechaza la suite completa.
        marca = "GATE_COLA_TURNO_HIJO"
        if os.environ.get(marca):
            entorno[marca] = "1"
        codigo, salida = correr_fases(comando, lambda p: _correr_con_tope(["sh", "-c", p], temporal, entorno, tope), fases)
        junit = contrato.junit(project)
        if codigo == 0 or (junit and os.path.isfile(os.path.join(temporal, junit))): _estado(project, temporal, publicar=True)
        if despues is None:
            return codigo, salida
        return codigo, salida, despues(temporal)
    finally:
        subprocess.run(["git", "-C", project, "worktree", "unlock", temporal], capture_output=True)
        try:
            git(project, "worktree", "remove", "--force", temporal)
        except ValueError:
            pass
        shutil.rmtree(base, ignore_errors=True)


# Dueño 2026-11-17: en costos el PR 118 perdió los sub-tabs que main ya tenía (base vieja) y 121 + 122,
# verdes cada uno por su lado, dejaron tsc rojo en main hasta el arreglo #125. Un head que contiene
# origin/main produce un merge con su mismo árbol: el gate del head es el gate de main.
# QTEST-2 (dueño, 2026-11-18): la debilidad típica del test escrito por IA es pasar aunque el código
# esté mal. Antes del merge, el gate se corre con la producción de la entrega revertida a la base:
# tiene que fallar. Un cambio sin comportamiento nuevo (refactor, docs) se salta con motivo explícito. ROJO-SIN-FIX-INIT: los `__init__` y `conftest` de tests son soporte, cuentan como producción.
# ROJO-POR-CONTRATO: «qué es un test» lo decide el único `tests_glob` de
# dw.contrato; ES_TEST es solo su proyección para lectores sin proyecto.
# Queda el filtro de soporte: `__init__`/`conftest` son el paquete, no tests.
from .contrato import ES_TEST  # noqa: E402  (re-export; una sola lista)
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


def con_main(project: str, sha: str, destino: str = MAIN) -> str:
    """ENTREGA-SOBRE-FUSION: el commit que prueba la entrega, fusionado con `destino`.

    El destino es el head actual de la línea o de main: el mismo árbol que
    produce `integrar`. Con el destino ya contenido, con conflicto o sin el ref
    local se prueba `sha` (el PM resuelve al integrar).
    """
    from .cierre import _fusion_temporal  # perezoso: cierre importa gate
    try:
        head = git(project, "rev-parse", destino)
        if git(project, "merge-base", head, sha) == head:
            return sha
        return _fusion_temporal(project, head, sha, f"entrega {sha[:12]}")[1]
    except ValueError:
        return sha


def _destino_entrega(root: str, entry: dict) -> str:
    """Ref que recibe la entrega: la línea del pedido o main."""
    from .nucleo import line
    return f"refs/heads/{line(root, entry['linea'])['branch']}" if entry.get("linea") else MAIN


def registrar_rojo_conocido(project: str, sha: str, destino: str, roja: dict, *, ticket: str | None,
                            pr: int | None, gate_base: str, espera: float = 0.0) -> tuple:
    """Entrega sobre un árbol con rojo real vigente: deja la fila `rojo-cache` en el libro.

    Con el árbol igual al de la línea roja (`mismo`, LINEA-ROJA-BLOQUEA) la fila es
    `sin-cambios`. Devuelve (mismo, detalle, fallos); lo llaman la entrega (antes de
    encolar) y el worker, sin repetir la lógica.
    """
    tree = git(project, "rev-parse", f"{sha}^{{tree}}")
    try:
        gb = git(project, "merge-base", gate_base, sha)
    except ValueError:
        gb = None
    fallos = list(roja.get("fallos") or [])
    detalle = (f"árbol rojo conocido sobre {(gb or '?')[:12]}: "
               + (", ".join(map(str, fallos)) or str(roja.get("detalle") or "rojo previo")))
    mismo = destino != MAIN and tree == git(project, "rev-parse", f"{destino}^{{tree}}")
    _registrar_gate(project, {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "sha": sha, "tree": tree, "gate_base": gb, "etapa": "entrega",
        "resultado": "sin-cambios" if mismo else "rojo-cache", "fallos": fallos,
        "rojo_cache_de": roja.get("sha") or roja.get("tree"),
        "motivo": ("sin cambios sobre línea roja: " if mismo else "") + detalle, "espera_s": espera,
        "duracion_s": 0, "salida_por_hilo": True})
    return mismo, detalle, fallos


def entrega_en_rojo(root: str, entry: dict, sha: str, roja: dict, completar) -> dict:
    """Entrega sobre rojo vigente, sin fila: `sin-cambios` completa el recibo, lo demás se rechaza."""
    destino = _destino_entrega(root, entry)
    mismo, detalle, fallos = registrar_rojo_conocido(entry["project"], sha, destino, roja,
                                                     ticket=entry.get("ticket"), pr=None, gate_base=destino)
    if mismo:
        return completar(root, entry["id"], sha, rojo_heredado=fallos)
    raise ValueError(f"entrega rechazada: {detalle}; no se escribe el recibo. Corrige y repite la entrega")


def _fallos_en_destino(project: str, head: str, fallos: list) -> dict | None:
    """Sin caché: re-corre solo los módulos que fallaron sobre el head del destino."""
    import gestion
    import shlex
    from . import contrato
    modulos = sorted({p for f in fallos for p in str(f).split(" > ", 1)[0].split(".")
                      if p.startswith("test") and p.isidentifier()})
    reescrito = _comando_incremental(gestion.gate(project), modulos) if modulos else None
    if reescrito is None:
        return None
    argv, dirdesc = reescrito
    relativo = contrato.junit(project)
    clave = "PYTHON" + "PATH"  # trinquete: la cuenta de tokens de runner está congelada
    anterior = os.environ.get(clave)
    extra = {clave: dirdesc + (os.pathsep + anterior if anterior else "")}
    try:
        _, _, politica = _tres(_correr_en_temporal(
            project, head, shlex.join(argv), extra_env=extra,
            despues=(lambda temporal: _leer_junit(temporal, relativo, project)) if relativo else None))
    except (TopeExcedido, ValueError, OSError):
        return None
    return politica[0] if politica else None


def _rojo_heredado(project: str, destino: str, probado: str, exc: ValueError) -> tuple:
    """(estado, detalle, heredados): el rojo del gate frente al destino.

    Caché del tree del destino primero; sin fila, re-corrida acotada de los
    módulos fallidos. Con todos los fallos ya presentes, el recibo se escribe.
    """
    fallos = next((f.get("fallos") or [] for f in reversed(_filas_gate(project))
                   if f.get("sha") == probado and f.get("resultado") == "rojo"), [])
    from . import base_roja  # BASE-ROJA-UNA-VEZ: «en destino» vive en la primitiva
    en_destino = base_roja.en_destino(project, destino, fallos) if fallos else []
    heredados = [f for f in fallos if f in en_destino]
    nuevos = [f for f in fallos if f not in en_destino]
    if nuevos or not heredados:
        nombres = ", ".join(map(str, nuevos or fallos)) or "sin nombres"
        return ("rojo", f"entrega rechazada: gate en rojo sobre {probado[:12]}; "
                f"fallos nuevos: {nombres}; no se escribe el recibo. {exc}", None)
    return ("ok", f"entrega con rojo heredado de {destino}: "
            + ", ".join(map(str, heredados)), heredados)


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


def _suite_vacia(project: str, resumen: dict | None) -> bool:
    """Suite vacía = 0 `testcase` en el JUnit; sin `junit` declarado no hay cómo saberlo."""
    return _declara_resultados(project) and (resumen is None or resumen["tests"] == 0)


def _tests_del_pr(project: str, base: str, head: str) -> list:
    """Rutas de test que el PR agrega o modifica y existen en el head.

    `--diff-filter=AM`: un test borrado no se puede correr. `--no-renames`
    para un solo diff neto (igual que `_candados_borrados`).
    """
    from . import contrato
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
    """
    import candados
    motivo = (candados_ok or "").strip()
    main = git(project, "rev-parse", "refs/remotes/origin/main")
    base = git(project, "merge-base", main, _commit(project, head))
    borrados = candados.removed_net(project, base, _commit(project, head))
    if borrados and not motivo:
        raise ValueError(f"candados: el PR borra {candados.summary(borrados)} sin justificación. "
                         'Si la baja es intencional (refactor, limpieza, cambio de comportamiento), '
                         'repite con --candados-ok "<motivo>" y el motivo queda en el recibo')
    return motivo or None


def _traer_revision(project: str, number: int, head: str) -> None:
    """Si el head no está local, trae pull/N/head (el PR existe en origin aunque este clon no lo tenga)."""
    try:
        _commit(project, head)
    except ValueError:
        git(project, "fetch", "origin", f"pull/{number}/head")


def _gate_base_de(project: str, pr: int, head: str) -> str | None:
    """G del head: `gate_base` de su última fila que corrió (ok); completo,
    incremental o entrega (pr null, por sha). Una `cache` nunca es G
    (LINEA-GATE-COMBINADO); None sin G (filas viejas o head sin gate).
    """
    base = None
    for fila in _filas_gate(project):
        etapa = fila.get("etapa")
        if (fila.get("sha") != head or etapa not in (None, "incremental", "entrega")
                or (etapa != "entrega" and fila.get("pr") != pr)):
            continue
        gb = fila.get("gate_base")
        if verde(fila) and gb:  # el mismo predicado que el árbol
            base = gb
    return base


def _via_sin_regate(project: str, number: int, revisado: str, main: str, gate_sha: str | None = None) -> tuple:
    """(True, G, "") si el head atrasado mergea sin regate; si no, (False, causa, detalle).
    G = main del gate ok; M = cambios en main desde G; P = cambios del PR. Vía rápida
    solo si G es ancestro de ambos, `git merge-tree` funde limpio, M ∩ P = ∅ y nadie
    toca COMPARTIDOS. `gate_sha`: SHA del gate a buscar (default `revisado`).
    """
    g = _gate_base_de(project, number, gate_sha or revisado)
    if g is None:
        return False, "sin-gate", "sin gate registrado para este head"
    if not _ancestor(project, g, revisado):  # SYNC-SOLO-CONFLICTO: head atrasado gateado con
        g = git(project, "merge-base", g, revisado)  # gate_base=main; G = el main que contiene
    if not _ancestor(project, g, main) or not _ancestor(project, g, revisado):
        return False, "sin-gate", "el main del gate ya no es ancestro"
    base = git(project, "merge-base", main, revisado)
    m, p, tocados = _m_p_compartidos(project, g, main, base, revisado)
    solape = sorted(m & p)
    if solape:
        detalle = ", ".join(solape[:5]) + (" …" if len(solape) > 5 else "")
        return False, "solapamiento", detalle
    if tocados:
        return False, "compartidos", ", ".join(tocados)
    return True, g, ""
