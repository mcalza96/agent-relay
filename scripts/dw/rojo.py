"""Rojo-sin-fix reutilizable (ROJO-REUSO): veredicto cacheado que vale aunque
main haya avanzado sin tocar el PR, y un registro a la vez por head.

Extraído de dw/gate (mismo patrón que dw/fallos en GATE-FALLOS):
gate re-exporta estos nombres, así que `dw_gate._x` sigue resolviendo.
Este módulo solo importa stdlib arriba; todo lo de `gate` se accede perezoso
vía `_puerta()` para no crear un ciclo y para que los dobles que parchean
`dw_gate.*` sigan viendo las llamadas.
"""
from __future__ import annotations

import fnmatch
import json
import os
import re
import sys
import time
from datetime import datetime, timedelta
from pathlib import Path


def _puerta():
    """El módulo dw/gate, ya cargado a la hora de correr."""
    from . import gate
    return gate


def _m_p_compartidos(project: str, m_desde: str, m_hasta: str,
                     p_desde: str, p_hasta: str) -> tuple:
    """(M, P, tocados): chokepoint de la regla M ∩ P = ∅ (ROJO-REUSO).

    M = archivos que cambió main entre sus dos puntos; P = los del PR entre
    los suyos; tocados = COMPARTIDOS ∩ (M ∪ P), ordenados. La llaman los dos:
    `_via_sin_regate` exige además que tocados esté vacío; el reúso del
    rojo-sin-fix ignora ese tercer conjunto (el rojo acotado no lee la
    config del gate: corre el comando del contrato).
    """
    from . import contrato
    _g = _puerta()
    m = {l for l in _g.git(project, "diff", "--name-only", "--no-renames", m_desde, m_hasta).splitlines()
         if l.strip()}
    p = {l for l in _g.git(project, "diff", "--name-only", "--no-renames", p_desde, p_hasta).splitlines()
         if l.strip()}
    globs = contrato.compartidos(project)
    return m, p, sorted(f for f in (m | p)
                        if any(fnmatch.fnmatchcase(f, g) for g in globs))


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


def _ruta_cache_rojo(project: str) -> Path:
    """Ruta de la caché de rojo-sin-fix por par (base, head)."""
    g = _puerta()
    return Path(g.git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-rojo-verde"


def _rojo_cacheado(project: str, base: str, head: str) -> str | None:
    """Veredicto cacheado para el par (base, head), o None si nunca corrió."""
    ruta = _ruta_cache_rojo(project)
    if not ruta.is_file():
        return None
    for linea in ruta.read_text().splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict) and fila.get("base") == base and fila.get("head") == head:
            return fila.get("veredicto")
    return None


def _cachear_rojo(project: str, base: str, head: str, veredicto: str, motivo: str | None = None) -> None:
    fila: dict = {"base": base, "head": head, "veredicto": veredicto}
    if motivo is not None:
        fila["motivo"] = motivo
    with _ruta_cache_rojo(project).open("a") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")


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


# ROJO-POR-CONTRATO: un test que no carga no detecta nada. El veredicto sale
# del JUnit (solo `error`, ningún `failure`) y la regla de carga compara nombres
# de archivo del mensaje con los que el PR agrega, sin mirar el lenguaje.


def _error_de_carga(salida: str) -> bool:
    """¿La salida huele a «no carga» y no a fallo de aserción? (default sin JUnit)."""
    texto = (salida or "").lower()
    return "error" in texto and "fail:" not in texto


def _mensaje_carga(salida: str) -> str:
    """La línea de error para el rechazo «el test no carga sobre la base: <mensaje>»."""
    lineas = [l.strip() for l in (salida or "").splitlines() if l.strip()]
    con_error = [l for l in lineas if "error" in l.lower()
                 and not l.startswith(("FAILED", "Ran ", "OK"))]
    if con_error:
        return con_error[-1]
    utiles = [l for l in lineas if not l.startswith("JUnit:")]
    return utiles[-1] if utiles else "el test no carga"


