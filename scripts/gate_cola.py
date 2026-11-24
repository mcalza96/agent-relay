#!/usr/bin/env python3
"""Cola visible de gates (GATE-COLA F1): encolar sin bloquear, un worker corre por prioridad.

`entregar`, `registrar-pr` y el regate de `mergear` no corren la suite en el
proceso del PM: encolan un pedido en `<gestion>/.sesiones/gate-cola.jsonl` y
vuelven de inmediato con el id. Un worker del nucleo (un proceso, agnostico
al harness) corre la cola por prioridad y FIFO, con concurrencia
`gate_concurrencia` de umbrales (1 por defecto). Reemplaza a
`suite_semaforo`: el semaforo se borro, no convive.

Prioridad (una sola tabla, un solo lugar: `NIVEL`): merge con dos firmas >
registro de PR > entrega; dentro del mismo nivel, `bug` primero.

Al terminar cada pedido, el worker deja la fila de siempre en `gates.jsonl`
(misma forma: la escribe el gate, no la cola), avisa al PM dueno con
`[aviso] gate <id> ok|rojo|tope` + SHA, y completa el paso en espera
(recibo de entrega, registro de PR o merge + cierre) en el mismo punto, sin
otra ronda PO-PM.

Dos niveles (GATE-DOS-NIVELES): la entrega corre solo los tests afectados
(`_gate_registro`: incremental o completa según el diff); el registro corre
la suite completa sobre el head exacto. Ya no hay gate post-merge: main queda
protegido por la completa del registro.

Sin duplicados: encolar dos veces el mismo (sha, etapa) devuelve el pedido
existente. El cache por arbol (`_verdes`) y `_via_sin_regate` responden antes
de encolar (eso lo decide cada llamador, no la cola).

Turno unico (SUITE-UNA-VEZ, dueño M-121/M-122): la suite completa la corre
solo el gate, una vez por arbol. `con_turno` (al final del modulo) es el
tope unico del worker; `reclamar_turno` es el guard que rechaza la suite
manual sin marca de hija.

Arranque: el barrido del nucleo asegura el worker vivo (`asegurar`: un solo
dueno, candado de archivo) y cada `encolar` reasegura (chokepoint: quien
encola necesita un worker vivo, sin depender de la cadencia del barrido;
bajo `unittest` no reasegura: los tests no levantan workers reales).
Un pedido a medio correr con dueno muerto queda `interrumpido` y al
reiniciar se re-encola una sola vez. La muerte del worker deja pid + causa
en `gate-worker.log` antes de salir.

Solo stdlib en este modulo; el trabajo pesado (suites, recibos, merges) vive
en `dw/` y se importa tarde para no cargar el nucleo en caliente.
"""
from __future__ import annotations

import concurrent.futures
import contextlib
import fcntl
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime

try:
    import resource
except ImportError:  # pragma: no cover - sin resource no hay CPU/RSS
    resource = None  # type: ignore[assignment]

COLA = "gate-cola.jsonl"
BLOQUEO = "gate-cola.lock"
DRENADOR = "gate-drenador.lock"
DIR_WORKER = "gate-worker"
LOG_WORKER = "gate-worker.log"
MENSAJE_DRENADOR = "la cola la drena el worker {pid}; se encola y listo"

# GATE-COLA disposicion 3: la prioridad es una sola tabla en un solo lugar.
# merge de PR con las dos firmas > registro de PR > entrega. El post-merge se
# borró (GATE-DOS-NIVELES): `encolar` rechaza el tipo desconocido.
NIVEL = {"merge": 0, "registro": 1, "entrega": 2}

# Estados con trabajo pendiente o en curso; el resto es terminal.
VIVOS = ("encolado", "corriendo")


def _sesiones(gestion: str) -> str:
    base = os.path.join(gestion, ".sesiones")
    os.makedirs(base, exist_ok=True)
    return base


def _ruta_cola(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), COLA)


def _ruta_bloqueo(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), BLOQUEO)


def _ahora_iso() -> str:
    return datetime.now().astimezone().isoformat(timespec="seconds")


