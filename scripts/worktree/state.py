#!/usr/bin/env python3
"""Primitivas compartidas de dev_worktree (git, recibos, worktrees)."""
from __future__ import annotations

from core import main as refmain
from pathlib import Path
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time

from datetime import datetime, timezone
from core.paths import QUEUE_DIRNAME, script as _script
from core.worktree_marker import MARKER, _gitdir, gitdir, metadata  # CORTE-CAPAS-CORE: capa 0
from core.records import (FINAL, LANZAR_DIR, SIN_ENTREGA, _id, _line_path,
                          launch_records, line, recibos)  # CORTE-CAPAS-MAILBOX: capa 0
from core import receipt_contract as _contrato  # CIERRE-COMANDO-HERRAMIENTA: única fuente del nombre de la herramienta
import harness as puerto  # CIERRE: única fuente de la ruta de adapters
import core.thresholds as umbrales


NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")


# Dueño de los campos gestionados del marker: quien escribe (entrega, lineas) y
# quien compara (cierre) derivan de aquí. Claves extra del recibo (rama_pr,
# session, linea, pm, futuras) no forman parte de la identidad del worktree.
CAMPOS_MARKER = ("id", "project", "branch", "base", "gestion", "directory")


SHA = re.compile(r"^[0-9a-f]{40}(\^\{commit\})?$")


_FIJAS = {("rev-parse", "--show-toplevel"), ("rev-parse", "--git-common-dir"),
          ("rev-parse", "--path-format=absolute", "--git-common-dir")}


_memo: dict = {}



def _fija(args: tuple) -> bool:
    """Respuesta inmutable mientras exista el repo: raíz, SHAs completos y funciones puras.

    Nunca entran ramas, HEAD ni SHA abreviados: cualquiera de ellos puede moverse o
    resolverse distinto entre dos llamadas del mismo proceso.
    """
    if args in _FIJAS:
        return True
    if not args:
        return False
    cmd = args[0]
    # `check-ref-format` valida la cadena: función pura de sus argumentos, sin estado del repo.
    if cmd == "check-ref-format":
        return True
    # Entre dos commits fijos no cambian. El flag --no-renames no altera la respuesta.
    if cmd in ("diff", "merge-base"):
        rest = list(args[1:])
        if cmd == "diff":
            if not rest or rest[0] != "--name-only":
                return False
            rest.pop(0)
            if rest and rest[0] == "--no-renames":
                rest.pop(0)
        elif rest and rest[0] == "--is-ancestor":
            rest.pop(0)
        return len(rest) == 2 and all(SHA.match(x) for x in rest)
    # `ls-tree -r <sha>`: el árbol de un commit fijo no cambia.
    if cmd == "ls-tree" and len(args) == 3 and args[1] == "-r":
        return bool(SHA.match(args[2]))
    if len(args) != 2:
        return False
    if cmd == "rev-parse":
        return bool(SHA.match(args[1]))
    # `show <sha>:<ruta>`: el contenido de un archivo en un commit fijo no cambia.
    return cmd == "show" and bool(SHA.match(args[1].partition(":")[0])) and ":" in args[1]



class Espera(ValueError):
    """Falla que el motor re-evalúa. Sigue siendo `ValueError` para todo llamador de hoy."""

    def __init__(self, mensaje: str, *, tipo: str, de):
        super().__init__(mensaje)
        self.tipo = tipo
        self.de = de  # número de PR (merge) o primera línea del error (transitorio)


TRANSITORIO = re.compile(
    r"HTTP 5\d\d|Bad Gateway|Service Unavailable|Gateway Time-?out|"
    r"Could not resolve host|Connection (?:timed out|reset)|Operation timed out|"
    r"remote end hung up unexpectedly|TLS handshake timeout|i/o timeout")


def fallo(comando: str, stderr: str) -> ValueError:
    """Único clasificador: lo que no calza con `TRANSITORIO` sigue siendo definitivo."""
    texto = f"{comando}: {stderr}"
    if TRANSITORIO.search(stderr):
        lineas = [linea for linea in stderr.splitlines() if linea.strip()]
        return Espera(texto, tipo="transitorio", de=lineas[0] if lineas else "")
    return ValueError(texto)


def git(repo: str, *args: str) -> str:
    # Un comando preguntaba lo mismo hasta 9 veces (QTEST-6 paso 8): las consultas fijas se
    # recuerdan por proceso. HEAD y las ramas cambian, así que nunca se recuerdan.
    clave = (repo, args) if _fija(args) else None
    if clave in _memo:
        return _memo[clave]
    result = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if result.returncode:
        raise fallo(f"git {' '.join(args)}", result.stderr.strip())
    if clave:
        _memo[clave] = result.stdout.strip()
    return result.stdout.strip()


