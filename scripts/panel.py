#!/usr/bin/env python3
"""PANEL: el pulso del enjambre en la terminal, sin correr `observa`.

`relay panel <gestion> [--cada S] [--json] [--una-vez] [--refrescos N]`.
Un solo `Pulso` en memoria: cada refresco drena solo lo nuevo (`pulso.py`),
mide su CPU (`getrusage`) y los bytes que leyó (abridor inyectable). Nada se
escribe en la gestión: el panel es solo vista. Sin TTY, una foto en texto y
sale; con TTY, pantalla alterna ANSI de solo stdlib (sin `curses`).
"""
from __future__ import annotations

import argparse
import datetime
import glob
import json
import os
import sys
import time

import firmas
import proyectos
import pulso
import teclado as teclado_mod

REFRESCO = 2.0       # D2
MIN_REFRESCO = 1.0
ANCHO_APILADO = 80


def _cpu_ms() -> float:
    try:
        import resource
        uso = resource.getrusage(resource.RUSAGE_SELF)
    except ImportError:                      # Windows: sin resource
        return 0.0
    return (uso.ru_utime + uso.ru_stime) * 1000


def _rss_mb() -> float | None:
    try:
        import resource
        uso = resource.getrusage(resource.RUSAGE_SELF)
    except ImportError:
        return None
    kb = uso.ru_maxrss / 1024 if sys.platform == "darwin" else uso.ru_maxrss
    return round(kb / 1024, 1)


class ContadorBytes:
    """Abridor inyectable que cuenta los bytes leídos por los cursores."""

    def __init__(self, abrir=None):
        self.abrir = abrir or open
        self.bytes = 0

    def __call__(self, path, modo="rb", *args, **kwargs):
        real = self.abrir(path, modo, *args, **kwargs)
        contador = self

        class Envuelto:
            def read(self, n=-1):
                datos = real.read(n)
                contador.bytes += len(datos)
                return datos

            def seek(self, *args, **kwargs):
                return real.seek(*args, **kwargs)

            def __enter__(self):
                real.__enter__()
                return self

            def __exit__(self, *exc):
                return real.__exit__(*exc)

        return Envuelto()


def _momento(ahora) -> datetime.datetime:
    """Sello inyectable, consciente de zona (datetime o ISO)."""
    if isinstance(ahora, datetime.datetime):
        momento = ahora
    else:
        momento = datetime.datetime.fromisoformat(
            str(ahora).replace("Z", "+00:00"))
    return firmas._consciente(momento)


def _fijar_reloj(estado, ahora) -> None:
    """Mueve el reloj del `Pulso` sin perder sus cursores ni series."""
    momento = _momento(ahora)
    estado.ahora = momento
    estado.ahora_ts = momento.timestamp()
    estado.hoy_ts = momento.replace(
        hour=0, minute=0, second=0, microsecond=0).timestamp()
    estado.un_hora_ts = (momento - datetime.timedelta(hours=1)).timestamp()


class Panel:
    """Estado del refresco: un `Pulso`, un contador de bytes y su CPU."""

    def __init__(self, gestion, cada=REFRESCO, abrir=None, ahora=None):
        self.gestion = gestion
        self.cada = cada
        self.contador = ContadorBytes(abrir)
        self.estado = pulso.Pulso(gestion, ahora=ahora, abrir=self.contador)
        self.inicio = time.perf_counter()
        self.n = 0
        self.arranque_ms = None

    def refresco(self, ahora=None) -> dict:
        if ahora is not None:
            _fijar_reloj(self.estado, ahora)
        cpu_antes, bytes_antes = _cpu_ms(), self.contador.bytes
        foto = self.estado.foto()
        cpu = round(_cpu_ms() - cpu_antes, 3)
        self.n += 1
        if self.arranque_ms is None:
            self.arranque_ms = round((time.perf_counter() - self.inicio) * 1000, 1)
        foto["costo"] = {
            "cpu_ms": cpu,
            "bytes": self.contador.bytes - bytes_antes,
            "refresco": self.n,
            "cada_s": self.cada,
            "arranque_ms": self.arranque_ms,
            "rss_mb": _rss_mb(),
        }
        return foto


