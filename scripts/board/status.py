#!/usr/bin/env python3
"""Un solo punto: el estado de una fila se deriva de recibos y de `origin/main`.

    status.py marcar <raíz> TICKET ESTADO [--nota "texto"]   # solo manuales
    status.py reactivar <raíz> TICKET --nota "por qué"       # deferred → derivado
    status.py alta <raíz> TICKET --titulo "..." --pm PM-x [--depende "..."]
    status.py depende <raíz> TICKET <deps>                   # A,B o — si no tiene
    status.py revisar <raíz>
    status.py migrar <raíz>

`alta` agrega la fila nueva (en `pending`) al STATUS de la épica del ticket;
`marcar`, `alta` y `sincronizar` comparten la misma relectura atómica y el
mismo `commitear`. `sincronizar` es el único escritor de los derivados: lo
llama el fondo en cada vuelta, sobre el mismo recorrido de `migrar`.

`pending`, `in progress`, `reported` y `closed` los decide `estado_derivado`
con los recibos y la vida que `dw.estado` deriva para los cinco lectores; el
fondo los escribe con `sincronizar`, y `check`/`lanzables` leen la celda.
A mano quedan `deferred`, `dropped` (con nota) y `returned`: caduca con pedido
posterior o entrega en main; `dw.revision` la deriva. También las notas de la celda.

Los lectores (lanzables, check, barrido, tablero) pasan por `inbox._filas_status`,
que sustituye la celda derivada por este resultado. `marcar` rechaza los derivados
con un mensaje que lo dice. Sin red: la ascendencia se mira en el ref local
`origin/main`, sin fetch.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths  # rutas del paquete movido
import argparse, fcntl, glob, json, os, re
import subprocess, sys, tarfile, tempfile
from contextlib import contextmanager
from contextvars import ContextVar

sys.path.insert(0, str(_paths.SCRIPTS))
import board.auto_close as _parseo  # noqa: E402 (parser puro, sin IO ni glob)
import board.pr_close as cierre_pr, board.closes_trailer as cierra_trailer  # noqa: E401,E402
import core.config as gmod  # noqa: E402
from worktree.delivery import retirar_no_finales  # noqa: E402 (retiro inyectado)

# LANZAR-DEPENDENCIAS (dueño 2026-11-21): la excepción citada en la fila:
# `[decisión-dueño] M-NNN` o `decisiones/<archivo>.md` (el lanzador la lee en Rust).
_EXCEPCION_RE = re.compile(r"\[decisi[oó]n-due[ñn]o\]\s*M-\d+|decisiones/[\w./-]+\.md",
                           re.IGNORECASE)
from core.records import FINAL, SIN_ENTREGA, vivo as _vivo  # noqa: E402 CORTE-CAPAS-BOARD: capa 0
from core.records import deriva_returned  # noqa: E402 CORTE-CAPAS-BOARD: derivación pura en capa 0
from messaging.store import now as _ahora  # noqa: E402 Updated: la misma hora (FMT) que los mensajes

cierre_auto = sys.modules[__name__]  # punto de parcheo histórico (`_filas`)

DERIVADOS = ("pending", "in progress", "reported", "closed")
MANUALES = ("deferred", "dropped", "returned")
CONOCIDOS = tuple(sorted(DERIVADOS + MANUALES, key=len, reverse=True))
CON_NOTA = {"dropped"}
MOTIVOS = {"closed": "entrega en origin/main",
           "reported": "PR registrada abierta en el recibo",
           "returned": "revisión devuelta del recibo vigente",
           "in progress": "pedido vivo o entrega sin integrar",
           "pending": "sin pedido vivo ni entrega en main"}
MAX_CELDA = 200
REINTENTOS_ALTA = 8
SHA_RE = re.compile(r"[0-9a-fA-F]{7,40}\Z")
DEP_ID_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")
PARTE_RE = re.compile(r"^##\s+Partes\b", re.IGNORECASE)
FECHA_MARCA_RE = re.compile(r"\breturned\s+(\d{4}-\d{2}-\d{2})(?!\d)")


TICKET_RE = _parseo.TICKET_RE
CELDA = _parseo.CELDA
_celdas = _parseo._celdas
ticket_de_pedido = _parseo.ticket_de_pedido
pm_de_pedido = _parseo.pm_de_pedido


def estado_de(celda: str) -> str | None:
    """El estado con que abre la celda (`closed (auto: …)` → `closed`), o None."""
    texto = celda.strip().strip("*").strip()
    for estado in CONOCIDOS:
        if re.match(re.escape(estado) + r"(?![\w-])", texto):
            return estado
    return None


def filas(gr: str, ticket: str | None = None, *, archivo: str = "STATUS.md"):
    """Único recorrido de `epic-*/<archivo>` → `(ruta, índice, celdas)`.
    ID exacto en la primera celda; el glob de STATUS vive solo aquí.
    """
    for ruta in sorted(glob.glob(os.path.join(gr, "epic-*", archivo))):
        try:
            with open(ruta, encoding="utf-8") as f:
                lineas = f.read().split("\n")
        except OSError:
            continue
        for i, linea in enumerate(lineas):
            cs = _celdas(linea)
            if cs and len(cs) >= 2 and (ticket is None or cs[0] == ticket
                                        or cs[0].startswith(ticket + " ")):
                cs += [""] * (4 - len(cs))  # tablas cortas: la celda de estado existe
                yield ruta, i, cs


def hay_status(gr: str) -> bool:
    return bool(glob.glob(os.path.join(gr, "epic-*", "STATUS.md")))


def _filas(gr: str, ticket: str) -> list[tuple[str, int, list[str]]]:
    return list(filas(gr, ticket))


def reportado(gr: str, ticket: str | None) -> bool:
    """¿Fila `reported` del ticket? Manda la celda; la subcadena, no."""
    if not ticket or ticket == "?":
        return False
    return any(estado_de(cs[3]) == "reported" or "reported" in cs[1:4]
               for archivo in ("STATUS.md", "STATUS-*.md")
               for _, _, cs in filas(gr, ticket, archivo=archivo))


def _fecha_iso(valor) -> str | None:
    """`AAAA-MM-DD` inicial del `ts` de un pedido, si lo hay."""
    if not isinstance(valor, str):
        return None
    m = re.match(r"(\d{4}-\d{2}-\d{2})(?!\d)", valor.strip())
    return m.group(1) if m else None


def _pedido_posterior(celda: str, ticket: str, lanzamientos: list[dict]) -> bool:
    """¿Se lanzó un pedido del ticket después del `returned AAAA-MM-DD` de la celda?

    La fecha del pedido es el `ts` de su registro de lanzamiento (el que el
    recibo referencia por id). Sin fecha comparable en la celda o en el pedido
    no hay evidencia por aquí: la entrega en main se mira aparte y gana igual.
    """
    fecha_marca = FECHA_MARCA_RE.search(celda)
    if not fecha_marca:
        return False
    for entry in lanzamientos:
        if entry.get("ticket") != ticket:
            continue
        fecha = _fecha_iso(entry.get("ts"))
        if fecha and fecha > fecha_marca.group(1):
            return True
    return False


def _root(gr: str) -> str:
    return os.path.join(gmod.raiz_gestion(gr), "inbox")


class _Ascendientes:
    """Ancestros de `origin/main` por repo, leídos una vez por evaluación.
    `None` (sin ref, git ausente o doble sin `rev-list`): `en_main` usa su veredicto de siempre."""

    def __init__(self):
        self._por_repo: dict[str, set[str] | None] = {}

    def conjunto(self, project: str) -> set[str] | None:
        if project not in self._por_repo:
            self._por_repo[project] = self._leer(project)
        return self._por_repo[project]

    @staticmethod
    def _leer(project: str) -> set[str] | None:
        try:
            ret = subprocess.run(["git", "-C", project, "rev-list", refmain.REMOTO],
                                 capture_output=True, text=True, timeout=30)
        except Exception:
            return None
        if ret.returncode != 0 or not hasattr(ret, "stdout"):
            return None
        return {linea.strip().lower() for linea in (ret.stdout or "").splitlines()
                if SHA_RE.fullmatch(linea.strip())}


_ASCENDIENTES = ContextVar("status_ascendientes", default=None)
con_forja = cierre_pr.con_forja  # el adapter inyecta el puerto sin nombrarlo aquí


@contextmanager
def con_ascendientes():
    """Una lectura de `origin/main` por repo; si ya hay ámbito activo se reutiliza."""
    if _ASCENDIENTES.get() is not None:
        yield
        return
    token = _ASCENDIENTES.set(_Ascendientes())
    try:
        yield
    finally:
        _ASCENDIENTES.reset(token)


def _en_main_merge_base(sha: str, project: str) -> bool:
    """Veredicto de un solo SHA con `merge-base` (camino aislado y reserva)."""
    try:
        ret = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor",
                              sha, refmain.REMOTO], capture_output=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return False
    return ret.returncode == 0


def _en_main_conjunto(sha: str, project: str, ascendientes: _Ascendientes) -> bool:
    """Pertenenencia al conjunto ya leído; resuelve abreviados por prefijo."""
    conjunto = ascendientes.conjunto(project)
    if conjunto is None:
        return _en_main_merge_base(sha, project)
    if len(sha) < 40:  # SHA abreviado: el mismo prefijo, sin ambigüedad
        return sum(1 for c in conjunto if c.startswith(sha.lower())) == 1
    return sha.lower() in conjunto


def _sha_en_main(sha, project: str) -> bool:
    if not isinstance(sha, str) or not SHA_RE.fullmatch(sha):
        return False
    ascendientes = _ASCENDIENTES.get()
    if ascendientes is not None:
        return _en_main_conjunto(sha, project, ascendientes)
    return _en_main_merge_base(sha, project)


def _fusion_sin_aporte(sha, project: str) -> bool:
    """La entrega fusionada con `origin/main` deja el tree de main: ya no aporta nada."""
    if not isinstance(sha, str) or not SHA_RE.fullmatch(sha):
        return False
    try:
        fusion = subprocess.run(["git", "-C", project, "merge-tree", "--write-tree", refmain.REMOTO, sha],
                                capture_output=True, text=True, timeout=30)
        if fusion.returncode != 0:
            return False
        main = subprocess.run(["git", "-C", project, "rev-parse", refmain.ARBOL],
                              capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return False
    arbol = fusion.stdout.split("\n", 1)[0].strip()
    return main.returncode == 0 and bool(arbol) and arbol == main.stdout.strip()


def en_main(datos: dict) -> bool:
    """¿El recibo ya está en `origin/main` local? Sin fetch. Único predicado.

    RECIBO-CERRADO-DERIVA: cierre verificado, `commit`/`integrado` ancestro de main,
    o fusión que deja el tree de main (entrega vacía). Con `con_ascendientes`
    reusa el conjunto ya leído.
    """
    from core.records import FINAL, SIN_ENTREGA  # CORTE-CAPAS-BOARD: capa 0
    if datos.get("status") in FINAL - SIN_ENTREGA:
        return True
    project = datos.get("project")
    # Los dobles de los tests unitarios apuntan a rutas sin git: ni subprocess
    # ni red. Si no hay repo, la entrega no está en main (fail-closed).
    if not project or not os.path.exists(os.path.join(project, ".git")):
        return False
    return (_sha_en_main(datos.get("commit"), project)
            or _sha_en_main(datos.get("integrado"), project)
            or _fusion_sin_aporte(datos.get("commit"), project))


_indice_recibos = ContextVar("status_indice_recibos", default=None)


@contextmanager
def con_indice_recibos(indice):
    """Comparte el índice de una evaluación con `inbox._filas_status` (por tarea y raíz)."""
    with con_ascendientes():
        token = _indice_recibos.set(indice)
        try:
            yield
        finally:
            _indice_recibos.reset(token)


def _indice_para(root: str, indice=None):
    if indice is None:
        indice = _indice_recibos.get()
    if indice is not None and os.path.realpath(indice.root) == os.path.realpath(root):
        return indice
    return None


def recibos(ticket: str, root: str, indice=None) -> list[tuple[str, dict, dict]]:
    """(id, recibo, registro de lanzamiento) vigentes del ticket, por pedido."""
    from worktree.state import IndiceRecibos  # perezoso: dw.nucleo no importa status

    return (_indice_para(root, indice) or IndiceRecibos(root)).entregas_de(ticket)


def partes(gr: str, ticket: str) -> list[tuple[str, list[str]]]:
    """Partes de `## Partes`: `(nombre, dependencias)`. Viñetas o filas de tabla;
    solo IDs con guion cuentan (no las decisiones `M-NNN`/`D-NN` citadas en prosa)."""
    rutas = sorted(glob.glob(os.path.join(gmod.raiz_gestion(gr), "epic-*",
                                          "tickets", ticket + ".md")))
    if not rutas:
        return []
    try:
        with open(rutas[0], encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return []
    dentro, salida = False, []
    for linea in lineas:
        if PARTE_RE.match(linea):
            dentro = True
            continue
        if dentro and re.match(r"^##\s+", linea):
            break
        if not dentro:
            continue
        viñeta = re.match(r"\s*[-*]\s+([A-Za-z0-9][\w.-]*)\b(.*)", linea)
        if viñeta:
            nombre, resto = viñeta.group(1), viñeta.group(2)
        else:
            celdas = _celdas(linea)
            if celdas and len(celdas) >= 2 and re.fullmatch(r"[A-Za-z0-9][\w.-]*", celdas[0]):
                nombre, resto = celdas[0], " ".join(celdas[1:])
            else:
                continue
        salida.append((nombre, sorted(set(DEP_ID_RE.findall(resto)))))
    return salida


def _filas_derivadas(gr: str, ticket: str) -> list[tuple[str, int, list[str]]]:
    """Filas del ticket, vivas o ya archivadas (PODA-LANZAR mueve las `closed`).

    STATUS-archivo es historia, no deja de existir para quien deriva: sin este
    respaldo, una fila recién archivada cambiaría de `closed` a `pending` aunque
    sus recibos sigan intactos. La fila viva gana si el ticket está en ambos.
    """
    vivas = _filas(gr, ticket)
    return vivas or list(filas(gr, ticket, archivo="STATUS-archivo.md"))




def estado_derivado(ticket: str, gr: str, root: str | None = None, indice=None,
                    celda: str | None = None, lector=None) -> str:
    """Único cálculo del estado, desde recibos y `origin/main`: in progress si
    pedido vivo o entrega sin integrar sin PR; reported si PR abierta; closed si
    última parte en main; pending si nada. `deferred`/`dropped` finales a mano;
    `returned` caduca/deriva igual que cualquier fila; `dw.revision` la deriva del recibo.
    """
    from core.records import estado_pedido  # CORTE-CAPAS-BOARD: capa 0
    import messaging.mailbox as inbox  # perezoso: inbox importa status vía _filas_status

    if celda is None:  # llamada aislada: no hay lector que traiga la celda
        filas = _filas_derivadas(gmod.raiz_gestion(gr), ticket)
        celda = filas[0][2][3] if filas else ""
    escrito = estado_de(celda)
    if escrito in ("deferred", "dropped"):
        return escrito
    root = root or _root(gr)
    idx = _indice_para(root, indice)
    # `recibos` ya devuelve solo entregas: `[-1]` y `len()` valen por construcción.
    entregas = recibos(ticket, root, idx)
    lanzamientos = idx.lanzamientos if idx is not None else inbox.launch_records(root)
    if escrito == "returned":
        # Un merge en main gana aunque no haya fecha comparable.
        if (not any(en_main(datos) for _, datos, _ in entregas)
                and not _pedido_posterior(celda, ticket, lanzamientos)):
            return "returned"
    vivos = []
    ids = {pid for pid, _, _ in entregas}
    for entry in lanzamientos:
        if entry.get("ticket") != ticket or entry.get("id") in ids:
            continue
        if _vivo(estado_pedido(entry, root, lector=lector)):
            vivos.append(entry)
    if vivos:
        return "in progress"
    if entregas:
        vigente = entregas[-1][1]
        puesto = en_main(vigente)
        if deriva_returned(vigente, puesto):
            return "returned"
        if not puesto and (cierra_trailer.cerrado(ticket, gr, lector if lector is not None
                                                  else _ASCENDIENTES.get())
                           or cierre_pr.cerrado(ticket, gr, _ASCENDIENTES.get(), lector=lector)):
            return "closed"  # a squash merge never puts the delivered sha in main
        if not puesto and "pr" not in vigente:
            return "in progress"
        if not puesto and "pr" in vigente:
            return "reported"
        declaradas = partes(gr, ticket)
        if puesto and len(entregas) >= (len(declaradas) or 1):
            return "closed"
    if cierra_trailer.cerrado(ticket, gr, lector if lector is not None else _ASCENDIENTES.get()):
        return "closed"
    if cierre_pr.cerrado(ticket, gr, _ASCENDIENTES.get(), lector=lector):
        return "closed"
    # Gracia de migración: sin ningún recibo ni pedido vivo, un `closed` o
    # `reported` escrito no se deshace (sus recibos pudieron archivarse).
    # `in progress`/`pending` sí se recalculan: no retienen archivos muertos.
    if not entregas and not vivos and escrito in ("closed", "reported"):
        return escrito
    return "pending"


def _escribir_atomico(ruta: str, antes: str, lineas: list[str]) -> str:
    """Relee bajo candado del directorio: `cambio` si otro movió el STATUS.

    El directorio es un inode estable (el STATUS se reemplaza), así que el
    candado cubre la relectura y el `os.replace` también entre procesos. El
    temporal es único por llamada: dos hilos no se pisan su archivo temporal.
    """
    directorio = os.path.dirname(os.path.abspath(ruta))
    try:
        fd_candado = os.open(directorio, os.O_RDONLY)
        try:
            fcntl.flock(fd_candado, fcntl.LOCK_EX)
            try:
                with open(ruta, encoding="utf-8") as f:
                    if f.read() != antes:
                        return "cambio"
                fd, tmp = tempfile.mkstemp(prefix=".tmp-status-", dir=directorio)
                try:
                    with os.fdopen(fd, "w", encoding="utf-8") as salida:
                        salida.write("\n".join(lineas))
                    os.chmod(tmp, os.stat(ruta).st_mode & 0o777)
                    os.replace(tmp, ruta)
                except OSError:
                    try:
                        os.unlink(tmp)
                    except OSError:
                        pass
                    raise
            finally:
                fcntl.flock(fd_candado, fcntl.LOCK_UN)
        finally:
            os.close(fd_candado)
    except OSError:
        return "error"
    return "ok"


def archivar_filas(ruta: str, lineas: list[str]) -> str:
    """Reemplaza un STATUS por el mismo candado de `marcar`/`alta` (PODA-LANZAR).

    `archivar.statuses` elige qué filas salen; el write lo hace aquí, bajo el
    flock del directorio y con relectura atómica. Nunca se reescribe a mano.
    """
    try:
        with open(ruta, encoding="utf-8") as f:
            antes = f.read()
    except OSError:
        return "error"
    return _escribir_atomico(ruta, antes, lineas)


def _escribir_celdas(ruta: str, por_ticket: dict[str, tuple[str, str]]) -> str:
    """Escribe estado y Updated de varias filas de un STATUS, con relectura atómica.

    Un solo `antes` y un solo `os.replace` por archivo: las filas ajenas se
    copian sin tocar y cualquier cambio concurrente se detecta en el candado.
    """
    try:
        with open(ruta, encoding="utf-8") as f:
            antes = f.read()
    except OSError:
        return "error"
    lineas = antes.split("\n")
    indices: dict[str, int] = {}
    for i, linea in enumerate(lineas):
        celdas = _celdas(linea)
        if not celdas or len(celdas) < 4:
            continue
        for ticket in por_ticket:
            if celdas[0] == ticket or celdas[0].startswith(ticket + " "):
                if ticket in indices:
                    return "cambio"  # apareció un duplicado
                indices[ticket] = i
    if len(indices) != len(por_ticket):
        return "cambio"
    for ticket, (texto, actualizado) in por_ticket.items():
        i = indices[ticket]
        celdas = _celdas(lineas[i])
        celdas[3] = texto
        if len(celdas) > 6:  # STATUS-NO-PISA: sin columna Updated no se toca otra celda
            celdas[6] = actualizado
        lineas[i] = "| " + " | ".join(celdas) + " |"
    return _escribir_atomico(ruta, antes, lineas)


def _escribir_celda(ruta: str, ticket: str, texto: str, actualizado: str) -> str:
    """Escribe la celda de estado (y Updated) de UNA fila, con relectura atómica."""
    return _escribir_celdas(ruta, {ticket: (texto, actualizado)})


def _texto_auto(derivado: str, motivo: str, hoy: str, anterior: str) -> str:
    """Celda derivada: `<estado> (auto: <motivo>) <fecha>`, con citas intactas."""
    texto = f"{derivado} (auto: {motivo}) {hoy}"
    vistas = {m.group(0) for m in _EXCEPCION_RE.finditer(texto)}
    for cita in (m.group(0) for m in _EXCEPCION_RE.finditer(anterior)):
        if cita not in vistas:
            vistas.add(cita)
            texto += f" {cita}"
    if len(texto) > MAX_CELDA:
        raise ValueError(f"la celda de estado quedaría en {len(texto)} caracteres"
                         f" (máximo {MAX_CELDA}); la historia va al reporte del ticket")
    return texto.replace("|", "\\|")


def _escribir_decision(raiz: str, ticket: str, estado: str, nota: str | None, hoy: str | None, verbo: str) -> str:
    """Único camino de escritura de una decisión a mano: fila, celda y commit."""
    gr = gmod.raiz_gestion(raiz)
    filas = _filas(gr, ticket)
    if not filas: raise ValueError(f"{ticket}: sin fila en los epic-*/STATUS.md")
    if len(filas) > 1: raise ValueError(f"{ticket}: fila duplicada en {', '.join(r for r, _, _ in filas)}")
    ruta, _, celdas = filas[0]
    actual = estado_de(celdas[3])
    if actual is None: raise ValueError(f"{ticket}: la fila dice «{celdas[3]}», fuera del flujo; corrígela a mano a uno de: {', '.join(CONOCIDOS)}")
    if actual == "dropped": raise ValueError(f"{ticket}: dropped es final (los derivados se recalculan, no se escriben)")
    if verbo == "reactivar" and actual != "deferred": raise ValueError(f"{ticket}: reactivar solo sale de deferred (la fila está en «{actual}»)")
    actualizado, hoy, base = hoy or _ahora(), hoy or _ahora()[:10], " ".join((nota or "").split())
    vistas = {m.group(0) for m in _EXCEPCION_RE.finditer(f"{estado} {hoy} {base}")}
    for cita in (m.group(0) for m in _EXCEPCION_RE.finditer(celdas[3])):
        if cita not in vistas: vistas.add(cita); base = f"{base} {cita}".strip()
    texto = f"{estado} {hoy}" + (f" ({base})" if base else "")
    if len(texto) > MAX_CELDA: raise ValueError(f"{ticket}: la celda State quedaría en {len(texto)} caracteres (máximo {MAX_CELDA}); la historia va al reporte del ticket, no a la celda")
    if _escribir_celda(ruta, ticket, texto.replace("|", "\\|"), actualizado) != "ok": raise ValueError(f"{ticket}: no se escribió; otro proceso movió {ruta}, reintenta")
    gmod.commitear(gr, [os.path.relpath(os.path.abspath(ruta), gr)], f"gestion: status.py {verbo} {ticket} {estado}")
    return f"{ticket}: {actual} → {estado} en {ruta}"

def marcar(raiz: str, ticket: str, nuevo: str, nota: str | None = None, hoy: str | None = None) -> str:
    """Escribe SOLO una decisión a mano; `dropped`/`deferred` retiran los pedidos del ticket."""
    if nuevo in DERIVADOS: raise ValueError(f"{ticket}: {nuevo} se deriva de los recibos y de main; no se escribe a mano")
    if nuevo not in MANUALES: raise ValueError(f"«{nuevo}» no es un estado a mano; usa uno de: {', '.join(MANUALES)} ({', '.join(DERIVADOS)} se derivan)")
    if nuevo in CON_NOTA and not (nota or "").strip(): raise ValueError(f"{ticket}: {nuevo} exige --nota con el porqué")
    resultado = _escribir_decision(raiz, ticket, nuevo, nota, hoy, "marcar")
    if nuevo in ("dropped", "deferred") and os.path.exists(os.path.join(_paths.queue_dir(_root(raiz)), "log")):
        resultado += retirar_no_finales(_root(raiz), ticket, nota or nuevo).get("aviso", "")
    return resultado

def reactivar(raiz: str, ticket: str, nota: str | None = None, hoy: str | None = None) -> str:
    """Vuelve al flujo derivado una fila `deferred`, por el camino de `marcar`."""
    if not (nota or "").strip(): raise ValueError(f"{ticket}: reactivar exige --nota con el porqué")
    derivado, base = estado_derivado(ticket, raiz, celda="pending"), " ".join(nota.split())
    return _escribir_decision(raiz, ticket, derivado, f"reactivado: {base}", hoy, "reactivar")

def _deps_de_argumento(ticket: str, deps: str) -> list[str]:
    """IDs de `A,B,C` (o `—`/vacío = ninguna), en orden y sin repetidos."""
    if not deps or not deps.strip() or deps.strip() in ("—", "-"): return []
    ids: list[str] = []
    for parte in re.split(r"[,;]", deps):
        tok = parte.strip()
        if tok and not DEP_ID_RE.fullmatch(tok):
            raise ValueError(f"{ticket}: «{tok}» no es un ID de ticket válido")
        if tok and tok not in ids: ids.append(tok)
    return ids


def _escribir_depende(ruta: str, ticket: str, valor: str) -> str:
    """Reemplaza solo la celda 2: mismo flock y escritor que `marcar`."""
    return _escribir_columna(ruta, ticket, 2, valor)


def _escribir_columna(ruta: str, ticket: str, n: int, valor: str) -> str:
    """Reemplaza solo la celda `n` (0 = Ticket) de la fila del ticket."""
    try:
        with open(ruta, encoding="utf-8") as f: antes = f.read()
    except OSError: return "error"
    lineas = antes.split("\n")
    idx = [i for i, ln in enumerate(lineas)
           if (c := _celdas(ln)) and len(c) >= 4
           and (c[0] == ticket or c[0].startswith(ticket + " "))]
    if len(idx) != 1: return "cambio"
    tubos = [m.start() for m in CELDA.finditer(lineas[idx[0]])]
    if len(tubos) < n + 2: return "cambio"
    ini, fin = tubos[n] + 1, tubos[n + 1]
    vieja = lineas[idx[0]][ini:fin]
    izq, der = vieja[:len(vieja) - len(vieja.lstrip())], vieja[len(vieja.rstrip()):]
    fila = lineas[idx[0]]
    lineas[idx[0]] = fila[:ini] + izq + valor + der + fila[fin:]
    return _escribir_atomico(ruta, antes, lineas)


def reasignar(raiz: str, ticket: str, pm: str) -> str:
    """Cambia el PM dueño (celda Lane): la decisión es del PO. La Lane decide a qué
    PM se le ofrece el ticket para lanzar (`launchable._pm_de_lane`)."""
    pm = (pm or "").strip()
    if not re.fullmatch(r"PM-[A-Za-z0-9-]+", pm):
        raise ValueError(f"{ticket}: PM inválido {pm!r} (se espera PM-<nombre>)")
    gr = gmod.raiz_gestion(raiz)
    filas = _filas(gr, ticket)
    if not filas: raise ValueError(f"{ticket}: sin fila en los epic-*/STATUS.md")
    if len(filas) > 1: raise ValueError(f"{ticket}: fila duplicada en {', '.join(r for r, _, _ in filas)}")
    ruta, _, celdas = filas[0]
    if _escribir_columna(ruta, ticket, 1, pm) != "ok":
        raise ValueError(f"{ticket}: no se escribió; otro proceso movió {ruta}, reintenta")
    gmod.commitear(gr, [os.path.relpath(os.path.abspath(ruta), gr)],
                   f"gestion: status.py reasignar {ticket}")
    return f"{ticket}: Lane «{celdas[1]}» → «{pm}» en {ruta}"


def depende(raiz: str, ticket: str, deps: str) -> str:
    """Reemplaza la celda «Depende»; mismo camino atómico y commit que `marcar`."""
    gr = gmod.raiz_gestion(raiz)
    filas = _filas(gr, ticket)
    if not filas: raise ValueError(f"{ticket}: sin fila en los epic-*/STATUS.md")
    if len(filas) > 1: raise ValueError(f"{ticket}: fila duplicada en {', '.join(r for r, _, _ in filas)}")
    ruta, _, celdas = filas[0]
    ids = _deps_de_argumento(ticket, deps)
    if ticket in ids: raise ValueError(f"{ticket}: ciclo directo: no puede depender de sí mismo")
    for dep in ids:
        if not _filas_derivadas(gr, dep): raise ValueError(f"{ticket}: dependencia inexistente {dep}")
    valor = ",".join(ids) if ids else "—"
    if _escribir_depende(ruta, ticket, valor) != "ok":
        raise ValueError(f"{ticket}: no se escribió; otro proceso movió {ruta}, reintenta")
    gmod.commitear(gr, [os.path.relpath(os.path.abspath(ruta), gr)],
                   f"gestion: status.py depende {ticket}")
    return f"{ticket}: Depende «{celdas[2]}» → «{valor}» en {ruta}"


CABECERA_TABLERO = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")


def _crear_tablero(ruta: str) -> None:
    """Épica nueva (tiene `tickets/`, no `STATUS.md`): crea el tablero solo con su
    cabecera. Creación exclusiva: si otro proceso lo creó, se usa el suyo."""
    epica = os.path.basename(os.path.dirname(ruta))
    try:
        with open(ruta, "x", encoding="utf-8") as f:
            f.write(f"# STATUS · {epica}\n\n{CABECERA_TABLERO}")
    except FileExistsError:
        pass


def _primer_archivo(linea: str) -> str | None:
    """Primera ruta con backticks de una entrada de `## Files` (puerto de `ticket.rs`).

    Solo viñetas `- `/`* ` que abren con backtick o continuaciones indentadas;
    la prosa a columna 0 queda ignorada: aflojar esto es fail-dangerous.
    """
    rec = linea.lstrip()
    if rec.startswith("- ") or rec.startswith("* "):
        resto, es_item = rec[2:].lstrip(), True
    else:
        resto, es_item = rec, False
    if not resto.startswith("`"):
        return None
    if not es_item and len(linea) == len(rec):
        return None  # prosa a columna 0, no entrada
    dentro = resto[1:]
    fin = dentro.find("`")
    if fin < 0:
        return None
    return dentro[:fin].strip() or None


def _error_files_alta(texto: str) -> str | None:
    """Rechazo fail-fast de `alta` (puerto de `Ticket::exigir_archivos`).

    La sección exacta `## Files` debe aportar ≥1 ruta con backticks; None si
    pasa. Misma regla de sección que el parser (`## ` + título): no afloja.
    """
    archivos, en_files = [], False
    files_linea, parecida = None, None
    for i, linea in enumerate(texto.splitlines(), 1):
        rec = linea.strip()
        if rec.startswith("## "):
            titulo = rec[3:].strip()
            en_files = titulo.lower() == "files"
            if en_files and files_linea is None:
                files_linea = i
            elif parecida is None and "files" in titulo.lower():
                parecida = (i, titulo)
            continue
        if parecida is None and rec.startswith("##"):
            titulo = rec.lstrip("#").strip()
            if titulo and titulo.lower() != "files" and "files" in titulo.lower():
                parecida = (i, titulo)
        if en_files:
            ruta = _primer_archivo(linea)
            if ruta:
                archivos.append(ruta)
    if archivos:
        return None
    ejemplo = "- `crates/ejemplo/src/archivo.rs`"
    if files_linea is not None:
        return (f"línea {files_linea}: la sección `## Files` no trae rutas entre backticks; "
                f"agrega al menos una entrada como `{ejemplo}` "
                f"(si tus rutas están bajo otro título, renombra esa sección a `## Files`)")
    if parecida is not None:
        n, titulo = parecida
        return (f"línea {n}: la sección se titula `## {titulo}` en vez de `## Files` "
                f"y sus rutas no cuentan; renómbrala a `## Files` "
                f"y declara cada ruta entre backticks, p. ej. `{ejemplo}`")
    return ("el ticket no trae sección `## Files`; agrégala en una línea propia "
            f"con al menos una ruta entre backticks, p. ej. `{ejemplo}`")


def alta(raiz: str, ticket: str, titulo: str, pm: str, depende: str = "—",
         hoy: str | None = None) -> str:
    """Alta `pending` del ticket en su STATUS: único, sin fila y camino atómico."""
    if not TICKET_RE.fullmatch(ticket):
        raise ValueError(f"{ticket}: ID de ticket inválido")
    if CELDA.search(titulo):
        raise ValueError(f"{ticket}: el título tiene un | sin escapar; escríbelo como \\|")
    if not (pm or "").strip():
        raise ValueError(f"{ticket}: falta --pm")
    gr = gmod.raiz_gestion(raiz)
    rutas = sorted(glob.glob(os.path.join(gr, "epic-*", "tickets", ticket + ".md")))
    if not rutas:
        raise ValueError(f"{ticket}: sin archivo epic-*/tickets/{ticket}.md")
    if len(rutas) > 1:
        raise ValueError(f"{ticket}: ticket duplicado en {', '.join(rutas)}")
    ruta = os.path.join(os.path.dirname(os.path.dirname(rutas[0])), "STATUS.md")
    import board.focus as focus, core.roles as roles  # perezoso: focus importa status de forma opcional
    if errores := focus.errores_cabecera(focus.read(rutas[0]) or ""):
        raise ValueError(f"{ticket}: cabecera de clase inválida ({'; '.join(errores)}). "
                         f"Escribe en líneas propias tras el título:\n\n# {titulo}\n\n"
                         f"clase: bug\nclase-validada: {roles.buzones_del_rol()[0]}\n")
    texto = focus.read(rutas[0])
    if texto is None:
        raise ValueError(f"{ticket}: no se pudo leer {rutas[0]}")
    if error := _error_files_alta(texto):
        raise ValueError(f"{ticket}: {error}")
    actualizado, hoy = hoy or _ahora(), hoy or _ahora()[:10]
    fila = (f"| {ticket} {titulo} | {pm.strip()} | {depende or '—'} | pending {hoy} "
            f"| — | {os.path.relpath(rutas[0], gr)} | {actualizado} |")
    _crear_tablero(ruta)
    for _ in range(REINTENTOS_ALTA):
        try:
            with open(ruta, encoding="utf-8") as f:
                antes = f.read()
        except OSError:
            raise ValueError(f"{ticket}: no se pudo leer {ruta}") from None
        if _filas(gr, ticket):
            raise ValueError(f"{ticket}: ya tiene fila en un STATUS de {gr}")
        lineas = antes.split("\n")
        if lineas and lineas[-1] == "":
            lineas.insert(len(lineas) - 1, fila)
        else:
            lineas.append(fila)
        escrito = _escribir_atomico(ruta, antes, lineas)
        if escrito == "ok":
            gmod.commitear(gr, [os.path.relpath(os.path.abspath(ruta), gr)],
                           f"gestion: status.py alta {ticket}")
            return f"{ticket}: alta en {ruta} (pending {hoy})"
        if escrito == "error":
            raise ValueError(f"{ticket}: no se pudo reemplazar {ruta}")
    raise ValueError(f"{ticket}: no se escribió; otro proceso movió {ruta}, reintenta")


def revisar(gestion_raiz: str) -> list[str]:
    """Filas de los epic-*/STATUS.md con estado no reconocido (TABLERO-EN-CODIGO)."""
    gr = gmod.raiz_gestion(gestion_raiz)
    flags: list[str] = []
    for ruta, i, celdas in filas(gr):
        if celdas[0] in ("Ticket", "") or all(re.fullmatch(r"-+", c.strip()) for c in celdas):
            continue
        if estado_de(celdas[3]) is None:
            flags.append(f"{ruta}:{i + 1}: {celdas[0][:40].strip()}: la fila dice"
                         f" «{celdas[3].strip()[:80]}», fuera del flujo"
                         f" (usa uno de: {', '.join(CONOCIDOS)})")
    return flags


def _diferencias(gr: str, root: str) -> list[tuple[str, str, list[str], str, str]]:
    """`(ruta, ticket, celdas, derivado, motivo)` de cada fila desfasada.

    Un solo recorrido de los STATUS: lo comparten `migrar` (solo lectura) y
    `sincronizar` (escritura). Respeta los estados a mano.
    """
    from worktree.state import IndiceRecibos  # perezoso: dw.nucleo no importa status

    with con_ascendientes():
        indice = IndiceRecibos(root)
        diff = []
        ruta_actual, columna_estado = None, False
        for ruta, _, celdas in filas(gr):
            if ruta != ruta_actual:  # STATUS-NO-PISA: la cabecera se mira por archivo
                ruta_actual, columna_estado = ruta, False
            if celdas[0].strip().lower() == "ticket":
                columna_estado = celdas[3].strip().lower() in ("state", "estado")
                continue
            if not columna_estado or not celdas[0] or all(re.fullmatch(r"-+", c.strip()) for c in celdas):
                continue
            ticket = celdas[0].split(" ", 1)[0]
            escrito = estado_de(celdas[3])  # returned caducado incluido: decide estado_derivado
            derivado = estado_derivado(ticket, gr, root, indice, celda=celdas[3])
            if derivado == escrito:
                continue
            motivo = MOTIVOS[derivado]
            if derivado == "closed":
                motivo = cierre_pr.razon(ticket, gr, _ASCENDIENTES.get()) or motivo
            diff.append((ruta, ticket, celdas, derivado, motivo))
        return diff


def migrar(gr: str, root: str | None = None) -> list[str]:
    """Filas cuyo estado derivado difiere del escrito, con el motivo del cambio.

    Respeta `deferred`/`dropped`/`returned`. Solo informa: mide sin tocar la
    gestión, para que el dev reporte el alcance real de la migración.
    """
    gr = gmod.raiz_gestion(gr)
    root = root or _root(gr)
    return [f"{os.path.basename(os.path.dirname(ruta))}/{ticket}:"
            f" {estado_de(celdas[3]) or '?'} → {derivado}: {motivo}"
            for ruta, ticket, celdas, derivado, motivo in _diferencias(gr, root)]


def sincronizar(gr: str, hoy: str | None = None) -> list[str]:
    """Escribe donde `migrar` ve diferencia: mismo camino atómico y commit que
    `marcar`/`alta`, solo estado y Updated de las filas afectadas, un commit por
    vuelta si cambió algo. Cambio concurrente en otra fila: se reintenta desde
    cero. Devuelve las líneas en formato `migrar`.
    """
    gr = gmod.raiz_gestion(gr)
    actualizado, hoy = hoy or _ahora(), hoy or _ahora()[:10]
    root = _root(gr)
    escritos: list[str] = []
    informes: list[str] = []
    for _ in range(REINTENTOS_ALTA):
        planes: dict[str, dict[str, tuple[str, str]]] = {}
        lineas: list[str] = []
        for ruta, ticket, celdas, derivado, motivo in _diferencias(gr, root):
            texto = _texto_auto(derivado, motivo, hoy, celdas[3])
            planes.setdefault(ruta, {})[ticket] = (texto, actualizado)
            lineas.append(f"{os.path.basename(os.path.dirname(ruta))}/{ticket}:"
                          f" {estado_de(celdas[3]) or '?'} → {derivado}: {motivo}")
        if not planes:
            break
        cambio = False
        for ruta, por_ticket in sorted(planes.items()):
            resultado = _escribir_celdas(ruta, por_ticket)
            if resultado == "cambio":
                cambio = True
                break
            if resultado == "error":
                raise ValueError(f"sincronizar: no se pudo escribir {ruta}")
            rel = os.path.relpath(os.path.abspath(ruta), gr)
            if rel not in escritos:
                escritos.append(rel)
        if not cambio:
            informes.extend(lineas)
            break
    else:
        raise ValueError("sincronizar: otro proceso movió el STATUS, reintenta")
    if escritos:
        gmod.commitear(gr, escritos, "gestion: status.py sincronizar")
    return informes


# ESTADO-SIN-RETROCESO: el freno vive en `registrar-pr`. Deriva los estados dos
# veces sobre la MISMA foto de la gestión (recibos y STATUS intactos): una con
# el código de `origin/main`, otra con el del head. Un ticket que era `closed`
# con main y deja de serlo con el head es un retroceso.


def _gestion_de_root(root: str) -> tuple[str, str]:
    """`(gr, inbox)` desde la raíz que trae el pedido (inbox o gestión)."""
    base = os.path.abspath(root)
    if os.path.basename(base) == "inbox":
        return os.path.dirname(base), base
    return base, os.path.join(base, "inbox")


def _tickets_sin_pedido_vivo(gr: str, root: str) -> list[str]:
    """Tickets de los STATUS sin pedido vivo en la foto: un pedido que cambia
    entre las dos derivaciones no debe dar un falso rojo."""
    import messaging.mailbox as inbox
    from core.records import estado_pedido, vivo_para

    vivos = set()
    for entry in inbox.launch_records(root):
        try:
            vivo = vivo_para(estado_pedido(entry, root), cupo=False)
        except Exception:
            vivo = True  # duda: se excluye del paralelo, nunca falso rojo
        if vivo:
            vivos.add(entry.get("ticket"))
    tickets = set()
    for _, _, celdas in filas(gr):
        if celdas[0] in ("Ticket", "") or all(re.fullmatch(r"-+", c.strip()) for c in celdas):
            continue
        ticket = celdas[0].split(" ", 1)[0]
        if ticket in vivos or estado_de(celdas[3]) in MANUALES:
            continue
        tickets.add(ticket)
    return sorted(tickets)


def _codigo_ref(project: str, ref: str, destino: str) -> str:
    """Árbol COMPLETO: `lanzar.propio()` ancla la config en `__file__`."""
    with tempfile.NamedTemporaryFile(suffix=".tar") as tar:
        subprocess.run(["git", "-C", project, "archive", "--format=tar",
                        ref], stdout=tar, check=True, timeout=60)
        tar.seek(0)
        with tarfile.open(fileobj=tar) as tf:
            try:
                tf.extractall(destino, filter="data")
            except TypeError:  # <3.12: sin filtro, se valida a mano
                if any(m.name.startswith(("/", "..")) or m.issym() or m.islnk()
                       for m in tf.getmembers()):
                    raise ValueError("archive inseguro")
                tf.extractall(destino)
    return os.path.join(destino, "scripts")


def _tiene_comando(codigo: str) -> bool:
    """¿Ese código trae el modo `sin-retroceso`? (primera vez: no lo trae)."""
    try:
        with open(os.path.join(codigo, "board", "status.py"), encoding="utf-8") as f:
            fuente = f.read()
    except OSError:
        return False
    return ("def sin_retroceso(" in fuente
            and 'add_parser("sin-retroceso"' in fuente)


_HIJO_DERIVAR = (
    "import json, sys\nfrom board import status\n"
    "tickets = json.load(sys.stdin)\n"
    "print(json.dumps({t: status.estado_derivado(t, sys.argv[1], sys.argv[2])"
    " for t in tickets}))\n"
)


def _derivar_en(codigo: str, gr: str, root: str, tickets: list[str]) -> dict[str, str]:
    """Deriva los estados con el código materializado en `codigo`."""
    from core import rust_puente as _puente
    from pathlib import Path as _Path
    binario = _puente._binario()
    if binario is not None:
        # El hijo deriva contra `relay rules` (`ticket_de_pedido`): la copia
        # no trae `target/`, así que se enlaza el binario del propio árbol
        # donde el hijo lo busca (raíz del materializado, padre de `codigo`)
        # para que use su misma compilación (RUST-64).
        destino = _Path(codigo).parent / "target" / "debug" / "relay"
        if not destino.is_file():
            destino.parent.mkdir(parents=True, exist_ok=True)
            try:
                destino.symlink_to(binario)
            except OSError:
                pass
    env = os.environ.copy()
    env["PYTHONPATH"] = codigo + os.pathsep + env.get("PYTHONPATH", "")
    env["SCRUM_GESTION"] = gr
    for clave in (gmod.TEST_REPO_ENV, gmod.TEST_GESTION_ENV):
        env.pop(clave, None)
    hijo = subprocess.run([sys.executable, "-c", _HIJO_DERIVAR, gr, root],
                          input=json.dumps(tickets), capture_output=True,
                          text=True, env=env, cwd=os.path.dirname(codigo),
                          timeout=120)
    if hijo.returncode:  # la causa va al final del traceback, no en `[:300]`
        raise ValueError(f"derivación falló con {codigo}: {(hijo.stderr.strip().splitlines() or ['(sin stderr)'])[-1]}")
    return json.loads(hijo.stdout)


def registrar_ack(root: str, request_id: str, clave: str, motivo: str) -> None:
    """Deja `clave` y su firma en el recibo, con el chokepoint de los candados."""
    from worktree.approvals import _sesion_firma
    from messaging.store import proyectar_recibo
    firma = _sesion_firma(root)
    cambios = {clave: motivo.strip()}
    if firma is not None:
        cambios[clave + "_firma"] = dict(zip(("buzon", "harness", "sesion"), firma))
    proyectar_recibo(root, request_id, **cambios)


def _nota_revision(r: dict) -> str:
    """La fila del gate: conteos, IDs, omisión y ack del PO, en un solo punto."""
    nota = (f"ESTADO-SIN-RETROCESO: comparados={r['comparados']} "
            f"retrocedidos={len(r['retrocedidos'])}")
    if r["omitido"]:
        nota += f" omitido={r['omitido']}"
    if r["retrocedidos"]:
        nota += f" ({', '.join(r['retrocedidos'])})"
    if r["estado_ok"]:
        nota += f" estado-ok={r['estado_ok']}"
    return nota


def sin_retroceso(project: str, head: str, root: str, *,
                  main_ref: str = refmain.REMOTO, estado_ok: str | None = None) -> dict:
    """Compara las dos derivaciones sobre la misma foto y devuelve la fila del gate.

    Los tickets con pedido vivo y los estados a mano quedan fuera: un pedido que
    cambia entre corridas no da falso rojo. Sin tickets, verde con 0 comparados;
    sin comando en main (primera vez), `omitido`. El veredicto vive en `brake_state`.
    """
    from types import SimpleNamespace

    from board.brake_state import revisar

    deps = SimpleNamespace(
        gestion_de_root=_gestion_de_root,
        tickets_sin_pedido_vivo=_tickets_sin_pedido_vivo,
        codigo_ref=_codigo_ref, tiene_comando=_tiene_comando,
        derivar_en=_derivar_en, nota_revision=_nota_revision,
        nombre_main=refmain.NOMBRE)
    return revisar(project, head, root, main_ref=main_ref,
                   estado_ok=estado_ok, deps=deps)


def frenar(project: str, head: str, root: str, main_ref: str,
           estado_ok: str | None) -> tuple[str, str]:
    """`(ok|rojo|error, nota)` para la fila del gate; solo delega el veredicto."""
    r = sin_retroceso(project, head, root, main_ref=main_ref, estado_ok=estado_ok)
    return r["estado"], r["nota"]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("marcar", help="escribe una decisión a mano (deferred/dropped/returned)")
    m.add_argument("raiz")
    m.add_argument("ticket")
    m.add_argument("estado")
    m.add_argument("--nota")
    v = sub.add_parser("reactivar", help="devuelve una fila deferred al flujo derivado")
    v.add_argument("raiz")
    v.add_argument("ticket")
    v.add_argument("--nota", required=True, help="porqué salta la decisión de dejarla en deferred")
    a = sub.add_parser("alta", help="agrega una fila nueva al STATUS de la épica del ticket")
    a.add_argument("raiz")
    a.add_argument("ticket")
    a.add_argument("--titulo", required=True)
    a.add_argument("--pm", required=True)
    a.add_argument("--depende", default="—")
    d = sub.add_parser("depende", help="reemplaza la celda «Depende» de una fila")
    d.add_argument("raiz")
    d.add_argument("ticket")
    d.add_argument("deps", help="IDs separados por comas, o — para ninguna")
    ra = sub.add_parser("reasignar", help="cambia el PM dueño (celda Lane) de una fila")
    ra.add_argument("raiz")
    ra.add_argument("ticket")
    ra.add_argument("pm", help="buzón del PM, ej. PM-rust")
    r = sub.add_parser("revisar", help="marca las filas con estado no reconocido")
    r.add_argument("raiz")
    g = sub.add_parser("migrar", help="informa las filas cuyo estado escrito difiere del derivado")
    g.add_argument("raiz")
    s = sub.add_parser("sin-retroceso", help="deriva con origin/main y con el head sobre la misma gestión")
    s.add_argument("project")
    s.add_argument("head")
    s.add_argument("root", help="raíz de gestión del pedido (inbox)")
    s.add_argument("--main", default=refmain.REMOTO)
    s.add_argument("--estado-ok", default="")
    args = parser.parse_args(argv)
    if args.cmd == "revisar":
        flags = revisar(args.raiz)
        for flag in flags:
            print(f"FLAG {flag}")
        if not flags:
            print("ok")
        return 1 if flags else 0
    if args.cmd == "migrar":
        cambios = migrar(args.raiz)
        for cambio in cambios:
            print(cambio)
        if not cambios:
            print("ok")
        return 0
    if args.cmd == "sin-retroceso":
        resultado = sin_retroceso(args.project, args.head, args.root,
                                  main_ref=args.main, estado_ok=args.estado_ok or None)
        print(resultado["nota"])
        for ticket in resultado["retrocedidos"]:
            print(f"RETROCESO {ticket}")
        return {"ok": 0, "rojo": 1, "error": 2}[resultado["estado"]]
    try:
        print(alta(args.raiz, args.ticket, args.titulo, args.pm, args.depende) if args.cmd == "alta"
              else depende(args.raiz, args.ticket, args.deps) if args.cmd == "depende"
              else reasignar(args.raiz, args.ticket, args.pm) if args.cmd == "reasignar"
              else reactivar(args.raiz, args.ticket, args.nota) if args.cmd == "reactivar"
              else marcar(args.raiz, args.ticket, args.estado, args.nota))
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    if args.cmd in ("marcar", "reactivar", "reasignar"):  # FONDO-A-EVENTOS: una decisión a mano puede liberar un lanzable
        import core.projects as proyectos
        proyectos.suelto("lanzar", _root(args.raiz))
    return 0


if __name__ == "__main__":
    sys.exit(main())