def unlock_tolerante(repo: str, directory: str) -> None:
    """Desbloquea un worktree; si ya estaba desbloqueado, sigue adelante.

    Idempotente para el cierre repetido: ignora solo «is not locked». Cualquier
    otro error de git se propaga sin tocar el retiro.
    """
    try:
        git(repo, "worktree", "unlock", directory)
    except ValueError as exc:
        if "is not locked" not in str(exc):
            raise



def _blobs_en_lote(project: str, base: str, relativos) -> dict:
    """Contenido de varias entradas de un commit con un solo `cat-file --batch`.

    Devuelve `{relativo: texto | None}`; None significa «no commiteada». El
    protocolo se consume en bytes: cortar `tamano` bytes sobre texto ya
    decodificado descuadra con cualquier no-ASCII y una línea de contenido
    termina parseada como cabecera.
    """
    nombres = [f"{base}:{r}" for r in relativos]
    result = subprocess.run(["git", "-C", project, "cat-file", "--batch"],
                            input=("\n".join(nombres) + "\n").encode(), capture_output=True)
    if result.returncode:
        raise ValueError("no se pudieron leer las entradas de main con git cat-file")
    out, pos, stdout = {}, 0, result.stdout
    for _nombre, relativo in zip(nombres, relativos):
        fin = stdout.find(b"\n", pos)
        cabecera = stdout[pos:fin] if fin >= 0 else b""
        pos = fin + 1
        campos = cabecera.split()
        if len(campos) == 3:
            tamano = int(campos[2])
            contenido = stdout[pos:pos + tamano].decode("utf-8")
            out[relativo] = contenido.strip()
            pos += tamano + 1  # `--batch` agrega un salto de línea tras el contenido
        else:
            out[relativo] = None
    return out


_LOTES: dict = {}


def _lote_de(project: str, base: str) -> dict:
    """Un solo `cat-file --batch` por (project, SHA resuelto), compartido por las entradas."""
    sha = git(project, "rev-parse", f"{base}^{{commit}}")
    clave = (project, sha)
    if clave not in _LOTES:
        from core import installation
        _LOTES[clave] = _blobs_en_lote(project, sha, installation.entries(installation.modo(project)))
    return _LOTES[clave]


def _validar_blobs(project: str, base: str, entradas: dict) -> None:
    """Cada entrada se lee por la costura `_blob`, que agrupa el lote en su interior."""
    from worktree import delivery as entrega
    from core import installation
    pares = list(entradas.items())
    vigentes = installation.entradas_vigentes(
        [(relative, entrega._blob(project, base, relative), expected)
         for relative, expected in pares])
    for (relative, _expected), vigente in zip(pares, vigentes):
        if not vigente:
            raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")



def marker_coincide(marker: dict | None, entry: dict) -> bool:
    """Igualdad sobre los campos gestionados del marker, no sobre el dict entero.

    Así un retry con `rama_pr` (o cualquier clave extra futura) cierra contra un
    marker que no la trae, sin dejar de rechazar un campo gestionado distinto.
    """
    return marker is not None and all(marker.get(key) == entry[key] for key in CAMPOS_MARKER)



def _location(project: str, request_id: str) -> tuple[str, str]:
    parent = Path(project).parent / ".scrum-worktrees" / Path(project).name
    return str(parent / _id(request_id)), f"dev/{request_id}"





def _estado(project: str, directorio: str, publicar: bool = False) -> None:
    """Aplica `[estado]`: clonar al entrar, publicar cachés al salir del gate.
    Sin la tabla retorna antes de cualquier proceso: el núcleo no nombra rutas.
    """
    from core import receipt_contract as contrato
    deps, caches, claves = contrato.estado(project)
    if not (deps or caches or claves):
        return
    raiz = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "agent-relay" / "estado"
    contenido = "".join(n + (Path(directorio, n).read_text() if Path(directorio, n).is_file() else "") for n in claves)
    almacen = raiz / hashlib.sha256(contenido.encode()).hexdigest()
    if publicar:
        raiz.mkdir(parents=True, exist_ok=True)
        tmp = raiz / f"{almacen.name}.{os.urandom(4).hex()}"
        for ruta in caches:
            origen = Path(directorio) / ruta
            if origen.is_dir():
                (tmp / ruta).parent.mkdir(parents=True, exist_ok=True)
                subprocess.run(["cp", "-cR", str(origen), str(tmp / ruta)], capture_output=True)
        for vieja in raiz.iterdir():  # las claves viejas se borran al publicar
            if vieja != tmp and vieja.is_dir(): shutil.rmtree(vieja, ignore_errors=True)
        try: os.rename(tmp, almacen)
        except OSError: shutil.rmtree(tmp, ignore_errors=True)  # otro gate ganó: descarta su copia
        return
    for origen, ruta, enlace in ([(Path(project) / r, r, True) for r in deps] + [(almacen / r, r, False) for r in caches]):
        destino = Path(directorio) / ruta
        if not origen.exists() or destino.exists() or destino.is_symlink(): continue
        if subprocess.run(["git", "-C", directorio, "check-ignore", "-q", ruta + "/"], capture_output=True).returncode: continue
        if subprocess.run(["cp", "-cR", str(origen), str(destino)], capture_output=True).returncode:
            shutil.rmtree(destino, ignore_errors=True)
            if enlace: destino.symlink_to(origen, target_is_directory=True)