class PanelMaquina:
    """Un `Pulso` por gestión registrada; la máquina es la carga más nueva.

    No hay lector propio de la carga: cada `Pulso` expone su última fila
    completa (`ultima_carga`) y de ahí sale el bloque de arriba. Los bloques de
    abajo son la misma `foto()` de siempre, instanciada una sola vez por
    gestión y reutilizada en cada refresco.
    """

    def __init__(self, casa=None, cada=REFRESCO, abrir=None, ahora=None,
                 registro=None):
        self.cada = cada
        self.contador = ContadorBytes(abrir)
        self.registro = registro or proyectos
        self.pulsos = []
        for entry in self.registro.lista(casa):
            gestion = entry.get("gestion")
            if not gestion or not os.path.isdir(gestion):
                continue
            nombre = os.path.basename(os.path.normpath(entry.get("repo") or gestion))
            self.pulsos.append((nombre, gestion,
                                pulso.Pulso(gestion, ahora=ahora, abrir=self.contador)))
        self.t = (_momento(ahora).timestamp() if ahora is not None
                  else datetime.datetime.now().astimezone().timestamp())
        self.inicio = time.perf_counter()
        self.n = 0
        self.arranque_ms = None
        self.detalles = []           # fotos ya calculadas, para las pestañas
        self.ultima = None

    def refresco(self, ahora=None) -> dict:
        if ahora is not None:
            self.t = _momento(ahora).timestamp()
            for _, _, estado in self.pulsos:
                _fijar_reloj(estado, ahora)
        cpu_antes, bytes_antes = _cpu_ms(), self.contador.bytes
        detalles = []
        for nombre, gestion, estado in self.pulsos:
            foto = estado.foto()
            detalles.append({"nombre": nombre, "gestion": gestion, "foto": foto,
                             "carga": estado.ultima_carga()})
        cpu = round(_cpu_ms() - cpu_antes, 3)
        self.n += 1
        if self.arranque_ms is None:
            self.arranque_ms = round((time.perf_counter() - self.inicio) * 1000, 1)
        cargas = [d["carga"] for d in detalles if d["carga"].get("cubierto")]
        maquina = (max(cargas, key=lambda c: c["t"] or 0) if cargas else None)
        self.detalles = detalles
        self.ultima = {
            "esquema": 1,
            "t": self.t,
            "maquina": maquina,
            "proyectos": [_resumen(d) for d in detalles],
            "roles": [_roles(d) for d in detalles],
            "costo": {
                "cpu_ms": cpu,
                "bytes": self.contador.bytes - bytes_antes,
                "refresco": self.n,
                "cada_s": self.cada,
                "arranque_ms": self.arranque_ms,
                "rss_mb": _rss_mb(),
            },
        }
        return self.ultima


def _prs_en_espera(gestion: str) -> int:
    """Recibos `inbox/.lanzar/*.delivery` con `pr` y `status: delivered`.

    Misma fuente local que `dw/registro.py` para detectar PRs sin integrar:
    sin red y sin depender de `gates` (cuyo `entregas` puede estar en 0). Un
    recibo `closed` ya se integró, así que no cuenta. Los recibos rotos se
    saltan, igual que en el registro.
    """
    total = 0
    patron = os.path.join(gestion, "inbox", ".lanzar", "*.delivery")
    for path in glob.glob(patron):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if not isinstance(datos, dict):
            continue
        pr = datos.get("pr")
        if (isinstance(pr, int) and not isinstance(pr, bool)
                and datos.get("status") == "delivered"):
            total += 1
    return total


