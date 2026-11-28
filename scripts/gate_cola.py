"""Cola visible de gates: encolar sin bloquear y lanzar el drenador único.

`entregar`, `registrar-pr` y `mergear` encolan en `<gestion>/.sesiones/gate-cola.jsonl`;
cada pedido corre en su hijo. `NIVEL` es la única tabla de prioridad. Entrega y
registro corren la selección sobre el head exacto; la completa va en mergear.
"""
from __future__ import annotations

import concurrent.futures
import contextlib
import fcntl
import fnmatch
import gestion as _g
import gate_transitorio
from dw import base_roja, gate_estado, nucleo
from dw.transicion import transicionar
import install
import json
import drenaje_fondo, motor, ruteo
import os
import signal
import skill_al_dia
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime
from pathlib import Path

try:
    import resource
except ImportError:  # pragma: no cover - sin resource no hay CPU/RSS
    resource = None  # type: ignore[assignment]

COLA = "gate-cola.jsonl"
BLOQUEO = "gate-cola.lock"
DRENADOR = "gate-drenador.lock"
MENSAJE_DRENADOR = "la cola la drena el worker {pid}; se encola y listo"

# GATE-COLA disposicion 3: prioridad única; merge > registro > entrega. La
# completa se borró (GATE-DOS-NIVELES): `encolar` rechaza el tipo desconocido.
NIVEL = {"merge": 0, "registro": 1, "entrega": 2}

# Estados con trabajo pendiente o en curso; el resto es terminal.
VIVOS = ("encolado", "corriendo")
REEMPLAZADO = "reemplazado"  # GATE-COLA-REEMPLAZO: una entrega más nueva tomó el lugar
ROJO_CACHE = "rojo-cache"   # GATE-COLA-REEMPLAZO: el árbol ya era rojo sobre la misma base


def _sesiones(gestion: str) -> str:
    base = os.path.join(gestion, ".sesiones")
    os.makedirs(base, exist_ok=True)
    return base


def _ahora_iso() -> str:
    return datetime.now().astimezone().isoformat(timespec="seconds")