def _ancestor(project: str, older: str, newer: str) -> bool:
    clave = (project, "ancestro", older, newer)
    if clave in _memo:
        return _memo[clave]
    result = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", older, newer], capture_output=True)
    if result.returncode > 1:
        raise ValueError("no se pudo comprobar la ascendencia")
    if SHA.match(older) and SHA.match(newer):  # entre dos commits fijos la respuesta no cambia
        _memo[clave] = result.returncode == 0
    return result.returncode == 0



def _main_fresco(project: str) -> str:
    """SHA de origin/main recién traído: todo worktree nace de ahí, nunca de un main local atrasado."""
    git(project, "fetch", "origin", refmain.NOMBRE)
    return git(project, "rev-parse", refmain.COMMIT)



def _binding(root: str, project: str) -> str:
    import core.config as gestion
    import core.projects as proyectos
    project = str(Path(project).resolve())
    if proyectos.es_copia_de_skill(project):
        raise ValueError(proyectos.texto_no_aplicacion(project))
    top = git(project, "rev-parse", "--show-toplevel")
    # La primera entrada de `worktree list` es el checkout principal: no cambia aunque se
    # agreguen o retiren worktrees, así que se pregunta una vez por proceso.
    clave = (project, "principal")
    if clave not in _memo:
        _memo[clave] = next((line[9:] for line in git(project, "worktree", "list", "--porcelain").splitlines()
                             if line.startswith("worktree ")), "")
    first = _memo[clave]
    if str(Path(top).resolve()) != project or str(Path(first).resolve()) != project:
        raise ValueError("project debe ser el checkout principal de la aplicación")
    if Path(gestion.inbox_root(project)).resolve() != Path(root).resolve():
        raise ValueError("el buzón no corresponde al proyecto explícito")
    return project



# LANZAR-POR-RUTA: un solo resolutor del lanzador por ruta. Vive aquí, donde
# ya está LANZAR_DIR, y no importa lanzar al cargar el módulo: lanzar importa
# inbox, que a su vez importa este núcleo. Ningún sitio resuelve el lanzador
# por nombre desnudo (adapters/opencode/lanzar.py hace sombra).
_LANZAR_NOMBRE = "_lanzar_nucleo_por_ruta"


def lanzar_modulo():
    """Devuelve SIEMPRE el lanzador canónico, por ruta, sin segunda copia.

    La ruta la da `core.paths.script("lanzar")`: tras el retiro resuelve al
    módulo canónico `launcher.launch`, no al puente borrado. Se carga bajo
    `_LANZAR_NOMBRE` para que el alias de comando `lanzar` no produzca una
    segunda copia del núcleo (inundación del 29-11).

    Si `sys.modules["lanzar"]` ya es ese archivo se reusa (TICK-MODULO-UNICO:
    lanzar se registra a sí mismo al cargarse). Si no, se carga por ruta bajo
    nombre propio y se cachea; una sombra anterior en `sys.path` no interviene.
    """
    objetivo = os.path.realpath(str(_script("lanzar")))
    for nombre in ("lanzar", _LANZAR_NOMBRE):
        modulo = sys.modules.get(nombre)
        if modulo is not None and os.path.realpath(getattr(modulo, "__file__", "") or "") == objetivo:
            return modulo
    import importlib.util
    spec = importlib.util.spec_from_file_location(_LANZAR_NOMBRE, objetivo)
    modulo = importlib.util.module_from_spec(spec)
    sys.modules[_LANZAR_NOMBRE] = modulo
    try:
        spec.loader.exec_module(modulo)
    except BaseException:
        sys.modules.pop(_LANZAR_NOMBRE, None)
        raise
    return modulo


def receipt(root: str, request_id: str) -> Path:
    return Path(root) / LANZAR_DIR / f"{_id(request_id)}.delivery"


