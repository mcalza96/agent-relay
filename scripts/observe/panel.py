#!/usr/bin/env python3
"""PANEL: el pulso del enjambre en la terminal (`pulso.py`), sin `observa`."""
from __future__ import annotations

import argparse
import datetime
import json
import os
import sys
import time

import carga
import estilo
import firmas
import proyectos
import pulso
import pulso_roles
import roles
import teclado as teclado_mod
import umbrales
from dw.nucleo import recibos as leer_recibos

SIN_REGISTRO = True  # PANEL-SIN-REGISTRO: solo lectura; `relay panel` no exige registro
REFRESCO = 2.0       # D2
MIN_REFRESCO = 1.0
ANCHO_APILADO = 100
# Columnas por prioridad (la primera nunca se suelta); el ancho es un mínimo.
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
    if isinstance(ahora, datetime.datetime):
        momento = ahora
    else:
        momento = datetime.datetime.fromisoformat(str(ahora).replace("Z", "+00:00"))
    return firmas._consciente(momento)

def _fijar_reloj(estado, ahora) -> None:
    momento = _momento(ahora)
    estado.ahora, estado.ahora_ts = momento, momento.timestamp()
    estado.hoy_ts = momento.replace(hour=0, minute=0, second=0, microsecond=0).timestamp()
    estado.un_hora_ts = (momento - datetime.timedelta(hours=1)).timestamp()

class Panel:
    """Estado del refresco: un `Pulso`, un contador de bytes y su CPU."""

    def __init__(self, gestion, cada=REFRESCO, abrir=None, ahora=None, casa=None, medir=False):
        self.gestion, self.cada, self.casa, self.medir = gestion, cada, casa, medir
        self.contador = ContadorBytes(abrir)
        # Sin PO/PM en el refresco de una gestión: parámetro, no atributo ajeno.
        self.estado = pulso.Pulso(gestion, ahora=ahora, abrir=self.contador, sesiones=False)
        self.inicio, self.n, self.arranque_ms, self.factor = time.perf_counter(), 0, None, 1

    def refresco(self, ahora=None) -> dict:
        if ahora is not None:
            _fijar_reloj(self.estado, ahora)
        cpu_antes, bytes_antes, t0 = (_cpu_ms(), self.contador.bytes,
                                      time.time() * umbrales.MS_POR_SEG)
        foto = self.estado.foto()
        # Enriquecimiento de vista: `pulso.foto()` conserva su esquema.
        foto["relojes"] = self.estado.relojes()
        foto["tokens"] = self.estado.tokens()
        foto["lineas"] = self.estado.lineas()
        foto["ahora"]["en_curso"] = self.estado.en_curso()
        foto["ciclo"] = self.estado.ciclo()
        foto["ayer_a_esta_hora"] = self.estado.ayer_a_esta_hora()
        razones = self.estado.razones(foto)
        if razones: foto["razones"] = razones
        # La carga de ahora se mide al mostrar, nunca se lee del registro.
        foto["ahora"]["carga"]["en_vivo"] = carga.maquina()
        cpu = round(_cpu_ms() - cpu_antes, 3)
        self.factor = pulso.factor_de_tope(foto)   # tope relativo: intervalo x2
        if self.medir: pulso.anotar_pintada(self.gestion, t0)
        self.n += 1
        if self.arranque_ms is None:
            self.arranque_ms = round((time.perf_counter() - self.inicio) * 1000, 1)
        foto["costo"] = {"cpu_ms": cpu, "bytes": self.contador.bytes - bytes_antes,
                         "refresco": self.n, "cada_s": self.cada * self.factor,
                         "arranque_ms": self.arranque_ms, "rss_mb": _rss_mb()}
        foto["relojes"][-1]["cada"] = self.cada * self.factor  # pulso se mide solo
        return foto

class PanelMaquina:
    """Un `Pulso` por gestión; la máquina la mide `medir`."""

    def __init__(self, casa=None, cada=REFRESCO, abrir=None, ahora=None,
                 registro=None, medir=None):
        self.cada, self.casa, self.medir = cada, casa, medir or carga.maquina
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
        self.inicio, self.n, self.arranque_ms = time.perf_counter(), 0, None
        self.detalles, self.ultima = [], None   # fotos ya calculadas, para las pestañas

    def refresco(self, ahora=None) -> dict:
        if ahora is not None:
            self.t = _momento(ahora).timestamp()
            for _, _, estado in self.pulsos:
                _fijar_reloj(estado, ahora)
        cpu_antes, bytes_antes = _cpu_ms(), self.contador.bytes
        detalles = []
        for nombre, gestion, estado in self.pulsos:
            foto = estado.foto()
            foto["relojes"] = estado.relojes()
            razones = estado.razones(foto)
            if razones: foto["razones"] = razones
            lineas = estado.lineas()
            detalles.append({"nombre": nombre, "gestion": gestion, "foto": foto,
                             "tokens": estado.tokens(), "lineas": lineas,
                             "sesiones": (estado.sesiones_roles() if hasattr(estado, "sesiones_roles") else None)})
        cpu = round(_cpu_ms() - cpu_antes, 3)
        self.n += 1
        if self.arranque_ms is None:
            self.arranque_ms = round((time.perf_counter() - self.inicio) * 1000, 1)
        maquina, gs = dict(self.medir()), [d["foto"]["ahora"]["carga"]["gates"] for d in detalles]
        tope = umbrales.gate_concurrencia_efectiva()
        c = sum(x["corriendo"] for x in gs); e = sum(x["encolados"] for x in gs)
        edades = [x["antiguo_min"] for x in gs if x["antiguo_min"] is not None]
        g = {"corriendo": c, "tope": tope, "encolados": e, "mas_antiguo_min": max(edades) if edades else None,
             "alerta": bool(e and c < tope), "ciego": any(x["ciego"] for x in gs) or not gs}
        maquina["gates"], self.detalles = g, detalles
        self.ultima = {"esquema": 1, "t": self.t, "maquina": maquina, "gates": g,
                       "relojes": (detalles[0]["foto"]["relojes"] if detalles else []),
                       "proyectos": [_resumen(d, tope) for d in detalles],
                       "roles": [_roles(d) for d in detalles],
                       "lineas": {"hoy": [f for d in detalles for f in d["lineas"]["hoy"]]},
                       "costo": {"cpu_ms": cpu, "bytes": self.contador.bytes - bytes_antes, "refresco": self.n,
                                 "cada_s": self.cada, "arranque_ms": self.arranque_ms, "rss_mb": _rss_mb()}}
        return self.ultima

