#!/usr/bin/env python3
"""Rojo-sin-fix reutilizable (ROJO-REUSO): veredicto cacheado que vale aunque
main haya avanzado sin tocar el PR, y un registro a la vez por head.

Extraído de `dw/gate.py` (mismo patrón que `dw/fallos.py` en GATE-FALLOS):
`gate.py` re-exporta estos nombres, así que `dw_gate._x` sigue resolviendo.
Este módulo solo importa stdlib arriba; todo lo de `gate` se accede perezoso
vía `_puerta()` para no crear un ciclo y para que los dobles que parchean
`dw_gate.*` sigan viendo las llamadas.
"""
from __future__ import annotations

import fnmatch
import json
import os
import re
import shlex
import shutil
import sys
import time
from datetime import datetime, timedelta
from pathlib import Path


def _puerta():
    """El módulo `dw/gate.py`, ya cargado a la hora de correr."""
    from . import gate
    return gate


def _m_p_compartidos(project: str, m_desde: str, m_hasta: str,
                     p_desde: str, p_hasta: str) -> tuple:
    """(M, P, tocados): chokepoint de la regla M ∩ P = ∅ (ROJO-REUSO).

    M = archivos que cambió main entre sus dos puntos; P = los del PR entre
    los suyos; tocados = COMPARTIDOS ∩ (M ∪ P), ordenados. La llaman los dos:
    `_via_sin_regate` exige además que tocados esté vacío; el reúso del
    rojo-sin-fix ignora ese tercer conjunto (el rojo acotado no lee la
    config del gate: corre `python3 -m unittest` directo).
    """
    _g = _puerta()
    m = {l for l in _g.git(project, "diff", "--name-only", "--no-renames", m_desde, m_hasta).splitlines()
         if l.strip()}
    p = {l for l in _g.git(project, "diff", "--name-only", "--no-renames", p_desde, p_hasta).splitlines()
         if l.strip()}
    return m, p, sorted((m | p) & _g.COMPARTIDOS)


def _candado_rojo_ruta(project: str, head: str) -> str:
    """Candado propio por head: `.sesiones/rojo-<sha12>.lock` (ROJO-REUSO)."""
    import gestion
    return os.path.join(gestion.raiz_gestion(project), ".sesiones", f"rojo-{head[:12]}.lock")


# Un candado sin pid legible y viejo es huérfano (el dueño murió entre
# `mkdir` y escribir el pid, o el write falló y se ignoró): se reclama en vez
# de girar para siempre. 60 s: el dueño vivo escribe el pid en milisegundos;
# solo un muerto deja un candado mudo por un minuto.
_CANDADO_ROJO_HUERFANO_S = 60


def _tomar_candado_rojo(project: str, head: str) -> None:
    """Uno a la vez por PR: mkdir atómico + PID, con recuperación de huérfanos.

    Igual que `_tomar_candado` pero sobre la ruta propia del head y con
    espera corta (el segundo registro lee la caché del primero en vez de
    correr otra vez).
    """
    from pid_vivo import pid_vivo
    lock = _candado_rojo_ruta(project, head)
    os.makedirs(os.path.dirname(lock), exist_ok=True)
    pid_path = os.path.join(lock, "pid")
    while True:
        try:
            os.mkdir(lock)
            try:
                with open(pid_path, "w", encoding="utf-8") as f:
                    f.write(str(os.getpid()))
            except OSError:
                pass
            return
        except FileExistsError:
            pass
        try:
            with open(pid_path, encoding="utf-8") as f:
                dueno = int(f.read().strip())
        except (OSError, ValueError):
            dueno = 0
        if dueno == os.getpid():
            return
        if not dueno:
            try:
                antiguedad = time.time() - os.stat(lock).st_mtime
            except OSError:
                continue
            if antiguedad <= _CANDADO_ROJO_HUERFANO_S:
                time.sleep(0.2)
                continue
            try:
                os.remove(pid_path)
            except OSError:
                pass
            try:
                os.rmdir(lock)
            except OSError:
                pass
            continue
        if not pid_vivo(dueno):
            try:
                os.remove(pid_path)
            except OSError:
                pass
            try:
                os.rmdir(lock)
            except OSError:
                pass
            continue
        time.sleep(0.2)