class IndiceRecibos:
    """Una lectura del log y de los recibos de la cola de lanzamientos, indexada por ticket.

    `recibos()` sigue siendo el único lector de archivos: esto solo recorre su
    resultado una vez y lo reparte por ticket. `entregas_de` devuelve la misma
    triple que devolvía `status.recibos` (id, recibo, lanzamiento) en el mismo
    orden, de modo que los lectores no cambian de resultado.
    """

    def __init__(self, root: str):
        import board.status as status  # perezoso: status importa dw.entrega, que importa dw.nucleo

        self.root = root
        self.lanzamientos = launch_records(root)
        por_id = {e.get("id"): e for e in self.lanzamientos}
        self.por_ticket: dict[str, list[tuple[str, dict, dict]]] = {}
        from messaging import store as puente  # perezoso: el puente lee por relay-log
        for pid, (datos, _path) in puente._recibos_de(root).items():
            if datos.get("status") in SIN_ENTREGA:
                continue
            triple = (pid, datos, por_id.get(pid) or {})
            # `status.recibos` admitía el recibo si su ticket O el prefijo del
            # id coincidían. Indexar por ambos conserva esa doble pertenencia
            # sin duplicar el recibo cuando los dos coinciden.
            for ticket in {datos.get("ticket"), status.ticket_de_pedido(pid)}:
                if ticket:
                    self.por_ticket.setdefault(ticket, []).append(triple)

    def entregas_de(self, ticket: str) -> list[tuple[str, dict, dict]]:
        return list(self.por_ticket.get(ticket, ()))


def _entry(root: str, request_id: str) -> dict:
    request_id = _id(request_id)
    found = [entry for entry in launch_records(root) if entry.get("id") == request_id]
    if len(found) != 1:
        raise ValueError("pedido sin lanzamiento único registrado")
    entry = found[0]
    expected, _ = _location(entry.get("project", ""), request_id)
    if entry.get("directory") != expected or not entry.get("base"):
        raise ValueError("pedido sin worktree administrado verificable")
    # Toda entrega administrada usa dev/<id>, salvo el retry que reusa la rama
    # de su PR abierta (RETRY-MISMA-PR), registrada en el lanzamiento.
    if entry.get("branch") not in (f"dev/{request_id}", entry.get("rama_pr")):
        raise ValueError("pedido sin worktree administrado verificable")
    _binding(root, entry["project"])
    return entry



def _proyectos_del_buzon(root: str) -> list[str]:
    """Proyectos que este buzón ya conoce (lanzamientos, recibos, cola y líneas).

    Un worktree manual no trae project en el pedido, pero vive en uno de estos
    proyectos: el buzón solo atiende a uno normalmente. Sin tocar prepare ni gate.
    """
    proyectos: list[str] = []

    def _agrega(project: object) -> None:
        if isinstance(project, str) and project and project not in proyectos:
            proyectos.append(project)

    for record in launch_records(root):
        _agrega(record.get("project"))
    for _, datos, _ in recibos(root):
        _agrega(datos.get("project"))
    for path in sorted((Path(root) / QUEUE_DIRNAME).glob("*.json")):
        try:
            _agrega(json.loads(path.read_text()).get("project"))
        except (OSError, ValueError):
            continue
    for path in sorted(Path(root, ".lineas").glob("*.json")):
        try:
            _agrega(json.loads(path.read_text()).get("project"))
        except (OSError, ValueError):
            continue
    return proyectos



def _manual(root: str, request_id: str) -> dict | None:
    """Entrada reconstruida de un worktree administrado sin lanzamiento ni recibo
    (DREAM-R1, sesiones manuales D-12): solo la metadata trae project/base/directory."""
    for project in _proyectos_del_buzon(root):
        directory, branch = _location(project, request_id)
        if not Path(directory).exists():
            continue
        meta = metadata(directory)
        if meta and all(meta.get(key) == value for key, value in
                        (("id", request_id), ("project", project),
                         ("branch", branch), ("directory", directory))) and meta.get("base"):
            return {"id": request_id, "project": project, "branch": branch,
                    "base": meta["base"], "gestion": meta.get("gestion"), "directory": directory}
    return None



def _clean(directory: str) -> None:
    sucios = git(directory, "status", "--porcelain", "--untracked-files=all", ":!target/")
    if sucios:
        lista = ", ".join(linea[3:].strip() for linea in sucios.splitlines())
        raise ValueError("el worktree tiene cambios sin commit o archivos sin seguimiento: " + lista)


CIERRE_PENDIENTE = "cierre pendiente:"


