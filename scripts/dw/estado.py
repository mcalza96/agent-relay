#!/usr/bin/env python3
"""Un solo lector: el recibo manda desde que se encola; sin él, migración.
Los cinco lectores preguntan y traducen con `vivo`/`abierto`."""
from __future__ import annotations

import glob
import json
import os
import subprocess
from pathlib import Path

from . import nucleo
from core.records import VIVOS, _LEGADO, vivo  # CORTE-CAPAS-BOARD: capa 0, identidad única


ESTADOS = (
    "encolado", "bloqueado", "lanzado", "en_gate", "entregado", "integrado",
    "registrado", "firmado", "mergeado", "cerrado", "sin_entrega",
    "descartado", "superseded", "excepcion",
)

# Con recibo ya entregado; vivo solo si el dev corre o su gate espera.
CON_RECIBO = frozenset({"entregado", "integrado", "registrado", "firmado",
                        "mergeado", "cerrado", "descartado", "superseded",
                        "excepcion"})
# VIVOS se reexporta desde core.records (CORTE-CAPAS-BOARD).
ABIERTOS = VIVOS | frozenset({"encolado", "bloqueado"})
TERMINALES = frozenset({"cerrado", "sin_entrega", "descartado", "superseded"})
# RECIBO-HUERFANO-SE-RETIRA: estados en vuelo que el barrido puede retirar.
RETIRABLES = frozenset({"encolado", "lanzado", "en_gate"})
# Con PR registrada el trabajo ya salió del vuelo: la integra `mergear`.
CON_PR = frozenset({"registrado", "firmado", "mergeado"})

# `wake_nucleo` todavía expone la vida de tres valores a sus dobles históricos.

_SUFIJOS = (".json", ".json.claim", ".json.blocked", ".json.discarded")

# Un sello por recibo (mtime y tamaño); `dw.nucleo.recibos` es el único lector.
_recibos_por_sello: dict = {}


# Memo del refresco: cada fuente se lee una vez por pasada. `foto` lo crea y lo
# pasa explícito por `lector=`; no hay contexto implícito que lo filtre.
def _clave(ruta: str) -> str:
    """Clave canónica del memo: `/tmp` y `/private/tmp` son el mismo."""
    try:
        return os.path.realpath(ruta or "")
    except (OSError, ValueError):
        return os.path.normpath(ruta or "")