def _soltar_candado_rojo(project: str, head: str) -> None:
    lock = _candado_rojo_ruta(project, head)
    pid_path = os.path.join(lock, "pid")
    try:
        with open(pid_path, encoding="utf-8") as f:
            propio = f.read().strip() == str(os.getpid())
    except (OSError, ValueError):
        propio = False
    if propio:
        try:
            os.remove(pid_path)
        except OSError:
            pass
    try:
        os.rmdir(lock)
    except OSError:
        pass


def _reuso_rojo_vale(project: str, b0: str, h0: str, b1: str, h1: str) -> bool:
    """True si el veredicto cacheado (B0, H0) vale para (B1, H1) (ROJO-REUSO).

    Vale si el conjunto de tests DEL PR es el mismo en ambos pares (lo que
    dice el ticket: los blobs de los módulos de test de H1 son iguales a los
    de H0): `_tests_del_pr(B0, H0)` vs `_tests_del_pr(B1, H1)`, no vacío y con
    blobs idénticos (`git rev-parse H:ruta`). Un PR sin tests propios nunca
    reusa un veredicto ajeno: corre y falla por falta de tests. Además ningún
    archivo que cambió en main entre B0 y B1 toca lo que prueba el PR: la
    misma regla M ∩ P = ∅ de `_via_sin_regate`, sin COMPARTIDOS, vía
    `_m_p_compartidos`. Ante cualquier duda git (diff imposible, sin
    merge-base, blob ilegible): False, se corre de nuevo (fail-closed).
    """
    _g = _puerta()
    try:
        t0 = _g._tests_del_pr(project, b0, h0)
        t1 = _g._tests_del_pr(project, b1, h1)
    except ValueError:
        return False
    if not t0 or t0 != t1:
        return False
    try:
        for ruta in t0:
            if _g.git(project, "rev-parse", f"{h0}:{ruta}") != _g.git(project, "rev-parse", f"{h1}:{ruta}"):
                return False
    except ValueError:
        return False
    try:
        p_desde = _g.git(project, "merge-base", b1, h1)
    except ValueError:
        p_desde = b1
    try:
        m, p, _tocados = _m_p_compartidos(project, b0, b1, p_desde, h1)
    except ValueError:
        return False
    return not (m & p)


def _veredicto_rojo_reutilizable(project: str, base: str, head: str) -> tuple:
    """(veredicto, cache) para (base, head): exacto o reusado, o (None, None).

    "exacta": el par ya corrió; "reuso": otro par cacheado (B0, H0) con
    veredicto "detecta" que `_reuso_rojo_vale` da por bueno para este par.
    Solo "detecta" se reusa: la excepción exige su motivo en cada registro.
    """
    _g = _puerta()
    veredicto = _g._rojo_cacheado(project, base, head)
    if veredicto is not None:
        return veredicto, "exacta"
    ruta = _g._ruta_cache_rojo(project)
    if not ruta.is_file():
        return None, None
    for linea in ruta.read_text().splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if not isinstance(fila, dict) or fila.get("veredicto") != "detecta":
            continue
        b0, h0 = fila.get("base"), fila.get("head")
        if not b0 or not h0 or (b0, h0) == (base, head):
            continue
        if _reuso_rojo_vale(project, b0, h0, base, head):
            return "detecta", "reuso"
    return None, None


def _responde_cache_rojo(project: str, base: str, head: str, *, ticket: str | None = None,
                         pr: int | None = None, motivo: str | None = None) -> tuple:
    """Si hay veredicto reusable para (base, head), deja su fila y devuelve (True, respuesta).

    Un solo lugar para el chequeo de caché que `_rojo_sin_fix` hace antes y
    después del candado (doble chequeo): respuesta None (detecta, fila "rojo")
    o el motivo (excepción, que exige motivo declarado en este registro: sin
    él raise ValueError, igual que antes). Sin veredicto reusable:
    (False, None) y el llamador corre el rojo de verdad.
    """
    _g = _puerta()
    veredicto, cache = _veredicto_rojo_reutilizable(project, base, head)
    if veredicto == "detecta":
        _g._fila_rojo(project, ticket, pr, datetime.now().astimezone().isoformat(timespec="seconds"),
                      _g._carga_1m(), 0.0, "rojo", base=base, head=head, cache=cache)
        return True, None
    if veredicto == "excepcion":
        if motivo is None:
            raise ValueError("rojo sin el fix: el par ya quedó exceptuado pero la excepción se declara "
                             'en cada registro con --sin-rojo "<motivo>"; no se registra')
        return True, motivo
    return False, None