def cierre_pendiente(root: str, request_id: str, entry: dict, data: dict,
                     pr: int, sha: str, exc: Exception, cita: str,
                     en_main: bool) -> dict:
    """Merge en main con cierre fallido: pendiente en el recibo y un aviso por hecho.

    El recibo sigue `delivered` para que el reconciliador reintente SOLO el cierre;
    el gate del merge ya terminó y no se reencola. Dedup por (pr, head, main):
    G-2457 y G-2459 comparten un solo aviso. Sin merge en main, sigue el error de hoy.
    """
    import messaging.routing as ruteo
    from messaging.store import proyectar_recibo

    if not en_main:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre quedó pendiente: {exc}. Cuando se resuelva: {cita}") from exc
    head = data.get("pr_head") or data.get("commit") or ""
    clave = f"{pr}:{head}:{sha}"
    vistos = [(d.get("cierre-pendiente") or {}) for _id, d, _ruta in recibos(root)]
    if any(p.get("hecho") == clave for p in vistos):
        return {"estado": "ok", "cierre-pendiente": next(p for p in vistos if p.get("hecho") == clave)}
    pendiente = {"hecho": clave, "pr": pr, "head": head, "main": sha,
                 "motivo": str(exc).strip()}
    proyectar_recibo(root, request_id, None, **{
        "cierre-pendiente": pendiente, "avisado_ts": time.time(),
        "excepcion": {"regla": "reconciliar", "motivo": pendiente["motivo"],
                      "commit": data.get("commit")}})
    ticket = entry.get("ticket") or request_id.split("--")[0]
    texto = (f"[encargo] {ticket}: merge de PR #{pr} en main {sha[:12]} con "
             f"{CIERRE_PENDIENTE} {pendiente['motivo']}. El cierre se reintenta "
             "solo; no se repite el gate del merge.")
    ruteo.enviar(root, "tecnico", "mergear", texto, pm=entry.get("pm"),
                 ticket=ticket, pr=pr, **ruteo.hecho_merge(pr, head, f"cierre pendiente en {sha[:12]}"))
    return {"estado": "ok", "cierre-pendiente": pendiente}


def cerrar_pendiente_fila(gestion: str, pedido_id: str, pendiente: dict) -> None:
    """Marca la fila ya terminada con el cierre pendiente, aparte del veredicto ok."""
    import gate.queue as gate_cola
    gate_cola.actualizar(gestion, lambda filas: [
        p.update(**{"cierre-pendiente": pendiente})
        for p in filas if p.get("id") == pedido_id])


def cabeza_o_huerfano(directory: str, permitir: bool) -> tuple[str | None, bool]:
    """Cabeza del worktree y si apuntaba a una ref inexistente.

    El huérfano muestra el índice completo como «A»: con `permitir` se omite
    `_clean` para que un cierre ya integrado pueda retirarlo con `--force`.
    """
    try:
        cabeza = git(directory, "rev-parse", "HEAD")
    except ValueError:
        if not permitir:
            raise ValueError("el worktree tiene cambios sin commit o archivos sin seguimiento") from None
        return None, True
    _clean(directory)
    return cabeza, False



def _commit(project: str, value: str) -> str:
    if not re.fullmatch(r"[0-9a-fA-F]{7,40}", value):
        raise ValueError("se requiere un SHA de commit")
    return git(project, "rev-parse", f"{value}^{{commit}}")



def _ruta_ticket(entry: dict) -> Path | None:
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    gestion = entry.get("gestion")
    if not gestion:
        return None
    return next(iter(sorted(Path(gestion).glob(f"*/tickets/{ticket}.md"))), None)


def clase_del_pedido(entry: dict) -> str:
    """Única primitiva de la clase de un pedido: la del ticket, o `mejora`.

    La entrega y el merge la usan para encolar: un mismo pedido no puede tener
    dos clases según quién lo encole.
    """
    import board.focus as focus  # perezoso: focus no importa el núcleo al cargarse
    return focus.clase_ticket(_ruta_ticket(entry))


def _reporte(entry: dict) -> Path | None:
    """Ruta del reporte del ticket si el ticket existe en gestión; None si no hay ticket."""
    tk = _ruta_ticket(entry)
    return tk.parent.parent / "reports" / tk.name if tk is not None else None


ADAPTERS = Path(puerto._dir_adapters())


def es_de_adapter(ruta: str) -> bool:
    from core import receipt_contract as contrato
    return re.fullmatch(rf"(?:scripts|{ADAPTERS.name}/[^/]+)/{re.escape(contrato.HARNESS)}",
                        str(ruta).replace("\\", "/")) is not None


# Las devoluciones de C2-E1 (jszip) y C2-D3b (compatibilidad 2-arg) salieron de decisiones del dev
# que el ticket no pedía; con esta sección el PM las ve antes de registrar-pr (dueño, 2026-11-13).
DECISIONES = "Decisiones fuera del ticket"