def _prs_en_espera(gestion: str) -> int:
    """Recibos del lector único; `closed` ya se integró."""
    total = 0
    for _pid, datos, _path in leer_recibos(os.path.join(gestion, "inbox")):
        pr = datos.get("pr")
        if (isinstance(pr, int) and not isinstance(pr, bool)
                and datos.get("status") == "delivered"):
            total += 1
    return total

def _resumen(detalle: dict, tope=None) -> dict:
    foto, carga = detalle["foto"], detalle["foto"]["ahora"]["carga"]
    g = carga.get("gates") or {}   # la cola que PULSO ya leyó: una sola fuente
    # El proyecto cuenta `corriendo`; AHORA muestra el `suites` de carga.
    return {"nombre": detalle["nombre"], "gestion": detalle["gestion"], "devs": carga["devs"],
            "suites": carga.get("suites_cola", carga["suites"]),
            "atascos": sum(len(v) for v in foto["ahora"]["atascos"].values() if isinstance(v, list)),
            "prs_espera": _prs_en_espera(detalle["gestion"]),
            "merges_hoy": foto["ventanas"]["hoy"]["flujo"]["merges"],
            "gates": g, "tope": tope, "vivos": g.get("vivos") or [], "tickets": g.get("tickets"),
            "sesiones": detalle.get("sesiones") or pulso_roles.VACIO}

def _roles(detalle: dict) -> dict:
    foto = detalle["foto"]
    uno, hoy = (foto["ventanas"][v]["devs"] for v in ("1h", "hoy"))
    modelos = sorted(set(uno["modelos"]) | set(hoy["modelos"]))
    return {"nombre": detalle["nombre"], "sesiones": {"1h": uno["sesiones"], "hoy": hoy["sesiones"]},
            "modelos": [{"modelo": m, "1h": uno["modelos"].get(m, 0), "hoy": hoy["modelos"].get(m, 0)} for m in modelos],
            "filas": (detalle.get("tokens") or {}).get("roles", [])}


