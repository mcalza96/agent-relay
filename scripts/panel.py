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

import estilo
import firmas
import proyectos
import pulso
import teclado as teclado_mod
import umbrales

REFRESCO = 2.0       # D2
MIN_REFRESCO = 1.0
ANCHO_APILADO = 100
# Una sola definición de columnas para todos los bloques de tabla: el orden es
# la prioridad (la primera nunca se suelta). El ancho es un mínimo: `tabla`
# ensancha la columna si una celda como «✖ 15,2 m» no cabe en siete.
TABLA_COLS = (("titulo", 11, "<"), ("1h", 7, ">"), ("hoy", 7, ">"),
              ("barra", 9, "<"))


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

    def __init__(self, gestion, cada=REFRESCO, abrir=None, ahora=None,
                 casa=None):
        self.gestion = gestion
        self.cada = cada
        self.casa = casa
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
        # Enriquecimiento de vista: `pulso.foto()` conserva su esquema; los
        # indicadores de tokens salen de los MISMOS cursores ya drenados.
        foto["tokens"] = self.estado.tokens()
        _enriquecer_fondo(foto, self.casa, self.estado.ahora_ts)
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
        self.casa = casa
        self.contador = ContadorBytes(abrir)
        self.registro = registro or proyectos
        self.pulsos = []
        for entry in self.registro.lista(casa):
            gestion = entry.get("gestion")
            if not gestion or not os.path.isdir(gestion):
                continue
            nombre = os.path.basename(os.path.normpath(entry.get("repo") or gestion))
            self.pulsos.append((nombre, gestion, pulso.Pulso(
                gestion, ahora=ahora, abrir=self.contador, repo=entry.get("repo"))))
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
            _enriquecer_fondo(foto, self.casa, self.t)
            detalles.append({"nombre": nombre, "gestion": gestion, "foto": foto,
                             "carga": estado.ultima_carga(),
                             "tokens": estado.tokens()})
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
        "merges_hoy": foto["ventanas"]["hoy"]["flujo"]["merges"],
    }