def _seccion(reporte: Path | None, titulo: str) -> str | None:
    """La sección `## <titulo>` del reporte en una línea; None si no está."""
    if reporte is None or not reporte.is_file():
        return None
    m = re.search(rf"^##\s*{re.escape(titulo)}\s*\n(.*?)(?=^##\s|\Z)",
                  reporte.read_text(encoding="utf-8", errors="replace"), re.M | re.S)
    return " ".join(m.group(1).split()) if m else None



def nacio_muerta(root: str, entry: dict, port=None, ahora: datetime | None = None) -> bool:
    """¿El puerto observa una sesión muerta al nacer?

    La observación la da `estado(sid)` del harness con tres nombres neutrales:
    `wait` (código del wait inicial), `mensajes` (cuántos vio) y `desde` o
    `actividad` (ISO de la última actividad). Si el puerto aún no da el código,
    `ultimo_turno(sid)` lo dice igual: sin idle que cierre el wait y sin trabajo
    observable. Con wait fallido, sin mensajes y sin actividad reciente, el
    núcleo la considera terminada o idle; la regla vive aquí y no en ningún
    adapter (D-49). Sin observación completa se sigue bloqueando.
    """
    sid = entry.get("session")
    if not sid:
        return False
    try:
        if port is None:
            nombre = entry.get("harness") or lanzar_modulo().propio(entry.get("project") or root)
            port = puerto.cargar(ADAPTERS, nombre).crear(root)
        visto = port.estado(sid)
        texto = visto.get("actividad") or visto.get("desde")
        espera = visto.get("wait")
        if espera is None:
            turno = port.ultimo_turno(sid)
            if turno.get("outcome") or turno.get("herramientas") or turno.get("shell"):
                return False
            mensajes = turno.get("mensajes", 0)
            texto = turno.get("cuando") or texto
        else:
            if isinstance(espera, bool) or not isinstance(espera, (int, float)) or espera < 400:
                return False
            mensajes = visto.get("mensajes", 0)
        if mensajes != 0 or not texto:
            return False
        cuando = datetime.fromisoformat(str(texto).replace("Z", "+00:00"))
        ahora = ahora or datetime.now(timezone.utc)
        if cuando.tzinfo is None:
            cuando = cuando.replace(tzinfo=ahora.tzinfo)
        umbral = float(umbrales.leer(root).get(
            "ocupada_frescura_s", umbrales.POR_DEFECTO["ocupada_frescura_s"]))
        return (ahora - cuando).total_seconds() >= umbral
    except Exception:
        return False


def _idle(root: str, entry: dict, db_path: str = "") -> None:
    """La sesión del dev terminó: el adapter de su harness la informa inactiva o muerta, o ya la procesó
    el reap, que es el único que la borra; una sesión que el adapter no conoce sin ese registro no
    prueba nada y sigue bloqueando. El runtime lo resuelve el adapter (sin base en el núcleo).

    Un recibo entregado sobre el HEAD limpio del worktree ya terminó el trabajo: lo único que
    puede quedar es el dev escribiendo el reporte. Se detiene si la sesión sigue ocupada y no
    bloquea si no se puede observar. Con el HEAD movido o cambios sin commit, rige la regla anterior.
    Sin `id` no hay recibo que mirar y rige también la regla anterior.
    """
    lanzar = lanzar_modulo()
    import harness
    import messaging.mailbox as inbox
    nombre, sid = entry.get("harness") or lanzar.propio(entry.get("project")), entry["session"]
    entregado = False
    pedido = entry.get("id")
    if pedido:
        path = receipt(root, pedido)
        if path.is_file():
            try:
                datos = json.loads(path.read_text())
                if datos.get("status") in ("delivered", "verified", "closed"):
                    _clean(entry["directory"])
                    entregado = git(entry["directory"], "rev-parse", "HEAD") == datos["commit"]
            except (OSError, ValueError, KeyError):
                entregado = False
    try:
        port = harness.cargar(ADAPTERS, nombre).crear(root)
        estado = port.estado(sid)["estado"]
    except harness.NoSoportado as exc:
        if entregado:
            return
        raise ValueError(f"el harness {nombre} no informa el estado de la sesión: {exc}") from exc
    except KeyError:
        if entregado or sid in inbox.devs_procesados(root):
            return
        raise ValueError("la sesión no está observada como terminada/idle") from None
    except (LookupError, RuntimeError) as exc:
        if entregado:
            return
        raise ValueError(f"runtime no observable ({nombre}): {exc}") from exc
    if estado == "ocupada":
        # SESION-NACE-MUERTA: el wait fallido sin trabajo ni actividad reciente
        # la observa terminada; no se interrumpe a quien nunca trabajó.
        if nacio_muerta(root, entry, port=port):
            return
        if entregado:
            _detener(root, entry)
            return
        raise ValueError("la sesión no está observada como terminada/idle")