def _carga_legitima(project: str, base: str, head: str, mensajes) -> list:
    """Cada error debe citar un nombre que el diff agrega (archivo nuevo o
    identificador nuevo en producción, no test); si uno no, fail-closed."""
    from . import contrato
    _g = _puerta()
    pal = lambda s: set("".join(c if c.isalnum() or c == "_" else " " for c in s).split())
    if isinstance(mensajes, str): mensajes = [mensajes]
    try:
        diff = _g.git(project, "diff", "--name-status", "--no-renames", f"{base}...{head}").splitlines()
    except ValueError:
        return []
    agregados, vistos = set(), []
    for estado, sep, ruta in (l.partition("\t") for l in diff):
        ruta, estado = (ruta or estado), (estado if sep else "A")  # doble viejo: línea plana
        if estado == "A": agregados |= {Path(ruta).name, Path(ruta).stem}
        if estado in ("A", "M") and not contrato.es_test(project, ruta):
            # Un archivo agregado no existe en la base: no se le hace `show`
            # sobre ella; todas sus palabras son nuevas por definición (regla b).
            antes = set() if estado == "A" else pal(_g.git(project, "show", f"{base}:{ruta}"))
            vistos.append((antes, pal(_g.git(project, "show", f"{head}:{ruta}"))))
    buenos = set()
    for mensaje in mensajes:
        n = next((x for c in set(re.findall(r"['\"]([^'\"]+)['\"]", mensaje or ""))
                  for x in dict.fromkeys((Path(c).name, Path(c).stem))
                  if x in agregados or any(x not in b and x in h for b, h in vistos)), None)
        if not n: return []
        buenos.add(n)
    buenos = sorted(buenos)
    if buenos:
        sys.stdout.write(f"[rojo-sin-fix] el test importa {', '.join(repr(m) for m in buenos)}, "
                         "que agrega el PR: sin el fix no carga (rojo legítimo)\n")
    return buenos