# --- Formato (funciones puras de la foto y del ancho) ---
def _n(valor) -> str:
    if valor is None or isinstance(valor, bool):
        return "—"
    if not isinstance(valor, (int, float)):
        return str(valor)
    if abs(valor) < 1000:
        texto = f"{valor:.1f}".replace(".", ",")
        return texto.rstrip("0").rstrip(",") or "0"
    redondeado = float(f"{valor:.3g}")
    for divisor, sufijo in ((1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")):
        if abs(redondeado) >= divisor:
            return f"{redondeado / divisor:.3g}".replace(".", ",") + sufijo
    return str(redondeado)

def _dur(segundos) -> str:
    if not isinstance(segundos, (int, float)) or isinstance(segundos, bool):
        return "—"
    if segundos < 60:
        return _n(round(segundos, 1)) + " s"
    if segundos < 3600:
        return _n(round(segundos / 60, 1)) + " m"
    return _n(round(segundos / 3600, 1)) + " h"

def _ms(milis) -> str:
    if not isinstance(milis, (int, float)) or isinstance(milis, bool):
        return "—"
    texto = f"{round(milis / 1000, 1):.1f}".replace(".", ",")
    return texto.rstrip("0").rstrip(",") + " s"

def _pct(tasa) -> str:
    return "—" if not isinstance(tasa, (int, float)) else f"{round(tasa * 100)}%"


# --- Estilo: alinear primero sobre texto plano, pintar después ---

def _nivel(clave, valor):
    return umbrales.nivel(clave, valor)

def _minutos(segundos):
    return None if not isinstance(segundos, (int, float)) else segundos / 60

def _nivel_atasco(minutos, clase):
    umbral = (umbrales.POR_DEFECTO["dp_atasco_min"] if clase == "buzon"
              else umbrales.LINEA_QUIETA_MIN)
    return _nivel("atasco", None if minutos is None else minutos / umbral)

def _alinear(texto, ancho, *, alinea=">", modo=None, color=None,
             negrita=False, atenuado=False) -> str:
    """Alinea una sola celda sobre texto visible, antes de pintar."""
    return estilo.tabla((("texto", ancho, alinea),), [{"texto": estilo.pintar(
        texto, color=color, negrita=negrita, atenuado=atenuado, modo=modo)}],
        ancho, modo=modo)[0]

def _con_marca(texto, nivel, modo=None) -> str:
    señal = estilo.marca(nivel, modo=modo)
    return (señal + " " + texto) if señal else texto

def _color_nivel(nivel):
    return estilo.COLOR_NIVEL.get(nivel)

def _celda(foto, fuente, valor, ventana, fmt=_n) -> str:
    """Celda de ancho fijo: dice `ciego`; el motivo va al pie (`_pie`)."""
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
    return {"titulo": estilo.pintar(titulo, color=estilo.ACENTO if acento else None,
                negrita=acento, atenuado=not acento, modo=modo),
            "1h": estilo.pintar(_con_marca(uno, u, modo), color=_color_nivel(u),
                negrita=negrita, atenuado=aten_u, modo=modo),
            "hoy": estilo.pintar(_con_marca(hoy, h, modo), color=_color_nivel(h),
                negrita=negrita, atenuado=aten_h, modo=modo),
            "barra": " " + barra if barra else ""}

def _tabla(filas, modo=None) -> list[str]:
    return estilo.tabla(TABLA_COLS, filas, sum(c[1] for c in TABLA_COLS),
                        modo=modo)

def _bloque_flujo(foto, modo=None) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["flujo"] for v in ("1h", "hoy"))
    filas = [_celdas("FLUJO", "1h", "hoy", acento=True, modo=modo)]
    for titulo, clave in (("entregas", "entregas"), ("merges", "merges")):
        filas.append(_celdas(titulo, _celda(foto, "gates", uno[clave], "1h"),
                             _celda(foto, "gates", hoy[clave], "hoy"), modo=modo))
    filas.append(_celdas("devueltas", _celda(foto, "gates", uno["devoluciones"]["total"], "1h"),
                         _celda(foto, "gates", hoy["devoluciones"]["total"], "hoy"), modo=modo))
    for causa in pulso.CAUSAS_FLUJO:
        u = _celda(foto, "gates", uno["devoluciones"]["por_causa"][causa], "1h")
        h = _celda(foto, "gates", hoy["devoluciones"]["por_causa"][causa], "hoy")
        filas.append(_celdas(" " + causa, u, h, modo=modo))
    u_tasa, h_tasa = (uno["primera_pasada"]["tasa"], hoy["primera_pasada"]["tasa"])
    u_n = _nivel("primera_pasada", None if u_tasa is None else u_tasa * 100)
    h_n = _nivel("primera_pasada", None if h_tasa is None else h_tasa * 100)
    bar = estilo.barra(h_tasa, 1, color=_color_nivel(h_n), modo=modo)
    filas.append(_celdas("1.ª pasada", _celda(foto, "gates", _pct(u_tasa), "1h"),
                         _celda(foto, "gates", _pct(h_tasa), "hoy"),
                         niveles=(u_n, h_n), barra=bar, modo=modo))
    return _tabla(filas, modo)

def _bloque_gate(foto, modo=None) -> list[str]:
    uno, hoy = (foto["ventanas"][v]["gate"] for v in ("1h", "hoy"))
    filas = [_celdas("GATE", "1h", "hoy", acento=True, modo=modo)]
    for titulo, clave, cual, umbral in (("espera p50", "espera", "p50", "gate_espera_p50"),
            ("espera p90", "espera", "p90", "gate_espera_p90"),
            ("dura p50", "duracion", "p50", "gate_dura_p50"),
            ("dura p90", "duracion", "p90", "gate_dura_p90")):
        niveles = (_nivel(umbral, _minutos(uno[clave][cual])),
                   _nivel(umbral, _minutos(hoy[clave][cual])))
        filas.append(_celdas(titulo, _dur(uno[clave][cual]), _dur(hoy[clave][cual]),
                             niveles=niveles, modo=modo))
    for titulo, clave in (("rojos", "rojos"), ("flaky", "flaky"), ("incremental", "incremental"),
                          ("completa", "completa"), ("cache", "cache")):
        niveles = ((_nivel("flaky", uno["flaky"]), _nivel("flaky", hoy["flaky"]))
                   if clave == "flaky" else (None, None))
        filas.append(_celdas(titulo, _celda(foto, "gates", uno[clave], "1h"),
                             _celda(foto, "gates", hoy[clave], "hoy"),
                             niveles=niveles, modo=modo))
    flujo_uno = foto["ventanas"]["1h"]["flujo"]["devoluciones"]["por_causa"]
    flujo_hoy = foto["ventanas"]["hoy"]["flujo"]["devoluciones"]["por_causa"]
    for causa in pulso.CAUSAS_GATE:
        u = _celda(foto, "gates", flujo_uno[causa], "1h")
        h = _celda(foto, "gates", flujo_hoy[causa], "hoy")
        filas.append(_celdas(causa, u, h, modo=modo))
    return _tabla(filas, modo)

def _ahora(foto, modo=None) -> list[str]:
    """AHORA abre el cuadro, fuera de la tabla de DEVS."""
    actual = foto["ahora"]["carga"]
    texto_carga = carga.texto_ahora(actual, _dato)
    return [estilo.pintar("AHORA", color=estilo.ACENTO, negrita=True, modo=modo)
            + estilo.pintar(
                f"  vivos {_dato(actual['devs'])} · "
                f"suites {_dato(actual['suites'])} · "
                f"{texto_carga}",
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
                       _dato(tu.get("tok_p50"), ciego="ciego"),
                       _dato(th.get("tok_p50"), ciego="ciego"), modo=modo))
    filas.append(_celdas("caché", _dato(tu.get("cache_pct"), _pct_token, "ciego"),
                       _dato(th.get("cache_pct"), _pct_token, "ciego"), modo=modo))
    for modelo in list(hoy["modelos"])[:2]:
        pm_u = tu.get("por_modelo", {}).get(modelo, {})
        pm_h = th.get("por_modelo", {}).get(modelo, {})
        filas.append(_celdas(" " + modelo[:10],
                           _dato(pm_u.get("tok_p50"), ciego="ciego"),
                           _dato(pm_h.get("tok_p50"), ciego="ciego"), modo=modo))
        filas.append(_celdas("  caché",
                           _dato(pm_u.get("cache_pct"), _pct_token, "ciego"),
                           _dato(pm_h.get("cache_pct"), _pct_token, "ciego"),
                           modo=modo))
    return _tabla(filas, modo)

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
    return _tabla(filas, modo)

def _bloque_relojes(foto, ancho, modo=None) -> list[str]:
    """RELOJES: una fila por reloj del registro, con el semáforo de atraso."""
    cols = (("reloj", 10, "<"), ("cada", 6, ">"), ("última", 8, ">"), ("atraso", 9, ">"),
            ("corridas 1h", 6, ">"), ("p50", 7, ">"), ("p90", 7, ">"),
            ("omitidas 1h", 6, ">"), ("CPU hoy", 8, ">"))
    def celda(r):
        m = estilo.marca(r["nivel"], modo=modo)
        return {"reloj": estilo.pintar(r["reloj"], color=estilo.ACENTO, modo=modo),
                "cada": _dur(r["cada"]), "última": "—" if r["ultima"] is None else _hora(r["ultima"]),
                "atraso": (m + " " if m else "") + (_dur(r["atraso"]) if r["atraso"] is not None else "—"),
                "corridas 1h": "sin corridas" if r["corridas"] is None else _n(r["corridas"]),
                "p50": _ms(r["p50"]), "p90": _ms(r["p90"]),
                "omitidas 1h": "—" if r["omitidas"] is None else _n(r["omitidas"]),
                "CPU hoy": _ms(r["cpu_ms"])}
    filas = [{c[0]: c[0] for c in cols}] + [celda(r) for r in foto.get("relojes", ())]
    return [estilo.pintar("RELOJES", color=estilo.ACENTO, negrita=True, modo=modo)] + estilo.tabla(
        cols, filas, ancho, separador=" ", modo=modo)

def render_relojes(foto: dict, ancho: int = 120, modo=None) -> str:
    """Tabla RELOJES: bloque listo para sumar a cualquier vista de PULSO."""
    ancho = max(24, int(ancho))
    return "\n".join(_cortar(x, ancho, modo=modo)
                     for x in _bloque_relojes(foto, ancho, modo))

def _bloque_atascos(foto, modo=None) -> list[str]:
    ata = foto["ahora"]["atascos"]
    filas = [estilo.pintar("ATASCOS", color=estilo.ACENTO, negrita=True, modo=modo)]
    for clave, plantilla in (
            ("buzones", "buzón {buzon}: {sin_leer} sin leer {min} min"),
            ("lineas_quietas", "línea {linea} quieta {min} min"),
            ("pedidos_varados", "pedido {id} {min} min")):
        for item in ata[clave]:
            nivel = _nivel_atasco(item["minutos"],
                                  "buzon" if clave == "buzones" else "linea")
            filas.append(_con_marca(plantilla.format(min=_n(item["minutos"]),
                                                     **item), nivel, modo))
    if len(filas) == 1:
        filas.append(estilo.pintar("sin atascos", atenuado=True, modo=modo))
    return filas

def _bloque_en_curso(foto, modo=None) -> list[str]:
    cols = (("ticket", 16, "<"), ("pr", 6, ">"), ("pm", 12, "<"),
            ("etapa", 11, "<"), ("hace", 7, ">"))
    filas = []
    for r in foto["ahora"]["en_curso"]:
        fase = r["etapa"]
        marca = ""
        if fase == "devuelta":
            marca = estilo.marca("malo", modo=modo)
        elif fase == "gate cola" and (r["minutos"] or 0) * 60 > umbrales.POR_DEFECTO["gate_tope_s"]:
            marca = estilo.marca("regular", modo=modo)
        elif fase in ("buzón", "línea"):
            marca = estilo.marca(_nivel_atasco(r["minutos"], "buzon" if fase == "buzón" else "linea"), modo=modo)
        filas.append({"ticket": str(r["ticket"] or "—"),
                      "pr": "#" + str(r["pr"]) if r["pr"] else "—",
                      "pm": str(r["pm"] or "—"),
                      "etapa": (marca + " " if marca else "") + fase,
                      "hace": "—" if r["minutos"] is None else _dur(r["minutos"] * 60)})
    titulo = estilo.pintar(f"EN CURSO · {len(filas)} pedidos abiertos", color=estilo.ACENTO, negrita=True, modo=modo)
    fases = {r["etapa"] for r in filas}
    ocioso = "ocioso: gate sin corriendo con cola" if "gate cola" in fases and "gate corre" not in fases else ""
    return [titulo] + ([estilo.pintar(ocioso, atenuado=True, modo=modo)] if ocioso else []) + estilo.tabla(cols, filas, sum(c[1] for c in cols), separador=" ", modo=modo)

def _bloque_ciclo(foto, modo=None) -> list[str]:
    """CICLO: tres tramos y el total, hoy contra ayer a esta hora (sin `1h`)."""
    cols = (("etapa", 24, "<"), ("1h", 7, ">"), ("hoy", 16, ">"))
    hoy, ayer = foto["ciclo"]["hoy"], foto["ciclo"]["ayer"]
    filas = [_celdas("CICLO p50", "hoy", "ayer a esta hora", acento=True, modo=modo)]
    for titulo, clave in (("lanzar → entrega verde", "lanzar_entrega"),
                          ("entrega verde → aprobada", "entrega_aprobada"),
                          ("aprobada → main", "aprobada_main"),
                          ("lanzar → main", "total")):
        filas.append({"titulo": estilo.pintar(titulo, atenuado=True, modo=modo),
                      "1h": _dur(hoy[clave]["p50"]), "hoy": _dur(ayer[clave]["p50"])})
    return estilo.tabla(cols, filas, sum(c[1] for c in cols), modo=modo)

def _bloque_razones(foto, modo=None) -> list[str]:
    r, g = foto["razones"], foto["razones"]["hoy"]
    rojas, corr, rp = g["rojas"]
    cache, ped, cp = g["cache"]
    filas = ["RAZONES GATE  " + f"corridas {_n(corr)} · rojas {_n(rojas)}"
             + (f" ({rp} %)" if rp is not None else " (—)"),
             "              " + f"caché {_n(cache)} de {_n(ped)}"
             + (f" ({cp} %)" if cp is not None else " (—)")]
    if r["larga"]:
        filas.append("              " + f"más larga {_dur(r['larga'][0])} ({r['larga'][1]})")
    cpu = r["cpu"]
    filas.append("        FONDO CPU ciego" if cpu is None else
                 f"        FONDO CPU {cpu[0]} % de un núcleo (mayor: {cpu[1]} {cpu[2]} %)")
    return [estilo.pintar(x, atenuado=True, modo=modo) for x in filas]

def _hora(t) -> str:
    return datetime.datetime.fromtimestamp(
        t, datetime.timezone.utc).astimezone().strftime("%H:%M:%S")

def _pie(foto, nombre, cada, cpu_ms, modo=None) -> list[str]:
    filas = [f"relay panel · {nombre} · {_hora(foto['t'])} · refresco {_n(cada)} s · {_n(cpu_ms)} ms CPU"]
    notas = []
    for fuente, cob in foto["cobertura"].items():
        if cob["ciego"]: notas.append(f"CIEGO:{cob['registro'] or fuente}")
        elif not cob["cubre_hoy"] and cob["desde"] is not None:
            notas.append(f"* {fuente} cubre {_n(round(max(0, (foto['t'] - cob['desde']) / 3600), 1))} h (retención del registro)")
    if notas:
        filas.append(" · ".join(notas))
    return [estilo.pintar(x, atenuado=True, modo=modo) for x in filas]

def _cortar(texto: str, ancho: int, *, modo=None) -> str:
    return estilo.cortar(texto, ancho, modo=modo)

def _lado_a_lado(bloques, ancho, partes, *, modo=None) -> list[str]:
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
    abiertas = foto["ahora"].get("en_curso") or []
    bloques = (_bloque_flujo(foto, modo), _bloque_gate(foto, modo),
               _bloque_devs(foto, modo), _bloque_fondo(foto, modo))
    if not abiertas: bloques += (_bloque_atascos(foto, modo),)
    pie = _pie(foto, nombre, cada, foto.get("costo", {}).get("cpu_ms"), modo)
    lineas = [_cortar(x, ancho, modo=modo) for x in _ahora(foto, modo)]
    if abiertas:
        lineas += [""] + [_cortar(x, ancho, modo=modo)
                          for x in _bloque_en_curso(foto, modo)]
    if ancho <= ANCHO_APILADO:
        for bloque in bloques:
            lineas += [_cortar(x, ancho, modo=modo) for x in [""] + bloque]
    else:
        lineas += [""] + _lado_a_lado(bloques[:3], ancho, (40, 28, 32), modo=modo)
        lineas += [""] + _lado_a_lado(bloques[3:], ancho, (33, 67), modo=modo)
    if any(foto.get("ciclo", {}).get(v, {}).get("n") for v in ("hoy", "ayer")):
        lineas += [""] + [_cortar(x, ancho, modo=modo) for x in _bloque_ciclo(foto, modo)]
    if foto.get("razones"):
        lineas += [""] + [_cortar(x, ancho, modo=modo)
                          for x in _bloque_razones(foto, modo)]
    lineas += [""] + [_cortar(x, ancho, modo=modo) for x in pie]
    return "\n".join(lineas).rstrip()

def _dato(valor, fmt=_n, ciego="CIEGO:carga") -> str:
    return ciego if valor is None else fmt(valor)

def _dato_carga(valor, fmt=_n): return _dato(valor, fmt)

def _usd(valor): return "CIEGO" if valor is None else "$" + _n(valor)

def _pct_token(valor) -> str:
    return _pct(None if valor is None else valor / 100)

def _bloque_maquina(maquina: dict | None, modo=None) -> list[str]:
    if not maquina or not maquina.get("cubierto"):
        maquina = {}  # sin productor: cada campo dice CIEGO, ninguno es cero
    ncpu, total = maquina.get("ncpu"), maquina.get("mem_total_mb")
    libre, rec = maquina.get("mem_libre_mb"), maquina.get("mem_recuperable_mb")
    carga = maquina.get("carga_1m")
    n = _nivel("carga", None if carga is None or not ncpu else carga / ncpu)
    bar = estilo.barra(carga, ncpu, color=_color_nivel(n), modo=modo)
    plano = lambda v: ("—" if v is None else f"{v:.1f}".replace(".", ",").rstrip("0").rstrip(","))
    filas = [estilo.pintar("MAQUINA", color=estilo.ACENTO, negrita=True, modo=modo)
             + f" · carga 1/5/15 sobre {_dato(ncpu)} CPU",
             f"1m {_dato(carga)}  5m {_dato(maquina.get('carga_5m'))}  15m {_dato(maquina.get('carga_15m'))}"
             + ("  " + bar if bar else "")]
    if None in (total, libre, rec):
        filas.append("memoria CIEGO:carga")
    else:
        disp = (libre + rec) / total * 100 if total else None
        b = estilo.barra(disp, 100, color=_color_nivel(_nivel("memoria", disp)), modo=modo)
        filas.append(f"mem libre {plano(libre)} / {plano(total)} MB · recuperable {plano(rec)} MB" + ("  " + b if b else ""))
    top = maquina.get("top") or []
    filas.append("top " + " · ".join(f"{p['nombre']} {plano(p.get('cpu'))}% {plano(p.get('rss_mb'))} MB"
                                    for p in top) if top else "top CIEGO:carga")
    return filas

def _bloque_proyectos(resumenes: list, ancho: int, modo=None, seleccion=None, abierta=None) -> list[str]:
    con_cola = any((r.get("gates") or {}).get("encolados") or (r.get("gates") or {}).get("ciego") for r in resumenes); con_tk = any(pulso.cola_tickets.normalizar(r.get("tickets"))["celda"] for r in resumenes)
    cols = (("proyecto", 16, "<"), ("devs", 5, ">"), ("PO/PMs", 9, ">"), ("suites", 6, ">"), *((("tickets", 8, ">"),) if con_tk else ()),
            *((("cola", 7, ">"),) if con_cola else ()), ("atascos", 8, ">"), ("PRs en espera", 14, ">"),
            ("mergeadas hoy", 14, ">"), ("barra devs/cupo", 9, "<"))
    filas = [{c[0]: c[0] for c in cols}]   # rótulo de la barra en la cabecera
    for i, r in enumerate(resumenes):
        g = r.get("gates") or {}; n = g.get("encolados") or 0; txt = f"{n}·{_n(g.get('antiguo_min'))}m"
        c = ("CIEGO:gates" if g.get("ciego") else "0" if not n else
             ((estilo.marca("regular", modo=modo) or "") + txt
              if n and r.get("tope") is not None and (g.get("corriendo") or 0) < r["tope"] else txt))
        nombre = estilo.pintar(r["nombre"], color=estilo.ACENTO, negrita=True, modo=modo); barra = estilo.barra(r["devs"], umbrales.cupo_maquina, color=estilo.ACENTO, modo=modo)
        vals = [nombre + " · " + os.path.basename(os.path.normpath(r["gestion"])), _n(r["devs"]), pulso_roles.celda(r.get("sesiones"), modo), _dato_carga(r["suites"])] + ([pulso.cola_tickets.normalizar(r.get("tickets"))["celda"]] if con_tk else [])
        if con_cola: vals.append(c)
        vals += [_n(r["atascos"]), _n(r["prs_espera"]), _n(r["merges_hoy"]), barra]
        if i == seleccion: vals[0] = "> " + vals[0]
        filas.append(dict(zip((k for k, _, _ in cols), vals)))
    tabla = estilo.tabla(cols, filas, ancho, separador=" ", modo=modo)
    salida = [tabla[0]]
    for i, r in enumerate(resumenes):
        salida.append(tabla[i + 1])
        if i == abierta and (pulso.cola_tickets.normalizar(r.get("tickets"))["filas"] or not (r.get("gates") or {}).get("ciego")):
            salida += pulso_roles.filas(r.get("sesiones"))
            vivos = sorted(r.get("vivos") or [], key=lambda v: (v.get("estado") != "corriendo", -(v.get("min") or 0)))
            for v in vivos:
                pr = "" if v.get("pr") in (None, "") else f"#{v['pr']}"
                salida.append("    " + f"{'corre' if v.get('estado') == 'corriendo' else 'cola':<5} {str(v.get('id') or ''):<7} " f"{str(v.get('tipo') or ''):<9} {str(v.get('ticket') or ''):<22} {pr:<6} {_n(v.get('min'))} min")
            salida += pulso.cola_tickets.normalizar(r.get("tickets"))["filas"]
    return [""] + [_cortar(x, ancho, modo=modo) for x in salida]

def render_maquina(foto: dict, ancho: int = 120, modo=None) -> str:
    ancho = max(24, int(ancho))
    lineas = [_cortar(x, ancho, modo=modo) for x in _bloque_maquina(foto.get("maquina"), modo)]
    lineas += [_cortar(x, ancho, modo=modo) for x in _bloque_proyectos(foto.get("proyectos", []), ancho, modo)]
    if foto.get("relojes"):
        lineas += [""] + render_relojes(foto, ancho, modo).splitlines()
    lineas.append("")
    cpu_ms = foto.get("costo", {}).get("cpu_ms")
    lineas.append(_cortar(estilo.pintar(
        f"relay panel · máquina · {_hora(foto['t'])} · refresco "
        f"{_n(foto.get('costo', {}).get('cada_s', REFRESCO))} s · {_n(cpu_ms)} ms CPU",
        atenuado=True, modo=modo), ancho, modo=modo))
    return "\n".join(lineas).rstrip()

def _bloque_maquina_tabla(maquina: dict | None, ancho: int, modo=None, gates=None) -> list[str]:
    m = maquina if maquina and maquina.get("cubierto") else {}
    cols = (("recurso", 9, "<"), ("uso", 22, "<"), ("barra", 8, "<"), ("estado", 9, "<"))
    carga, ncpu, quince = m.get("carga_1m"), m.get("ncpu"), m.get("carga_15m"); pct = None if carga is None or not ncpu else carga / ncpu * 100
    nivel = _nivel("carga", None if pct is None else pct / 100); tend = "" if None in (carga, quince) else ("↑" if carga > quince else "↓" if carga < quince else "=")
    total, libre, rec = m.get("mem_total_mb"), m.get("mem_libre_mb"), m.get("mem_recuperable_mb"); usado = None if None in (total, libre, rec) or not total else (total - libre - rec) / total * 100; mem = _nivel("memoria", usado)
    def fila(recurso, val, nivel, tend="", ciego="CIEGO:carga"):
        return {"recurso": recurso, "uso": "CIEGO:carga" if val is None else _n(val) + " %",
                "barra": estilo.barra(val, 100, color=_color_nivel(nivel), modo=modo),
                "estado": (estilo.marca(nivel, modo=modo) + tend) or ciego}
    filas = [fila("CPU", pct, nivel, tend), fila("memoria", usado, mem, ciego="=")]
    grupos: dict = {}
    for p in m.get("top") or []:
        g = grupos.setdefault(p.get("dueno") or p.get("ticket") or p.get("rol") or "otro", [0.0, 0.0])
        g[0] += p.get("cpu") or 0; g[1] += p.get("rss_mb") or 0
    if not grupos: filas.append({"recurso": "procesos", "uso": "CIEGO:carga"})
    for clave, (cpu, mb) in sorted(grupos.items(), key=lambda kv: -kv[1][0])[:5]:
        filas.append({"recurso": "procesos", "uso": f"{clave} · {_n(cpu)}% · {_n(mb)} MB", "estado": "="})
    g = gates if gates is not None else m.get("gates") or {}; c, t, e = g.get("corriendo"), g.get("tope"), g.get("encolados")
    uso = "CIEGO:gates" if g.get("ciego") or None in (c, t, e) else (f"{c}/{t} corriendo · {e} en cola"
        + ("" if g.get("mas_antiguo_min") is None else f" · más antiguo {_n(g['mas_antiguo_min'])} min"))
    barra = "" if uso == "CIEGO:gates" else estilo.barra(c, t, color=estilo.ACENTO, modo=modo); estado = "=" if uso == "CIEGO:gates" else (estilo.marca("regular" if g.get("alerta") else None, modo=modo) or "=")
    filas.append({"recurso": "gates", "uso": uso, "barra": barra, "estado": estado})
    return [estilo.pintar("MAQUINA", color=estilo.ACENTO, negrita=True, modo=modo)] + estilo.tabla(cols, filas, ancho, separador=" ", modo=modo)

def _bloque_roles(foto: dict, ancho: int, modo=None, seleccion=0,
                  abierta=None) -> list[str]:
    """ROLES en 3 filas por proyecto; ↑↓ elige, Enter abre/contrae el detalle."""
    suma = lambda fs, v: sum(f[v]["tokens"] or 0 for f in fs if not f.get("ciego"))
    usd = lambda fs: _usd(sum(f["hoy"]["costo_usd"] for f in fs) if fs and all(f["hoy"].get("costo_usd") is not None for f in fs) else None)
    lineas = ["", estilo.pintar("ROLES  ↑↓ elige · Enter expande", color=estilo.ACENTO, negrita=True, modo=modo)]
    cols = (("rol", 11, "<"), ("detalle", 22, "<"), ("1h", 7, ">"), ("hoy", 7, ">"), ("barra", 7, "<"), ("caché", 6, ">"), ("USD hoy", 8, ">"))
    i = len(foto.get("proyectos", []))   # un solo cursor: proyectos y luego roles
    for proyecto in foto.get("roles", []):
        lineas.append(estilo.pintar(proyecto["nombre"], color=estilo.ACENTO, negrita=True, modo=modo))
        filas = proyecto.get("filas") or []
        grupos = {r: [] for r in (roles.PO_POR_DEFECTO, "PM", "DEV")}
        for fila in filas:
            rol = str(fila.get("rol") or "").lower()
            clave = roles.PO_POR_DEFECTO if rol.startswith("po") else "PM" if rol.startswith("pm") else "DEV"
            grupos[clave].append(fila)
        total = suma(filas, "hoy")
        tabla_filas = []
        for rol, detalle_filas in grupos.items():
            ciego = not detalle_filas or all(f.get("ciego") for f in detalle_filas)
            etiqueta = f"{'>' if i == seleccion else ' '} {rol}{'-' if i == abierta else '+'}"
            barra = "" if ciego else estilo.barra(suma(detalle_filas, "hoy"), total, color=estilo.ACENTO, modo=modo)
            tabla_filas.append({"rol": estilo.pintar(etiqueta, negrita=i == seleccion, modo=modo),
                "detalle": ", ".join(sorted({f.get("modelo") for f in detalle_filas if f.get("modelo")}))[:22] or "—",
                "1h": "ciego" if ciego else _n(suma(detalle_filas, "1h")), "hoy": "ciego" if ciego else _n(suma(detalle_filas, "hoy")),
                "barra": barra,
                "caché": "ciego" if ciego else _pct_token(next((f["hoy"]["cache_pct"] for f in detalle_filas if not f.get("ciego")), None)),
                "USD hoy": usd(detalle_filas), })
            if i == abierta:
                for f in detalle_filas:
                    tabla_filas.append({"rol": "  " + str(f.get("buzon") or f["rol"])[:11],
                        "detalle": f"{f.get('harness') or '—'} · {f.get('modelo') or '—'}",
                        "1h": _n(f["1h"]["tokens"]), "hoy": _n(f["hoy"]["tokens"]),
                        "caché": _pct_token(f["hoy"]["cache_pct"]), "USD hoy": usd([f])})
            i += 1
        lineas += [_cortar(x, ancho, modo=modo) for x in estilo.tabla(cols, tabla_filas, ancho, separador=" ", modo=modo)]
    return lineas

def _bloque_lineas(foto, ancho, modo=None) -> list[str]:
    filas = (foto.get("lineas") or {}).get("hoy") or []
    if not filas: return []
    cols = (("PM", 13, "<"), ("desp.", 7, ">"), ("lanz", 5, ">"), ("relanz", 6, ">"),
            ("merges", 6, ">"), ("tok devs", 9, ">"), ("tok/merge", 10, ">"), ("tok PM", 7, ">"))
    tabla = [{"PM": str(f["pm"])[:13], "desp.": _dur(f["desp"]), "lanz": _dato(f["lanz"]),
              "relanz": _dato(f["relanz"]), "merges": _dato(f["merges"]), "tok devs": _dato(f["tok_devs"], ciego="—"),
              "tok/merge": _dato(f["tok_por_merge"], ciego="—"), "tok PM": "ciego" if f["tok_pm"] is None else _dato(f["tok_pm"])} for f in filas]
    return [_cortar(x, ancho, modo=modo) for x in ["", estilo.pintar(
        "LÍNEAS hoy · devs de cada PM", color=estilo.ACENTO, negrita=True, modo=modo)]
        + estilo.tabla(cols, tabla, ancho, separador=" ", modo=modo)]

def render_global(foto: dict, ancho: int = 120, modo=None, *, seleccion=0,
                  abierta=None) -> str:
    """Pestaña Global: MAQUINA en tabla, PROYECTOS y ROLES compactos."""
    ancho = max(24, int(ancho))
    return "\n".join([_cortar(x, ancho, modo=modo)
         for x in _bloque_maquina_tabla(foto.get("maquina"), ancho, modo,
                                        gates=foto.get("gates"))
         + _bloque_proyectos(foto.get("proyectos", []), ancho, modo, seleccion, abierta)] +
        _bloque_roles(foto, ancho, modo, seleccion, abierta) + _bloque_lineas(foto, ancho, modo)).rstrip()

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
    """Una foto de máquina y una por proyecto, calculadas en `refresco()`."""

    def __init__(self, casa=None, cada=REFRESCO, abrir=None, ahora=None,
                 gestion=None, registro=None, medir=False):
        self.maquina = PanelMaquina(casa=casa, cada=cada, abrir=abrir,
                                    ahora=ahora, registro=registro)
        self.cada, self.medir, self.factor, self.gestion = cada, medir, 1, gestion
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
                        pulso.Pulso(gestion, ahora=ahora, abrir=self.maquina.contador)))
                    self.nombres.append(nombre)
                    self.gestiones.append(gestion)
                    self.activa = len(self.nombres) - 1
        self.fotos = []
        self.fila = 0                 # fila ROLES elegida (3 por proyecto)
        self.abierta = None           # fila ROLES desplegada, o ninguna

    def refresco(self, ahora=None):
        """Calcula todas las fotos una vez; devuelve la activa."""
        self.maquina.refresco(ahora)
        self.fotos = ([self.maquina.ultima] +
                      [d["foto"] for d in self.maquina.detalles])
        self.factor = max((pulso.factor_de_tope(f) for f in self.fotos), default=1)
        if self.medir and self.gestion:
            pulso.anotar_pintada(self.gestion, time.time() * umbrales.MS_POR_SEG)
        return self.fotos[self.activa]

    def cambiar(self, tecla) -> str | None:
        """Aplica una tecla sin leer nada. Devuelve 'salir' o None."""
        if tecla in ("q", "Q", "\x03"):
            return "salir"
        if tecla in ("↑", "↓"):
            f = self.fotos[0] if self.fotos else {}
            total = len(f.get("proyectos", [])) + 3 * len(f.get("roles", []))
            self.fila = max(0, min(total - 1, self.fila + (-1 if tecla == "↑" else 1)))
        elif tecla in teclado_mod.ENTER:
            self.abierta = None if self.abierta == self.fila else self.fila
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
            cuerpo = render_global(self.fotos[0], ancho, modo,
                                   seleccion=self.fila, abierta=self.abierta)
        else:
            cuerpo = render(self.fotos[self.activa], ancho, modo=modo,
                            nombre=self.nombres[self.activa], cada=self.cada)
        if self.fotos[self.activa].get("relojes"):
            cuerpo += "\n" + render_relojes(self.fotos[self.activa], ancho, modo)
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
            tecla = teclado.leer(cada * getattr(pestanas, "factor", 1))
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
                dormir(cada * getattr(estado, "factor", 1))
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
                dormir(cada * getattr(estado, "factor", 1))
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
    # Una detección al partir: sin TTY o --json, texto plano.
    modo = estilo.detectar(salida=out, json_mode=args.json, tty=es_tty)
    reloj = reloj or (lambda: datetime.datetime.now().astimezone())
    dormir = dormir or time.sleep
    ancho = _ancho_terminal()
    limite = args.refrescos if args.refrescos > 0 else (
        1 if args.una_vez or not es_tty else None)
    comun = {"cada": args.cada, "json_mode": args.json, "una_vez": args.una_vez,
             "es_tty": es_tty, "limite": limite, "reloj": reloj, "dormir": dormir, "out": out}

    # Con TTY, sin JSON ni foto única hay pestañas; el resto va por `_correr`.
    if es_tty and not args.json and not args.una_vez and limite is None:
        try:
            pestanas = PanelPestanas(casa=casa, cada=args.cada, ahora=reloj(),
                                     gestion=args.gestion, medir=True)
        except (ValueError, OSError) as exc:
            print("panel: " + str(exc), file=sys.stderr)
            return 2
        teclado = teclado or teclado_mod.Teclado(espera=args.cada)
        return _correr_pestanas(pestanas, cada=args.cada, limite=limite,
                                reloj=reloj, teclado=teclado, out=out, ancho=ancho, modo=modo)

    if args.gestion is None:
        try:
            estado = PanelMaquina(casa=casa, cada=args.cada, ahora=reloj())
        except (ValueError, OSError) as exc:
            print("panel: " + str(exc), file=sys.stderr)
            return 2
        return _correr(estado, lambda f: render_maquina(f, ancho, modo), **comun)

    nombre = os.path.basename(os.path.normpath(args.gestion))
    try:
        estado = Panel(args.gestion, cada=args.cada, ahora=reloj(), casa=casa,
                       medir=True)
    except (ValueError, OSError) as exc:
        print("panel: " + str(exc), file=sys.stderr)
        return 2
    return _correr(estado,
                   lambda f: render(f, ancho, nombre=nombre, cada=args.cada, modo=modo),
                   **comun)

if __name__ == "__main__":
    sys.exit(main())