def _leer(gestion: str) -> list:
    """Todos los pedidos (el archivo puede no existir: cola vacia)."""
    try:
        with open(_ruta_cola(gestion), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
    except OSError:
        return []
    return [p for p in filas if isinstance(p, dict)]


def _escribir(gestion: str, pedidos: list) -> None:
    """Reescritura atomica (tmp + replace); el llamador trae el bloqueo."""
    ruta = _ruta_cola(gestion)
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
        with open(_ruta_bloqueo(gestion), "a+") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            yield
    return _dentro()


def _ruta_drenador(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), DRENADOR)


@contextlib.contextmanager
def _drenador(gestion: str):
    """Candado exclusivo de drenado de la cola (flock no bloqueante).

    Un solo proceso drena por gestion: el worker oficial y un `avanzar` a mano
    compiten por el mismo archivo, sin flag ni variable para saltarselo. Quien
    pierde la carrera no reclama nada: `avanzar` sale en el acto con el pid del
    dueno en una linea visible. El flock se suelta solo si el dueno muere.
    """
    _sesiones(gestion)
    descriptor = os.open(_ruta_drenador(gestion), os.O_RDWR | os.O_CREAT, 0o644)
    with os.fdopen(descriptor, "r+") as candado:
        try:
            fcntl.flock(candado, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            try:
                candado.seek(0)
                dueno = int(candado.read().strip())
            except (OSError, ValueError):
                dueno = 0
            print(MENSAJE_DRENADOR.format(pid=dueno))
            yield None
            return
        try:
            candado.seek(0)
            candado.write(f"{os.getpid()}\n")
            candado.truncate()
            candado.flush()
        except OSError:
            pass
        try:
            yield os.getpid()
        finally:
            fcntl.flock(candado, fcntl.LOCK_UN)


def _orden(pedido: dict) -> tuple:
    """Clave de prioridad y FIFO: nivel, bug primero, encolado, secuencia."""
    return (NIVEL[pedido["tipo"]], 0 if pedido.get("clase") == "bug" else 1,
            pedido.get("encolado_ts", 0), pedido.get("seq", 0))


def encolar(project: str, *, sha: str, tipo: str, ticket: str | None = None,
            pr: int | None = None, clase: str = "mejora",
            quien: str | None = None, etapa: str | None = None,
            gate_base: str | None = None, **carga) -> dict:
    """Agrega un pedido en estado encolado y vuelve con el pedido.

    Sin duplicados: el mismo (sha, etapa) en estado vivo devuelve el pedido
    existente, no crea otro. `carga` trae lo que el worker necesita para
    completar el paso (root, request_id, linea, db_path, observado...).
    """
    import gestion
    if tipo not in NIVEL:
        raise ValueError(f"tipo de gate desconocido: {tipo!r}")
    gest = gestion.raiz_gestion(project)
    nombre = os.path.basename(os.path.abspath(project))
    with _bloqueo(gest):
        pedidos = _leer(gest)
        for p in pedidos:
            if (p.get("sha") == sha and p.get("etapa") == etapa
                    and p.get("estado") in VIVOS):
                _asegurar_best_effort(gest)
                return p
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        pedido = {"id": f"G-{seq}", "seq": seq, "proyecto": nombre,
                  "project": project, "sha": sha, "ticket": ticket, "pr": pr,
                  "clase": clase, "quien": quien, "tipo": tipo,
                  "etapa": etapa, "gate_base": gate_base,
                  "estado": "encolado", "encolado_ts": time.time(),
                  "encolado": _ahora_iso(), "reintentos": 0}
        pedido.update(carga)
        pedidos.append(pedido)
        _escribir(gest, pedidos)
        _asegurar_best_effort(gest)
        return pedido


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
        if not vivos:
            return None
        elegido = vivos[0]
        ahora = time.time()
        elegido["estado"] = "corriendo"
        elegido["inicio_ts"] = ahora
        elegido["inicio"] = _ahora_iso()
        elegido["dueno"] = os.getpid()
        elegido["espera_s"] = round(ahora - elegido.get("encolado_ts", ahora), 2)
        _escribir(gestion, pedidos)
        return dict(elegido)


def _terminar(gestion: str, pedido_id: str, estado: str,
              extra: dict | None = None) -> dict | None:
    """Marca el estado terminal (ok|rojo|tope|error|interrumpido)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p["estado"] = estado
                p["fin"] = _ahora_iso()
                if extra:
                    p.update(extra)
                _escribir(gestion, pedidos)
                return dict(p)
    return None


def _marcar_avisado(gestion: str, pedido_id: str) -> None:
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p["avisado_tope"] = True
        _escribir(gestion, pedidos)


def seccion_check(root: str, gestion: str, today: datetime) -> tuple[list[str], list[str]]:
    """Seccion de la cola de gates para `check` (GATE-COLA punto 5).

    Muestra quien espera, en que lugar y desde cuando. Un pedido con mas de
    `gate_tope_s` esperando sin correr se avisa al PO una sola vez (marca en
    la cola). Nunca tumba el diagnostico: sin lectura, una linea lo dice.
    """
    import inbox
    import roles
    import umbrales
    lineas: list[str] = []
    flags: list[str] = []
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
    for lugar, p in enumerate(vivos, 1):
        quien = p.get("quien") or "sin-dueno"
        que = p.get("tipo") or "?"
        if p.get("pr") is not None:
            que += f" PR#{p['pr']}"
        if p.get("ticket"):
            que += f" {p['ticket']}"
        clase = f" {p['clase']}" if p.get("clase") else ""
        espera = max(0.0, ahora - p.get("encolado_ts", ahora))
        lineas.append(f"  {p.get('id')} {que}{clase} {quien}: lugar {lugar} de {len(vivos)}, "
                      f"{p.get('estado')} {espera:.0f} s (desde {p.get('encolado') or '?'})")
        if p.get("estado") == "encolado" and espera > tope and not p.get("avisado_tope"):
            texto = (f"[aviso] gate {p.get('id')} ({que}{clase}, {quien}) lleva "
                     f"{espera:.0f} s en espera sin correr (tope {tope:g} s)")
            try:
                inbox.send(root, roles.po(root), "check", texto)
                _marcar_avisado(gestion, p.get("id"))
                flags.append(f"PO: gate {p.get('id')} en espera {espera:.0f} s")
            except Exception as exc:
                lineas.append(f"  {p.get('id')}: sin aviso al PO ({exc})")
    return lineas, flags


def _reencolar(gestion: str, pedido: dict) -> dict:
    """Re-encola una vez un pedido interrumpido (marca el origen)."""
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo = {k: v for k, v in pedido.items()
                 if k not in ("id", "seq", "estado", "inicio_ts", "inicio",
                              "dueno", "fin", "espera_s", "avisado_tope")}
        nuevo.update(id=f"G-{seq}", seq=seq, estado="encolado",
                     encolado_ts=time.time(), encolado=_ahora_iso(),
                     reintentos=pedido.get("reintentos", 0) + 1,
                     reencolado_de=pedido.get("id"), reencolado=True)
        pedidos.append(nuevo)
        _escribir(gestion, pedidos)
        return dict(nuevo)


def reclamar_huerfanos(gestion: str) -> list:
    """Pedidos corriendo con dueno muerto: interrumpido + re-encola una vez.

    Solo re-encola si el pedido no es ya un re-encolado (una sola vez).
    Devuelve [(id, estado_final)].
    """
    from pid_vivo import pid_vivo
    hechos = []
    with _bloqueo(gestion):
        pedidos = _leer(gestion)
        for p in pedidos:
            if p.get("estado") != "corriendo":
                continue
            dueno = p.get("dueno") or 0
            if dueno and pid_vivo(dueno):
                continue
            p["estado"] = "interrumpido"
            p["fin"] = _ahora_iso()
            p["motivo"] = "worker muerto a mitad de corrida"
            hechos.append((p.get("id"), "interrumpido"))
        if hechos:
            _escribir(gestion, pedidos)
    for pid, _ in hechos:
        original = next((p for p in _leer(gestion) if p.get("id") == pid), None)
        if original is not None and not original.get("reencolado"):
            nuevo = _reencolar(gestion, original)
            hechos.append((nuevo["id"], "encolado"))
    return hechos


def _concurrencia() -> int:
    """Suites a la vez: `gate_concurrencia` de umbrales (1 por defecto)."""
    import umbrales
    try:
        return max(1, int(umbrales.gate_concurrencia))
    except (AttributeError, TypeError, ValueError):
        return 1


# --- Turno unico de suites (SUITE-UNA-VEZ, dueño M-121/M-122) ---
#
# La suite completa la corre solo el gate, una vez por arbol: el worker la
# corre con `con_turno` (el mismo `gate_concurrencia`, un solo tope, un solo
# lugar) y la hija trae la marca (`TURNO_HIJO_ENV`, que `_correr_en_temporal`
# inyecta) sin pedir otro turno, asi las nietas tampoco piden. No hay via
# manual: `reclamar_turno` rechaza la suite completa sin la marca en el acto,
# sin tomar turno; el diagnostico que necesite una completa se encola en el
# gate (`encolar`). No hay variable de entorno para saltarse el candado.
TURNOS_DIR_ENV = "GATE_COLA_TURNOS_DIR"
TURNO_HIJO_ENV = "GATE_COLA_TURNO_HIJO"
_TURNOS: list = []

# Mensaje que enseña (lo muestra el guard al rechazar la suite manual).
MENSAJE_SUITE_MANUAL = (
    "[suite-completa] la suite completa no se corre a mano: la corre solo el gate "
    "al llamar a `entregar` o `registrar-pr`, una vez por arbol, y su resultado queda "
    "en `.sesiones/gates.jsonl` sobre el arbol del commit.\n"
    "Para iterar usa `-p <archivo>` / `-k <filtro>` o la lista de modulos afectados. "
    "Si necesitas una suite completa fuera del gate (diagnostico), encolala en el gate "
    "(`gate_cola.encolar`); no hay variable de entorno para saltarse este candado."
)


def _dir_turnos() -> str:
    base = os.environ.get(TURNOS_DIR_ENV) or os.path.join(tempfile.gettempdir(), "gate-cola-turnos")
    os.makedirs(base, exist_ok=True)
    return base


def _cupos() -> int:
    """El tope unico: el mismo numero que corre el worker."""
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
    try:
        os.mkdir(ruta)
    except FileExistsError:
        pass
    else:
        try:
            with open(os.path.join(ruta, "pid"), "w", encoding="utf-8") as f:
                f.write(str(os.getpid()))
        except OSError:
            pass
        return True
    try:
        with open(os.path.join(ruta, "pid"), encoding="utf-8") as f:
            dueno = int(f.read().strip())
    except (OSError, ValueError):
        dueno = 0
    if dueno == os.getpid():
        return False
    if dueno and pid_vivo(dueno):
        return False
    try:
        os.remove(os.path.join(ruta, "pid"))
    except OSError:
        pass
    try:
        os.rmdir(ruta)
    except OSError:
        return False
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
    try:
        yield espera
    finally:
        for posicion in range(len(_TURNOS) - 1, -1, -1):
            if _TURNOS[posicion] == (indice, True, directorio):
                del _TURNOS[posicion]
                break
        liberar_turno(indice, directorio)


def es_suite_completa(argv) -> bool:
    """True si `argv` es una corrida completa sin filtro por archivo."""
    args = list(argv)[1:]
    return "discover" in args and "-p" not in args and "-k" not in args


def reclamar_turno(argv, entorno=None):
    """Guard de suite completa: (modo, espera_s).

    `modo` es "heredado" (hija del gate: trae la marca, no pide otro turno)
    o None (no es suite completa: con `-p`/`-k` no se pide nada). Una suite
    completa sin la marca no corre: sale con `SystemExit` y el mensaje que
    enseña (SUITE-UNA-VEZ, dueño M-121/M-122). No hay modo manual ni toma de
    turno fuera del worker.
    """
    if not es_suite_completa(argv):
        return None, 0.0
    if entorno is None:
        entorno = os.environ
    if entorno.get(TURNO_HIJO_ENV):
        _TURNOS.append((-1, False, _dir_turnos()))
        return "heredado", 0.0
    raise SystemExit(MENSAJE_SUITE_MANUAL)


def soltar_turno() -> None:
    """Suelta el reclamo del guard; la hija no libera el turno ajeno."""
    if not _TURNOS:
        return
    indice, propio, directorio = _TURNOS.pop()
    if propio:
        liberar_turno(indice, directorio)


def _avisar(root: str, pedido: dict, estado: str, sha: str) -> str | None:
    """[aviso] al PM dueno con el id, el veredicto y el SHA (best-effort)."""
    quien = pedido.get("quien")
    if not quien:
        return None
    import inbox
    pr_txt = f" PR #{pedido['pr']}" if pedido.get("pr") is not None else ""
    ticket_txt = f" {pedido['ticket']}" if pedido.get("ticket") else ""
    texto = (f"[aviso] gate {pedido['id']} {estado}{pr_txt}{ticket_txt}: "
             f"{pedido.get('tipo')} sobre {sha[:12]}")
    try:
        return inbox.send(root, quien, "gate-cola", texto)
    except Exception as exc:
        print(f"aviso: no se pudo avisar a {quien} del gate {pedido['id']}: {exc}",
              file=sys.stderr)
        return None


def _ejecutar_entrega(pedido: dict) -> tuple:
    """Gate de entrega + recibo (dw.entrega): incremental o completo según el diff.

    GATE-DOS-NIVELES: la entrega usa `_gate_registro` (solo los tests
    afectados; completa si toca COMPARTIDOS o no-.py). La fila dice
    `modo: incremental` y los `modulos`, o `modo: completa` con el motivo.
    Rojo/tope del gate no escriben recibo; un fallo al completar (HEAD movido)
    es error, no rojo: el gate ya paso.
    """
    from dw import gate as dw_gate
    from dw import entrega as dw_entrega
    project, sha = pedido["project"], pedido["sha"]
    try:
        dw_gate._gate_registro(project, sha, None, ticket=pedido.get("ticket"),
                               pr=pedido.get("pr"),
                               gate_base=pedido.get("gate_base"),
                               clase=pedido.get("clase") or "mejora",
                               espera=pedido.get("espera_s", 0.0))
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        return "rojo", (f"entrega rechazada: gate en rojo sobre {sha[:12]}; "
                        f"no se escribe el recibo. Corrige y repite la entrega. {exc}")
    dw_entrega.completar(pedido["root"], pedido["request_id"], sha)
    return "ok", ""


def _ejecutar_registro(pedido: dict) -> tuple:
    """Gate de registro + recibo con pr/pr_head (dw.registro); rojo no registra.

    GATE-DOS-NIVELES: el registro es el único punto donde corre la suite
    completa por defecto (`gate()` directo, sin selección), aunque el diff sea
    de un módulo. La fila queda `modo: completa`.
    """
    import pr_watch
    import despliegue
    import focus
    from dw import gate as dw_gate
    from dw import registro as dw_registro
    from dw.nucleo import _entry, _ruta_ticket
    project = pedido["project"]
    entry = _entry(pedido["root"], pedido["request_id"])
    observado = pedido["observado"]
    head = observado["pr_head"]
    dw_gate.git(project, "fetch", "origin", "main")
    main = dw_gate.git(project, "rev-parse", "refs/remotes/origin/main")
    ticket = entry.get("ticket")
    pr = pedido.get("pr")
    try:
        dw_gate.gate(project, head, ticket=ticket, pr=pr, gate_base=main,
                     clase=focus.clase_ticket(_ruta_ticket(entry)),
                     espera=pedido.get("espera_s", 0.0))
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        return "rojo", (f"registrar-pr no registra el PR #{pr}: gate en rojo sobre "
                        f"{head[:12]} ({exc}). Corrige y vuelve a registrar")
    reciente = pr_watch.pull_identity(project, pr)
    if reciente["pr_head"] != head:
        return "error", (f"el head del PR #{pr} cambió durante el gate (gateado "
                         f"{head[:12]}, ahora {reciente['pr_head'][:12]}); revisa el "
                         "nuevo head y repite registrar-pr; no se registra")
    vigente = dw_registro.completar(
        pedido["root"], pedido["request_id"], pr=pr, observado=observado,
        data=pedido["data"], reciente=reciente, base=main,
        cupo=despliegue.cupo(project),
        cambia_matriz=dw_registro._exigir_adapters_en_files(entry, project, main, head),
        excepcion=pedido.get("excepcion"))
    _ = vigente
    return "ok", ""


def continuar_merge(pedido: dict) -> dict:
    """Completa en el worker un merge cuyo regate se encolo (GATE-COLA punto 4).

    Re-resuelve el estado fresco (linea o pedido) y sigue el mismo camino con
    `_pedido`: el regate corre en linea con el turno de la cola, y el cierre +
    aviso ocurren aqui, en el mismo punto. El `.merge.lock` de mergear
    serializa con los merges en vivo (TECNICA-DIRECTA).
    """
    from dw import cierre as dw_cierre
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
            raise ValueError(f"la línea {origen['linea']} ya no tiene pedidos para el PR "
                             f"#{pedido['pr']}; no se mergeó")
        return dw_cierre._mergear_linea(root, origen["linea"], pedidos, pedido["pr"], **comun)
    if "request_id" in origen:
        return dw_cierre.mergear(root, origen["request_id"], origen.get("pr"), **comun)
    raise ValueError("el pedido de merge no trae origen; no se puede completar")


def _ejecutar_merge(pedido: dict) -> tuple:
    """Merge en espera del regate: decide con head fresco y cierra (dw.cierre).

    Rojo: el regate no paso o el merge se rechazo (familia ValueError `no se
    mergeo`); tope: el regate colgo el gate; error: lo inesperado.
    """
    from dw import gate as dw_gate
    try:
        continuar_merge(pedido)
    except dw_gate.TopeExcedido as exc:
        return "tope", str(exc)
    except ValueError as exc:
        return "rojo", str(exc).strip().splitlines()[0] if str(exc).strip() else "rojo"
    return "ok", ""


def _ejecutar(pedido: dict) -> tuple:
    """Corre un pedido reclamado; devuelve (estado, detalle). Nunca lanza."""
    tipo = pedido.get("tipo")
    try:
        if tipo == "entrega":
            return _ejecutar_entrega(pedido)
        if tipo == "registro":
            return _ejecutar_registro(pedido)
        if tipo == "merge":
            return _ejecutar_merge(pedido)
        return "error", f"tipo de gate desconocido: {tipo!r}"
    except Exception as exc:
        return "error", str(exc).strip().splitlines()[0] if str(exc).strip() else "error"


# COSTO-RECURSOS Parte 2: `gates.jsonl` lo escribe dw.origen, pero la suite la
# corre este proceso. El escritor unico se decora una vez; el baseline por hilo
# evita medir dos pedidos concurrentes juntos (dos getrusage, best-effort).
_RECURSOS = threading.local()
_REGISTRADOR_INSTALADO = False


def _rss_mb(maxrss: float, plataforma: str) -> float:
    """`ru_maxrss` a MB: bytes en Darwin, KB en Linux (criterio Parte 1)."""
    return round(maxrss / (1024.0 * 1024.0), 3) if plataforma == "darwin" \
        else round(maxrss / 1024.0, 3)


def _uso_children():
    """Snapshot de RUSAGE_CHILDREN; None si no hay resource o falla."""
    try:
        return resource.getrusage(resource.RUSAGE_CHILDREN) if resource else None
    except Exception:
        return None


def _con_recursos(fila: dict, antes, inicio: float) -> dict:
    """CPU/RSS de los hijos y espera; RSS solo si sube el pico, nunca lanza."""
    try:
        if isinstance(fila, dict) and antes is not None and resource is not None:
            uso = resource.getrusage(resource.RUSAGE_CHILDREN)
            cpu_ms = round(max(uso.ru_utime + uso.ru_stime
                               - antes.ru_utime - antes.ru_stime, 0.0) * 1000.0, 3)
            dur = fila.get("duracion_s")
            dur_ms = float(dur) * 1000.0 if isinstance(dur, (int, float)) \
                else (time.monotonic() - inicio) * 1000.0
            fila["cpu_ms"] = cpu_ms
            if uso.ru_maxrss > antes.ru_maxrss:
                fila["rss_max_mb"] = _rss_mb(uso.ru_maxrss, sys.platform)
            fila["espera_ms"] = round(max(dur_ms - cpu_ms, 0.0), 3)
    except Exception:
        pass  # la fila se escribe igual, sin los campos
    return fila


def _instalar_registrador() -> None:
    """Decora una sola vez el escritor unico de `gates.jsonl`."""
    global _REGISTRADOR_INSTALADO
    if _REGISTRADOR_INSTALADO:
        return
    from dw import origen
    original = origen._registrar_gate

    def _escribir(project: str, fila: dict) -> None:
        _con_recursos(fila, getattr(_RECURSOS, "antes", None),
                      getattr(_RECURSOS, "inicio", 0.0))
        original(project, fila)

    for nombre, modulo in list(sys.modules.items()):
        if nombre.startswith("dw.") and getattr(modulo, "_registrar_gate", None) is original:
            modulo._registrar_gate = _escribir
    _REGISTRADOR_INSTALADO = True


def _ejecutar_con_turno(pedido: dict) -> tuple:
    """Un pedido corre con un turno del tope unico (nunca dos suites a la vez)."""
    with con_turno():
        _instalar_registrador()
        _RECURSOS.antes, _RECURSOS.inicio = _uso_children(), time.monotonic()
        try:
            return _ejecutar(pedido)
        finally:
            _RECURSOS.antes = None


def avanzar(gestion: str) -> list:
    """Procesa la cola hasta vaciarla; devuelve [(id, estado)].

    Un solo drenador por gestion: si otro proceso ya drena, imprime quien lo
    hace y sale sin reclamar nada. Con el candado libre, drena igual que hoy.
    Punto de entrada del worker y de los tests: reclama por prioridad, corre
    (hasta `gate_concurrencia` a la vez) y al terminar deja la fila de siempre
    en gates.jsonl (la escribe el gate), marca el pedido y avisa al PM.
    """
    with _drenador(gestion) as dueno:
        if dueno is None:
            return []
        reclamar_huerfanos(gestion)
        hechos = []
        n = _concurrencia()
        while True:
            lote = []
            for _ in range(n):
                pedido = _reclamar(gestion)
                if pedido is None:
                    break
                lote.append(pedido)
            if not lote:
                return hechos
            if len(lote) == 1:
                resultados = [_ejecutar_con_turno(lote[0])]
            else:
                with concurrent.futures.ThreadPoolExecutor(max_workers=n) as pool:
                    resultados = list(pool.map(_ejecutar_con_turno, lote))
            for pedido, (estado, detalle) in zip(lote, resultados):
                extra = {"detalle": detalle} if detalle else None
                final = _terminar(gestion, pedido["id"], estado, extra)
                if pedido.get("root"):
                    _avisar(pedido["root"], pedido, estado, pedido.get("sha") or "")
                hechos.append((pedido["id"], (final or {}).get("estado", estado)))


def drenar(gestiones: list[str]) -> list:
    """Drena en este proceso la cola de cada gestion, una detras de otra.

    Sin worker propio: el drenaje corre en quien llama (el fondo), no lanza
    `gate_cola.py worker`. Un solo tope global: `avanzar` ya corre hasta
    `gate_concurrencia` suites a la vez por gestion; al drenar una gestion
    despues de otra, el proceso nunca tiene mas de `gate_concurrencia` suites
    en vuelo aunque haya varias gestiones. Best-effort: una gestion rota no
    tumba el drenaje de las demas.
    """
    hechos = []
    for gestion in gestiones:
        try:
            hechos.extend(avanzar(gestion))
        except Exception as exc:
            print(f"aviso: no se pudo drenar la cola de {gestion}: {exc}",
                  file=sys.stderr)
    return hechos


def _candado_worker(gestion: str) -> str:
    return os.path.join(_sesiones(gestion), DIR_WORKER)


def _dueno_worker(gestion: str) -> int:
    try:
        with open(os.path.join(_candado_worker(gestion), "pid"), encoding="utf-8") as f:
            return int(f.read().strip())
    except (OSError, ValueError):
        return 0


def _asegurar_best_effort(gestion: str) -> None:
    """`asegurar` sin lanzar nunca: el chokepoint no rompe a quien encola.

    `asegurar` ya es best-effort por contrato; este cinturón cubre que un
    cambio futuro lo rompa: encolar escribe la fila igual.
    Bajo `unittest` no asegura (candado anti-fuga M-111/M-112: ningún test
    levanta workers reales; cada test maneja la cola con dobles o `avanzar`
    en proceso). Ningún módulo de producción importa `unittest`, así que en
    producción el chokepoint sigue intacto.
    """
    if "unittest" in sys.modules:
        return
    try:
        asegurar(gestion)
    except Exception as exc:
        print(f"aviso: encolar no pudo asegurar el worker: {exc}",
              file=sys.stderr)


def asegurar(gestion: str) -> str:
    """Asegura el worker vivo para esta gestion (un solo dueno).

    Si el dueno del candado sigue vivo, no hace nada ("vivo"). Si no, dispara
    el worker detached ("arrancado": el hijo reclama el candado al arrancar;
    si pierde la carrera, sale en silencio). Best-effort: nunca lanza.
    """
    from pid_vivo import pid_vivo
    try:
        if _dueno_worker(gestion) and pid_vivo(_dueno_worker(gestion)):
            return "vivo"
        script = os.path.abspath(__file__)
        log = os.path.join(_sesiones(gestion), LOG_WORKER)
        with open(log, "a", encoding="utf-8") as salida:
            subprocess.Popen(
                [sys.executable, script, "worker", gestion],
                stdin=subprocess.DEVNULL, stdout=salida, stderr=subprocess.STDOUT,
                start_new_session=(os.name == "posix"),
                env=dict(os.environ, PYTHONUNBUFFERED="1"))
        return "arrancado"
    except Exception as exc:
        print(f"aviso: no se pudo asegurar el worker de gates de {gestion}: {exc}",
              file=sys.stderr)
        return "error"


def _anotar(gestion: str, suceso: str) -> None:
    """Una línea con pid + suceso en el log del worker (best-effort).

    El worker redirige su stderr al log al arrancar (`asegurar`), pero con
    buffering por bloques ese rastro se pierde si muere de golpe; esta
    escritura abre-escribe-cierra y no depende del buffer del proceso.
    Nunca lanza: es el último rastro, no una segunda falla.
    """
    try:
        log = os.path.join(_sesiones(gestion), LOG_WORKER)
        with open(log, "a", encoding="utf-8") as f:
            f.write(f"[gate-worker pid={os.getpid()}] {suceso}\n")
    except Exception:
        pass


def _salir_por_senial(gestion: str, signo: int) -> None:
    """Rastro ante una señal capturable (separada del instalador para
    probarla sin señales reales)."""
    try:
        nombre = signal.Signals(signo).name
    except (ValueError, AttributeError):
        nombre = str(signo)
    _anotar(gestion, f"muerto por señal {nombre}")


def _instalar_seniales(gestion: str) -> dict:
    """TERM/INT/HUP dejan causa en el log y salen (128+signo).

    Sin esto, SIGTERM mata en silencio y el log queda vacío. Devuelve lo
    instalado (para tests). Donde no existe la señal, se salta.
    """
    instaladas = {}

    def _manejar(signo, _marco):
        _salir_por_senial(gestion, signo)
        os._exit(128 + signo)

    for nombre in ("SIGTERM", "SIGINT", "SIGHUP"):
        numero = getattr(signal, nombre, None)
        if numero is None:
            continue
        try:
            signal.signal(numero, _manejar)
            instaladas[numero] = _manejar
        except (OSError, ValueError):
            continue
    return instaladas


def worker_main(gestion: str, intervalo: float = 5) -> None:
    """Bucle del worker: reclama el candado y procesa hasta que lo maten.

    Toda excepción que escape deja pid + causa en `gate-worker.log` antes de
    salir (`_anotar`); las señales capturables también (`_instalar_seniales`).
    """
    from pid_vivo import pid_vivo
    try:
        _instalar_seniales(gestion)
        candado = _candado_worker(gestion)
        try:
            os.mkdir(candado)
        except FileExistsError:
            pass
        try:
            with open(os.path.join(candado, "pid"), encoding="utf-8") as f:
                dueno = int(f.read().strip())
        except (OSError, ValueError):
            dueno = 0
        if dueno and dueno != os.getpid() and pid_vivo(dueno):
            return
        if dueno and dueno != os.getpid():
            try:
                os.remove(os.path.join(candado, "pid"))
            except OSError:
                pass
        try:
            with open(os.path.join(candado, "pid"), "w", encoding="utf-8") as f:
                f.write(str(os.getpid()))
        except OSError:
            _anotar(gestion, "sin candado: no se pudo escribir el pid")
            return
        _anotar(gestion, "arrancado")
        while True:
            try:
                avanzar(gestion)
            except Exception as exc:
                print(f"[gate-cola] avanzar fallo: {exc}", file=sys.stderr)
            time.sleep(intervalo)
    except Exception as exc:
        _anotar(gestion, f"muerto por excepción {type(exc).__name__}: {exc}")
        raise


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 2 or argv[0] not in ("worker", "avanzar"):
        print("uso: gate_cola.py worker|avanzar <gestion>", file=sys.stderr)
        return 2
    if argv[0] == "worker":
        worker_main(argv[1])
    else:
        for pid, estado in avanzar(argv[1]):
            print(f"{pid} {estado}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