# ROJO-IMPORT (dueño 2026-11-21): un test que no carga sobre la base no es
# rojo. La corrida acotada usa el mismo directorio de descubrimiento que la
# suite completa (stems + PYTHONPATH=dirdesc, igual que el gate incremental);
# y un error de carga (`_FailedTest` / ImportError al importar el módulo)
# rechaza con «el test no carga sobre la base: <error>», salvo que el módulo
# ausente sea justo lo que agrega el PR (rojo legítimo, y lo dice).
_AUSENTE_RE = re.compile(r"No module named '([\w.]+)'")
_NOMBRE_RE = re.compile(r"cannot import name '([\w.]+)' from '([\w.]+)'")


def _seleccion_tests(project: str, rutas: list) -> tuple:
    """(tests, plantilla): con `rojo`, los que matcheen `tests_glob`; sin él, los de hoy.

    Sin la clave rige el comando por defecto y se devuelven
    módulos punteados: agent-relay no cambia. Con `rojo` se entregan rutas de
    archivo, sin mirar el lenguaje, para superponerlas y pasarlas al comando.
    """
    import gestion
    # Un proceso puede traer un `gestion` viejo sin los lectores nuevos y los
    # fixtures usan stubs sin ellos: sin lector rige el default de hoy.
    lector = getattr(gestion, "rojo", None)
    plantilla = lector(project) if lector is not None else None
    if plantilla is None:
        return sorted(p[:-3].replace("/", ".") for p in rutas if p.endswith(".py")), None
    lector_glob = getattr(gestion, "tests_glob", None)
    valor_glob = lector_glob(project) if lector_glob is not None else None
    globs = (valor_glob or "scripts/tests/test_*.py").split(",")
    patrones = [g.strip() for g in globs if g.strip()]
    return sorted(p for p in rutas if any(fnmatch.fnmatch(p, g) for g in patrones)), plantilla


def _argv_rojo(project: str, rutas: list) -> tuple:
    """(comando, extra_env, corridos): la acotada con el dirdesc de la suite.

    Si el gate es discovery reescribible y todas las rutas del PR cuelgan
    directo del dirdesc, corre sus stems con la ruta del dirdesc (lo que
    carga en la completa carga en la acotada); si no, cae al punteado desde
    la raíz, como antes. Con `rojo` en la config, la plantilla manda.
    """
    _g = _puerta()
    import gestion
    modulos, plantilla = _seleccion_tests(project, rutas)
    if plantilla is not None:
        prueba = " ".join(shlex.quote(m) for m in modulos)
        if "{tests}" in plantilla:
            return plantilla.replace("{tests}", prueba), None, modulos
        return plantilla + (" " + prueba if prueba else ""), None, modulos
    comando_gate = gestion.gate(project)
    forma = _g._forma_descubrimiento(comando_gate)
    if forma is not None:
        dirdesc = forma[2]
        pref = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
        pys = [r for r in rutas if r.endswith(".py")]
        if pys and all(r.startswith(pref) and "/" not in r[len(pref):] for r in pys):
            stems = sorted(Path(r).stem for r in pys)
            reescrito = _g._comando_incremental(comando_gate, stems)
            if reescrito is not None:
                argv, dd = reescrito
                anterior = os.environ.get("PYTHONPATH")
                partes = [p for p in (anterior or "").split(os.pathsep) if p and p != dd]
                extra = {"PYTHONPATH": os.pathsep.join([dd] + partes)}
                return shlex.join(argv), extra, stems
    return "python3 -m unittest " + " ".join(modulos), None, modulos


def _es_solo_carga(salida: str, resumen: dict | None) -> bool:
    """True si la corrida no cargó módulos y ningún test falló de verdad.

    Los nombres de fallos salen del JUnit leído por ellector único.
    """
    _g = _puerta()
    if "_FailedTest" not in (salida or ""):
        return False
    fallos = (resumen or {}).get("nombres") or []
    if not fallos:
        # Sin `junit` declarado, el rojo acotado sigue leyendo los encabezados
        # del propio log para no confundir una aserción con un error de carga.
        fallos = re.findall(r"^(?:FAIL|ERROR): .+$", salida or "", re.MULTILINE)
    if not fallos:
        return True
    return all("_FailedTest" in f for f in fallos)