def _detener(root: str, entry: dict) -> None:
    """Interrumpe el turno del dev por el puerto y relee el estado una sola vez.

    El núcleo no nombra harnesses: la identidad y el id salen del lanzamiento y
    todo pasa por `harness.cargar(...).crear(root)`. Sin esperas ni umbrales: si
    tras interrumpir la sesión sigue ocupada, o el puerto no declara
    `INTERRUMPIR`, falla con un mensaje que manda repetir; nunca se señala un
    pid a mano.
    """
    lanzar = lanzar_modulo()
    import harness
    nombre, sid = entry.get("harness") or lanzar.propio(entry.get("project")), entry["session"]
    try:
        port = harness.cargar(ADAPTERS, nombre).crear(root)
        port.interrumpir(sid)
        estado = port.estado(sid)["estado"]
    except harness.NoSoportado as exc:
        raise ValueError(
            f"no se pudo detener la sesión {sid} del pedido {entry['id']}: "
            f"el harness no soporta interrumpir ({exc}); repite") from exc
    if estado == "ocupada":
        raise ValueError(
            f"no se pudo detener la sesión {sid} del pedido {entry['id']}: "
            "sigue ocupada tras interrumpirla; repite")



def _integrated(entry: dict, sha: str, tip: str) -> None:
    result = subprocess.run(["git", "-C", entry["project"], "merge-base", "--is-ancestor", tip, sha],
                            capture_output=True)
    if result.returncode == 0:
        return
    if result.returncode != 1:
        raise ValueError("no se pudo comprobar la integración")
    lines = git(entry["project"], "cherry", sha, tip, entry["base"]).splitlines()
    if not lines or any(not line.startswith("- ") for line in lines):
        raise ValueError("el commit entregado todavía no está integrado en main")



def close_command(root: str, request_id: str, sha: str = "<SHA-main>") -> str:
    return shlex.join([_contrato.INTERPRETE, _contrato.HERRAMIENTA, "cerrar", str(Path(root).resolve()),
                       "--pedido", request_id, "--integrado", sha, "--sincronizar"])


# Dueño 2026-11-17 (TEMPORIZADORES en costos): una auditoría de solo lectura no deja commit ni PR,
# y su cierre quedaba a mano (worktree y rama ancla vivos, fila editada sin flujo). La Lane se lee
# de STATUS.md, nunca de un flag: sin fila única o con otra Lane, el cierre sin merge falla.
SOLO_LECTURA = "solo lectura"



def lane(gestion: str, ticket: str) -> str | None:
    """Lane normalizada de la única fila del ticket en los epic-*/STATUS.md; None si no hay una sola."""
    import board.status as status
    filas = list(status.filas(gestion, ticket))
    if len(filas) != 1 or len(filas[0][2]) < 2:
        return None
    return " ".join(filas[0][2][1].strip("* ").lower().replace("-", " ").split())



def close_sin_merge_command(root: str, request_id: str, reporte: str = "<ruta-del-reporte>") -> str:
    return shlex.join([_contrato.INTERPRETE, _contrato.HERRAMIENTA, "cerrar", str(Path(root).resolve()),
                       "--pedido", request_id, "--sin-merge", "--reporte", reporte])



class CheckoutConCambios(ValueError):
    """El checkout que tiene `main` tiene cambios rastreados: no se sincroniza.

    Subclase de ValueError para que `sync_main`, CHECKOUT-AL-DIA y sus candados
    sigan rechazando igual; solo el camino del cierre decide seguir adelante.
    """

    def __init__(self, checkout: str):
        self.checkout = checkout
        super().__init__(f"main está en uso por un checkout con cambios ({checkout}); "
                         "sincronízalo allí sin descartarlos")


def _avanzar_main(project: str, remote: str) -> None:
    """Avanza main local hasta el remoto (solo avance directo, sin reescribir historia).

    Si el remoto no avanza al local, no hay nada que traer: se sigue con el
    main local (M-154: cerrar acepta cualquier SHA de main, así que un local
    que ya contiene al remoto sirve igual).
    """
    old = git(project, "rev-parse", refmain.LOCAL)
    if old == remote:
        return
    if _ancestor(project, remote, old):
        return
    ancestry = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", old, remote], capture_output=True)
    if ancestry.returncode == 1:
        raise ValueError("main local diverge de origin/main; se conserva la historia y se requiere revisión antes de sincronizar")
    if ancestry.returncode:
        raise ValueError("no se pudo comprobar el avance directo de main")
    for bloque in git(project, "worktree", "list", "--porcelain").split("\n\n"):
        if f"branch {refmain.LOCAL}" in bloque.splitlines():
            checkout = bloque.splitlines()[0].removeprefix("worktree ")
            # Lo sin seguimiento no es "cambio" del checkout: si el avance lo pisaría, el propio
            # `git merge --ff-only` se niega y su error se propaga. Solo bloquea lo con seguimiento.
            if git(checkout, "status", "--porcelain", "--untracked-files=no"):
                raise CheckoutConCambios(checkout)
            git(checkout, "merge", "--ff-only", remote)  # limpio: avanzar es lo mismo que haría el dueño a mano
            return
    git(project, "update-ref", refmain.LOCAL, remote, old)



