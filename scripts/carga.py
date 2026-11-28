#!/usr/bin/env python3
"""Serie de carga y memoria de la maquina, una fila por minuto (CARGA-MAQUINA).

La escribe el tick del lider (`lanzar.py main`): una fila JSON por minuto en
`<gestion>/.sesiones/carga.jsonl` con carga media, memoria, devs vivos,
suites con turno y los 5 procesos con mas CPU (nombre del ejecutable sin
argumentos, para no filtrar datos privados). Todo es lectura barata (un
`getloadavg`, una lectura de memoria, un solo `ps`); cualquier error al
muestrear o escribir deja el campo en `null` y el tick sigue (best-effort).
La agrupacion por tipo de proceso se hace al analizar, no al registrar.
"""
from __future__ import annotations

import datetime
import json
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pid_vivo import pid_vivo  # noqa: E402
import costo_fondo  # noqa: E402

# 7 dias a 1 fila/min son 10 080 filas; el tope cubre mas de 7 dias.
CARGA_MAX_LINEAS = 11_000
NOMBRE = "carga.jsonl"
N_TOP = 5

_CAMPOS = ("carga_1m", "carga_5m", "carga_15m", "ncpu", "mem_total_mb",
           "mem_libre_mb", "mem_recuperable_mb", "devs", "suites", "top")


def ruta(root: str) -> str:
    """`<gestion>/.sesiones/carga.jsonl` (el buzon `root` es `<gestion>/inbox`)."""
    return os.path.join(os.path.dirname(os.path.abspath(root)), ".sesiones", NOMBRE)


def _cargas() -> dict | None:
    try:
        uno, cinco, quince = os.getloadavg()
        return {"carga_1m": uno, "carga_5m": cinco, "carga_15m": quince,
                "ncpu": os.cpu_count() or 0}
    except Exception:
        return None


def _memoria() -> dict | None:
    try:
        if sys.platform == "darwin":
            return _memoria_darwin()
        return _memoria_linux()
    except Exception:
        return None


def _memoria_darwin() -> dict:
    total = int(subprocess.run(["sysctl", "-n", "hw.memsize"], capture_output=True,
                               text=True, check=True).stdout.strip())
    vm = subprocess.run(["vm_stat"], capture_output=True, text=True, check=True).stdout
    pagina = int(re.search(r"page size of (\d+) bytes", vm).group(1))
    paginas = {}
    for clave in ("free", "inactive", "occupied by compressor"):
        m = re.search(r"Pages " + clave + r":\s+(\d+)", vm)
        paginas[clave] = int(m.group(1)) if m else 0
    mb = pagina / (1024 * 1024)
    return {
        "mem_total_mb": round(total / (1024 * 1024), 1),
        "mem_libre_mb": round(paginas["free"] * mb, 1),
        "mem_recuperable_mb": round((paginas["inactive"] + paginas["occupied by compressor"]) * mb, 1),
    }


def _memoria_linux() -> dict:
    datos: dict[str, int] = {}
    with open("/proc/meminfo", encoding="utf-8") as f:
        for linea in f:
            partes = linea.split()
            if len(partes) >= 2 and partes[0].endswith(":"):
                try:
                    datos[partes[0][:-1]] = int(partes[1])
                except ValueError:
                    pass
    return {
        "mem_total_mb": round(datos["MemTotal"] / 1024, 1),
        "mem_libre_mb": round(datos["MemFree"] / 1024, 1),
        "mem_recuperable_mb": round(datos.get("Inactive", 0) / 1024, 1),
    }


def _top() -> list | None:
    """Los 5 procesos con mas CPU: pid, %cpu, rss en MB y ejecutable.

    Un solo `ps` con `comm` (nombre sin argumentos); el corte al primer
    token es el candado: aunque la linea trajera argumentos, no se filtran.
    """
    try:
        salida = subprocess.run(["ps", "-axo", "pid,pcpu,rss,comm"],
                                capture_output=True, text=True).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    filas = []
    for linea in salida.splitlines()[1:]:
        partes = linea.split(None, 3)
        if len(partes) != 4:
            continue
        try:
            pid = int(partes[0])
            cpu = float(partes[1])
            rss = int(partes[2])
        except ValueError:
            continue
        primero = partes[3].strip().split(None, 1)[0] if partes[3].strip() else ""
        if not primero:
            continue
        filas.append({"pid": pid, "cpu": cpu, "rss_mb": round(rss / 1024, 1),
                      "nombre": os.path.basename(primero)})
    filas.sort(key=lambda d: d["cpu"], reverse=True)
    return filas[:N_TOP]


def _suites(root: str | None = None) -> int | None:
    """Suites con turno tomado en la cola (pedidos corriendo con dueno vivo).

    GATE-COLA: el semaforo se borro; la concurrencia la pone el worker sobre la
    cola visible. Sin root (o sin lectura) no se sabe: None.
    """
    try:
        import gate_cola
        from pid_vivo import pid_vivo
        if root is None:
            return None
        gestion = os.path.dirname(os.path.abspath(root))
        if not os.path.isdir(os.path.join(gestion, ".sesiones")):
            return None
        vivas = 0
        for p in gate_cola._leer(gestion):
            if p.get("estado") == "corriendo" and (p.get("dueno") or 0) and pid_vivo(p["dueno"]):
                vivas += 1
        return vivas
    except Exception:
        return None