def _roles(detalle: dict) -> dict:
    """Modelos y sesiones del proyecto, de su propia `foto()` ya calculada.

    Los tokens por rol vienen del mismo `Pulso` que ya drenó la foto: el
    harness y el modelo son datos de la fila, nunca literales de `panel.py`.
    Un rol sin tokens lleva `ciego`: la vista no inventa un cero.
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
        "filas": (detalle.get("tokens") or {}).get("roles", []),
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


# --- Estilo: alinear primero sobre texto plano, pintar después ---

def _nivel(clave, valor):
    """Nivel de la tabla única; el panel no lleva números de umbral."""
    return umbrales.nivel(clave, valor)


def _minutos(segundos):
    return None if not isinstance(segundos, (int, float)) else segundos / 60


def _nivel_atasco(minutos, clase):
    """Razón minutos/umbral sobre el umbral existente, sin crear uno nuevo."""
    umbral = (umbrales.POR_DEFECTO["dp_atasco_min"] if clase == "buzon"
              else umbrales.LINEA_QUIETA_MIN)
    return _nivel("atasco", None if minutos is None else minutos / umbral)


def _alinear(texto, ancho, *, alinea=">", modo=None, color=None,
             negrita=False, atenuado=False) -> str:
    """Alinea una sola celda sobre texto visible, antes de pintar."""
    return estilo.tabla((("texto", ancho, alinea),),
                        [{"texto": estilo.pintar(texto, color=color,
                                                negrita=negrita, atenuado=atenuado,
                                                modo=modo)}], ancho, modo=modo)[0]


def _con_marca(texto, nivel, modo=None) -> str:
    señal = estilo.marca(nivel, modo=modo)
    return (señal + " " + texto) if señal else texto


def _color_nivel(nivel):
    return estilo.COLOR_NIVEL.get(nivel)


def _celda(foto, fuente, valor, ventana, fmt=_n) -> str:
    """Celda de ancho fijo: dice `ciego`, nunca `CIEGO:<registro>` pegado.

    El motivo va al pie (`_pie`), que ya lo escribe. Así `558` y `ciego` no se
    pegan en `558CIEGO:ticks` cuando el ancho de columna es 7.
    """
    cob = foto["cobertura"].get(fuente, {})
    ciego = bool(cob.get("ciego") or (ventana == "hoy" and not cob.get("cubre_hoy", True)))
    if not ciego:
        return fmt(valor)
    if valor is None:
        return "ciego"
    return fmt(valor) + "*"


def _celdas(titulo, uno, hoy, *, niveles=(None, None), modo=None,
            acento=False, negrita=False, barra="") -> dict:
    """Una fila ya pintada en texto visible: `estilo.tabla` la alinea después."""
    u, h = (("cabecera", "cabecera") if acento else niveles)
    aten_u = u in ("cabecera", "ciego") or uno == "ciego"
    aten_h = h in ("cabecera", "ciego") or hoy == "ciego"
    return {
        "titulo": estilo.pintar(titulo, color=estilo.ACENTO if acento else None,
                                 negrita=acento, atenuado=not acento, modo=modo),
        "1h": estilo.pintar(_con_marca(uno, u, modo), color=_color_nivel(u),
                            negrita=negrita, atenuado=aten_u, modo=modo),
        "hoy": estilo.pintar(_con_marca(hoy, h, modo), color=_color_nivel(h),
                             negrita=negrita, atenuado=aten_h, modo=modo),
        "barra": " " + barra if barra else "",
    }


def _tabla(filas, modo=None) -> list[str]:
    return estilo.tabla(TABLA_COLS, filas, sum(c[1] for c in TABLA_COLS),
                        modo=modo)


def _bloque_flujo(foto, modo=None) -> list[str]:
    uno = foto["ventanas"]["1h"]["flujo"]
    hoy = foto["ventanas"]["hoy"]["flujo"]
    filas = [_celdas("FLUJO", "1h", "hoy", acento=True, modo=modo)]
    for titulo, clave in (("entregas", "entregas"), ("merges", "merges")):
        filas.append(_celdas(titulo, _celda(foto, "gates", uno[clave], "1h"),
                             _celda(foto, "gates", hoy[clave], "hoy"), modo=modo))
    filas.append(_celdas("devueltas",
                         _celda(foto, "gates", uno["devoluciones"]["total"], "1h"),
                         _celda(foto, "gates", hoy["devoluciones"]["total"], "hoy"),
                         modo=modo))
    for causa in pulso.CAUSAS_FLUJO:
        filas.append(_celdas(" " + causa,
                             _celda(foto, "gates", uno["devoluciones"]["por_causa"][causa], "1h"),
                             _celda(foto, "gates", hoy["devoluciones"]["por_causa"][causa], "hoy"),
                             modo=modo))
    u_tasa = uno["primera_pasada"]["tasa"]
    h_tasa = hoy["primera_pasada"]["tasa"]
    u_n = _nivel("primera_pasada", None if u_tasa is None else u_tasa * 100)
    h_n = _nivel("primera_pasada", None if h_tasa is None else h_tasa * 100)
    bar = estilo.barra(h_tasa, 1, color=_color_nivel(h_n), modo=modo)
    filas.append(_celdas("1.ª pasada",
                         _celda(foto, "gates", _pct(u_tasa), "1h"),
                         _celda(foto, "gates", _pct(h_tasa), "hoy"),
                         niveles=(u_n, h_n), barra=bar, modo=modo))
    return _tabla(filas, modo)


def _bloque_gate(foto, modo=None) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["gate"] for v in ("1h", "hoy"))
    filas = [_celdas("GATE", "1h", "hoy", acento=True, modo=modo)]
    for titulo, clave, cual, umbral in (
            ("espera p50", "espera", "p50", "gate_espera_p50"),
            ("espera p90", "espera", "p90", "gate_espera_p90"),
            ("dura p50", "duracion", "p50", "gate_dura_p50"),
            ("dura p90", "duracion", "p90", "gate_dura_p90")):
        niveles = (_nivel(umbral, _minutos(uno[clave][cual])),
                   _nivel(umbral, _minutos(hoy[clave][cual])))
        filas.append(_celdas(titulo, _dur(uno[clave][cual]), _dur(hoy[clave][cual]),
                             niveles=niveles, modo=modo))
    for titulo, clave in (("rojos", "rojos"), ("flaky", "flaky"),
                          ("incremental", "incremental"), ("completa", "completa"),
                          ("cache", "cache")):
        niveles = ((_nivel("flaky", uno["flaky"]), _nivel("flaky", hoy["flaky"]))
                   if clave == "flaky" else (None, None))
        filas.append(_celdas(titulo, _celda(foto, "gates", uno[clave], "1h"),
                             _celda(foto, "gates", hoy[clave], "hoy"),
                             niveles=niveles, modo=modo))
    flujo_uno = foto["ventanas"]["1h"]["flujo"]["devoluciones"]["por_causa"]
    flujo_hoy = foto["ventanas"]["hoy"]["flujo"]["devoluciones"]["por_causa"]
    for causa in pulso.CAUSAS_GATE:
        filas.append(_celdas(causa,
                             _celda(foto, "gates", flujo_uno[causa], "1h"),
                             _celda(foto, "gates", flujo_hoy[causa], "hoy"), modo=modo))
    return _tabla(filas, modo)


def _ahora(foto, modo=None) -> list[str]:
    """AHORA abre el cuadro, fuera de la tabla de DEVS."""
    carga = foto["ahora"]["carga"]
    return [estilo.pintar("AHORA", color=estilo.ACENTO, negrita=True, modo=modo)
            + estilo.pintar(
                f"  vivos {_dato_carga(carga['devs'])} · "
                f"suites {_dato_carga(carga['suites'])} · "
                f"carga {_dato_carga(carga['carga_1m'])}",
                negrita=True, modo=modo)]


def _bloque_devs(foto, modo=None) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["devs"] for v in ("1h", "hoy"))
    filas = [_celdas("DEVS", "1h", "hoy", acento=True, modo=modo)]
    filas.append(_celdas("sesiones", _celda(foto, "metricas", uno["sesiones"], "1h"),
                       _celda(foto, "metricas", hoy["sesiones"], "hoy"), modo=modo))
    niveles = (_nivel("dur_sesion_p50", _minutos(uno["duracion"]["p50"])),
               _nivel("dur_sesion_p50", _minutos(hoy["duracion"]["p50"])))
    filas.append(_celdas("dur p50", _dur(uno["duracion"]["p50"]),
                       _dur(hoy["duracion"]["p50"]), niveles=niveles, modo=modo))
    for modelo, cuenta in list(hoy["modelos"].items())[:2]:
        filas.append(_celdas(modelo[:11],
                           _celda(foto, "metricas", uno["modelos"].get(modelo), "1h"),
                           _celda(foto, "metricas", cuenta, "hoy"), modo=modo))
    tok = foto.get("tokens", {}).get("devs", {})
    tu, th = tok.get("1h", {}), tok.get("hoy", {})
    # Un dev sin tokens dice ciego en las dos columnas; nunca un cero.
    filas.append(_celdas("tok/entr.",
                       _dato_token(tu.get("tok_p50")),
                       _dato_token(th.get("tok_p50")), modo=modo))
    filas.append(_celdas("caché", _dato_token(tu.get("cache_pct"), _pct_token),
                       _dato_token(th.get("cache_pct"), _pct_token), modo=modo))
    for modelo in list(hoy["modelos"])[:2]:
        pm_u = tu.get("por_modelo", {}).get(modelo, {})
        pm_h = th.get("por_modelo", {}).get(modelo, {})
        filas.append(_celdas(" " + modelo[:10],
                           _dato_token(pm_u.get("tok_p50")),
                           _dato_token(pm_h.get("tok_p50")), modo=modo))
        filas.append(_celdas("  caché",
                           _dato_token(pm_u.get("cache_pct"), _pct_token),
                           _dato_token(pm_h.get("cache_pct"), _pct_token),
                           modo=modo))
    return _tabla(filas, modo)


def _antiguedad_fondo(casa: str | None, ahora_ts: float) -> float | None:
    """Segundos desde la última pasada del fondo; None si aún no hay marca."""
    datos = proyectos._leer_estado(casa)
    pasada = datos.get("ultima_pasada")
    if not isinstance(pasada, dict):
        return None
    epoch = pasada.get("epoch")
    if not isinstance(epoch, (int, float)) or isinstance(epoch, bool):
        return None
    return max(0.0, ahora_ts - epoch)


def _enriquecer_fondo(foto: dict, casa: str | None, ahora_ts: float) -> dict:
    """Agrega la antigüedad a la foto sin inventar marca cuando no hay datos."""
    edad = _antiguedad_fondo(casa, ahora_ts)
    if edad is not None:
        foto["ultima_pasada"] = {"edad_s": edad}
    return foto


def _bloque_fondo(foto, modo=None) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["fondo"] for v in ("1h", "hoy"))
    marcas = []
    for fuente in ("wakes", "ticks", "costo-fondo"):
        if foto["cobertura"][fuente]["ciego"] or not foto["cobertura"][fuente]["cubre_hoy"]:
            marcas.append("*")
    filas = [_celdas("FONDO", "1h", "hoy" + ("".join(marcas) if marcas else ""),
                   acento=True, modo=modo)]
    for titulo, clave, fuente in (("despertares", "despertares", "wakes"),
                                  ("ticks omit.", "ticks_omitidos", "ticks")):
        filas.append(_celdas(titulo,
                           _celda(foto, fuente, uno[clave]["total"], "1h"),
                           _celda(foto, fuente, hoy[clave]["total"], "hoy"), modo=modo))
    filas.append(_celdas("CPU fondo",
                       _celda(foto, "costo-fondo", uno["cpu"]["total"], "1h", _ms),
                       _celda(foto, "costo-fondo", hoy["cpu"]["total"], "hoy", _ms),
                       modo=modo))
    marca = foto.get("ultima_pasada")
    if isinstance(marca, dict) and isinstance(marca.get("edad_s"), (int, float)):
        filas.append({"titulo": estilo.pintar(
            f"última pasada hace {_dur(marca['edad_s'])}",
            atenuado=True, modo=modo)})
    return _tabla(filas, modo)


def _bloque_atascos(foto, modo=None) -> list[str]:
    ata = foto["ahora"]["atascos"]
    filas = [estilo.pintar("ATASCOS", color=estilo.ACENTO, negrita=True, modo=modo)]
    for item in ata["buzones"]:
        nivel = _nivel_atasco(item["minutos"], "buzon")
        filas.append(_con_marca(
            f"buzón {item['buzon']}: {item['sin_leer']} sin leer "
            f"{_n(item['minutos'])} min", nivel, modo))
    for item in ata["lineas_quietas"]:
        nivel = _nivel_atasco(item["minutos"], "linea")
        filas.append(_con_marca(
            f"línea {item['linea']} quieta {_n(item['minutos'])} min", nivel, modo))
    for item in ata["pedidos_varados"]:
        nivel = _nivel_atasco(item["minutos"], "linea")
        filas.append(_con_marca(
            f"pedido {item['id']} {_n(item['minutos'])} min", nivel, modo))
    if len(filas) == 1:
        filas.append(estilo.pintar("sin atascos", atenuado=True, modo=modo))
    return filas


def _hora(t) -> str:
    return datetime.datetime.fromtimestamp(
        t, datetime.timezone.utc).astimezone().strftime("%H:%M:%S")


def _pie(foto, nombre, cada, cpu_ms, modo=None) -> list[str]:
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
    return [estilo.pintar(x, atenuado=True, modo=modo) for x in filas]


def _cortar(texto: str, ancho: int, *, modo=None) -> str:
    """Recorta por columnas visibles: el ancho se mide sin escapes."""
    return estilo.cortar(texto, ancho, modo=modo)


def _lado_a_lado(bloques, ancho, partes, *, modo=None) -> list[str]:
    """Bloques como columnas de UNA tabla; el orden es su prioridad."""
    disp = ancho - 2 * (len(bloques) - 1)
    anchos = [max(8, disp * p // 100) for p in partes]
    anchos[-1] = disp - sum(anchos[:-1])
    cols = [(f"b{i}", w, "<") for i, w in enumerate(anchos)]
    return estilo.tabla(cols, [{f"b{i}": b for i, b in enumerate(bloques)}],
                        ancho, separador="  ", modo=modo)


def render(foto: dict, ancho: int = 120, *, nombre: str = "gestion",
           cada: float = REFRESCO, modo=None) -> str:
    """Texto de la foto: función pura de la foto, el ancho y la etiqueta."""
    ancho = max(24, int(ancho))
    bloques = (_bloque_flujo(foto, modo), _bloque_gate(foto, modo),
               _bloque_devs(foto, modo), _bloque_fondo(foto, modo),
               _bloque_atascos(foto, modo))
    pie = _pie(foto, nombre, cada, foto.get("costo", {}).get("cpu_ms"), modo)
    lineas = [_cortar(x, ancho, modo=modo) for x in _ahora(foto, modo)]
    if ancho <= ANCHO_APILADO:
        for bloque in bloques:
            lineas.append("")
            lineas += [_cortar(x, ancho, modo=modo) for x in bloque]
    else:
        lineas.append("")
        lineas += _lado_a_lado(bloques[:3], ancho, (40, 28, 32), modo=modo)
        lineas.append("")
        lineas += _lado_a_lado(bloques[3:], ancho, (33, 67), modo=modo)
    lineas.append("")
    lineas += [_cortar(x, ancho, modo=modo) for x in pie]
    return "\n".join(lineas).rstrip()


def _dato_carga(valor, fmt=_n) -> str:
    """Campo de la fila de carga: sin productor dice CIEGO, nunca cero."""
    return "CIEGO:carga" if valor is None else fmt(valor)


def _pct_token(valor) -> str:
    """`cache_pct` ya viene en porcentaje; `_pct` espera una tasa 0-1."""
    return _pct(None if valor is None else valor / 100)


def _dato_token(valor, fmt=_n) -> str:
    """Celda de tokens: sin dato dice `ciego`, atenuado, nunca 0."""
    return "ciego" if valor is None else fmt(valor)


def _bloque_maquina(maquina: dict | None, modo=None) -> list[str]:
    if not maquina or not maquina.get("cubierto"):
        maquina = {}  # sin productor: cada campo dice CIEGO, ninguno es cero
    ncpu, total = maquina.get("ncpu"), maquina.get("mem_total_mb")
    libre, rec = maquina.get("mem_libre_mb"), maquina.get("mem_recuperable_mb")
    carga = maquina.get("carga_1m")
    n_carga = _nivel("carga", None if carga is None or not ncpu else carga / ncpu)
    bar_carga = estilo.barra(carga, ncpu, color=_color_nivel(n_carga), modo=modo)
    filas = [
        estilo.pintar("MAQUINA", color=estilo.ACENTO, negrita=True, modo=modo)
        + f" · carga 1/5/15 sobre {_dato_carga(ncpu)} CPU",
        (f"1m {_dato_carga(maquina.get('carga_1m'))}  "
         f"5m {_dato_carga(maquina.get('carga_5m'))}  "
         f"15m {_dato_carga(maquina.get('carga_15m'))}"),
    ]
    if bar_carga:
        filas[1] += "  " + bar_carga
    if None in (total, libre, rec):
        filas.append("memoria CIEGO:carga")
    else:
        disp = (libre + rec) / total * 100 if total else None
        bar_mem = estilo.barra(disp, 100, color=_color_nivel(_nivel("memoria", disp)),
                               modo=modo)
        filas.append(f"mem libre {_n(libre)} / {_n(total)} MB · "
                     f"recuperable {_n(rec)} MB" + ("  " + bar_mem if bar_mem else ""))
    top = maquina.get("top") or []
    if top:
        filas.append("top " + " · ".join(
            f"{p['nombre']} {_n(p.get('cpu'))}% {_n(p.get('rss_mb'))} MB"
            for p in top))
    else:
        filas.append("top CIEGO:carga")
    return filas


def _bloque_proyectos(resumenes: list, ancho: int, modo=None) -> list[str]:
    """PROYECTOS como tabla: una fila por proyecto, alineada por `estilo.tabla`."""
    cols = (("proyecto", 16, "<"), ("devs", 5, ">"), ("suites", 6, ">"),
            ("atascos", 8, ">"), ("PRs en espera", 14, ">"),
            ("mergeadas hoy", 14, ">"), ("barra devs/cupo", 9, "<"))
    filas = [{c[0]: c[0] for c in cols}]   # rótulo de la barra en la cabecera
    for r in resumenes:
        filas.append(dict(zip(
            (c[0] for c in cols),
            (estilo.pintar(r["nombre"], color=estilo.ACENTO, negrita=True, modo=modo)
             + " · " + os.path.basename(os.path.normpath(r["gestion"])),
             "devs " + _n(r["devs"]), "suites " + _dato_carga(r["suites"]),
             "atascos " + _n(r["atascos"]), "PRs en espera " + _n(r["prs_espera"]),
             "mergeadas hoy " + _n(r["merges_hoy"]), estilo.barra(
                 r["devs"], umbrales.cupo_maquina, color=estilo.ACENTO, modo=modo)))))
    return [""] + estilo.tabla(cols, filas, ancho, separador=" ", modo=modo)


def render_maquina(foto: dict, ancho: int = 120, modo=None) -> str:
    """Texto del panel de máquina: función pura de la foto y del ancho."""
    ancho = max(24, int(ancho))
    lineas = [_cortar(x, ancho, modo=modo)
              for x in _bloque_maquina(foto.get("maquina"), modo)]
    lineas += [_cortar(x, ancho, modo=modo)
               for x in _bloque_proyectos(foto.get("proyectos", []), ancho, modo)]
    lineas.append("")
    cpu_ms = foto.get("costo", {}).get("cpu_ms")
    lineas.append(_cortar(
        estilo.pintar(
            f"relay panel · máquina · {_hora(foto['t'])} · refresco "
            f"{_n(foto.get('costo', {}).get('cada_s', REFRESCO))} s · "
            f"{_n(cpu_ms)} ms CPU", atenuado=True, modo=modo), ancho, modo=modo))
    return "\n".join(lineas).rstrip()


def _bloque_roles(foto: dict, ancho: int, modo=None) -> list[str]:
    """ROLES de todos los proyectos, sobre la foto de máquina ya en memoria.

    Forma de la propuesta de Fable: `rol · harness · modelo`, tokens 1h/hoy
    con barra de parte sobre el total del día y % de caché. Un rol sin tokens
    muestra `ciego` en las tres columnas y no dibuja barra. Harness y modelo
    son datos de la fila, nunca nombres escritos aquí.
    """
    lineas = ["", estilo.pintar(
        "ROLES       rol · harness · modelo  tok 1h  tok hoy         caché",
        color=estilo.ACENTO, negrita=True, modo=modo)]
    cols = (("rol", 12, "<"), ("detalle", 21, "<"), ("1h", 7, ">"),
            ("hoy", 7, ">"), ("barra", 8, "<"), ("caché", 6, ">"))
    for proyecto in foto.get("roles", []):
        lineas.append(_cortar(proyecto["nombre"], ancho, modo=modo))
        filas = proyecto.get("filas") or []
        if not filas:
            lineas.append(_cortar(estilo.pintar(
                "  sin roles con dato de tokens", atenuado=True, modo=modo),
                ancho, modo=modo))
            continue
        total = sum(f["hoy"]["tokens"] or 0 for f in filas
                    if not f.get("ciego"))
        tabla_filas = []
        for fila in filas:
            ciego = bool(fila.get("ciego"))
            etiqueta = (f"dev ×{fila['n']}" if fila["rol"] == "dev"
                        else str(fila.get("buzon") or fila["rol"]))
            detalle = f"{fila.get('harness') or '—'} · {fila.get('modelo') or '—'}"
            if ciego:
                tabla_filas.append({
                    "rol": estilo.pintar(etiqueta, atenuado=True, modo=modo),
                    "detalle": estilo.pintar(detalle, atenuado=True, modo=modo),
                    "1h": estilo.pintar("ciego", atenuado=True, modo=modo),
                    "hoy": estilo.pintar("ciego", atenuado=True, modo=modo),
                    "caché": estilo.pintar("ciego", atenuado=True, modo=modo),
                })
            else:
                barra = estilo.barra(fila["hoy"]["tokens"], total,
                                     color=estilo.ACENTO, modo=modo)
                tabla_filas.append({
                    "rol": etiqueta, "detalle": detalle,
                    "1h": _n(fila["1h"]["tokens"]), "hoy": _n(fila["hoy"]["tokens"]),
                    "barra": barra, "caché": _pct_token(fila["hoy"]["cache_pct"]),
                })
        lineas += [_cortar(x, ancho, modo=modo)
                   for x in estilo.tabla(cols, tabla_filas, ancho,
                                         separador=" ", modo=modo)]
    return lineas


def render_global(foto: dict, ancho: int = 120, modo=None) -> str:
    """Pestaña Global: la vista de máquina más los ROLES de cada proyecto."""
    ancho = max(24, int(ancho))
    return "\n".join([render_maquina(foto, ancho, modo)] +
                     _bloque_roles(foto, ancho, modo)).rstrip()


def _barra_pestanas(nombres: list[str], activa: int, ancho: int, modo=None) -> str:
    partes = []
    for i, nombre in enumerate(nombres):
        etiqueta = f"{i + 1} {nombre}" if i < 9 else f"   {nombre}"
        if i == activa:
            if modo is not None and not modo.unicode:
                etiqueta = "[" + etiqueta + "]"
            else:
                etiqueta = "▌" + etiqueta + "▐"
            partes.append(estilo.pintar(etiqueta, color=estilo.ACENTO,
                                        negrita=True, modo=modo))
        else:
            partes.append(estilo.pintar(etiqueta, atenuado=True, modo=modo))
    return _cortar("  ".join(partes), ancho, modo=modo)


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

    def dibujar(self, ancho: int = 120, modo=None) -> str:
        barra = _barra_pestanas(self.nombres, self.activa, ancho, modo)
        if not self.fotos:
            return barra
        if self.activa == 0:
            cuerpo = render_global(self.fotos[0], ancho, modo)
        else:
            cuerpo = render(self.fotos[self.activa], ancho, modo=modo,
                            nombre=self.nombres[self.activa], cada=self.cada)
        return barra + "\n" + cuerpo


def _correr_pestanas(pestanas, *, cada, limite, reloj, teclado, out, ancho,
                     modo=None) -> int:
    """Bucle con teclado: `leer` reemplaza al `sleep` y la terminal se restaura."""
    out.write("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")
    hecho = 0
    try:
        teclado.activar()
        pestanas.refresco(reloj())
        while limite is None or hecho < limite:
            out.write("\x1b[H\x1b[2J" + pestanas.dibujar(ancho, modo) + "\n")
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
    # Una sola detección al partir: sin TTY, NO_COLOR, TERM=dumb o --json,
    # texto plano. El modo viaja hasta el render; las barras y marcas siguen.
    modo = estilo.detectar(salida=out, json_mode=args.json, tty=es_tty)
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
                                reloj=reloj, teclado=teclado, out=out, ancho=ancho,
                                modo=modo)

    if args.gestion is None:
        try:
            estado = PanelMaquina(casa=casa, cada=args.cada, ahora=reloj())
        except (ValueError, OSError) as exc:
            print("panel: " + str(exc), file=sys.stderr)
            return 2
        return _correr(estado, lambda f: render_maquina(f, ancho, modo), **comun)

    nombre = os.path.basename(os.path.normpath(args.gestion))
    try:
        estado = Panel(args.gestion, cada=args.cada, ahora=reloj(), casa=casa)
    except (ValueError, OSError) as exc:
        print("panel: " + str(exc), file=sys.stderr)
        return 2
    return _correr(estado,
                   lambda f: render(f, ancho, nombre=nombre, cada=args.cada, modo=modo),
                   **comun)


if __name__ == "__main__":
    sys.exit(main())
