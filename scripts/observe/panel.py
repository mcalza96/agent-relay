#!/usr/bin/env python3
"""PANEL: the swarm pulse in the terminal (RUST-80 R3 bridge).

Same public API as before; every body only calls the binary
(`relay panel render` ops via `core/rust_puente.py`). All panel decisions
(text, tables, tabs, summaries) live in `relay-observe`; this module keeps
no formatting logic.

What stays in Python, and why (RUST-81 owns the pulse):
- photo gathering: `pulso.Pulso` builds the `foto` dicts (its port is
  RUST-81; the bridge only orchestrates its calls and the cost accounting).
- live measurement: `carga.maquina`/`devs`/`suites`, CPU/RSS and byte
  counts are process-local IO the binary cannot take over.
- the interactive loop: one keypress, one background refresh and the
  alt-screen live in `observe.keys` / `observe.refresh_bg` (pure terminal
  and thread IO, no decisions to move).
- `estilo.tabla` stays the single alignment point of the Python side
  (`_alinear`); the binary aligns in `relay-observe::style::table`.
"""
from __future__ import annotations

import argparse
import datetime
import json
import os
import sys
import time

import launcher.load as carga
import observe.style as estilo
import core.signatures as firmas
import core.projects as proyectos
import observe.pulse as pulso
import observe.refresh_bg as refresh_bg
import core.thresholds as umbrales
import observe.keys as teclado_mod
from core import rust_puente as _puente
from worktree.state import recibos as leer_recibos

SIN_REGISTRO = True  # PANEL-SIN-REGISTRO: solo lectura; `relay panel` no exige registro
REFRESCO = 2.0       # D2
MIN_REFRESCO = 1.0
ANCHO_APILADO = 100  # bajo este ancho los bloques se apilan (lo aplica el binario)

_SUBCOMANDO = "panel render"


def _pieza(op: str, **carga_json) -> dict:
    """One bridge call: serialize, call, return the decoded answer."""
    respuesta = _puente.llamar(_SUBCOMANDO, {"op": op, "puente": True, **carga_json})
    if not isinstance(respuesta, dict):
        raise RuntimeError(f"panel {op} returned no JSON object")
    return respuesta


def _modo(modo) -> dict | None:
    """Bridge mode: explicit null keeps plain; otherwise color/unicode flags."""
    if modo is None:
        return None
    return {"color": bool(modo.color), "unicode": bool(modo.unicode)}


def _hora_local(t) -> str:
    """Local `HH:MM:SS` of the photo epoch (the binary cannot know the TZ)."""
    return datetime.datetime.fromtimestamp(
        t, datetime.timezone.utc).astimezone().strftime("%H:%M:%S")


def _texto(respuesta: dict, op: str) -> str:
    texto = respuesta.get("texto")
    if not isinstance(texto, str):
        raise RuntimeError(f"panel {op} returned no text")
    return texto


