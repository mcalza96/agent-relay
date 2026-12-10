#!/usr/bin/env python3
"""Primitivas compartidas de dev_worktree (git, recibos, worktrees)."""
from __future__ import annotations

from pathlib import Path
import hashlib
import json
import os
import re
import shutil
import subprocess

from datetime import datetime, timezone
from core.paths import QUEUE_DIRNAME
from core.worktree_marker import metadata  # CORTE-CAPAS-CORE: capa 0
from core.records import (FINAL, LANZAR_DIR, SIN_ENTREGA, _id,
                          launch_records, line, recibos)  # CORTE-CAPAS-MAILBOX: capa 0
import harness as puerto  # CIERRE: única fuente de la ruta de adapters

# Frescura de sesión ocupada (RUST-93B1): la fija el binario.
_TOPES: dict[str, float] = {}


def _frescura_ocupada_s(root: str) -> float:
    if root not in _TOPES:
        from core import rust_puente
        try:
            t = rust_puente.llamar("motor", {"op": "worktree.topes", "base": root}).get("topes") or {}
            _TOPES[root] = float(t.get("ocupada_frescura_s") or 900.0)
        except Exception:
            _TOPES[root] = 900.0
    return _TOPES[root]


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


# LANZAR-POR-RUTA: retirado en RUST-91A-LANZADOR; el lanzador es Rust.
# Ningún sitio resuelve el lanzador por nombre desnudo.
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
        # RUST-70-STATUS: the board is native; receipts come from the store.

        self.root = root
        self.lanzamientos = launch_records(root)
        por_id = {e.get("id"): e for e in self.lanzamientos}
        self.por_ticket: dict[str, list[tuple[str, dict, dict]]] = {}
        from messaging import store as puente  # perezoso: el puente lee por relay-log
        from core import rust_puente  # perezoso: el parseo vive en relay rules (RUST-70-STATUS)
        recibos = [(pid, datos) for pid, (datos, _path) in puente._recibos_de(root).items()
                   if datos.get("status") not in SIN_ENTREGA]
        _tickets = (rust_puente.llamar(
            "rules", {"op": "trailer.tickets_de_pedidos",
                      "ids": [pid for pid, _ in recibos]}).get("tickets") or {}
                    if recibos else {})
        for pid, datos in recibos:
            triple = (pid, datos, por_id.get(pid) or {})
            # `status.recibos` admitía el recibo si su ticket O el prefijo del
            # id coincidían. Indexar por ambos conserva esa doble pertenencia
            # sin duplicar el recibo cuando los dos coinciden.
            for ticket in {datos.get("ticket"), _tickets.get(pid)}:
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
    # RUST-70-STATUS: the board is native; the class comes from `relay focus`.
    from core import rust_puente
    ruta = _ruta_ticket(entry)
    try:
        texto = open(ruta, encoding="utf-8").read() if ruta else ""
    except OSError:
        texto = ""
    if not texto:
        return "mejora"
    try:
        base = entry.get("gestion")
        buzones = rust_puente.llamar("motor", {"op": "worktree.buzones", "base": base or ""}).get("buzones") or {}
        return rust_puente.llamar("focus", {"op": "clase", "texto": texto, "buzones": list(buzones.values())})["clase"]
    except Exception:
        return "mejora"


ADAPTERS = Path(puerto._dir_adapters())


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
            nombre = entry.get("harness") or puerto.propio(entry.get("project") or root)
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
        umbral = _frescura_ocupada_s(root)
        return (ahora - cuando).total_seconds() >= umbral
    except Exception:
        return False


def _detener(root: str, entry: dict) -> None:
    """Interrumpe el turno del dev por el puerto y relee el estado una sola vez.

    El núcleo no nombra harnesses: la identidad y el id salen del lanzamiento y
    todo pasa por `harness.cargar(...).crear(root)`. Sin esperas ni umbrales: si
    tras interrumpir la sesión sigue ocupada, o el puerto no declara
    `INTERRUMPIR`, falla con un mensaje que manda repetir; nunca se señala un
    pid a mano.
    """
    import harness
    nombre, sid = entry.get("harness") or harness.propio(entry.get("project")), entry["session"]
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