def _leer(gestion: str) -> list:
    """Todos los pedidos (el archivo puede no existir: cola vacia)."""
    try:
        with open(os.path.join(_sesiones(gestion), COLA), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
    except OSError:
        return []
    return [({**p, "root": _g.buzon(os.path.join(gestion, p["root"]))} if p.get("root") and not os.path.isabs(p["root"]) else p) for p in filas if isinstance(p, dict)]


def _escribir(gestion: str, pedidos: list) -> None:
    """Reescritura atomica (tmp + replace); el llamador trae el bloqueo."""
    ruta = os.path.join(_sesiones(gestion), COLA)
    tmp = ruta + f".tmp-{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        for p in pedidos:
            f.write(json.dumps(p, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, ruta)


def _bloqueo(gestion: str):
    """Candado de archivo de la cola (solo mutaciones; leer no bloquea)."""
    import contextlib

    @contextlib.contextmanager
    def _dentro():
        _sesiones(gestion)
        with open(os.path.join(_sesiones(gestion), BLOQUEO), "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            yield
    return _dentro()


def _ruta_drenador(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), DRENADOR)


@contextlib.contextmanager
def _drenador(gestion: str):
    """Envoltorio fino del candado de la primitiva: mismo nombre y mensaje."""
    import consumidor
    with consumidor.candado(_sesiones(gestion), "gate-drenador",
                            ruta_candado=_ruta_drenador(gestion),
                            mensaje=MENSAJE_DRENADOR) as dueno:
        yield dueno


def _orden(pedido: dict) -> tuple:
    """Nivel, bug primero, encolado, secuencia; entrega vieja sube a registro."""
    import umbrales
    tipo = "registro" if umbrales.entrega_sube_a_registro(pedido) else pedido["tipo"]
    return (NIVEL[tipo], 0 if pedido.get("clase") == "bug" else 1,
            pedido.get("encolado_ts", 0), pedido.get("seq", 0))


def encolar(project: str, *, sha: str, tipo: str, ticket: str | None = None,
            pr: int | None = None, clase: str = "mejora",
            quien: str | None = None, etapa: str | None = None,
            gate_base: str | None = None, **carga) -> dict:
    """Encola y vuelve; (sha, etapa) vivo devuelve el existente; el ticket manda."""
    if carga.get("root"): abs_root = _g.buzon(carga["root"]); carga["root"] = carga["root"] if os.path.isabs(carga["root"]) else abs_root
    if tipo not in NIVEL:
        raise ValueError(f"tipo de gate desconocido: {tipo!r}")
    gest = _g.raiz_gestion(project)
    nombre = os.path.basename(os.path.abspath(project))
    with _bloqueo(gest):
        pedidos = _leer(gest)
        from dw import aprobaciones
        for p in pedidos:
            if p.get("estado") in VIVOS and aprobaciones.mismo_pedido(p, project, sha, tipo, pr, etapa, carga): return p
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo_id = f"G-{seq}"
        if tipo == "entrega" and ticket:
            for p in pedidos:
                if (p.get("ticket") == ticket and p.get("tipo") == "entrega"
                        and p.get("estado") in VIVOS):
                    if p["estado"] == "corriendo": _matar(p.get("dueno"))
                    p.update(estado=REEMPLAZADO, reemplazado_por=nuevo_id, fin=_ahora_iso())
        pedido = {"id": nuevo_id, "seq": seq, "proyecto": nombre,
                  "project": project, "sha": sha, "ticket": ticket, "pr": pr,
                  "clase": clase, "quien": quien, "tipo": tipo,
                  "etapa": etapa, "gate_base": gate_base,
                  "estado": "encolado", "encolado_ts": time.time(),
                  "encolado": _ahora_iso(), "reintentos": 0}
        pedido.update(carga)
        pedidos.append(pedido)
        _escribir(gest, pedidos)
    _despertar(gest)
    if (tipo == "entrega" and carga.get("root") and carga.get("request_id")
            and nucleo.receipt(carga["root"], carga["request_id"]).exists()):
        transicionar(carga["root"], carga["request_id"], "en_gate")
    return pedido


def _matar(pid):
    """Mata proceso y grupo del hijo; su sesión propia preserva al drenador."""
    if not pid:
        return
    for fn in (os.killpg, os.kill):
        with contextlib.suppress(OSError):
            fn(pid, signal.SIGKILL)


def _despertar(gestion: str) -> None:
    """DRENADOR-POR-EVENTO: encolar asegura ya el drenador (misma primitiva)."""
    drenaje_fondo.despertar(gestion)


class _RegatePendiente(Exception):
    """El regate debe correr en la cola: lo convierten mergear/_mergear_linea.

    Lleva la decision frozen (base_g, causa, detalle, main, revisado). La
    levanta `_merge_pr` (dw.cierre); el camino del PM la convierte en pedido
    encolado y el worker corre el regate en linea (con `_pedido`).
    """

    def __init__(self, base_g: str, causa: str, detalle: str, main: str, revisado: str):
        super().__init__(f"regate pendiente ({causa}: {detalle})")
        self.base_g = base_g
        self.causa = causa
        self.detalle = detalle
        self.main = main
        self.revisado = revisado


def _encolar_regate(entry: dict, pendiente: _RegatePendiente, *, root: str, db_path: str,
                    candados_ok: str | None, merge_auto: bool, head: str | None,
                    pr: int, linea: str | None = None,
                    request_id: str | None = None) -> dict:
    """Encola el regate pendiente y devuelve el recibo en espera (punto 4).

    Lo llaman mergear/_mergear_linea al atrapar `_RegatePendiente`: el worker
    completa el merge en el mismo punto, sin otra ronda PO-PM.
    """
    import focus
    from dw.nucleo import _ruta_ticket
    pedido = encolar(
        entry["project"], sha=pendiente.revisado, tipo="merge",
        ticket=entry.get("ticket"), pr=pr,
        clase=focus.clase_ticket(_ruta_ticket(entry)), quien=entry.get("pm"),
        etapa="regate", gate_base=pendiente.main, root=root, db_path=db_path,
        candados_ok=candados_ok, merge_auto=merge_auto, head=head,
        origen={"linea": linea, "pr": pr} if linea is not None
        else {"request_id": request_id, "pr": pr})
    if linea is not None:
        return {"status": "gate-encolado", "gate_pedido": pedido["id"],
                "pr": pr, "linea": linea, "pr_head": pendiente.revisado}
    return {"id": request_id, "status": "gate-encolado",
            "gate_pedido": pedido["id"], "pr": pr,
            "pr_head": pendiente.revisado}


def _reclamar(gestion: str) -> dict | None:
    """El primer encolado por prioridad pasa a corriendo (atomico)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        vivos = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                       key=_orden)
        if not vivos: return None
        elegido = vivos[0]
        elegido.update(estado="corriendo", drenador=os.getpid())  # RELEVO-DRENADOR
        _escribir(gestion, pedidos)
        return dict(elegido)


def _terminar(gestion: str, pedido_id: str, estado: str,
              extra: dict | None = None) -> dict | None:
    """Marca el estado terminal (ok|rojo|tope|error|interrumpido)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                if p.get("estado") != REEMPLAZADO:
                    p["estado"] = estado
                    p["fin"] = _ahora_iso()
                    if extra: p.update(extra)
                    _escribir(gestion, pedidos)
                return dict(p)
    return None


def retirar_pedido(gestion: str, root: str, request_id: str) -> list:
    """Saca de la cola las entradas vivas del pedido (enganche de `descartar`)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        ids = [p["id"] for p in pedidos if p.get("estado") in VIVOS
               and p.get("root") in (None, root)
               and (p.get("request_id") == request_id
                    or (p.get("origen") or {}).get("request_id") == request_id)]
        for p in pedidos:
            if p["id"] in ids and p["estado"] == "corriendo": _matar(p.get("dueno"))
        _escribir(gestion, [p for p in pedidos if p["id"] not in ids])
    return ids


def _marcar_avisado(gestion: str, pedido_id: str) -> None:
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p["avisado_tope"] = True
        _escribir(gestion, pedidos)


linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado
_motor_encendido = lambda project: motor.encendido(project)  # MOTOR-ENCENDER: el sufijo lo decide `linea_estado`


def seccion_check(root: str, gestion: str, today: datetime) -> tuple[list[str], list[str]]:
    """Cola para `check`: quién espera y aviso único al PO tras `gate_tope_s`."""
    import inbox
    import roles
    import umbrales
    lineas, flags = [], []
    gate_transitorio.recoger(gestion)
    try:
        pedidos = _leer(gestion)
    except Exception as exc:
        return [f"cola-gates: sin lectura ({exc})"], []
    vivos = sorted((p for p in pedidos if p.get("estado") in VIVOS),
                   key=_orden)
    if not vivos:
        return ["cola-gates: vacia"], []
    tope = umbrales.leer(gestion).get("gate_tope_s", 900)
    ahora = today.timestamp()
    espera_n = sum(1 for p in vivos if p.get("estado") == "encolado")
    lineas.append(f"cola-gates: {espera_n} en espera, {len(vivos) - espera_n} corriendo")
    for p in vivos:
        que = " ".join(x for x in (p.get("tipo") or "?",
                                   f"PR#{p['pr']}" if p.get("pr") is not None else "",
                                   p.get("ticket") or "", p.get("clase") or "") if x)
        espera = max(0.0, ahora - p.get("encolado_ts", ahora))
        lineas.append("  " + linea_estado(gestion, p))
        if p.get("estado") == "encolado" and espera > tope and not p.get("avisado_tope"):
            texto = (f"[aviso] gate {p.get('id')} ({que}, {p.get('quien') or 'sin-dueno'}) lleva "
                     f"{espera:.0f} s en espera sin correr (tope {tope:g} s)")
            try:
                ruteo.enviar(root, "estado", "check", texto)
                _marcar_avisado(gestion, p.get("id"))
                flags.append(f"PO: gate {p.get('id')} en espera {espera:.0f} s")
            except Exception as exc:
                lineas.append(f"  {p.get('id')}: sin aviso al PO ({exc})")
    return lineas, flags


def reclamar_huerfanos(gestion: str) -> list:
    """Corriendo con dueno muerto: cosecha el veredicto que el hijo dejó (GATE-COSECHA:
    un gate terminado no se repite) o interrumpido + re-encola una vez. [(id, estado)]."""
    from pid_vivo import pid_vivo
    muertos, cosechados = [], []
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("estado") != "corriendo" or any(x and pid_vivo(x) for x in (p.get("dueno"), p.get("drenador"))):
                continue
            if (v := _veredicto_hijo(gestion, p)): cosechados.append((dict(p), *v)); continue
            p.update(estado="interrumpido", fin=_ahora_iso(), motivo="worker muerto a mitad de corrida",
                     **skill_al_dia.huerfano(p))  # P0: quién detectó y si el wt seguía
            muertos.append(p.get("id"))
        if muertos: _escribir(gestion, pedidos)
    hechos = [(pid, "interrumpido") for pid in muertos]
    for p, estado, detalle in cosechados:  # fuera del bloqueo: _terminar lo toma
        _terminar(gestion, p["id"], estado, {"detalle": detalle} if detalle else None)
        if p.get("root"): _avisar(p["root"], p, estado, p.get("sha") or "")
        hechos.append((p["id"], estado))
    for pid in muertos:
        original = next((p for p in _leer(gestion) if p.get("id") == pid), None)
        if original is None: continue
        if (nuevo := gate_transitorio.reintentar(gestion, original)): hechos.append((nuevo["id"], "encolado"))
        else: _avisar(original.get("root") or "", original, "interrumpido", original.get("sha") or "", original.get("motivo") or "muerto")
    return hechos


def _concurrencia() -> int:
    """Suites a la vez: lector único de umbrales, que relee el config cada vez."""
    import umbrales
    try:
        return max(1, int(umbrales.gate_concurrencia_efectiva()))
    except (AttributeError, TypeError, ValueError):
        return max(1, int(umbrales.gate_concurrencia))


# --- Turno unico (SUITE-UNA-VEZ): `con_turno` pone la marca en el ambiente del
# proceso (único, venga de `__main__` o de otro `import`); `_correr_en_temporal`
# la reenvía a la hija. Sin marca, `reclamar_turno` rechaza la suite completa.
TURNOS_DIR_ENV = "GATE_COLA_TURNOS_DIR"
TURNO_HIJO_ENV = "GATE_COLA_TURNO_HIJO"
_TURNOS: list = []

# Mensaje que enseña el guard al rechazar la suite manual.
MENSAJE_SUITE_MANUAL = (
    "[suite-completa] la suite completa no se corre a mano: la corre solo el gate "
    "al llamar a `entregar`/`registrar-pr`, una vez por arbol, en `.sesiones/gates.jsonl`.\n"
    "Usa `-k` o módulos afectados; `-p` con patrón ancho cuenta como suite completa; diagnóstico con `gate_cola.encolar`. Sin variable para saltarse el candado."
)


def _dir_turnos() -> str:
    base = os.environ.get(TURNOS_DIR_ENV) or os.path.join(tempfile.gettempdir(), "gate-cola-turnos")
    os.makedirs(base, exist_ok=True)
    return base


def _cupos() -> int:
    """El tope unico: relee el config en cada reclamo de turno."""
    return _concurrencia()


def _ruta_turno(indice: int, directorio: str | None = None) -> str:
    return os.path.join(directorio or _dir_turnos(), f"turno-{indice}")


def _dueno_turno(indice: int, directorio: str | None = None) -> int:
    try:
        with open(os.path.join(_ruta_turno(indice, directorio), "pid"), encoding="utf-8") as f:
            return int(f.read().strip())
    except (OSError, ValueError):
        return 0


def _tomar_turno(ruta: str) -> bool:
    """True si este proceso se quedo con el turno; el huerfano se recupera."""
    from pid_vivo import pid_vivo
    pidfile = os.path.join(ruta, "pid")
    try: os.mkdir(ruta)
    except FileExistsError:
        try:
            with open(pidfile, encoding="utf-8") as f: dueno = int(f.read().strip())
        except (OSError, ValueError): dueno = 0
        if dueno == os.getpid() or (dueno and pid_vivo(dueno)): return False
        with contextlib.suppress(OSError): os.remove(pidfile)
        try: os.rmdir(ruta)
        except OSError: return False
    else:
        with contextlib.suppress(OSError):
            with open(pidfile, "w", encoding="utf-8") as f: f.write(str(os.getpid()))
        return True
    return _tomar_turno(ruta)


def intentar_turno() -> int | None:
    """Un turno libre del tope unico, o None (no espera). Recupera huerfanos."""
    directorio = _dir_turnos()
    with open(os.path.join(directorio, ".turno"), "a+") as candado:
        fcntl.flock(candado, fcntl.LOCK_EX)
        for indice in range(_cupos()):
            if _tomar_turno(_ruta_turno(indice, directorio)):
                return indice
    return None


def adquirir_turno(intervalo: float = 0.2) -> tuple:
    """Bloquea hasta conseguir turno; devuelve (indice, espera_s)."""
    inicio = time.monotonic()
    while True:
        indice = intentar_turno()
        if indice is not None:
            return indice, time.monotonic() - inicio
        time.sleep(intervalo)


def liberar_turno(indice: int, directorio: str | None = None) -> None:
    """Suelta el turno propio en `directorio` (el de origen, no el vigente)."""
    try:
        base = directorio or _dir_turnos()
        with open(os.path.join(base, ".turno"), "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            if _dueno_turno(indice, base) == os.getpid():
                ruta = _ruta_turno(indice, base)
                os.remove(os.path.join(ruta, "pid"))
                os.rmdir(ruta)
    except OSError:
        pass


@contextlib.contextmanager
def con_turno():
    """Turno del worker (y de lo que corra suites en este proceso)."""
    directorio = _dir_turnos()
    if any(d == directorio for (_, _, d) in _TURNOS):
        yield 0.0
        return
    indice, espera = adquirir_turno()
    _TURNOS.append((indice, True, directorio))
    previa = os.environ[TURNO_HIJO_ENV] if TURNO_HIJO_ENV in os.environ else None
    os.environ[TURNO_HIJO_ENV] = "1"
    try:
        yield espera
    finally:
        if previa is None: os.environ.pop(TURNO_HIJO_ENV, None)
        else: os.environ[TURNO_HIJO_ENV] = previa
        _TURNOS.remove((indice, True, directorio))
        liberar_turno(indice, directorio)


def es_suite_completa(argv, directorio=None) -> bool:
    """True si la invocación no demuestra una selección acotada (fail-closed)."""
    a = list(argv)[1:]
    if "-k" in a or not (any(r in a for r in ("discover", "unit" + "test", "afectados", "py" + "test")) or "py" + "test" in str(argv[0])): return False
    m = [n for n in os.listdir(directorio or os.path.join(os.path.dirname(os.path.abspath(__file__)), "tests")) if n.startswith("test_") and n.endswith("." + "py")]
    p = "discover" in a and "-p" in a and a.index("-p") + 1 < len(a)
    n = sum(fnmatch.fnmatch(x, a[a.index("-p") + 1]) for x in m) if p else sum(x.endswith("." + "py") or "::" in x or "." in x and "/" not in x for x in a)
    return n * 2 >= len(m) if p else (not n or n * 2 >= len(m))


def reclamar_turno(argv, entorno=None):
    if not es_suite_completa(argv): return None, 0.0
    if entorno is None: entorno = os.environ
    if entorno.get(TURNO_HIJO_ENV): _TURNOS.append((-1, False, _dir_turnos())); return "heredado", 0.0
    raise SystemExit(MENSAJE_SUITE_MANUAL)


def reclamar_turno_con_salida(argv):
    try: return reclamar_turno(argv)
    except SystemExit as salida:
        sys.stderr.write(str(salida.code) + "\n"); os._exit(1)  # discovery traga SystemExit


def soltar_turno() -> None:
    """Suelta el reclamo del guard; la hija no libera el turno ajeno."""
    if not _TURNOS:
        return
    indice, propio, directorio = _TURNOS.pop()
    if propio:
        liberar_turno(indice, directorio)


def _avisar(root: str, pedido: dict, estado: str, sha: str,
            causa: str = "") -> str | None:
    """Un aviso por hecho y la vuelta al dev si el gate de entrega salió rojo."""
    if estado != "ok" and pedido.get("tipo") == "entrega" and pedido.get("request_id"):
        try: transicionar(root, pedido["request_id"], "lanzado")
        except ValueError: pass  # recibo ajeno o ya materializado: no es este gate
    if estado == "ok" and pedido.get("tipo") == "registro" and not pedido.get("excepcion"): return None  # AVISO-ACCIONABLE; PM-DESPIERTA: el dev ya salió al entregar
    if estado == "rojo-base": return base_roja.aviso_pm(pedido, sha)  # un solo aviso por (PM, SHA de main)
    if pedido.get("tipo") == "merge" and estado != "ok":
        from dw import aprobaciones
        try: return aprobaciones.alarma_merge_rojo(
            root, pedido, estado, causa or pedido.get("detalle"))
        except Exception as exc: print(f"aviso: merge {pedido['id']}: {exc}", file=sys.stderr)
    import inbox
    import roles
    etiqueta = "[aviso]" if estado == "ok" and pedido.get("tipo") == "merge" else "[encargo]"
    avisado = dict(pedido)
    if estado not in VIVOS: avisado["estado"] = estado  # drenar avisa con la foto de `corriendo`
    avisado["sha"] = sha
    if causa and not (avisado.get("detalle") or avisado.get("motivo")): avisado["detalle"] = causa
    texto = f"{etiqueta} {linea_estado(root, avisado)}"
    destinos = [pedido.get("quien"), roles.po(root) if pedido.get("tipo") == "merge" else None]
    destinos = list(dict.fromkeys(d for d in destinos if d))
    resultado = None
    for buzon in destinos:
        try:
            clase = "estado" if pedido.get("tipo") == "merge" and buzon == roles.po(root) else "resultado" if pedido.get("tipo") == "entrega" else "tecnico"
            resultado = ruteo.enviar(root, clase, "gate-cola", texto, pm=pedido.get("quien") if clase != "estado" else None, ticket=pedido.get("id"), pr=pedido.get("pr"), objeto=pedido.get("ticket") or pedido.get("id"), head=pedido.get("sha")) or resultado
        except Exception as exc:
            print(f"aviso: no se pudo avisar a {buzon} del gate {pedido['id']}: {exc}", file=sys.stderr)
    return resultado


def _ejecutar_entrega(pedido: dict) -> tuple:
    """Entrega + recibo; el rojo que el destino ya traía no bloquea el recibo."""
    from dw import gate as dw_gate
    from dw import entrega as dw_entrega
    from dw import repite
    project, sha = pedido["project"], pedido["sha"]
    destino = dw_gate._destino_entrega(pedido["root"], dw_entrega.pedido_vivo(pedido["root"], pedido["request_id"]))  # GATE-PEDIDO-VIVO
    filas = dw_gate._filas_gate(project)
    roja = None
    if any(repite.rojo_real(f) for f in filas):  # sin rojo real no se consulta git
        try:
            tree = dw_gate.git(project, "rev-parse", f"{sha}^{{tree}}")
            gb = dw_gate.git(project, "merge-base", pedido["gate_base"], sha)
        except (ValueError, OSError, KeyError):
            tree, gb = None, None
        if tree:
            roja = repite.rojo_por_arbol(filas, tree)
    if roja:
        fallos = list(roja.get("fallos") or [])
        detalle = (f"árbol rojo conocido sobre {(gb or '?')[:12]}: "
                   + (", ".join(map(str, fallos)) or str(roja.get("detalle") or "rojo previo")))
        mismo = destino != dw_gate.MAIN and tree == dw_gate.git(project, "rev-parse", f"{destino}^{{tree}}")  # LINEA-ROJA-BLOQUEA
        dw_gate._registrar_gate(project, {"inicio": _ahora_iso(),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": pedido.get("ticket"), "pr": pedido.get("pr"), "sha": sha,
            "tree": tree, "gate_base": gb, "etapa": "entrega", "resultado": "sin-cambios" if mismo else ROJO_CACHE,
            "fallos": fallos, "rojo_cache_de": roja.get("sha") or roja.get("tree"),
            "motivo": ("sin cambios sobre línea roja: " if mismo else "") + detalle, "espera_s": pedido.get("espera_s", 0.0),
            "duracion_s": 0, "salida_por_hilo": True})
        if mismo:
            dw_entrega.completar(pedido["root"], pedido["request_id"], sha, rojo_heredado=fallos)
            return "ok", "sin cambios sobre línea roja: " + detalle
        return ROJO_CACHE, detalle
    probado = (dw_gate.con_main(project, sha, destino) if destino != dw_gate.MAIN else dw_gate.con_main(project, sha))
    try:
        dw_gate._gate_registro(project, probado, destino, ticket=pedido.get("ticket"),
                               pr=pedido.get("pr"), gate_base=pedido.get("gate_base"),
                               clase=pedido.get("clase") or "mejora",
                               espera=pedido.get("espera_s", 0.0), regate=pedido.get("regate"), sha_dev=sha)
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        estado, detalle, heredados = dw_gate._rojo_heredado(project, destino, probado, exc)
        if heredados: dw_entrega.completar(pedido["root"], pedido["request_id"], sha, rojo_heredado=heredados)
        return estado, detalle
    dw_entrega.completar(pedido["root"], pedido["request_id"], sha)
    return "ok", ""


def _ejecutar_registro(pedido: dict) -> tuple:
    """Gate de registro + recibo (dw.registro); rojo no registra. La completa
    va en mergear; el freno corre con `pedido["root"]`.
    """
    import pr_watch, despliegue, focus, status
    from dw import gate as dw_gate
    from dw import registro as dw_registro
    from dw.nucleo import _entry, _ruta_ticket
    project = pedido["project"]
    entry = _entry(pedido["root"], pedido["request_id"])
    observado = pedido["observado"]
    head = observado["pr_head"]
    dw_gate.git(project, "fetch", "origin", "main")
    main = dw_gate.git(project, "rev-parse", "refs/remotes/origin/main")
    resultado, nota = status.frenar(project, head, pedido["root"], main, pedido.get("estado_ok"))
    if resultado != "ok": return resultado, nota
    pr = pedido.get("pr")
    regate = pedido.get("regate")
    try:
        sel = ("completa", f"regate: {regate}") if regate else dw_gate._seleccion_gate(project, main, head, pr)
        dw_gate.verificar_head(pedido)  # GATE-FAIL-FAST: tras la selección
        kw = dict(ticket=entry.get("ticket"), pr=pr, gate_base=main,
                  clase=focus.clase_ticket(_ruta_ticket(entry)), espera=pedido.get("espera_s", 0.0))
        if sel[0] == "incremental":
            dw_gate._gate_incremental(project, head, sel[2], sel[1], **kw)
        else:
            dw_gate.gate(project, head, motivo=nota, regate=regate, **kw)
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        return "rojo", (f"registrar-pr no registra el PR #{pr}: gate en rojo sobre "
                        f"{head[:12]} ({exc}). Corrige y vuelve a registrar")
    reciente = pr_watch.pull_identity(project, pr)
    if reciente["pr_head"] != head:
        with contextlib.suppress(dw_gate.HeadMovido):
            dw_gate.verificar_head(pedido, actual=reciente["pr_head"])
        return "error", (f"el head del PR #{pr} cambió durante el gate ({head[:12]} → "
                         f"{reciente['pr_head'][:12]}); repite registrar-pr; no se registra")
    dw_registro.completar(
        pedido["root"], pedido["request_id"], pr=pr, observado=observado,
        data=pedido["data"], reciente=reciente, base=main,
        cupo=despliegue.cupo(project),
        cambia_matriz=dw_registro._cambia_matriz_harness(project, main, head),
        excepcion=pedido.get("excepcion"))
    return "ok", ""


def continuar_merge(pedido: dict) -> dict:
    """Completa en el worker un merge cuyo regate se encolo (GATE-COLA punto 4).

    Re-resuelve el estado fresco (linea o pedido) y sigue el mismo camino con
    `_pedido`: el regate corre en linea con el turno de la cola, y el cierre +
    aviso ocurren aqui, en el mismo punto. El `.merge.lock` de mergear
    serializa con los merges en vivo (TECNICA-DIRECTA).
    """
    from dw import cierre as dw_cierre, pr_mergeada
    from dw.nucleo import _entry
    from dw.registro import _pedidos_de_pr
    root = pedido["root"]
    origen = pedido.get("origen") or {}
    comun = dict(db_path=pedido["db_path"], candados_ok=pedido.get("candados_ok"),
                 head=pedido.get("head"), merge_auto=pedido.get("merge_auto", False),
                 _pedido=pedido)
    if "linea" in origen:
        pedidos = [i for i in _pedidos_de_pr(root, pedido["pr"])
                   if _entry(root, i).get("linea") == origen["linea"]]
        if not pedidos:
            if ya := pr_mergeada.constancia_pedido(root, pedido): return {"constancia": ya}
            raise ValueError(f"la línea {origen['linea']} ya no tiene pedidos para el PR #{pedido['pr']}; no se mergeó")
        return dw_cierre._mergear_linea(root, origen["linea"], pedidos, pedido["pr"], **comun)
    if "request_id" in origen:
        return dw_cierre.mergear(root, origen["request_id"], origen.get("pr"), **comun)
    raise ValueError("el pedido de merge no trae origen; no se puede completar")


def _ejecutar_merge(pedido: dict) -> tuple:
    """Merge encolado: cierra y avisa desde el worker; PR y firmas quedan."""
    from dw import gate as dw_gate
    try:
        res = continuar_merge(pedido)
    except (dw_gate.TopeExcedido, ValueError) as exc:
        estado = "tope" if isinstance(exc, dw_gate.TopeExcedido) else "rojo"
        detalle = str(exc).strip().splitlines()[0] or estado; pedido.update(estado=estado, detalle=detalle, _avisado=True)
        _avisar(pedido["root"], pedido, estado, pedido.get("head") or pedido.get("sha") or "", detalle)
    else:
        return "ok", res.get("constancia", "") if isinstance(res, dict) else ""
    return estado, detalle


def _ejecutar(pedido: dict) -> tuple:
    """Corre un pedido reclamado; devuelve (estado, detalle). Nunca lanza."""
    from dw import gate as dw_gate
    tipo = pedido.get("tipo")
    try:
        dw_gate.verificar_head(pedido)  # antes de cada fase; el cupo se libera al volver
        if tipo == "entrega":
            return _ejecutar_entrega(pedido)
        if tipo == "registro":
            return _ejecutar_registro(pedido)
        if tipo == "merge":
            return _ejecutar_merge(pedido)
        return "error", f"tipo de gate desconocido: {tipo!r}"
    except dw_gate.HeadMovido as exc:
        return "reemplazado", str(exc)
    except Exception as exc:
        return "error", str(exc).strip().splitlines()[0] if str(exc).strip() else "error"


# COSTO-RECURSOS Parte 2: la mide el hijo, un pedido por proceso. Sin
# `threading.local` ni flag de instalación: el baseline es del proceso.
_MEDICION: tuple = (None, 0.0)


def _rss_mb(maxrss: float, plataforma: str) -> float:
    """`ru_maxrss` a MB: bytes en Darwin, KB en Linux."""
    return round(maxrss / (1024.0 ** 2 if plataforma == "darwin" else 1024.0), 3)


def _uso_children():
    try: return resource.getrusage(resource.RUSAGE_CHILDREN) if resource else None
    except Exception: return None


def _con_recursos(fila: dict, antes, inicio: float) -> dict:
    """CPU/RSS de los hijos y espera; RSS solo si sube, nunca lanza."""
    try:
        if isinstance(fila, dict) and antes is not None and resource is not None:
            uso = resource.getrusage(resource.RUSAGE_CHILDREN)
            cpu = round(max(uso.ru_utime + uso.ru_stime - antes.ru_utime - antes.ru_stime, 0.0) * 1000, 3)
            dur = fila.get("duracion_s")
            dur_ms = float(dur) * 1000 if isinstance(dur, (int, float)) else (time.monotonic() - inicio) * 1000
            fila.update(cpu_ms=cpu, espera_ms=round(max(dur_ms - cpu, 0.0), 3))
            if uso.ru_maxrss > antes.ru_maxrss: fila["rss_max_mb"] = _rss_mb(uso.ru_maxrss, sys.platform)
    except Exception: pass  # la fila se escribe igual, sin los campos
    return fila


def _instalar_registrador() -> None:
    """El hijo decora el escritor de `gates.jsonl` con su baseline y su gate_id."""
    global _MEDICION
    _MEDICION = _uso_children(), time.monotonic()
    argv = sys.argv
    id_gate = (argv[3] if len(argv) >= 4 and argv[1] == "ejecutar"
               and argv[3].startswith("G-") else None)
    from dw import origen
    original = origen._registrar_gate
    if getattr(original, "_medido", False): return

    def _escribir_fila(project: str, fila: dict) -> None:
        if id_gate:
            fila["gate_id"] = id_gate
        _con_recursos(fila, *_MEDICION)
        original(project, fila)
    _escribir_fila._medido = True
    for nombre, modulo in list(sys.modules.items()):
        if nombre.startswith("dw.") and getattr(modulo, "_registrar_gate", None) is original:
            modulo._registrar_gate = _escribir_fila


def _ejecutar_medido(pedido: dict) -> tuple:
    """Un pedido corre en este proceso (hijo) con un turno del tope unico."""
    with con_turno():
        _instalar_registrador()
        return _ejecutar(pedido)


# FONDO-RECARGA (R2): la foto del import sirve al relevo; el sha del hijo lo
# decide `drenaje_fondo.head_hijo`, sin execv ni recarga a mitad de un gate.
def _head_skill_instalada() -> str | None:
    """HEAD de la skill instalada desde `.git/HEAD`, sin lanzar git."""
    try:
        raiz = Path(str(install.skill_dir()))
        gitdir = raiz / ".git"
        if gitdir.is_file():  # worktree: "gitdir: <ruta>"
            primero = gitdir.read_text(encoding="utf-8").strip()
            if not primero.startswith("gitdir:"): return None
            gitdir = Path(primero.split(":", 1)[1].strip())
            if not gitdir.is_absolute(): gitdir = raiz / gitdir
        head = (gitdir / "HEAD").read_text(encoding="utf-8").strip()
        if head.startswith("ref:"):
            head = (gitdir / head.split(":", 1)[1].strip()).read_text(encoding="utf-8").strip()
        return head or None
    except Exception: return None


_HEAD_SKILL_IMPORT = _head_skill_instalada()


def _correr_hijo(gestion: str, pedido: dict) -> tuple:
    """Lanza `ejecutar <gestion> <id>` y cosecha (estado, detalle); nunca corre la suite."""
    ruta, motivo, usar = skill_al_dia.instantanea(drenaje_fondo.head_hijo())
    script = os.path.join(ruta, "scripts", os.path.basename(__file__)) if ruta else os.path.abspath(__file__)
    with usar:  # la instantánea no se poda mientras este hijo la usa
        proc = subprocess.Popen([sys.executable, script, "ejecutar", gestion, pedido["id"]],
                                start_new_session=True, cwd=gestion)  # sesión matable sin tocar el drenador; cwd neutro, no el del dev
        rc = proc.wait()
    v = _veredicto_hijo(gestion, pedido) or ("error", f"hijo {proc.pid}: sin veredicto" + (f" [{motivo}]" if motivo else ""))
    return v if rc >= 0 else (v[0], (v[1] + f" señal {-rc}").strip())  # P0: returncode negativo


def _veredicto_hijo(gestion: str, pedido: dict) -> tuple | None:
    """(estado, detalle) que el hijo dejó en ESTA corrida (mtime ≥ inicio), o None."""
    ruta = os.path.join(_sesiones(gestion), f"gate-resultado-{pedido['id']}.json")
    try:
        if os.path.getmtime(ruta) < (pedido.get("inicio_ts") or 0): return None
        with open(ruta, encoding="utf-8") as f: res = json.load(f)
        return res["estado"], res.get("detalle", "")
    except (OSError, ValueError, KeyError): return None


def _ejecutar_hijo(gestion: str, pedido_id: str) -> None:
    """Hijo: toma turno, fija `inicio` y corre la suite; deja el veredicto."""
    with con_turno():
        ahora = time.time()
        with _bloqueo(gestion):
            pedidos = _leer(gestion)
            for p in pedidos:
                if p.get("id") == pedido_id:
                    p.update(dueno=os.getpid(), inicio=_ahora_iso(), inicio_ts=ahora,
                             espera_s=round(ahora - p.get("encolado_ts", ahora), 2))
                    pedido = dict(p)
                    break
            else:
                pedido = None
            _escribir(gestion, pedidos)
        _instalar_registrador()
        estado, detalle = _ejecutar(pedido) if pedido else ("error", "pedido ausente")
    ruta = os.path.join(_sesiones(gestion), f"gate-resultado-{pedido_id}.json")
    with open(ruta, "w", encoding="utf-8") as f:
        json.dump({"estado": estado, "detalle": detalle}, f)


def drenar(gestiones: list[str], *, fondo: bool = True) -> list:
    """Drena en continuo: un hijo por pedido, sin barrera entre pedidos."""
    from drenaje_fondo import esperar, firmas, rechazar, relevar
    if not rechazar(fondo):
        return []
    fin = skill_al_dia.senales(os.path.join(_sesiones(gestiones[0]), "gate-senales.log"), "drenador")
    import barrido
    import consumidor
    import umbrales
    try: intervalo = max(0.05, float(umbrales.leer().get("vigia_intervalo_s", 5)))
    except (TypeError, ValueError): intervalo = 5.0
    hechos, vigias = [], []
    for g in gestiones:
        parar = threading.Event()
        def _vigia(gestion=g):
            while not parar.wait(intervalo):
                try: barrido.muestrear(gestion)
                except Exception as exc: print(f"[vigía] muestreo falló: {exc}", file=sys.stderr)
        hilo = threading.Thread(target=_vigia, daemon=True)
        hilo.start()
        vigias.append((parar, hilo))
    with contextlib.ExitStack() as pila:
        for parar, hilo in vigias:
            pila.callback(hilo.join, intervalo); pila.callback(parar.set)
        candados = pila.enter_context(contextlib.ExitStack())  # RELEVO-DRENADOR: se suelta antes
        def trabajar():
            if any(candados.enter_context(_drenador(g)) is None for g in gestiones):
                return consumidor.NO_CORRI
            ruta = os.path.join(gestiones[0], ".sesiones", "gate-turno-rota.json")
            inicio = 0
            with contextlib.suppress(OSError, ValueError, TypeError, AttributeError):
                with open(ruta, encoding="utf-8") as f:
                    inicio = int(json.load(f).get("vuelta", 0))
            n, vuelta, fallidas, vieja = _concurrencia(), 0, set(), False
            for g in gestiones: reclamar_huerfanos(g)
            with concurrent.futures.ThreadPoolExecutor(max_workers=n) as pool:
                futuros, espera, relee = {}, {}, True  # DRENADOR-SIN-BUCLE-ACTIVO
                rutas = [os.path.join(_sesiones(g), COLA) for g in gestiones]
                while True:
                    if relee or espera["plazo"] >= espera["tope"]:
                        if relee: espera["firmas"], colas = firmas(rutas), {g: _leer(g) for g in gestiones}
                        vieja = vieja or relevar(candados, gestiones)
                    while not vieja and len(futuros) < n:
                        pend = [g for g in gestiones if g not in fallidas and any(p["estado"] == "encolado" for p in colas[g])]
                        if not pend: break
                        g = sorted(pend, key=lambda x: (
                            any(p["estado"] == "corriendo" for p in colas[x]),
                            (gestiones.index(x) - inicio - vuelta) % len(gestiones)))[0]
                        try: pedido = _reclamar(g)
                        except Exception as exc:
                            fallidas.add(g); print(f"aviso: no se pudo drenar la cola de {g}: {exc}", file=sys.stderr)
                            continue
                        if pedido is None: break
                        futuros[pool.submit(_correr_hijo, g, pedido)] = (g, pedido)
                        vuelta += 1
                    if not futuros: break
                    evento, listos = esperar(futuros, rutas, espera); relee = evento != "plazo"
                    for futuro in listos:
                        g, pedido = futuros.pop(futuro)
                        try: estado, detalle = futuro.result()
                        except Exception as exc: estado, detalle = "error", str(exc)
                        estado = gate_transitorio.clasificar(estado, detalle)
                        estado = base_roja.clasificar(estado, pedido)  # BASE-ROJA-UNA-VEZ
                        final = _terminar(g, pedido["id"], estado,
                                          {"detalle": detalle} if detalle else None)
                        if pedido.get("root") and not gate_transitorio.reintentar(g, final or {}) and not pedido.get("_avisado"):
                            _avisar(pedido["root"], pedido, estado, pedido.get("sha") or "", causa=detalle)
                        hechos.append((pedido["id"], (final or {}).get("estado", estado)))
                        base_roja.revisar(g)  # BASE-ROJA-UNA-VEZ: el arreglo entró en main
            with contextlib.suppress(OSError):
                with open(ruta, "w", encoding="utf-8") as f:
                    json.dump({"vuelta": inicio + 1}, f)
            fin(); return hechos
        corrido = consumidor.correr(
            "gate-drenador", _sesiones(gestiones[0]), trabajar,
            relanzar=lambda: _despertar(gestiones[0]),
            ruta_candado=_ruta_drenador(gestiones[0]),
            log=os.path.join(_sesiones(gestiones[0]), "gate-drenador.log"),
            soltar=candados.close)
        return hechos if corrido is None else corrido


def avanzar(gestion: str, *, fondo: bool = True) -> list:
    return drenar([gestion], fondo=fondo)


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) == 3 and argv[0] == "ejecutar":
        skill_al_dia.senales(os.path.join(_sesiones(argv[1]), "gate-senales.log"), argv[2])
        _ejecutar_hijo(argv[1], argv[2])
        return 0
    if argv[:1] == ["estado"]:
        return gate_estado._cmd_estado(argv[1:])  # solo lectura: no pasa por el fondo
    from drenaje_fondo import es_fondo, rechazar
    if argv[:1] == ["drenar"]:
        import proyectos
        for pid, estado in drenar(proyectos.gestiones()):
            print(f"{pid} {estado}")
        return 0
    if len(argv) != 2 or argv[0] != "avanzar":
        print(f"uso: {Path(__file__).name} estado <gestion> [clave…] | avanzar <gestion> | ejecutar <gestion> <id>", file=sys.stderr)
        return 2
    if not rechazar(es_fondo()):
        return 2
    for pid, estado in avanzar(argv[1]):
        print(f"{pid} {estado}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