def _nucleos_rendimiento() -> int:
    """Núcleos de rendimiento (P-cores), no el total de lógicos.

    Apple Silicon los expone en `hw.perflevel0.physicalcpu`; en otras
    plataformas no hay distinción y el total es la única cifra honesta.
    """
    if sys.platform == "darwin":
        for clave in ("hw.perflevel0.physicalcpu", "hw.physicalcpu"):
            try:
                salida = subprocess.run(["sysctl", "-n", clave], capture_output=True,
                                        text=True, check=True, timeout=5).stdout.strip()
                numero = int(salida)
                if numero > 0:
                    return numero
            except (OSError, subprocess.SubprocessError, ValueError):
                continue
    return os.cpu_count() or 1


def workers(root: str | None = None, *, nucleos=None, carga=None, suites=None) -> int:
    """N de intérpretes para la suite: `min(4, P-cores libres)`, 1 si hay gate.

    Decisión del dueño (2026-11-27): un gate a la vez con paralelismo interno.
    La carga 1m se mide sobre TODOS los núcleos, así que los núcleos de
    rendimiento libres son `P-cores - floor(carga)`. Con otro gate corriendo
    (_suites > 0) N es 1: dos gates con N alto reparten los mismos P-cores y
    empeoran (SUITE-CUELLOS §1.2). Los tres insumos son inyectables para que
    la regla sea probada sin procesos ni sesión.
    """
    perf = nucleos if nucleos is not None else _nucleos_rendimiento()
    try:
        perf = max(1, int(perf))
    except (TypeError, ValueError):
        perf = 1
    carga_1m = carga if carga is not None else _seccion(_cargas)
    try:
        ocupados = max(0, int(float((carga_1m or {}).get("carga_1m", 0))))
    except (TypeError, ValueError):
        ocupados = 0
    corriendo = suites if suites is not None else _seccion(_suites, root)
    if corriendo:
        return 1
    return max(1, min(4, perf - ocupados))


def _devs(root: str) -> int | None:
    """Devs vivos segun el puerto de cada pedido, como cuenta el cupo."""
    try:
        import wake_nucleo
        return wake_nucleo.vivos_en(root)[0]
    except Exception:
        return None


def _seccion(fn, *args):
    """Una seccion que falla deja sus campos en `null` (best-effort)."""
    try:
        return fn(*args)
    except Exception:
        return None


def muestrear(root: str) -> dict:
    """Fila del minuto; un error en una seccion deja sus campos en `null`."""
    fila: dict = {"ts": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
                 "buzon": root}
    for campo in _CAMPOS:
        fila[campo] = None
    cargas = _seccion(_cargas)
    if cargas is not None:
        fila.update(cargas)
    memoria = _seccion(_memoria)
    if memoria is not None:
        fila.update(memoria)
    devs = _seccion(_devs, root)
    if devs is not None:
        fila["devs"] = devs
    suites = _seccion(_suites, root)
    if suites is not None:
        fila["suites"] = suites
    top = _seccion(_top)
    if top is not None:
        fila["top"] = top
    return fila


_TOP_CADA_S = 30  # el `ps` del top es lo único caro: el panel lo repite cada 30 s
_top_memo: list = [None, None]  # (monotonic de la medición, filas)


def maquina(reloj=None) -> dict:
    """La máquina ahora, medida por quien la muestra (dueño 2026-11-26): el panel
    no espera al fondo, cuyas pasadas tardan más que la vigencia de una fila."""
    import time
    t = (reloj or time.monotonic)()
    if _top_memo[0] is None or t - _top_memo[0] >= _TOP_CADA_S:
        _top_memo[:] = [t, _seccion(_top)]
    fila = {"cubierto": True, "registro": None, "top": _top_memo[1]}
    for fn in (_cargas, _memoria):
        fila.update(_seccion(fn) or {})
    return fila


def texto_ahora(fila: dict, fmt) -> str:
    """El fragmento `carga …` de AHORA: historia con hora y medida en vivo.

    `fmt` es el formateador del panel: la coma decimal sigue viviendo allí.
    """
    valor = fila["carga_1m"] if fila.get("cubierto") else None
    hist = f" (hist {fila['hora']})" if valor is not None and fila.get("hora") else ""
    vivo = fila.get("en_vivo") or {}
    en_vivo = (f" · en vivo {fmt(vivo.get('carga_1m'))}"
               if vivo.get("cubierto") else "")
    return f"carga {fmt(valor)}{hist}{en_vivo}"


def _marca(root: str) -> str:
    """Marca de minuto del propio registro, junto al jsonl (un archivo)."""
    return os.path.join(os.path.dirname(ruta(root)), ".carga-minuto")


def registrar(root: str) -> None:
    """Agrega la fila del minuto y recorta al tope; nunca levanta.

    CARGA-BUCLE: una sola fila por minuto aunque el watcher patee
    `lanzar.py` N veces; la marca la escribe esta función, no el tick.
    """
    t0 = costo_fondo.ahora_ms()
    minuto = str(int(t0 // 60_000))
    marca = _marca(root)
    try:
        with open(marca, encoding="utf-8") as f:
            if f.read().strip() == minuto:
                return
    except OSError:
        pass
    try:
        fila = muestrear(root)
    except Exception:
        return
    try:
        path = ruta(root)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        from dw.nucleo import lanzar_modulo
        _recorta_tick_log = lanzar_modulo()._recorta_tick_log
        _recorta_tick_log(path, CARGA_MAX_LINEAS)
        with open(marca, "w", encoding="utf-8") as f:
            f.write(minuto)
    except Exception:
        pass
    costo_fondo.anotar("carga", root, t0, "hizo")