def _correr_rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                         pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """Corre el rojo acotado para (base, head): el llamador ya tomó el candado del head.

    Movido de dw/gate sin cambiar la lógica: solo corre bajo el candado y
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
    if not rutas:
        if _g._solo_prosa(project, base, head): return None  # ROJO-PROSA: solo prosa, no corre el rojo
        raise ValueError(
            "rojo sin el fix: el PR no agrega ni modifica tests ejecutables sobre la base. "
            "Agrega al menos un test que falle sin el fix, o declara la excepción de refactor "
            'sin cambio de comportamiento con --sin-rojo "<motivo>" en registrar-pr; no se registra')
    from . import contrato
    declarado = contrato.rojo(project) is not None
    comando, extra, corridos = contrato.comando_rojo(project, rutas)
    if comando is None:
        return None  # renuncia en [gate_sin]: no corre el rojo (punto 4)
    muestra = ", ".join(corridos[:3]) + (" …" if len(corridos) > 3 else "")

    def fila(resultado, motivo=None):
        _g._fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, resultado, motivo,
                      base=base, head=head, cache=None)

    def detecta():
        fila("rojo")
        _g._cachear_rojo(project, base, head, "detecta")
        return None

    def rechaza_vacio():
        fila("vacia")
        raise ValueError(
            "rojo sin el fix: la corrida acotada sobre la base no corrió ningún test "
            f"(código {codigo}) sobre ({muestra}): el candado pasaría sin haber probado nada. "
            "Agrega un test que detecte el cambio, o declara la excepción con "
            '--sin-rojo "<motivo>" en registrar-pr; no se registra')

    def rechaza_carga(mensaje):
        fila("carga", mensaje)
        raise ValueError(f"rojo sin el fix: el test no carga sobre la base: {mensaje}. "
                         "Arregla la carga del test (un test que no carga no prueba nada); "
                         "no se registra")

    def rechaza_pasa():
        fila("ok")
        raise ValueError(f"rojo sin el fix: los tests del PR pasan sobre la base ({muestra}). "
                         "Ningún test detecta el cambio: agrega uno que falle sin él, o declara "
                         'la excepción con --sin-rojo "<motivo>" en registrar-pr; no se registra')

    def superponer(directorio: str) -> None:
        for ruta in rutas:
            destino = Path(directorio, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(_g.git(project, "show", f"{head}:{ruta}"))

    try:
        codigo, salida, politica = _g._tres(_g._correr_en_temporal(
            project, base, comando, superponer, extra_env=extra,
            despues=lambda temporal: _g._resumen_junit(project, temporal)))
        if salida:
            sys.stdout.write(salida)
    except _g.TopeExcedido:
        fila("tope")
        raise ValueError("rojo sin el fix: la corrida acotada excedió el tope; no prueba nada "
                         "y no se registra") from None

    resumen = politica[0] if politica else None
    if declarado and resumen is not None:
        if resumen.get("tests", 0) == 0:
            rechaza_vacio()
        errores = resumen.get("errores", 0)
        mensajes = resumen.get("errores_mensajes") or []
        if errores and not _carga_legitima(project, base, head, mensajes):
            malos = [m for m in mensajes if not _carga_legitima(project, base, head, [m])]
            rechaza_carga(f"{len(malos)} de {errores} errores no es legítimo: "
                          f"{malos[0] if malos else next(iter(mensajes), 'sin mensaje')}")
        if resumen.get("fallos", 0) or errores:
            return detecta()
        return rechaza_pasa()
    # Punto 4: sin `rojo` declarado sigue el default de hoy hasta GATE-NUCLEO.
    if codigo == 5 or "Ran 0 tests" in (salida or ""):
        rechaza_vacio()
    if codigo != 0 and _error_de_carga(salida):
        mensaje = _mensaje_carga(salida)
        if _carga_legitima(project, base, head, mensaje):
            return detecta()
        rechaza_carga(mensaje)
    if codigo == 0:
        rechaza_pasa()
    return detecta()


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
    corrida se excluye por sha + inicio. Extraído de gate como el resto de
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
    completas = _completas(os.path.join(gestion_dir, ".sesiones", _puerta().GATES))
    if completas is None:
        return False
    a, b = intervalo
    propia = (fila.get("sha"), fila.get("inicio"))
    return any(clave != propia and a <= fin and ini <= b for clave, ini, fin in completas)


_COMPLETAS: dict = {}


def _completas(ruta: str):
    """Intervalos de las filas completas del libro, leídos una vez por versión.

    GATE-ROJOS-SIN-RELECTURA: `verde()` se llama por fila; releer y parsear el
    libro entero en cada llamada volvía cuadrática la clasificación de rojos
    (horas bajo el candado de base roja). El libro se lee por la `Memoria` común
    de `registros` (sin cambios no abre; un append lee solo lo agregado) y los
    intervalos se recalculan solo si esa versión cambia. None si no se puede leer.
    """
    import registros
    gestion_dir = os.path.dirname(os.path.dirname(ruta))
    try:
        memo = registros.memoria(gestion_dir, "gates")  # la misma que `_filas_gate`
        todas = memo.filas_jsonl()
        os.stat(ruta)
    except (OSError, ValueError):
        return None
    version = (memo.ino, memo.mtime_ns, memo.offset)
    hit = _COMPLETAS.get(ruta)
    if hit and hit[0] == version:
        return hit[1]
    filas = [f for f in todas if f.get("modo") == "completa"]
    completas = []
    for otra in filas:
        iv = _intervalo_gate(otra)
        if iv:
            completas.append(((otra.get("sha"), otra.get("inicio")), iv[0], iv[1]))
    _COMPLETAS.clear()
    _COMPLETAS[ruta] = (version, completas)
    return completas