def _resumen(detalle: dict) -> dict:
    """Datos compactos de un proyecto, todos de su propia `foto()`."""
    foto = detalle["foto"]
    carga = foto["ahora"]["carga"]
    return {
        "nombre": detalle["nombre"],
        "gestion": detalle["gestion"],
        "devs": carga["devs"],
        "suites": carga["suites"],
        "atascos": sum(len(v) for v in foto["ahora"]["atascos"].values()
                       if isinstance(v, list)),
        "prs_espera": _prs_en_espera(detalle["gestion"]),
    }


def _roles(detalle: dict) -> dict:
    """Modelos y sesiones del proyecto, de su propia `foto()` ya calculada.

    Hasta PULSO-TOKENS la foto no trae tokens por rol: las columnas de tokens
    y caché se dibujan `ciego`, nunca con un cero inventado. Es dato derivado
    de las mismas ventanas que ya leyó `foto()`: no abre nada.
    """
    foto = detalle["foto"]
    uno = foto["ventanas"]["1h"]["devs"]
    hoy = foto["ventanas"]["hoy"]["devs"]
    modelos = sorted(set(uno["modelos"]) | set(hoy["modelos"]))
    return {
        "nombre": detalle["nombre"],
        "sesiones": {"1h": uno["sesiones"], "hoy": hoy["sesiones"]},
        "modelos": [{"modelo": m, "1h": uno["modelos"].get(m, 0),
                     "hoy": hoy["modelos"].get(m, 0)} for m in modelos],
    }


# --- Formato (funciones puras de la foto y del ancho) ---

def _n(valor) -> str:
    if valor is None or isinstance(valor, bool):
        return "—"
    if isinstance(valor, int) and abs(valor) >= 1000:
        text = f"{valor / 1000:.1f}".replace(".", ",")
        return text.rstrip("0").rstrip(",") + "k"
    if isinstance(valor, float):
        text = f"{valor:.1f}".replace(".", ",")
        return text.rstrip("0").rstrip(",") or "0"
    return str(valor)


def _dur(segundos) -> str:
    if not isinstance(segundos, (int, float)) or isinstance(segundos, bool):
        return "—"
    if segundos < 60:
        return _n(round(segundos, 1)) + " s"
    if segundos < 3600:
        return _n(round(segundos / 60, 1)) + " m"
    return _n(round(segundos / 3600, 1)) + " h"


def _ms(milis) -> str:
    """`costo-fondo` acumula milisegundos, no segundos."""
    if not isinstance(milis, (int, float)) or isinstance(milis, bool):
        return "—"
    return _n(round(milis / 1000, 1)) + " s"


def _pct(tasa) -> str:
    return "—" if not isinstance(tasa, (int, float)) else f"{round(tasa * 100)}%"


def _celda(foto, fuente, valor, ventana, fmt=_n) -> str:
    cob = foto["cobertura"].get(fuente, {})
    ciego = bool(cob.get("ciego") or (ventana == "hoy" and not cob.get("cubre_hoy", True)))
    if not ciego:
        return fmt(valor)
    if valor is None:
        return "CIEGO:" + str(cob.get("registro") or fuente)
    return fmt(valor) + "*"


def _fila(titulo, uno, hoy) -> str:
    return f"{titulo:<11}{_n(uno):>7}{_n(hoy):>7}"


def _bloque_flujo(foto) -> list[str]:
    uno = foto["ventanas"]["1h"]["flujo"]
    hoy = foto["ventanas"]["hoy"]["flujo"]
    filas = [_fila("FLUJO", "1h", "hoy")]
    for titulo, clave in (("entregas", "entregas"), ("merges", "merges")):
        filas.append(_fila(titulo, _celda(foto, "gates", uno[clave], "1h"),
                           _celda(foto, "gates", hoy[clave], "hoy")))
    filas.append(_fila("devueltas",
                       _celda(foto, "gates", uno["devoluciones"]["total"], "1h"),
                       _celda(foto, "gates", hoy["devoluciones"]["total"], "hoy")))
    for causa in pulso.CAUSAS_FLUJO:
        filas.append(_fila(" " + causa,
                           _celda(foto, "gates", uno["devoluciones"]["por_causa"][causa], "1h"),
                           _celda(foto, "gates", hoy["devoluciones"]["por_causa"][causa], "hoy")))
    filas.append(_fila("1.ª pasada",
                       _celda(foto, "gates", _pct(uno["primera_pasada"]["tasa"]), "1h"),
                       _celda(foto, "gates", _pct(hoy["primera_pasada"]["tasa"]), "hoy")))
    return filas