def _traer_main(project: str, *, reintentos: int = 3, espera: float = 0.2) -> str:
    """fetch + avance directo de main local; retorna el tip remoto.

    M-154: cerrar ya no exige un SHA esperado (acepta cualquier SHA de main
    que contenga la entrega), así que no se compara contra un SHA previo.

    El fetch choca con otro fetch concurrente (`cannot lock ref`, PR 285):
    se reintenta con tope corto. Otro error no reintenta.
    """
    for intento in range(reintentos):
        try:
            git(project, "fetch", "origin", refmain.NOMBRE)
            break
        except ValueError as exc:
            if "cannot lock ref" not in str(exc) or intento == reintentos - 1:
                raise
            time.sleep(espera)
    remote = git(project, "rev-parse", refmain.REF)
    _avanzar_main(project, remote)
    return remote



def sync_main(project: str, expected: str) -> None:
    """Actualiza solo main, nunca el checkout/index compartidos de otra rama."""
    git(project, "fetch", "origin", refmain.NOMBRE)
    remote = git(project, "rev-parse", refmain.REF)
    if remote != expected:
        raise ValueError("origin/main cambió; usa el SHA remoto actual y repite el cierre")
    _avanzar_main(project, remote)



def _limpiar_worktree(directory: str) -> None:
    """Aplica la regla común por cwd antes de retirar el worktree.

    Respaldo de la detección: un dev que el núcleo no alcanzó a avisar igual
    queda limpio al cerrar o descartar. Best-effort: un fallo se anota en
    stderr y nunca impide el retiro.
    """
    try:
        import wakeup.wake_loop as wake_nucleo
    except Exception as e:
        print(f"aviso: sin regla de limpieza para {directory}: {e}", file=sys.stderr)
        return
    try:
        res = wake_nucleo.terminar_procesos_worktree(directory)
    except Exception as e:
        print(f"aviso: limpieza de {directory} falló: {e}", file=sys.stderr)
        return
    for pid in res.get("terminados", []):
        print(f"limpieza: terminado {pid} (cwd en {directory})", file=sys.stderr)
    for pid in res.get("siguen", []):
        print(f"aviso: {pid} sigue vivo (cwd en {directory})", file=sys.stderr)
    for detalle in res.get("fallos", []):
        print(f"aviso: limpieza de {directory} falló: {detalle}", file=sys.stderr)


def _retirar_worktree(project: str, directory: str, forzado: bool = False) -> None:
    """Retira el worktree si existe; forzado borra aunque no esté integrado."""
    _limpiar_worktree(directory)
    from core import build_cache
    shutil.rmtree(build_cache.dir_target(directory), ignore_errors=True)
    if not Path(directory).exists():
        return
    if forzado:
        subprocess.run(["git", "-C", project, "worktree", "unlock", directory], capture_output=True)
        git(project, "worktree", "remove", "--force", directory)
        return
    unlock_tolerante(project, directory)
    try:
        git(project, "worktree", "remove", directory)
    except ValueError:
        git(project, "worktree", "lock", "--reason", "cierre incompleto", directory)
        raise


def linea_del_pedido(root: str, request_id: str) -> str | None:
    """Fuente única de la línea del pedido: recibo con fallback al lanzamiento.

    El recibo manda; el lanzamiento solo cubre el hueco cuando el recibo aún no trae línea
    (MERGE-LOTE-LINEA #994: el recibo trae `lote-X` y el lanzamiento no).
    Sin línea en ninguno, None. Nunca lanza: recibo ilegible o pedido sin
    lanzamiento verificable es «sin línea», no un error.
    """
    try:
        datos = json.loads(receipt(root, request_id).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        datos = {}
    if isinstance(datos, dict) and datos.get("linea"):
        return datos["linea"]
    try:  # lectura pura del lanzamiento: `_entry` valida el worktree con git (proceso real)
        hallados = [e for e in launch_records(root) if e.get("id") == request_id]
    except (OSError, ValueError):
        return None
    return hallados[0].get("linea") if len(hallados) == 1 else None