def _lineas(respuesta: dict, op: str) -> list[str]:
    lineas = respuesta.get("lineas")
    if not isinstance(lineas, list):
        raise RuntimeError(f"panel {op} returned no lines")
    return [str(x) for x in lineas]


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
        from core import records as _registros  # PANEL-CPU: proceso largo, memo de terminales
        if _registros.MEMO_TERMINALES is None:
            _registros.MEMO_TERMINALES = {}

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
        foto["ahora"]["carga"] = _pieza(
            "ahora-vivo", carga=foto["ahora"]["carga"],
            medido=carga.maquina() or {},
            vivos=carga.devs(os.path.join(self.gestion, "inbox")),
            suites=carga.suites(os.path.join(self.gestion, "inbox")))["carga"]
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
                             "sesiones": (estado.sesiones_roles() if hasattr(estado, "sesiones_roles") else None),
                             "prs": _prs_en_espera(gestion)})
        cpu = round(_cpu_ms() - cpu_antes, 3)
        self.n += 1
        if self.arranque_ms is None:
            self.arranque_ms = round((time.perf_counter() - self.inicio) * 1000, 1)
        maquina = dict(self.medir())
        tope = umbrales.gate_concurrencia_efectiva()
        foto = _pieza("maquina", detalles=detalles, tope=tope)
        maquina["gates"] = foto["gates"]
        self.detalles = detalles
        self.ultima = {"esquema": 1, "t": self.t, "maquina": maquina, "gates": foto["gates"],
                       "relojes": (detalles[0]["foto"]["relojes"] if detalles else []),
                       "proyectos": foto["proyectos"],
                       "roles": foto["roles"],
                       "mes": foto["mes"],
                       "lineas": foto["lineas"],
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
    """Un resumen de proyecto: la decisión vive en el binario (op `resumen`)."""
    return _pieza("resumen", detalle=detalle, tope=tope,
                  prs=_prs_en_espera(detalle["gestion"]))["proyecto"]


def _alinear(texto, ancho, *, alinea=">", modo=None, color=None,
             negrita=False, atenuado=False) -> str:
    """Alinea una sola celda sobre texto visible, antes de pintar."""
    return estilo.tabla((("texto", ancho, alinea),), [{"texto": estilo.pintar(
        texto, color=color, negrita=negrita, atenuado=atenuado, modo=modo)}],
        ancho, modo=modo)[0]


def _ahora(foto: dict, modo=None) -> list[str]:
    """AHORA abre el cuadro: la fila la decide el binario (op `ahora`)."""
    return _lineas(_pieza("ahora", foto=foto, modo=_modo(modo)), "ahora")


def _bloque_devs(foto: dict, modo=None, ancho=120) -> list[str]:
    """Bloque DEVS: lo decide el binario (op `devs`)."""
    return _lineas(_pieza("devs", foto=foto, width=ancho, modo=_modo(modo)), "devs")


def _bloque_roles(foto: dict, ancho: int = 120, modo=None, seleccion=0,
                  abierta=None) -> list[str]:
    """ROLES en 3 filas por proyecto: lo decide el binario (op `roles-bloque`)."""
    return _lineas(_pieza("roles-bloque", foto=foto, width=ancho,
                          row=seleccion, open=abierta, modo=_modo(modo)), "roles-bloque")


def render(foto: dict, ancho: int = 120, *, nombre: str = "gestion",
           cada: float = REFRESCO, modo=None) -> str:
    """Texto de la foto: lo decide el binario (op `single`)."""
    return _texto(_pieza("single", foto=foto, width=ancho, nombre=nombre,
                         cada=cada, hora=_hora_local(foto["t"]),
                         modo=_modo(modo)), "single")


def render_maquina(foto: dict, ancho: int = 120, modo=None) -> str:
    """Vista de máquina: la decide el binario (op `machine`)."""
    return _texto(_pieza("machine", foto=foto, width=ancho,
                         hora=_hora_local(foto["t"]), modo=_modo(modo)), "machine")


def render_global(foto: dict, ancho: int = 120, modo=None, *, seleccion=0,
                  abierta=None) -> str:
    """Pestaña Global: la decide el binario (op `global`)."""
    return _texto(_pieza("global", foto=foto, width=ancho, row=seleccion,
                         open=abierta, hora=_hora_local(foto.get("t", 0.0)),
                         modo=_modo(modo)), "global")


def _barra_pestanas(nombres: list[str], activa: int, ancho: int, modo=None) -> str:
    """Tira de pestañas: la decide el binario (op `barra`)."""
    return _texto(_pieza("barra", tabs=nombres, tab=activa, width=ancho,
                         modo=_modo(modo)), "barra")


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
        primera = self.fotos[0] if self.fotos else {}
        respuesta = _pieza("cambiar", nombres=self.nombres, activa=self.activa,
                           fila=self.fila, abierta=self.abierta,
                           proyectos=len(primera.get("proyectos", [])),
                           roles=len(primera.get("roles", [])),
                           tecla=tecla if isinstance(tecla, str) else "")
        self.activa, self.fila = respuesta["activa"], respuesta["fila"]
        self.abierta = respuesta.get("abierta")
        return "salir" if respuesta.get("salir") else None

    def dibujar(self, ancho: int = 120, modo=None) -> str:
        fotos = self.fotos
        if not fotos:
            return _barra_pestanas(self.nombres, self.activa, ancho, modo)
        return _texto(_pieza("draw", nombres=self.nombres, activa=self.activa,
                             fila=self.fila, abierta=self.abierta, photos=fotos,
                             width=ancho, cada=self.cada,
                             hora=_hora_local(fotos[self.activa].get("t", 0.0)
                                              if self.activa < len(fotos) else 0.0),
                             modo=_modo(modo)), "draw")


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
        return refresh_bg.correr(pestanas, cada=args.cada, limite=limite,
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