def _bloque_gate(foto) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["gate"] for v in ("1h", "hoy"))
    filas = [_fila("GATE", "1h", "hoy")]
    for titulo, clave in (("espera p50", "espera"), ("espera p90", "espera"),
                          ("dura p50", "duracion"), ("dura p90", "duracion")):
        cual = "p50" if "50" in titulo else "p90"
        filas.append(_fila(titulo, _dur(uno[clave][cual]), _dur(hoy[clave][cual])))
    for titulo, clave in (("rojos", "rojos"), ("flaky", "flaky"),
                          ("incremental", "incremental"), ("completa", "completa"),
                          ("cache", "cache")):
        filas.append(_fila(titulo, _celda(foto, "gates", uno[clave], "1h"),
                           _celda(foto, "gates", hoy[clave], "hoy")))
    flujo_uno = foto["ventanas"]["1h"]["flujo"]["devoluciones"]["por_causa"]
    flujo_hoy = foto["ventanas"]["hoy"]["flujo"]["devoluciones"]["por_causa"]
    for causa in pulso.CAUSAS_GATE:
        filas.append(_fila(causa,
                           _celda(foto, "gates", flujo_uno[causa], "1h"),
                           _celda(foto, "gates", flujo_hoy[causa], "hoy")))
    return filas


def _bloque_devs(foto) -> list[str]:
    carga = foto["ahora"]["carga"]
    uno, hoy = (foto["ventanas"][v]["devs"] for v in ("1h", "hoy"))
    ahora = (f"AHORA  vivos {_dato_carga(carga['devs'])} · "
             f"suites {_dato_carga(carga['suites'])} · "
             f"carga {_dato_carga(carga['carga_1m'])}")
    filas = [ahora, _fila("DEVS", "1h", "hoy")]
    filas.append(_fila("sesiones", _celda(foto, "metricas", uno["sesiones"], "1h"),
                       _celda(foto, "metricas", hoy["sesiones"], "hoy")))
    filas.append(_fila("dur p50", _dur(uno["duracion"]["p50"]),
                       _dur(hoy["duracion"]["p50"])))
    for modelo, cuenta in list(hoy["modelos"].items())[:2]:
        filas.append(_fila(modelo[:11],
                           _celda(foto, "metricas", uno["modelos"].get(modelo), "1h"),
                           _celda(foto, "metricas", cuenta, "hoy")))
    filas.append("one-shot   CIEGO (T-ONE-SHOT-2)")
    return filas


def _bloque_fondo(foto) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["fondo"] for v in ("1h", "hoy"))
    marcas = []
    for fuente in ("wakes", "ticks", "costo-fondo"):
        if foto["cobertura"][fuente]["ciego"] or not foto["cobertura"][fuente]["cubre_hoy"]:
            marcas.append("*")
    filas = [_fila("FONDO", "1h", "hoy" + ("".join(marcas) if marcas else ""))]
    for titulo, clave, fuente in (("despertares", "despertares", "wakes"),
                                  ("ticks omit.", "ticks_omitidos", "ticks")):
        filas.append(_fila(titulo,
                           _celda(foto, fuente, uno[clave]["total"], "1h"),
                           _celda(foto, fuente, hoy[clave]["total"], "hoy")))
    filas.append(_fila("CPU fondo",
                       _celda(foto, "costo-fondo", uno["cpu"]["total"], "1h", _ms),
                       _celda(foto, "costo-fondo", hoy["cpu"]["total"], "hoy", _ms)))
    return filas


