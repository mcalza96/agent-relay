"""F2: evidencia del humo por capacidad del puerto de harness.

`verificado` NO se declara en el adapter: se lee de
`<gestion>/.sesiones/harness-verificacion.jsonl`. Vive en su propio modulo
porque `harness.py` esta en el tope de 1000 lineas de la frontera (R5) y el
encargo no autoriza subir deuda. Misma capa (nucleo), sin nombres de harness:
el adapter se elige por datos (`BINARIO_HUMO`, `crear`).
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from datetime import datetime, timezone

import harness as puerto

CONOCIDAS = puerto.CONOCIDAS
TICKET_F2 = puerto.TICKET_F2
FECHA_EVIDENCIA = puerto.FECHA_EVIDENCIA
RUTA_EVIDENCIA = puerto.RUTA_EVIDENCIA
HUMO_CAPACIDADES = puerto.HUMO_CAPACIDADES
FRASE_HUMO = puerto.FRASE_HUMO
RESULTADO_OK = puerto.RESULTADO_OK
RESULTADO_FALLO = puerto.RESULTADO_FALLO
LANZAR, BASICA, HISTORIAL, INTERRUMPIR, BORRAR = (
    puerto.LANZAR, puerto.BASICA, puerto.HISTORIAL, puerto.INTERRUMPIR, puerto.BORRAR)


def _gestion_por_defecto():
    """Raiz de gestion: `SCRUM_GESTION` o la declarada en `.scrum.toml`."""
    declarado = os.environ.get("SCRUM_GESTION")
    if declarado:
        return os.path.abspath(declarado)
    ruta = os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "..", ".scrum.toml"))
    try:
        import tomllib
        with open(ruta, "rb") as f:
            valor = tomllib.load(f).get("gestion")
        if isinstance(valor, str) and valor:
            return os.path.abspath(valor)
    except (OSError, ValueError, ImportError):
        pass
    return None


def ruta_evidencia(gestion=None):
    """`<gestion>/.sesiones/harness-verificacion.jsonl` (acepta el `inbox`)."""
    base = gestion or _gestion_por_defecto()
    if not base:
        raise ValueError("sin gestion para la evidencia de harness")
    base = os.path.abspath(base)
    if os.path.basename(base) == "inbox":
        base = os.path.dirname(base)
    return os.path.join(base, ".sesiones", RUTA_EVIDENCIA)


def leer_evidencia(gestion=None):
    """Filas del jsonl de evidencia; [] si no existe o esta corrupto."""
    try:
        with open(ruta_evidencia(gestion), encoding="utf-8") as f:
            lineas = f.readlines()
    except (OSError, ValueError):
        return []
    filas = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except (TypeError, ValueError):
            continue
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def escribir_evidencia(fila, gestion=None):
    """Append de una fila; devuelve la ruta escrita."""
    ruta = ruta_evidencia(gestion)
    os.makedirs(os.path.dirname(ruta), exist_ok=True)
    with open(ruta, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    return ruta


def estados_por_evidencia(filas, nombre, version):
    """{capacidad: estado} solo con filas `ok` de (harness, version) exactos."""
    if not version:
        return {}
    estados = {}
    for fila in filas or []:
        if (fila.get("harness") == nombre and fila.get("version") == version
                and fila.get("resultado") == RESULTADO_OK
                and fila.get("capacidad") in CONOCIDAS):
            estados[fila["capacidad"]] = puerto.estado_verificado(
                fila.get("fecha") or FECHA_EVIDENCIA,
                fila.get("salida") or fila.get("evidencia") or "")
    return estados


def matriz_efectiva(mod, nombre, gestion=None, version=None):
    """Matriz declarada con el `verificado` leido de la evidencia (F2).

    Los `no-soporta` declarados se conservan; toda otra capacidad sin fila
    `ok` para la version actual queda `pendiente`. El estado no se decide
    en el codigo del adapter.
    """
    declarada = getattr(mod, "MATRIZ", None)
    if not isinstance(declarada, dict):
        declarada = getattr(mod, "CAPACIDADES", None)
    if not isinstance(declarada, dict):
        raise ValueError(f"{nombre}: sin MATRIZ declarada")
    filas = leer_evidencia(gestion)
    if version is None:
        versiones = [f.get("version") for f in filas
                     if f.get("harness") == nombre and isinstance(f.get("version"), str)]
        version = versiones[-1] if versiones else None
    estados = estados_por_evidencia(filas, nombre, version)
    resultado = {}
    for cap in sorted(CONOCIDAS):
        registro = declarada.get(cap)
        if isinstance(registro, dict) and registro.get("estado") == "no-soporta":
            resultado[cap] = dict(registro)
        elif cap in estados:
            resultado[cap] = estados[cap]
        elif isinstance(registro, dict) and registro.get("estado") == "pendiente":
            resultado[cap] = dict(registro)  # conserva el ticket de la brecha
        else:
            resultado[cap] = puerto.estado_pendiente(TICKET_F2)
    return resultado


def version_actual(mod, correr=None):
    """Version del binario de humo que declara el adapter, o None."""
    binario = getattr(mod, "BINARIO_HUMO", None)
    if not binario:
        return None
    if correr is None:
        correr = lambda cmd: subprocess.run(cmd, text=True, capture_output=True)
    cmd = [binario, "--version"]
    proceso = correr(cmd)
    salida = " ".join(((getattr(proceso, "stdout", "") or "") +
                       (getattr(proceso, "stderr", "") or "")).split())
    if getattr(proceso, "returncode", 1) != 0 or not salida:
        return None
    return salida


def _humo_capacidades(mod, root, nombre, version, fecha, gestion=None, crear=None):
    """Recorre una sesion desechable; `crear` es el doble de los candados."""
    h = (crear or mod.crear)(root)
    pedido = {"buzon": "humo", "rol": "dev", "ticket": TICKET_F2,
              "titulo": "humo", "prompt": FRASE_HUMO, "directorio": root,
              "padre": None, "harness": nombre}
    sid = None
    resultados = {}
    for cap in HUMO_CAPACIDADES:
        try:
            if cap == LANZAR:
                sid = h.lanzar(pedido)
                texto = f"sid={sid}"
            elif cap == BASICA:
                texto = f"enviar={h.enviar(sid, FRASE_HUMO)}; estado={h.estado(sid).get('estado')}"
            elif cap == HISTORIAL:
                texto = f"prompt={h.ultimo_turno(sid).get('prompt')}"
            elif cap == INTERRUMPIR:
                texto = f"interrumpir={h.interrumpir(sid)}"
            else:
                texto = f"borrar={h.borrar(sid)}"
            resultados[cap] = {"resultado": RESULTADO_OK, "salida": str(texto)[:200]}
        except Exception as exc:
            resultados[cap] = {"resultado": RESULTADO_FALLO,
                               "salida": f"{type(exc).__name__}: {exc}"[:200]}
    return resultados


def verificar(nombre, dir_adapters=None, *, gestion=None, correr=None, humo=None,
              crear=None):
    """Humo real por capacidad, con evidencia escrita en la gestion.

    `correr` dobla `--version`, `humo` dobla el recorrido y `crear` dobla la
    sesion desechable: candados deterministas, sin binarios ni cuota. Nunca
    corre en el gate.
    """
    if dir_adapters is None:
        dir_adapters = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))
    mod = puerto.cargar(dir_adapters, nombre)  # valida antes del binario
    binario = getattr(mod, "BINARIO_HUMO", None)
    if not binario:
        raise ValueError(f"verificar no tiene humo real para {nombre}")
    if correr is None:
        correr = lambda cmd: subprocess.run(cmd, text=True, capture_output=True)
    cmd = [binario, "--version"]
    proceso = correr(cmd)
    salida = " ".join(((getattr(proceso, "stdout", "") or "") +
                       (getattr(proceso, "stderr", "") or "")).split())
    rc = getattr(proceso, "returncode", 1)
    fecha = datetime.now(timezone.utc).isoformat(timespec="seconds")
    try:
        detectar = getattr(mod.crear(puerto._RAIZ_CANDADO), "cuota_agotada", None)
    except Exception:
        detectar = None
    reanudar = detectar(salida) if callable(detectar) else None
    if reanudar is not None:
        print(f"error: cuota agotada en {nombre}; se reanuda {reanudar}", file=sys.stderr)
        return 1
    print(f"fecha: {fecha}")
    print(f"comando: {' '.join(cmd)}")
    print(f"version: {salida}")
    print(f"resultado: {'OK' if rc == 0 and salida else 'FALLO'} (rc={rc})")
    if rc != 0 or not salida:
        print(f"estado: pendiente {TICKET_F2}")
        return 1
    with tempfile.TemporaryDirectory(prefix="harness-verificar-") as root:
        resultados = (humo or _humo_capacidades)(mod, root, nombre, salida, fecha,
                                                 gestion, crear=crear)
    for cap in HUMO_CAPACIDADES:
        registro = resultados.get(cap)
        if registro is None:
            continue
        escribir_evidencia({
            "fecha": fecha, "harness": nombre, "version": salida,
            "capacidad": cap, "resultado": registro["resultado"],
            "salida": registro.get("salida", ""),
        }, gestion=gestion)
    fallidas = [cap for cap in HUMO_CAPACIDADES
                if cap in resultados and resultados[cap]["resultado"] != RESULTADO_OK]
    print(f"estado: {'pendiente ' + TICKET_F2 if fallidas else 'verificado'}")
    return 1 if fallidas else 0


def verificar_si_cambio(nombre, dir_adapters=None, *, gestion=None, correr=None,
                        humo=None, crear=None):
    """F2 (barrido): verifica SOLO si cambio la version del binario."""
    if dir_adapters is None:
        dir_adapters = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))
    mod = puerto.cargar(dir_adapters, nombre)
    actual = version_actual(mod, correr=correr)
    if not actual:
        return None
    if any(f.get("harness") == nombre and f.get("version") == actual
           for f in leer_evidencia(gestion)):
        return None
    fecha = datetime.now(timezone.utc).isoformat(timespec="seconds")
    for cap in HUMO_CAPACIDADES:
        escribir_evidencia({"fecha": fecha, "harness": nombre, "version": actual,
                            "capacidad": cap, "resultado": RESULTADO_FALLO,
                            "salida": "version cambiada; pendiente de verificacion"},
                           gestion=gestion)
    return verificar(nombre, dir_adapters, gestion=gestion, correr=correr,
                     humo=humo, crear=crear)