def _linea_error_carga(salida: str) -> str:
    """La línea del error de carga para el rechazo (el test no carga sobre la base: <error>)."""
    texto = salida or ""
    for patron in (_AUSENTE_RE, _NOMBRE_RE):
        hallado = patron.search(texto)
        if hallado:
            return hallado.group(0)
    for linea in reversed(texto.splitlines()):
        s = linea.strip()
        if re.fullmatch(r"\w*(Error|Exception)(:.*)?", s):
            return s
    return "el módulo de test no se pudo importar"


def _carga_del_pr(project: str, base: str, head: str, salida: str) -> list:
    """Módulos ausentes que el PR agrega, o [] (el carve-out del rojo legítimo).

    Sin el fix el test no puede cargar lo que el propio PR agrega: eso sí
    detecta el cambio. Cualquier otro ausente es un test roto, no un rojo.
    """
    _g = _puerta()
    ausentes = {m.group(1).split(".")[0] for m in _AUSENTE_RE.finditer(salida or "")}
    # Ambos grupos: el 1 es el submódulo importado (lo que agrega el PR), el 2 el paquete.
    ausentes |= {n.split(".")[-1] for m in _NOMBRE_RE.finditer(salida or "")
                 for n in m.groups()}
    if not ausentes:
        return []
    try:
        diff = _g.git(project, "diff", "--name-only", "--no-renames",
                      "--diff-filter=AM", f"{base}...{head}").splitlines()
    except ValueError:
        return []
    agregados = {Path(l.strip()).stem for l in diff if l.strip().endswith(".py")}
    return sorted(ausentes & agregados)


def _correr_rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                         pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """Corre el rojo acotado para (base, head): el llamador ya tomó el candado del head.

    Movido de `gate.py` sin cambiar la lógica: solo corre bajo el candado y
    con doble chequeo de caché, así que cada par corre una sola vez. Cada fila
    nueva trae `base`, `head` y `cache` None (se corrió de verdad).
    """
    _g = _puerta()
    motivo = (sin_rojo or "").strip() or None
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    carga = _g._carga_1m()
    t0 = time.monotonic()
    if motivo is not None:
        _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "excepcion", motivo,
                      base=base, head=head, cache=None)
        _g._cachear_rojo(project, base, head, "excepcion", motivo)
        return motivo
    rutas = _g._tests_del_pr(project, base, head)
    modulos = _g._modulos_de_rutas(project, rutas)
    if not modulos:
        if _g._solo_prosa(project, base, head): return None  # ROJO-PROSA: solo prosa, no corre el rojo
        raise ValueError(
            "rojo sin el fix: el PR no agrega ni modifica tests ejecutables sobre la base. "
            "Agrega al menos un test que falle sin el fix, o declara la excepción de refactor "
            'sin cambio de comportamiento con --sin-rojo "<motivo>" en registrar-pr; no se registra')
    if shutil.which("python3") is None:
        raise ValueError("rojo sin el fix: sin python3 no se pueden correr los tests del PR; no se registra")
    comando, extra, corridos = _argv_rojo(project, rutas)
    muestra = ", ".join(corridos[:3]) + (" …" if len(corridos) > 3 else "")

    # ROJO-SIN-FIX-GENERICO: con `rojo` se superponen los tests elegidos, sin
    # mirar el lenguaje; sin la clave se conserva la superposición de hoy.
    import gestion
    lector = getattr(gestion, "rojo", None)
    generico = lector is not None and lector(project) is not None
    a_superponer = corridos if generico else [r for r in rutas if r.endswith(".py")]

    def superponer(directorio: str) -> None:
        for ruta in a_superponer:
            destino = Path(directorio, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(_g.git(project, "show", f"{head}:{ruta}"))

    try:
        # QTEST-4 en el rojo acotado (fusión con main): la salida se captura
        # para detectar la suite vacía; un 0 tests con código 0 es un pase
        # vacuo, no un rojo confirmado.
        codigo, salida, politica = _g._tres(_g._correr_en_temporal(
            project, base, comando, superponer, extra_env=extra,
            despues=lambda temporal: _g._resumen_junit(project, temporal)))
        if salida:
            sys.stdout.write(salida)
    except _g.TopeExcedido:
        _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "tope",
                      base=base, head=head, cache=None)
        raise ValueError("rojo sin el fix: la corrida acotada excedió el tope; no prueba nada "
                         "y no se registra") from None
    resumen = politica[0] if politica else None
    # Sin capacidad `resultados`, el rojo acotado sigue juzgando por la salida.
    vacia = (_g._suite_vacia(project, resumen) if resumen is not None
             else codigo == 5 or "Ran 0 tests" in (salida or ""))
    if vacia:
        _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "vacia",
                      base=base, head=head, cache=None)
        raise ValueError(
            "rojo sin el fix: la corrida acotada sobre la base no corrió ningún test "
            f"(código {codigo}) sobre ({muestra}): el candado pasaría sin haber probado nada. "
            "Agrega un test que detecte el cambio, o declara la excepción con "
            '--sin-rojo "<motivo>" en registrar-pr; no se registra')
    if codigo != 0 and _es_solo_carga(salida, resumen):
        # ROJO-IMPORT: un test que no carga no detecta nada. Salvo que lo
        # ausente sea justo lo que agrega el PR: sin el fix no puede cargar
        # (rojo legítimo, y lo dice).
        propios = _carga_del_pr(project, base, head, salida)
        if propios:
            sys.stdout.write(f"[rojo-sin-fix] el test importa {', '.join(repr(m) for m in propios)}, "
                             "que agrega el PR: sin el fix no carga (rojo legítimo)\n")
            _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "rojo",
                          base=base, head=head, cache=None)
            _g._cachear_rojo(project, base, head, "detecta")
            return None
        error = _linea_error_carga(salida)
        _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "carga", error,
                      base=base, head=head, cache=None)
        raise ValueError(f"rojo sin el fix: el test no carga sobre la base: {error}. "
                         "Arregla la carga del test (un test que no carga no prueba nada); "
                         "no se registra")
    _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "ok" if codigo == 0 else "rojo",
                  base=base, head=head, cache=None)
    if codigo != 0:
        _g._cachear_rojo(project, base, head, "detecta")
        return None
    raise ValueError(f"rojo sin el fix: los tests del PR pasan sobre la base ({muestra}). "
                     "Ningún test detecta el cambio: agrega uno que falle sin él, o declara "
                     'la excepción con --sin-rojo "<motivo>" en registrar-pr; no se registra')