def _bloque_atascos(foto) -> list[str]:
    ata = foto["ahora"]["atascos"]
    filas = ["ATASCOS"]
    for item in ata["buzones"]:
        filas.append(f"buzón {item['buzon']}: {item['sin_leer']} sin leer "
                     f"{_n(item['minutos'])} min")
    for item in ata["lineas_quietas"]:
        filas.append(f"línea {item['linea']} quieta {_n(item['minutos'])} min")
    for item in ata["pedidos_varados"]:
        filas.append(f"pedido {item['id']} {_n(item['minutos'])} min")
    if len(filas) == 1:
        filas.append("sin atascos")
    return filas


def _hora(t) -> str:
    return datetime.datetime.fromtimestamp(
        t, datetime.timezone.utc).astimezone().strftime("%H:%M:%S")


def _pie(foto, nombre, cada, cpu_ms) -> list[str]:
    filas = [f"relay panel · {nombre} · {_hora(foto['t'])} · refresco {_n(cada)} s · "
             f"{_n(cpu_ms)} ms CPU"]
    notas = []
    for fuente, cob in foto["cobertura"].items():
        if cob["ciego"]:
            notas.append(f"CIEGO:{cob['registro'] or fuente}")
        elif not cob["cubre_hoy"] and cob["desde"] is not None:
            horas = max(0, (foto["t"] - cob["desde"]) / 3600)
            notas.append(f"* {fuente} cubre {_n(round(horas, 1))} h "
                         "(retención del registro)")
    if notas:
        filas.append(" · ".join(notas))
    return filas


def _cortar(texto: str, ancho: int) -> str:
    return texto[:ancho]