class MemoLectura:
    """Fuentes de UN refresco: recibos, cola, gate, firmas, líneas y cupo.

    Sin `git` propio: el veredicto de línea sale de un barrido por proyecto
    (`for-each-ref`, O(líneas)) y, si el `git` no está disponible (los
    unitarios lo prohíben y lo doblan), repliega al mismo `_linea_en_main`
    que los tests ya doblan. Nada sobrevive al refresco.
    """

    def __init__(self, gestion: str):
        self.gestion, self.root = gestion, os.path.join(gestion, "inbox")
        self._recibos: dict = {}
        self._por_ticket: dict = {}
        self._por_ruta: dict = {}
        self._lanzamientos: dict = {}
        self._procesados: dict = {}
        self._firmas: dict = {}
        self._cola: dict = {}
        self._pedidos: dict = {}
        self._pedidos_error: dict = {}
        self._gate: dict = {}
        self._lotes: dict = {}
        self._veredictos: dict = {}
        self._lineas: dict = {}
        self._filas: dict = {}
        self._indices: dict = {}
        self.vivos: dict = {}  # conteo del cupo ya hecho en esta pasada
        self.estados: dict = {}  # vida ya derivada en esta pasada, por pedido

    def recibos(self, root: str) -> dict:
        clave = _clave(root)
        if clave not in self._recibos:
            self._recibos[clave] = _recibos_de(clave)
        return self._recibos[clave]

    def refrescar_recibos(self, root: str) -> None:
        """Tras retirar un recibo, olvida la foto para que el refresco no la reuse."""
        self._recibos.pop(_clave(root), None)

    def por_ticket(self, root: str) -> dict:
        clave = _clave(root)
        if clave not in self._por_ticket:
            indice = {}
            for pid, (datos, path) in self.recibos(clave).items():
                ticket = datos.get("ticket")
                if ticket:
                    indice.setdefault(ticket, (datos, path))
            self._por_ticket[clave] = indice
        return self._por_ticket[clave]

    def por_ruta(self, root: str) -> dict:
        """Recibos por nombre de archivo: la ruta puntual no escanea la cola."""
        clave = _clave(root)
        if clave not in self._por_ruta:
            self._por_ruta[clave] = {
                os.path.basename(path): datos
                for datos, path in self.recibos(clave).values()}
        return self._por_ruta[clave]

    def procesados(self, root: str) -> set:
        clave = _clave(root)
        if clave not in self._procesados:
            try:
                import inbox  # perezoso: inbox importa dw.estado
                self._procesados[clave] = inbox.devs_procesados(clave)
            except Exception:
                self._procesados[clave] = set()
        return self._procesados[clave]

    def modulo_lanzar(self):
        if not hasattr(self, "_lanzar"):
            self._lanzar = nucleo.lanzar_modulo()
        return self._lanzar

    def lanzamientos(self, root: str) -> list:
        clave = _clave(root)
        if clave not in self._lanzamientos:
            self._lanzamientos[clave] = nucleo.launch_records(clave)
        return self._lanzamientos[clave]

    def pedidos(self, gestion: str, estricto: bool = False) -> list:
        clave = _clave(gestion)
        if clave not in self._pedidos:
            try:
                import gate_cola  # perezoso: la cola no se abre fuera del refresco
                self._pedidos[clave] = gate_cola._leer(gestion)
            except Exception as exc:
                self._pedidos[clave] = []
                self._pedidos_error[clave] = exc
        if estricto and clave in self._pedidos_error:
            raise self._pedidos_error[clave]
        return self._pedidos[clave]

    def cola(self, root: str) -> dict:
        """Índice único de los sufijos en cola, en el orden de precedencia."""
        ck = _clave(root)
        if ck not in self._cola:
            base, index = os.path.join(ck, nucleo.LANZAR_DIR), {}
            for sufijo in _SUFIJOS:
                estado = ("descartado" if sufijo.endswith(".discarded")
                          else "bloqueado" if sufijo.endswith(".blocked") else "encolado")
                for path in sorted(glob.glob(os.path.join(base, "*" + sufijo))):
                    try:
                        datos = json.loads(Path(path).read_text(encoding="utf-8"))
                    except (OSError, ValueError):
                        continue
                    if not isinstance(datos, dict):
                        continue
                    nombre = os.path.basename(path).split(".json")[0]
                    for pid in (datos.get("id"), nombre):
                        if pid:
                            index.setdefault(pid, estado)
                    ticket = datos.get("ticket")
                    if ticket:
                        index.setdefault("ticket:" + str(ticket), estado)
            self._cola[ck] = index
        return self._cola[ck]

    def en_cola(self, root: str, pid, ticket) -> str | None:
        index = self.cola(root)
        if pid:
            return index.get(pid)
        return index.get("ticket:" + str(ticket)) if ticket else None

    def en_gate_idx(self, gestion: str, pedidos=None) -> set:
        """Claves (id o ticket) con entrega viva; la cola ya leída se reutiliza."""
        ck = _clave(gestion)
        if ck not in self._gate:
            try:
                import gate_cola  # perezoso: la cola no se abre fuera del refresco
                vivos = gate_cola.VIVOS
            except Exception:
                vivos = ("encolado", "corriendo")
            index = set()
            for p in (self.pedidos(gestion) if pedidos is None else pedidos):
                if (isinstance(p, dict) and p.get("tipo") == "entrega"
                        and p.get("estado") in vivos):
                    for k in (p.get("request_id"), p.get("ticket")):
                        if k:
                            index.add(str(k))
            self._gate[ck] = index
        return self._gate[ck]

    def firmas(self, gestion: str) -> list:
        ck = _clave(gestion)
        if ck not in self._firmas:
            ruta = Path(ck) / ".sesiones" / "aprobaciones.jsonl"
            try:
                self._firmas[ck] = [
                    f for f in (json.loads(l) for l in
                                ruta.read_text(encoding="utf-8").splitlines())
                    if isinstance(f, dict)]
            except (OSError, UnicodeError, ValueError):
                self._firmas[ck] = []
        return self._firmas[ck]

    def _lote(self, project: str):
        """Un barrido de ramas y de main por proyecto, no un `git` por pedido.

        `None` si el `git` no corre (los unitarios lo prohíben y lo doblan):
        el veredicto repliega al `_linea_en_main` que los tests ya doblan.
        """
        ck = _clave(project)
        if ck not in self._lotes:
            lote = None
            try:
                if not project:  # sin repo no hay barrido: manda el doble
                    raise OSError("sin proyecto")
                from core import main as refmain  # perezoso: main es la única ref leída
                sha = refmain.sha(ck)
                done = subprocess.run(
                    ["git", "-C", ck, "for-each-ref",
                     "--format=%(refname:short) %(objectname)", "refs/heads/"],
                    capture_output=True, text=True)
                if done.returncode:  # git no leyó el repo: no es un barrido vacío
                    raise OSError(done.stderr or "for-each-ref falló")
                ramas = {}
                for linea in done.stdout.splitlines():
                    rama, _, head = linea.partition(" ")
                    if rama and head:
                        ramas[rama] = head
                done = subprocess.run(
                    ["git", "-C", ck, "for-each-ref", "--format=%(refname:short)",
                     "--merged=" + refmain.REF, "refs/heads/"],
                    capture_output=True, text=True)
                if done.returncode:  # sin merged fiable tampoco hay veredicto propio
                    raise OSError(done.stderr or "for-each-ref falló")
                mergeadas = set(done.stdout.split())
                lote = (ramas, mergeadas, sha)
            except Exception:
                lote = None
            self._lotes[ck] = lote
        return self._lotes[ck]

    def veredicto(self, project: str, branch: str, base: str | None):
        """El mismo veredicto de `_linea_activa`, una vez por (proyecto, rama, base)."""
        if not branch:
            return None
        clave = (_clave(project), branch, base)
        if clave not in self._veredictos:
            lote = self._lote(project)
            if lote is None:
                import inbox  # perezoso: el doble de los tests vive aquí
                self._veredictos[clave] = inbox._linea_en_main(project, branch, base)
            else:
                ramas, mergeadas, sha = lote
                head = ramas.get(branch)
                if head is None:
                    self._veredictos[clave] = ""  # rama retirada: no está activa
                elif base and head == base:
                    self._veredictos[clave] = None  # recién abierta: activa sin commits
                else:
                    self._veredictos[clave] = sha if sha and branch in mergeadas else None
        return self._veredictos[clave]

    def lineas(self, root: str) -> list:
        """`.lineas/*.json` activas, con el mismo predicado de `_lineas_abiertas`."""
        ck = _clave(root)
        if ck not in self._lineas:
            salida = []
            for path in sorted(glob.glob(os.path.join(ck, ".lineas", "*.json"))):
                try:
                    datos = json.loads(Path(path).read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    continue
                if (isinstance(datos, dict) and datos.get("branch")
                        and self.veredicto(datos.get("project") or "",
                                           datos.get("branch") or "",
                                           datos.get("base")) is None):
                    salida.append(datos)
            self._lineas[ck] = salida
        return self._lineas[ck]

    def indice(self, gestion: str):
        """Un índice de recibos por gestión y refresco, compartido por la derivación."""
        ck = _clave(gestion)
        if ck not in self._indices:
            from dw.nucleo import IndiceRecibos  # perezoso: dw.nucleo no importa estado
            self._indices[ck] = IndiceRecibos(os.path.join(ck, "inbox"))
        return self._indices[ck]

    def filas_status(self, gestion: str) -> list:
        """Filas del STATUS con derivado, una vez por gestión y refresco."""
        ck = _clave(gestion)
        if ck not in self._filas:
            import inbox  # perezoso: inbox importa dw.estado
            from status import con_indice_recibos  # perezoso: status importa dw.entrega
            with con_indice_recibos(self.indice(gestion)):
                self._filas[ck] = inbox._filas_status(gestion, lector=self)
        return self._filas[ck]


def _para(lector, root: str):
    """El memo del refresco, sea cual sea la ruta que se consulte.

    `MemoLectura` indexa cada fuente por su propia clave de ruta, así que un
    mismo memo atiende todas las gestiones que mide el cupo sin mezclar fuentes.
    """
    return lector


def _para_gestion(lector, gestion: str):
    """El memo del refresco, para cualquier gestión del cupo."""
    return lector


def _recibos_de(root: str) -> dict:
    base = os.path.join(root, nucleo.LANZAR_DIR)
    sellos = []
    rutas = glob.glob(os.path.join(base, "*.delivery")) + \
        glob.glob(os.path.join(base, "archivo", "**", "*.delivery"), recursive=True)
    for ruta in sorted(rutas):
        try:
            sello = os.stat(ruta)
            sellos.append((ruta, sello.st_mtime_ns, sello.st_size))
        except OSError:
            sellos.append((ruta, 0, 0))
    clave = (os.path.realpath(root), tuple(sellos))
    if clave not in _recibos_por_sello:
        _recibos_por_sello[clave] = {pid: (datos, str(path))
                                     for pid, datos, path in nucleo.recibos(root)}
    return _recibos_por_sello[clave]


def _entrada(root: str, pedido, lector=None) -> dict:
    if isinstance(pedido, dict):
        return pedido
    pid = str(pedido)
    memo = _para(lector, root)
    registros = memo.lanzamientos(root) if memo is not None else nucleo.launch_records(root)
    return next((e for e in registros if e.get("id") == pid), {"id": pid})


def _en_cola(root: str, pid, ticket, lector=None) -> str | None:
    memo = _para(lector, root)
    if memo is not None:
        return memo.en_cola(root, pid, ticket)
    base = os.path.join(root, nucleo.LANZAR_DIR)
    for sufijo in _SUFIJOS:
        estado = ("descartado" if sufijo.endswith(".discarded")
                  else "bloqueado" if sufijo.endswith(".blocked") else "encolado")
        for path in sorted(glob.glob(os.path.join(base, "*" + sufijo))):
            try:
                datos = json.loads(Path(path).read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if not isinstance(datos, dict):
                continue
            nombre = os.path.basename(path).split(".json")[0]
            if (pid and (datos.get("id") == pid or nombre == pid)) or \
                    (not pid and ticket and datos.get("ticket") == ticket):
                return estado
    return None


def _recibo(root: str, pid, ticket, ruta=None, lector=None) -> dict | None:
    if not pid and not ticket:
        return None
    objetivo = os.path.basename(str(ruta)) if ruta else None
    memo = _para(lector, root)
    if memo is not None:
        if pid:
            found = memo.recibos(root).get(pid)
            if found:
                return found[0]
            if objetivo:
                return memo.por_ruta(root).get(objetivo)
            return None
        return memo.por_ticket(root).get(ticket, (None,))[0] if ticket else None
    recibos = _recibos_de(root)
    if pid:
        found = recibos.get(pid)
        if found:
            return found[0]
        if objetivo:
            return next((datos for datos, path in recibos.values()
                         if os.path.basename(path) == objetivo), None)
        return None
    if ticket:
        return next((datos for datos, _ in recibos.values()
                     if datos.get("ticket") == ticket), None)
    return None


def _en_gate(root: str, pid, ticket, pedidos, lector=None) -> bool:
    if not pid and not ticket:
        return False
    try:
        import gate_cola  # perezoso: la cola no se abre en el camino recibido
    except Exception:
        return False
    gestion = os.path.dirname(os.path.abspath(root))
    memo = _para_gestion(lector, gestion)
    if pedidos is None:
        if memo is not None:
            return str(pid or ticket) in memo.en_gate_idx(gestion)
        try:
            pedidos = gate_cola._leer(gestion)
        except Exception:
            return False
    if memo is not None:
        return str(pid or ticket) in memo.en_gate_idx(gestion, pedidos)
    return any(p.get("tipo") == "entrega"
               and ((pid and p.get("request_id") == pid)
                    or (not pid and ticket and p.get("ticket") == ticket))
               and p.get("estado") in gate_cola.VIVOS
               for p in pedidos if isinstance(p, dict))


def _firmado(root: str, pr, lector=None) -> bool:
    if pr is None:
        return False
    gestion = os.path.dirname(os.path.abspath(root))
    memo = _para_gestion(lector, gestion)
    if memo is not None:
        filas = memo.firmas(gestion)
    else:
        ruta = Path(gestion) / ".sesiones" / "aprobaciones.jsonl"
        try:
            filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()]
        except (OSError, UnicodeError, ValueError):
            return False
    return any(isinstance(f, dict) and f.get("pr") == pr
               and f.get("por") in ("po", "tecnica") for f in filas)


def estado(root: str, pedido, *, recibo=None, puerto=None, pedidos=None,
           db_path=None, desconocidos=None, lector=None) -> str:
    """Uno de `ESTADOS`. El recibo manda; `desconocidos` recibe los ids sin ver.

    Los opcionales son los dobles y la foto que ya traían los lectores. `lector`
    es el memo del refresco: ninguna fuente se abre dos veces; sin memo rige
    el camino de hoy.
    """
    entry = _entrada(root, pedido, lector)
    pid, ticket, sit, sid = (entry.get("id"), entry.get("ticket"),
                             entry.get("status"), entry.get("session"))
    datos = _recibo(root, pid, ticket, recibo, lector)
    # `lanzado` con sesión no dice si el dev sigue vivo: lo decide el puerto (abajo).
    if datos is not None and not (sid and datos.get("status") == "lanzado"):
        sit = datos.get("status")
        # MOTOR-RECIBO-UNICO: nace encolado y cubre hasta cerrado, sin sufijos.
        if sit in ("encolado", "bloqueado", "lanzado", "en_gate", "sin_entrega"):
            return sit
        if sit == "closed":
            return "cerrado"
        if sit in nucleo.SIN_ENTREGA:
            return "superseded" if sit == "superseded" else "descartado"
        if datos.get("excepcion"):
            return "excepcion"
        if datos.get("merged_at"):
            return "mergeado"
        pr = datos.get("pr")
        if _firmado(root, pr, lector):
            return "firmado"
        if datos.get("linea_integrada"):
            return "integrado"
        return "registrado" if pr else "entregado"

    # MIGRACIÓN (borrar 2026-12-31): sin recibo, el primer `transicionar`
    # materializa el pedido en vuelo; luego esta rama se retira.
    en_cola = _en_cola(root, pid, ticket, lector) if datos is None else None
    if en_cola:
        if en_cola == "encolado" and any(e.get("id") == pid
                                         for e in nucleo.launch_records(root)):
            return "lanzado"  # el registro de lanzamiento manda sobre el sufijo
        return en_cola

    if sit not in nucleo.FINAL and _en_gate(root, pid, ticket, pedidos, lector):
        return "en_gate"

    if sit in nucleo.SIN_ENTREGA:
        return "superseded" if sit == "superseded" else "descartado"
    if sit == "closed":
        return "cerrado"
    if not pid:
        if desconocidos is not None:
            desconocidos.append(pid or "")
        return "lanzado"  # fail-closed para el cupo; sin id no hay observación

    if _procesado(root, sid, lector):
        return "sin_entrega"
    try:
        if puerto is None:
            memo = _para(lector, root)
            lanzar = memo.modulo_lanzar if memo is not None else nucleo.lanzar_modulo
            _puerto = lanzar()._puerto  # perezoso: lanzar importa wake_nucleo
            puerto = _puerto(entry, root, db_path=db_path)
        corriendo = bool(puerto.activas(root, [entry]))
    except Exception:
        if desconocidos is not None:
            desconocidos.append(pid)
        return "lanzado"  # fail-closed: sin puerto no se inventa vida ni muerte
    # SESION-NACE-MUERTA: único punto de decisión. `pedido_abierto` y `estado_pedido`
    # heredan de aquí, sin preguntarle al predicado por su cuenta.
    if corriendo and nucleo.nacio_muerta(root, entry):
        return "sin_entrega"
    return "lanzado" if corriendo else "sin_entrega"


def retirar_huerfanos(root: str, *, registros=None, lector=None, puerto=None,
                      db_path: str | None = None) -> list[str]:
    """Retira a `superseded` los recibos huérfanos del barrido, sin borrar nada.

    Todas las condiciones a la vez: en vuelo, sin commit, pedido más nuevo del
    mismo ticket y sin sesión viva (la prueba del puerto). Devuelve los ids
    retirados para que el memo del refresco descarte su foto anterior.
    """
    from core.records import pedido_mas_nuevo, sesion_viva
    from dw import transicion  # perezoso: el único escritor de recibos

    memo = _para(lector, root)
    registros = registros if registros is not None else (
        memo.lanzamientos(root) if memo is not None else nucleo.launch_records(root))
    por_id = {e.get("id"): e for e in registros if isinstance(e, dict) and e.get("id")}
    recibos = memo.recibos(root) if memo is not None else _recibos_de(root)
    retirados = []
    for pid, (datos, _path) in sorted(recibos.items()):
        if datos.get("status") not in RETIRABLES or datos.get("commit"):
            continue
        nuevo = pedido_mas_nuevo(root, datos.get("ticket"), pid, registros=registros)
        if nuevo is None:
            continue
        entry = dict(por_id.get(pid, {}))
        entry.setdefault("session", datos.get("session"))
        observable = puerto
        if observable is None and entry.get("session"):
            try:  # vía pública del lanzador: sin acceso a nombres privados ajenos
                observable = nucleo.lanzar_modulo().puerto_de_sesion(
                    entry, root, db_path=db_path)
            except Exception:
                continue  # sin puerto no se inventa muerte
        if sesion_viva(entry, root, puerto=observable):
            continue
        motivo = f"recibo huérfano: pedido {nuevo}"
        if datos.get("status") == "en_gate":
            # TABLA no permite en_gate → superseded: `sin_entrega` es el puente.
            transicion.transicionar(root, pid, "sin_entrega", motivo=motivo)
        transicion.transicionar(root, pid, "superseded", superseded_by=nuevo, motivo=motivo)
        retirados.append(pid)
    return retirados


def _procesado(root: str, sid: str | None, lector=None) -> bool:
    """El reap ya procesó la sesión: terminal, igual que en el lector original."""
    if not sid:
        return False
    memo = _para(lector, root)
    if memo is not None:
        return sid in memo.procesados(root)
    try:
        import inbox  # perezoso: inbox importa status, que importa dw.entrega
        return sid in inbox.devs_procesados(root)
    except Exception:
        return False


def abierto(estado: str, *, retry: bool = False) -> bool:
    """¿El pedido sigue abierto? `--retry` ignora un recibo no final, como siempre."""
    if estado in TERMINALES:
        return False
    return (estado in ABIERTOS or estado in _LEGADO
            or (not retry and estado in CON_RECIBO))