def _intervalo_gate(fila: dict):
    """[inicio, inicio + duracion_s + espera_s] de una fila, o None si no se puede.

    El código viejo restaba la espera de una corrida que ya la excluía, así que
    `duracion_s` puede ser 0: sumar `espera_s` cubre la corrida y, cuando vale 0,
    es cota superior (falla hacia cerrado). Lo que distingue una fila nueva no
    es su fecha sino el campo `salida_por_hilo`, así que no hay corte de tiempo.
    """
    inicio, dur = fila.get("inicio"), fila.get("duracion_s")
    if not inicio or dur is None:
        return None
    try:
        a = datetime.fromisoformat(inicio)
        return a, a + timedelta(seconds=float(dur) + float(fila.get("espera_s") or 0))
    except (ValueError, TypeError, OverflowError):
        return None


def _cruza_completa_pre_fix(fila: dict) -> bool:
    """¿Fila completa sin `salida_por_hilo` que cruza otra completa?

    Lee gates.jsonl (ruta que la fila conoce); nunca lo reescribe. La propia
    corrida se excluye por sha + inicio. Extraído de gate.py como el resto de
    este módulo; `GATES` se toma perezoso para no crear ciclo de import.
    """
    if fila.get("salida_por_hilo") or fila.get("modo") != "completa":
        return False
    intervalo = _intervalo_gate(fila)
    if intervalo is None:
        return False
    gestion_dir = fila.get("gestion")
    if not gestion_dir:
        return False
    try:
        with open(os.path.join(gestion_dir, ".sesiones", _puerta().GATES), encoding="utf-8") as f:
            filas = [f for f in (json.loads(l) for l in f if l.strip())
                     if isinstance(f, dict) and f.get("modo") == "completa"]
    except (OSError, ValueError):
        return False
    a, b = intervalo
    for otra in filas:
        if (otra.get("sha") == fila.get("sha")
                and otra.get("inicio") == fila.get("inicio")):
            continue
        otro_iv = _intervalo_gate(otra)
        if otro_iv and a <= otro_iv[1] and otro_iv[0] <= b:
            return True
    return False