def _anchos(ancho: int, partes: tuple[int, ...]) -> list[int]:
    disponible = ancho - 2 * (len(partes) - 1)
    crudos = [max(8, disponible * p // 100) for p in partes]
    crudos[-1] = disponible - sum(crudos[:-1])
    return crudos


def _rejilla(bloques: list[list[str]], anchos: list[int]) -> list[str]:
    alto = max(len(b) for b in bloques)
    salida = []
    for i in range(alto):
        celdas = []
        for bloque, ancho in zip(bloques, anchos):
            texto = bloque[i] if i < len(bloque) else ""
            celdas.append(_cortar(texto, ancho).ljust(ancho))
        salida.append("  ".join(celdas).rstrip())
    return salida


def render(foto: dict, ancho: int = 120, *, nombre: str = "gestion",
           cada: float = REFRESCO) -> str:
    """Texto de la foto: función pura de la foto, el ancho y la etiqueta."""
    ancho = max(24, int(ancho))
    bloques = (_bloque_flujo(foto), _bloque_gate(foto), _bloque_devs(foto),
               _bloque_fondo(foto), _bloque_atascos(foto))
    pie = _pie(foto, nombre, cada, foto.get("costo", {}).get("cpu_ms"))
    if ancho < ANCHO_APILADO:
        lineas: list[str] = []
        for bloque in bloques:
            lineas += [_cortar(x, ancho) for x in bloque]
            lineas.append("")
    else:
        anchos = _anchos(ancho, (33, 30, 37))
        lineas = _rejilla(list(bloques[:3]), anchos)
        lineas.append("")
        anchos = _anchos(ancho, (33, 67))
        lineas += _rejilla(list(bloques[3:]), anchos)
        lineas.append("")
    lineas += [_cortar(x, ancho) for x in pie]
    return "\n".join(lineas).rstrip()


def _dato_carga(valor, fmt=_n) -> str:
    """Campo de la fila de carga: sin productor dice CIEGO, nunca cero."""
    return "CIEGO:carga" if valor is None else fmt(valor)


def _bloque_maquina(maquina: dict | None) -> list[str]:
    if not maquina or not maquina.get("cubierto"):
        maquina = {}  # sin productor: cada campo dice CIEGO, ninguno es cero
    ncpu, total = maquina.get("ncpu"), maquina.get("mem_total_mb")
    libre, rec = maquina.get("mem_libre_mb"), maquina.get("mem_recuperable_mb")
    filas = [
        f"MAQUINA · carga 1/5/15 sobre {_dato_carga(ncpu)} CPU",
        (f"1m {_dato_carga(maquina.get('carga_1m'))}  "
         f"5m {_dato_carga(maquina.get('carga_5m'))}  "
         f"15m {_dato_carga(maquina.get('carga_15m'))}"),
    ]
    if None in (total, libre, rec):
        filas.append("memoria CIEGO:carga")
    else:
        filas.append(f"mem libre {_n(libre)} / {_n(total)} MB · "
                     f"recuperable {_n(rec)} MB")
    top = maquina.get("top") or []
    if top:
        filas.append("top " + " · ".join(
            f"{p['nombre']} {_n(p.get('cpu'))}% {_n(p.get('rss_mb'))} MB"
            for p in top))
    else:
        filas.append("top CIEGO:carga")
    return filas


def _bloque_proyecto(resumen: dict) -> list[str]:
    return [
        f"{resumen['nombre']} · {os.path.basename(os.path.normpath(resumen['gestion']))}",
        (f"devs {_n(resumen['devs'])} · suites {_dato_carga(resumen['suites'])} · "
         f"atascos {_n(resumen['atascos'])} · PRs en espera "
         f"{_n(resumen['prs_espera'])}"),
    ]


def render_maquina(foto: dict, ancho: int = 120) -> str:
    """Texto del panel de máquina: función pura de la foto y del ancho."""
    ancho = max(24, int(ancho))
    lineas = [_cortar(x, ancho) for x in _bloque_maquina(foto.get("maquina"))]
    for resumen in foto.get("proyectos", []):
        lineas.append("")
        lineas += [_cortar(x, ancho) for x in _bloque_proyecto(resumen)]
    lineas.append("")
    cpu_ms = foto.get("costo", {}).get("cpu_ms")
    lineas.append(_cortar(
        f"relay panel · máquina · {_hora(foto['t'])} · refresco "
        f"{_n(foto.get('costo', {}).get('cada_s', REFRESCO))} s · "
        f"{_n(cpu_ms)} ms CPU", ancho))
    return "\n".join(lineas).rstrip()


def _bloque_roles(foto: dict, ancho: int) -> list[str]:
    """ROLES de todos los proyectos, sobre la foto de máquina ya en memoria."""
    lineas = ["", "ROLES           modelo · harness      ses 1h  ses hoy   tok/caché"]
    for proyecto in foto.get("roles", []):
        lineas.append(_cortar(proyecto["nombre"], ancho))
        modelos = proyecto["modelos"] or [{"modelo": None, "1h": None, "hoy": None}]
        for m in modelos:
            lineas.append(_cortar(
                f"  dev  {_n(m['1h']):>5} {_n(m['hoy']):>5}  "
                f"{str(m['modelo'] or '—')[:14]:<14} · ciego   ciego", ancho))
    return lineas


def render_global(foto: dict, ancho: int = 120) -> str:
    """Pestaña Global: la vista de máquina más los ROLES de cada proyecto."""
    ancho = max(24, int(ancho))
    return "\n".join([render_maquina(foto, ancho)] +
                     _bloque_roles(foto, ancho)).rstrip()


def _barra_pestanas(nombres: list[str], activa: int, ancho: int) -> str:
    partes = []
    for i, nombre in enumerate(nombres):
        etiqueta = f"{i + 1} {nombre}" if i < 9 else f"   {nombre}"
        if i == activa:
            etiqueta = "▌" + etiqueta + "▐"
        partes.append(etiqueta)
    return _cortar("  ".join(partes), ancho)


class PanelPestanas:
    """Una foto de máquina y una por proyecto, todas calculadas en `refresco()`.

    `cambiar()` solo mueve el índice: la foto activa ya está en memoria, así
    que redibujar no lee nada. `relay panel <gestion>` abre en la pestaña de
    ese proyecto; si no está registrado, se agrega con su propio `Pulso`.
    """

    def __init__(self, casa=None, cada=REFRESCO, abrir=None, ahora=None,
                 gestion=None, registro=None):
        self.maquina = PanelMaquina(casa=casa, cada=cada, abrir=abrir,
                                    ahora=ahora, registro=registro)
        self.cada = cada
        self.nombres = ["Global"] + [n for n, _, _ in self.maquina.pulsos]
        self.gestiones = [None] + [g for _, g, _ in self.maquina.pulsos]
        self.activa = 0
        if gestion is not None:
            objetivo = os.path.realpath(gestion)
            for i, g in enumerate(self.gestiones[1:], 1):
                if os.path.realpath(g) == objetivo:
                    self.activa = i
                    break
            else:
                if os.path.isdir(gestion):
                    nombre = os.path.basename(os.path.normpath(gestion))
                    self.maquina.pulsos.append((
                        nombre, gestion,
                        pulso.Pulso(gestion, ahora=ahora,
                                    abrir=self.maquina.contador)))
                    self.nombres.append(nombre)
                    self.gestiones.append(gestion)
                    self.activa = len(self.nombres) - 1
        self.fotos = []

    def refresco(self, ahora=None):
        """Calcula todas las fotos una vez; devuelve la activa."""
        self.maquina.refresco(ahora)
        self.fotos = ([self.maquina.ultima] +
                      [d["foto"] for d in self.maquina.detalles])
        return self.fotos[self.activa]

    def cambiar(self, tecla) -> str | None:
        """Aplica una tecla sin leer nada. Devuelve 'salir' o None."""
        if tecla in ("q", "Q", "\x03"):
            return "salir"
        n = len(self.nombres)
        if tecla in ("→", "\t"):
            self.activa = (self.activa + 1) % n
        elif tecla == "←":
            self.activa = (self.activa - 1) % n
        elif isinstance(tecla, str) and tecla.isdigit():
            indice = int(tecla) - 1
            if 0 <= indice < n:
                self.activa = indice
        return None

    def dibujar(self, ancho: int = 120) -> str:
        barra = _barra_pestanas(self.nombres, self.activa, ancho)
        if not self.fotos:
            return barra
        if self.activa == 0:
            cuerpo = render_global(self.fotos[0], ancho)
        else:
            cuerpo = render(self.fotos[self.activa], ancho,
                            nombre=self.nombres[self.activa], cada=self.cada)
        return barra + "\n" + cuerpo


def _correr_pestanas(pestanas, *, cada, limite, reloj, teclado, out, ancho) -> int:
    """Bucle con teclado: `leer` reemplaza al `sleep` y la terminal se restaura."""
    out.write("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")
    hecho = 0
    try:
        teclado.activar()
        pestanas.refresco(reloj())
        while limite is None or hecho < limite:
            out.write("\x1b[H\x1b[2J" + pestanas.dibujar(ancho) + "\n")
            out.flush()
            hecho += 1
            if limite is not None and hecho >= limite:
                break
            tecla = teclado.leer(cada)
            if tecla is None:
                pestanas.refresco(reloj())     # venció el intervalo: lee lo nuevo
            elif pestanas.cambiar(tecla) == "salir":
                break
            # cambio de pestaña: redibuja la foto en memoria, sin leer nada
    except KeyboardInterrupt:
        pass
    finally:
        teclado.cerrar()
        out.write("\x1b[?25h\x1b[?1049l")
        out.flush()
    return 0


def _ancho_terminal() -> int:
    try:
        return os.get_terminal_size(sys.stdout.fileno()).columns
    except (OSError, AttributeError):
        return 120


def _correr(estado, dibujar, *, cada, json_mode, una_vez, es_tty, limite,
            reloj, dormir, out) -> int:
    """Bucle de refresco compartido: JSON, foto única o pantalla alterna."""
    hecho = 0
    if json_mode:
        while limite is None or hecho < limite:
            out.write(json.dumps(estado.refresco(reloj()), ensure_ascii=False) + "\n")
            out.flush()
            hecho += 1
            if limite is None or hecho < limite:
                dormir(cada)
        return 0

    if not es_tty or una_vez:
        out.write(dibujar(estado.refresco(reloj())) + "\n")
        out.flush()
        return 0

    out.write("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")
    try:
        while limite is None or hecho < limite:
            out.write("\x1b[H\x1b[2J" + dibujar(estado.refresco(reloj())) + "\n")
            out.flush()
            hecho += 1
            if limite is None or hecho < limite:
                dormir(cada)
    except KeyboardInterrupt:
        pass
    finally:
        out.write("\x1b[?25h\x1b[?1049l")
        out.flush()
    return 0


def main(argv=None, *, reloj=None, dormir=None, tty=None, salida=None,
         casa=None, teclado=None) -> int:
    ap = argparse.ArgumentParser(
        prog="relay panel", description="pulso del enjambre en la terminal")
    ap.add_argument("gestion", nargs="?", default=None)
    ap.add_argument("--cada", type=float, default=REFRESCO, help="segundos (mínimo 1)")
    ap.add_argument("--json", action="store_true", help="una línea JSON por refresco")
    ap.add_argument("--una-vez", action="store_true", help="una foto y sale, con TTY")
    ap.add_argument("--refrescos", type=int, default=0, help="número de refrescos")
    args = ap.parse_args(argv)
    if args.cada < MIN_REFRESCO or args.refrescos < 0:
        print("panel: --cada debe ser ≥ 1 s y --refrescos ≥ 0", file=sys.stderr)
        return 2

    out = salida if salida is not None else sys.stdout
    es_tty = sys.stdout.isatty() if tty is None else tty
    reloj = reloj or (lambda: datetime.datetime.now().astimezone())
    dormir = dormir or time.sleep
    ancho = _ancho_terminal()
    limite = args.refrescos if args.refrescos > 0 else (
        1 if args.una_vez or not es_tty else None)
    comun = {"cada": args.cada, "json_mode": args.json, "una_vez": args.una_vez,
             "es_tty": es_tty, "limite": limite, "reloj": reloj,
             "dormir": dormir, "out": out}

    # Con TTY, sin JSON y sin foto única hay pestañas y teclado. El JSON y
    # todos los caminos sin TTY siguen por `_correr`, con el contrato de hoy.
    if es_tty and not args.json and not args.una_vez and limite is None:
        try:
            pestanas = PanelPestanas(casa=casa, cada=args.cada, ahora=reloj(),
                                     gestion=args.gestion)
        except (ValueError, OSError) as exc:
            print("panel: " + str(exc), file=sys.stderr)
            return 2
        teclado = teclado or teclado_mod.Teclado(espera=args.cada)
        return _correr_pestanas(pestanas, cada=args.cada, limite=limite,
                                reloj=reloj, teclado=teclado, out=out, ancho=ancho)

    if args.gestion is None:
        try:
            estado = PanelMaquina(casa=casa, cada=args.cada, ahora=reloj())
        except (ValueError, OSError) as exc:
            print("panel: " + str(exc), file=sys.stderr)
            return 2
        return _correr(estado, lambda f: render_maquina(f, ancho), **comun)

    nombre = os.path.basename(os.path.normpath(args.gestion))
    try:
        estado = Panel(args.gestion, cada=args.cada, ahora=reloj())
    except (ValueError, OSError) as exc:
        print("panel: " + str(exc), file=sys.stderr)
        return 2
    return _correr(estado, lambda f: render(f, ancho, nombre=nombre, cada=args.cada),
                   **comun)


if __name__ == "__main__":
    sys.exit(main())
