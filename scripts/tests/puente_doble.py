"""Common double of the Rust bridge for unit tests.

In unit tests the bridge never spawns the real binary: `llamar` is
replaced by this pure-Python projection, which writes the receipt at `_ruta`
without `subprocess` (the `[protocolo-tests]` guard rejects real processes in
unit tests). Only code marked `@integracion` uses the real binary; production
never goes through here.

Parity with `relay request transition --payload-json`: the receipt is
`datos` without the `_` keys, plus `id` and `status`, written atomically to
`_ruta`. Without a usable binary it fails like the real bridge
(same message as `rust_puente`). This double carries NO business logic:
`request transition` only persists the receipt, and the `inbox` ops only
append mailbox rows. Anything that decides (gate verdicts, locks, JUnit
parsing) runs in the real binary, never here.
"""
from __future__ import annotations

import json
import glob
import fcntl
import os
import re
import time
import unicodedata


SUBCOMANDOS = frozenset({"request transition", "request show", "inbox send", "inbox ack", "inbox delivered", "notice", "gate_cola",
                         "motor", "rules", "request register-pr", "lanzables",
                         "signatures repetition", "signatures tool_error", "signatures turn_error",
                         "signatures guard_block",
                         "signatures guard_first_seen", "signatures compaction"})


def proyectar(subcomando: str, carga: dict, binario) -> dict:
    """Emula el subcomando del puente sin lanzar procesos.

    `binario` es lo que resolvió `rust_puente._binario()`: si es `None`, se
    falla con el mismo mensaje del puente real. No se ejecuta nada: un
    `release` presente (M-2918) o ausente da el mismo resultado.
    """
    if subcomando not in SUBCOMANDOS:
        raise RuntimeError(f"{subcomando} has no unit double: mark the test @integracion")
    if subcomando == "notice":
        return _notice(carga)
    if subcomando == "lanzables":
        return _lanzables(carga)
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    if subcomando.startswith("signatures "):
        return _signatures(subcomando)
    if subcomando == "motor":
        return _motor(carga)
    if subcomando == "inbox send":
        return _inbox_send(carga)
    if subcomando == "inbox ack":
        return _inbox_ack(carga)
    if subcomando == "inbox delivered":
        return _inbox_delivered(carga)
    if subcomando == "gate_cola":
        return _gate_cola(carga)
    if subcomando == "request show":
        return _mostrar(carga)
    if subcomando == "rules":
        return _rules(carga)
    if subcomando == "request register-pr":
        return _register_pr(carga)
    datos = dict(carga.get("datos") or {})
    ruta = datos.get("_ruta")
    if not ruta:
        raise RuntimeError("request transition sin _ruta (puente-doble)")
    recibo = {k: v for k, v in datos.items() if not k.startswith("_")}
    recibo["id"] = carga["id"]
    if "status" not in recibo:
        recibo["status"] = datos.get("status", "encolado")
    texto = json.dumps(recibo, ensure_ascii=False)
    tmp = str(ruta) + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(texto)
    os.replace(tmp, str(ruta))
    return recibo


# RUST-42 (M-6513): `gate_cola` decisions live in the binary; unit tests
# answer them here with the same pure rules (no processes, no git), mirroring
# the Python the binary replaced (parity snapshots in
# `crates/relay-gate/tests/paridad/`). Integration tests use the real binary.
_INFRA_MOTIVOS = ("sin-conteo", "sin-resultados", "error", "tope", "conteo-ambiguo")


def _gate_cola(carga: dict) -> dict:
    """Pure projection of the `gate_cola` ops the bridges call in unit tests."""
    op = carga.get("op")
    if op == "suite.is_complete":
        return {"completa": _suite_completa(carga.get("argv") or [],
                                            carga.get("comando", ""),
                                            carga.get("inventario") or [])}
    if op == "suite.claim_turn":
        completa = _suite_completa(carga.get("argv") or [], carga.get("comando", ""),
                                   carga.get("inventario") or [])
        if not completa:
            return {"turno": None}
        return {"turno": "heredado" if carga.get("marca") else "manual"}
    if op == "cola.verdict_of":
        return _veredicto_de(carga.get("fila") or {}, carga.get("inicio_ts") or 0.0)
    if op == "drenar.child_head":
        viejo, actual, ajena = carga.get("importada"), carga.get("instalada"), carga.get("ajena")
        if viejo is None:
            return {"sha": actual}
        if actual is None or actual == viejo:
            return {"sha": viejo}
        return {"sha": actual if ajena else viejo}
    if op == "drenar.should_relay":
        vieja, actual, ajena = carga.get("vieja"), carga.get("actual"), carga.get("ajena")
        return {"relevar": not (None in (vieja, actual) or actual == vieja or ajena)}
    if op == "evidencia.real_red":
        return {"roja": _rojo_real(carga.get("fila") or {})}
    if op == "evidencia.has_evidence":
        filas, verdes = carga.get("filas") or [], carga.get("verdes") or []
        arbol = carga.get("arbol")
        return {"tiene": any(f.get("tree") == arbol and bool(v)
                             and f.get("modo", "completa") == "completa"
                             for f, v in zip(filas, verdes))}
    if op == "evidencia.current_green":
        return {"fila": _verde_vigente(carga.get("filas") or [], carga.get("verdes") or [],
                                       carga.get("arbol"), carga.get("nivel") or "seleccion")}
    if op == "evidencia.failures_in":
        return {"fallos": _fallos_en(carga.get("filas") or [], carga.get("verdes") or [],
                                      carga.get("arbol"))}
    if op == "evidencia.classify":
        fila, en_main = carga.get("fila"), set(carga.get("fallos_main") or [])
        base_roja = (fila is not None and bool(en_main)
                     and set(map(str, fila.get("fallos") or [])) <= en_main)
        return {"base_roja": base_roja, "avisar_dueno": base_roja}
    if op == "evidencia.for_book":
        return {"avisos": _para_libro(carga.get("avisos"), int(carga.get("tope") or 0))}
    if op == "evidencia.book_row":
        return {"fila": _fila_para_libro(dict(carga.get("fila") or {}),
                                          int(carga.get("tope") or 0))}
    raise RuntimeError(f"gate_cola op {op!r} has no unit double: mark the test @integracion")


def _suite_completa(argv, comando, inventario) -> bool:
    """True when the invocation shows no bounded selection (fail-closed)."""
    import fnmatch
    a = list(argv)[1:]
    if "-k" in a or not (any(r in a for r in ("discover", "unittest", "afectados", "pytest"))
                         or "pytest" in str(comando or (argv[0] if argv else ""))):
        return False
    m = list(inventario)
    p = "discover" in a and "-p" in a and a.index("-p") + 1 < len(a)
    n = (sum(fnmatch.fnmatch(x, a[a.index("-p") + 1]) for x in m) if p
         else sum(x.endswith(".py") or "::" in x or "." in x and "/" not in x for x in a))
    return n * 2 >= len(m) if p else (not n or n * 2 >= len(m))


def _veredicto_de(fila: dict, inicio_ts: float) -> dict:
    """(estado, detalle) when the verdict belongs to this run (ts >= inicio)."""
    v = fila.get("veredicto")
    try:
        if isinstance(v, dict) and float(v.get("ts", 0)) >= (inicio_ts or 0):
            return {"estado": v["estado"], "detalle": v.get("detalle", "")}
    except (ValueError, TypeError, KeyError):
        pass
    return {"none": True}


def _rojo_real(fila: dict) -> bool:
    """Real red on the single result: JUnit count plus named failures."""
    return (fila.get("resultado") == "rojo" and fila.get("modo") != "cache"
            and isinstance(fila.get("tests"), dict) and bool(fila.get("fallos"))
            and not any(m in str(fila.get("motivo") or "") for m in _INFRA_MOTIVOS))


def _verde_vigente(filas: list, verdes: list, arbol, nivel: str = "seleccion"):
    """The standing green row of the tree, or None; selection green does not
    clear a previous real red."""
    ok, rojo = None, False
    for f, v in zip(filas, verdes):
        if f.get("tree") != arbol:
            continue
        if v:
            if f.get("modo") != "incremental":
                ok, rojo = f, False
            elif nivel == "seleccion" and not rojo:
                ok = f
        elif _rojo_real(f):
            ok, rojo = None, True
    return ok


def _fallos_en(filas: list, verdes: list, arbol) -> list:
    """Failing tests on `arbol`; [] with a standing green or no real red."""
    if _verde_vigente(filas, verdes, arbol):
        return []
    return next((list(map(str, f["fallos"])) for f, v in zip(filas, verdes)
                 if f.get("tree") == arbol and _rojo_real(f)), [])


def _para_libro(avisos, tope: int):
    """Notices as written in the `gates.jsonl` row (time notices capped)."""
    if not avisos:
        return avisos
    tiempo = [a for a in avisos if isinstance(a, str) and " ms en " in a and ": mediana " in a]
    if len(tiempo) <= tope:
        return avisos
    resto = [a for a in avisos if a not in tiempo]
    return resto + tiempo[:tope] + [
        f"{len(tiempo) - tope} avisos de tiempo más ({len(tiempo)} en total; "
        "detalle en frontera.avisos_tiempo)"]


def _fila_para_libro(fila: dict, tope: int) -> dict:
    """The row as written in `gates.jsonl`: bounded notices, counted junit."""
    out = dict(fila)
    if isinstance(out.get("avisos"), list):
        out["avisos_n"] = len(out["avisos"])
        out["avisos"] = _para_libro(out["avisos"], tope)
    junit = out.get("junit")
    if isinstance(junit, dict) and any(isinstance(v, list) for v in junit.values()):
        out["junit"] = {k: v for k, v in junit.items() if not isinstance(v, list)}
    return out

# RUST-25B: `request show` como el puente: el `.delivery` vivo y, si no, el archivado.
def _mostrar(carga: dict) -> dict | None:
    from worktree.state import LANZAR_DIR
    base, nombre = os.path.join(str(carga.get("inbox") or ""), LANZAR_DIR), f"{carga.get('id')}.delivery"
    for ruta in [os.path.join(base, nombre)] + sorted(
            os.path.join(d, nombre) for d, _, fs in os.walk(os.path.join(base, "archivo")) if nombre in fs):
        try:
            with open(ruta, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict):
            return datos


# RUST-30 (TESTS-CARGA): `relay inbox send|ack` escriben `inbox/<pm>.md`. En
# un unitario el doble hace la misma escritura con las primitivas de
# `messaging.store` (fila, cabecera, candado y secuencia), sin binario. Así
# un unitario que envía o lee un mensaje no lanza un proceso por mensaje.
def _inbox_send(carga: dict) -> dict:
    from messaging import store
    root, pm = carga["root"], carga["pm"]
    store.ensure_mailbox(root)

    def cambio(viejo: str):
        viejo = viejo or store.HEADER.format(pm=pm)
        seq = store.path_of(root, pm) + ".seq"
        try:
            with open(seq, encoding="utf-8") as f:
                n = int(f.read())
        except (OSError, ValueError):
            n = 0
        n = max([n] + [int(m.id[2:]) for m in store.parse(viejo)] + [store._archived_max(root, pm)])
        mid = f"M-{n + 1}"
        with open(seq, "w", encoding="utf-8") as f:
            f.write(str(n + 1))
        fila = store.Message(mid, carga["sender"], carga["when"], carga["texto"], "unread").row()
        return viejo.rstrip("\n") + "\n" + fila + "\n", mid

    return {"id": store._locked_update(store.path_of(root, pm), cambio)}


def _inbox_delivered(c: dict) -> dict:  # excepción del dueño 2026-12-07: relay-notify token_delivered
    from messaging import store
    vivos = store.mailboxes(c["root"]) if c.get("todos") else [c["po"]]
    arch = [p for p in glob.glob(os.path.join(c["root"], "archivo", "*.md"))
            if (m := store.ARCHIVED.fullmatch(os.path.basename(p))) and m.group("pm") == c["po"]]
    msgs = [m for b in vivos for m in store.messages(c["root"], b)] + [m for p in arch for m in store.parse(open(p).read())]
    return {"delivered": any(c["token"] in m.text for m in msgs)}


def _inbox_ack(carga: dict) -> dict:
    from messaging import store
    root, pm, ids = carga["root"], carga["pm"], list(carga["ids"])
    ruta = store.path_of(root, pm)
    if not os.path.exists(ruta):
        return {"faltan": sorted(ids)}
    archivado = store._archived_max(root, pm)

    def cambio(viejo: str):
        vistos, salida = set(), []
        for linea in viejo.splitlines():
            m = store.ROW.match(linea)
            if m and m.group(1) in ids:
                msgs = store.parse(linea)
                if msgs:
                    msg = msgs[0]
                    vistos.add(msg.id)
                    if msg.unread:
                        msg.read, msg.ack_by = carga["when"], carga.get("actor", "")
                        linea = msg.row()
            salida.append(linea)
        faltan = sorted(i for i in ids if i not in vistos
                        and not (i[2:].isdigit() and int(i[2:]) <= archivado))
        return "\n".join(salida) + "\n", faltan

    return {"faltan": store._locked_update(ruta, cambio)}


# RUST-31 (PUENTE-DOBLE-NOTICE): projection of the `relay notice` ops with
# live Python callers (R4 keeps only those; the crate tests pin the rest).
# Mirrors `relay-avisos` op by op (same wire names, same fail-closed
# answers); the real binary stays the source of truth. Anything that reads
# the disk or network lives in the Python bridges, never here: this only
# decides over the given payload.
_TABLA = (
    ("firma", "firma", "buzon-despierta"),
    ("autorizacion", "tecnica", "buzon-despierta"),
    ("decision", "po", "buzon-despierta"),
    ("al-dueno", "al-dueno", "buzon-despierta"),
    ("tecnico", "pm", "buzon-despierta"),
    ("resultado", "pm", "buzon-silencioso"),
    ("estado", "po", "consultable"),
    ("bloqueo", "po", "buzon-despierta"),
)
_FILAS = {clase: (rol, modo) for clase, rol, modo in _TABLA}
_TIPOS = ("sin-rojo", "candados-ok", "files", "tope")

_BASE_LATINA = {
    "á": "a", "à": "a", "â": "a", "ä": "a", "ã": "a", "å": "a",
    "ā": "a", "ă": "a", "ą": "a", "Á": "A", "À": "A", "Â": "A",
    "Ä": "A", "Ã": "A", "Å": "A", "Ā": "A", "Ă": "A", "Ą": "A",
    "é": "e", "è": "e", "ê": "e", "ë": "e", "ē": "e", "ĕ": "e",
    "ė": "e", "ę": "e", "ě": "e", "É": "E", "È": "E", "Ê": "E",
    "Ë": "E", "Ē": "E", "Ĕ": "E", "Ė": "E", "Ę": "E", "Ě": "E",
    "í": "i", "ì": "i", "î": "i", "ï": "i", "ĩ": "i", "ī": "i",
    "ĭ": "i", "į": "i", "ı": "i", "Í": "I", "Ì": "I", "Î": "I",
    "Ï": "I", "Ĩ": "I", "Ī": "I", "Ĭ": "I", "Į": "I", "İ": "I",
    "ó": "o", "ò": "o", "ô": "o", "ö": "o", "õ": "o", "ø": "o",
    "ō": "o", "ŏ": "o", "ő": "o", "Ó": "O", "Ò": "O", "Ô": "O",
    "Ö": "O", "Õ": "O", "Ø": "O", "Ō": "O", "Ŏ": "O", "Ő": "O",
    "ú": "u", "ù": "u", "û": "u", "ü": "u", "ũ": "u", "ū": "u",
    "ŭ": "u", "ů": "u", "ű": "u", "ų": "u", "Ú": "U", "Ù": "U",
    "Û": "U", "Ü": "U", "Ũ": "U", "Ū": "U", "Ŭ": "U", "Ů": "U",
    "Ű": "U", "Ų": "U", "ñ": "n", "Ñ": "N", "ý": "y", "ÿ": "y",
    "Ý": "Y", "Ÿ": "Y", "ç": "c", "ć": "c", "ĉ": "c", "ċ": "c",
    "č": "c", "Ç": "C", "Ć": "C", "Ĉ": "C", "Ċ": "C", "Č": "C",
    "ß": "ss", "æ": "ae", "Æ": "AE", "œ": "oe", "Œ": "OE",
}


def _plain(nombre: str) -> str:
    fuera = []
    for c in nombre or "":
        if "\u0300" <= c <= "\u036f":
            continue
        if c in _BASE_LATINA:
            fuera.append(_BASE_LATINA[c])
            continue
        descompuesto = unicodedata.normalize("NFD", c)
        base = "".join(x for x in descompuesto
                       if not unicodedata.combining(x) and ord(x) < 128)
        fuera.append(base if base else c)
    return "".join(fuera)


def _find_clave(hay: str, clave: str):
    if clave == "PM=":
        return hay.find("PM=")
    return hay.lower().find(clave.lower())


def _parse_marca(texto: str):
    lower = (texto or "").lower()
    inicio = lower.find("autorizacion tipo=")
    if inicio < 0:
        return None
    resto = texto[inicio + len("autorizacion tipo="):]
    valores = {}
    actual = resto
    for clave in ("tipo=", "ticket=", "head=", "PM=", "motivo="):
        if clave == "tipo=":
            valor = actual
        else:
            pos = _find_clave(actual, clave)
            if pos is None or pos < 0:
                return None
            valor = actual[pos + len(clave):]
        siguientes = [_find_clave(valor, c) for c in
                      ("tipo=", "ticket=", "head=", "PM=", "motivo=") if c != clave]
        siguientes = [p for p in siguientes if p is not None and p >= 0]
        fin = min(siguientes) if siguientes else len(valor)
        valores[clave] = valor[:fin].strip()
        if clave != "motivo=":
            actual = valor[fin:]
    if valores["tipo="] not in _TIPOS:
        return None
    return {"tipo": valores["tipo="], "ticket": valores["ticket="],
            "head": valores["head="], "pm": valores["PM="],
            "motivo": valores["motivo="]}


def _rutas(motivo: str):
    return [l.strip() for l in (motivo or "").splitlines()
            if l.strip().startswith("/") and len(l.strip()) > 1]


def _es_sha(valor: str) -> bool:
    return 7 <= len(valor) <= 40 and all(c in "0123456789abcdefABCDEF" for c in valor)


def _referencia(texto):
    texto = texto or ""
    if not texto:
        return None
    inicio = texto.find("[pr:")
    if inicio >= 0:
        resto = texto[inicio + 4:]
        fin = resto.find("]")
        if fin >= 0:
            dentro = resto[:fin]
            if "@" in dentro:
                repo_num, sha = dentro.rsplit("@", 1)
                sha = sha if _es_sha(sha) else None
                if sha is None:
                    repo_num, sha = dentro, None
            else:
                repo_num, sha = dentro, None
            if "#" in repo_num:
                repo, num = repo_num.rsplit("#", 1)
                if repo and num.isdigit() and int(num) > 0:
                    return {"pr": {"repo": repo, "num": int(num), "sha": sha}}
    for i in range(len(texto)):
        resto = texto[i:]
        j = 0
        while j < len(resto) and (resto[j].isalnum() or resto[j] in "_.-"):
            j += 1
        repo = resto[:j]
        if not repo or not resto[j:].startswith("#"):
            continue
        k = j + 1
        while k < len(resto) and resto[k].isdigit():
            k += 1
        num = resto[j + 1:k]
        if num and int(num) > 0:
            antes = texto[i - 1] if i > 0 else ""
            if antes == "" or not (antes.isalnum() or antes in "_-"):
                return {"pr": {"repo": repo, "num": int(num), "sha": None}}
    for palabra in ("sha ", "head ", "commit "):
        resto = texto
        while True:
            pos = resto.lower().find(palabra)
            if pos < 0:
                break
            j = pos + len(palabra)
            while j < len(resto) and resto[j] in "0123456789abcdefABCDEF":
                j += 1
            sha = resto[pos + len(palabra):j]
            if _es_sha(sha):
                return {"sha": sha}
            resto = resto[max(pos + len(palabra), 1):]
    i = 0
    while True:
        pos = texto.find("-", i)
        if pos < 0:
            return None
        j = pos - 1
        while j >= 0 and texto[j].isalnum():
            j -= 1
        izq = texto[j + 1:pos]
        k = pos + 1
        while k < len(texto) and texto[k].isdigit():
            k += 1
        der = texto[pos + 1:k]
        if (len(izq) >= 2 and izq[0].isupper()
                and all(c.isupper() or c.isdigit() for c in izq) and der):
            return {"ticket": f"{izq}-{der}"}
        i = pos + 1


def _clave_curso(referencia):
    if isinstance(referencia, dict) and "pr" in referencia and referencia["pr"]:
        pr = referencia["pr"]
        return {"repo": pr["repo"], "num": pr["num"], "sha": pr.get("sha")}
    return None


def _enmascarar(texto: str) -> str:
    fuera, i = [], 0
    while i < len(texto):
        if texto[i:].startswith("```"):
            fin = texto[i + 3:].find("```")
            if fin < 0:
                fuera.append(" ")
                break
            fuera.append(" ")
            i += 3 + fin + 3
            continue
        resto = texto[i:]
        cierre = None
        if resto.startswith("`"):
            cierre = "`"
        elif resto.startswith('"'):
            cierre = '"'
        elif resto.startswith("'"):
            cierre = "'"
        elif resto.startswith("\u201c"):
            cierre = "\u201d"
        elif resto.startswith("\u00ab"):
            cierre = "\u00bb"
        if cierre:
            pos = resto[len(cierre):].find(cierre)
            if pos >= 0:
                fuera.append(" ")
                i += len(cierre) + pos + len(cierre)
                continue
        fuera.append(texto[i])
        i += 1
    return "".join(fuera)


def _es_pregunta(texto) -> bool:
    sin_codigo = _enmascarar(texto or "")
    sin_git = sin_codigo.replace("??", " ")
    if "?" in sin_git:
        return True
    bajo = sin_git.lower()
    return "dime cual" in bajo or "dime cuál" in bajo


def _etiqueta_dueno(texto: str):
    recorte = (texto or "").lstrip()
    if not recorte.startswith("["):
        return None
    fin = recorte.find("]")
    if fin < 0:
        return None
    dentro = recorte[1:fin].lower().replace("ñ", "n").replace("ó", "o")
    if dentro == "decision-dueno":
        return "decisión"
    if dentro == "bloqueo":
        return "bloqueo"
    return None


def _destinatario(prompt: str):
    recorte = (prompt or "").lstrip(" \t\n\r\"'")
    if recorte.startswith("TO:"):
        ficha = recorte[3:].lstrip()
        fin = 0
        while fin < len(ficha) and (ficha[fin].isalnum() or ficha[fin] in "_-."):
            fin += 1
        return _plain(ficha[:fin]) if fin > 0 else None
    bajo = recorte.lower()
    if not bajo.startswith("eres"):
        return None
    resto = recorte[4:].lstrip()
    rbajo = resto.lower()
    if rbajo.startswith("el "):
        resto = resto[3:]
    elif rbajo.startswith("la "):
        resto = resto[3:]
    for prefijo in ("PM-", "Director-"):
        if resto.startswith(prefijo):
            cola = resto[len(prefijo):]
            fin = 0
            while fin < len(cola) and (cola[fin].isalnum() or cola[fin] in "_-."):
                fin += 1
            return _plain(prefijo + cola[:fin]) if fin > 0 else None
    resto_bajo = resto.lower()
    if resto_bajo.startswith("po"):
        cola = resto[2:]
    else:
        return None
    if cola == "" or not (cola[0].isalnum() or cola[0] in "_-."):
        return "PO"
    return None


def _notice(carga: dict) -> dict:
    """Projection of the `relay notice` ops with live Python callers (RUST-31)."""
    op = (carga or {}).get("op", "")
    get = (carga or {}).get
    if op == "ruteo.validar":
        clase = get("clase") or ""
        if clase in _FILAS:
            rol, modo = _FILAS[clase]
            return {"clase": clase, "rol": rol, "modo": modo}
        return {"error": f"unknown name: {clase}"}
    if op == "ruteo.modo":
        clase = get("clase") or ""
        if clase in _FILAS:
            return {"modo": _FILAS[clase][1]}
        return {"error": f"unknown name: {clase}"}
    if op == "ruteo.despierta":
        clase = get("clase")
        return {"despierta": bool(clase in _FILAS and _FILAS[clase][1] == "buzon-despierta")}
    if op == "ruteo.clase_de":
        texto = get("texto") or ""
        inicio = texto.rfind("{clase:")
        if inicio >= 0:
            resto = texto[inicio + 7:]
            fin = resto.find("}")
            if fin >= 0 and resto[:fin] in _FILAS:
                return {"clase": resto[:fin]}
        return {"clase": None}
    if op == "autorizacion.tipos":
        return {"tipos": list(_TIPOS)}
    if op == "autorizacion.validar":
        tipo, ticket, motivo = get("tipo") or "", (get("ticket") or "").strip(), (get("motivo") or "").strip()
        if tipo not in _TIPOS:
            return {"denegado": f"--pide '{tipo}' desconocido; usa uno de candados-ok, files, sin-rojo, tope"}
        if not ticket:
            return {"denegado": f"--pide {tipo} necesita --ticket <ID>"}
        if not motivo:
            return {"denegado": f"--pide {tipo} necesita el motivo"}
        if tipo == "files" and not _rutas(motivo):
            return {"denegado": "--pide files exige las rutas completas en el motivo, una por línea"}
        bajo = motivo.lower()
        if tipo == "tope" and ("frontera.txt" in bajo or "subir el tope" in bajo
                               or "elevar el tope" in bajo or "aumentar el tope" in bajo
                               or "tope de frontera" in bajo):
            return {"denegado": "--pide tope no autoriza subir el tope de frontera.txt; "
                    "pide mover la lógica a un módulo nuevo o agregar el archivo a Files"}
        return {"tipo": tipo, "ticket": ticket, "motivo": motivo}
    if op == "autorizacion.destino":
        tipo, reemplazos, buzones = get("tipo") or "", list(get("reemplazos") or []), list(get("buzones") or [])
        if tipo == "candados-ok" and not reemplazos:
            return {"destino": None}
        if tipo not in _TIPOS:
            return {"destino": None}
        return {"destino": buzones[0] if buzones else None}
    if op == "autorizacion.parse":
        return {"marca": _parse_marca(get("texto") or "")}
    if op == "autorizacion.rutas":
        return {"rutas": _rutas(get("motivo") or "")}
    if op == "identidad.desde_sesion":
        sesion = (get("sesion") or "").strip()
        reclamos = list(get("reclamos") or [])
        registro = dict(get("registro") or {})
        if not sesion:
            return {"estado": "ajena"}
        for buzon in sorted(registro):
            entrada = registro[buzon] or {}
            if not entrada.get("creating") and (entrada.get("id") or "") == sesion:
                return {"estado": "vigente", "buzon": buzon, "sesion": sesion}
        for buzon in reclamos:
            entrada = registro.get(buzon)
            if not entrada or entrada.get("creating") or not (entrada.get("id") or ""):
                continue
            if entrada["id"] == sesion:
                return {"estado": "vigente", "buzon": buzon, "sesion": sesion}
            return {"estado": "relevada", "buzon": buzon, "vigente": entrada["id"]}
        return {"estado": "ajena"}
    if op == "identidad.plain":
        return {"plano": _plain(get("nombre") or "")}
    if op == "identidad.destinatario":
        return {"buzon": _destinatario(get("prompt") or "")}
    if op == "dueno.etiqueta":
        return {"etiqueta": _etiqueta_dueno(get("texto") or "")}
    if op == "dueno.clase":
        etiqueta = (get("etiqueta") or "").lower()
        if etiqueta in ("decisión", "decision"):
            return {"clase": "decisión"}
        if etiqueta == "bloqueo":
            return {"clase": "bloqueo"}
        return {"clase": "encargo"}
    if op == "dueno.es_pregunta":
        return {"pregunta": _es_pregunta(get("texto"))}
    if op == "dueno.exige":
        etiqueta = (get("etiqueta") or "").lower()
        if etiqueta in ("decisión", "decision") and get("escribe_asistente"):
            return {"etiqueta": None}
        if etiqueta in ("decisión", "decision"):
            return {"etiqueta": "decisión"}
        return {"etiqueta": "bloqueo" if etiqueta == "bloqueo" else None}
    if op == "dueno.instruccion":
        asistente, pm = get("asistente") or "", get("pm") or ""
        if pm != asistente:
            return {"texto": None}
        preguntas = [f"{mid}: {texto}" for mid, texto in (get("noleidos") or [])
                     if "[al-dueno]" in (texto or "").lower().replace("ñ", "n")]
        if not preguntas:
            return {"texto": None}
        return {"texto": "asistente: lleva esta pregunta al dueño ahora por el canal directo de tu "
                "harness (notificación al teléfono), con el M-NNN y las opciones: " + "; ".join(preguntas)}
    if op == "resuelto.referencia":
        return {"referencia": _referencia(get("texto"))}
    if op == "resuelto.clave_curso":
        return {"clave": _clave_curso(_referencia_de_carga(get("referencia")))}
    if op == "resuelto.hecho_curso":
        referencia = _referencia_de_carga(get("referencia"))
        clave = _clave_curso(referencia)
        if clave is None:
            return {"evidencia": None}
        objeto = f"{clave['repo']}#{clave['num']}"
        head = clave.get("sha") or ""
        posteriores = [tuple(p) for p in (get("posteriores") or [])]
        mids = {tuple(m) for m in (get("mids") or [])}
        for buzon, mid, _texto in posteriores:
            if (mid, buzon) in mids:
                return {"evidencia": f"encargo en curso {buzon} {mid} para {objeto}@{head}"}
        if head:
            marca = f"[pr:{objeto}@{head}]"
            for buzon, mid, texto in posteriores:
                if marca in (texto or ""):
                    return {"evidencia": f"encargo en curso {buzon} {mid} con {marca}"}
        for pid, pm, viva in (get("devoluciones") or []):
            if viva:
                return {"evidencia": f"devolución vigente {pid} de {pm} en {objeto}@{head}"}
        return {"evidencia": None}
    raise RuntimeError(f"notice op without unit double: {op}")


def _referencia_de_carga(referencia):
    if not isinstance(referencia, dict):
        return None
    if referencia.get("pr"):
        return {"pr": referencia["pr"]}
    if referencia.get("sha"):
        return {"sha": referencia["sha"]}
    if referencia.get("ticket"):
        return {"ticket": referencia["ticket"]}
    return None


# RUST-50 (PUENTE-DOBLE-MOTOR): projection of the `relay motor` bridge ops
# with live Python callers (`core.reposo`, `core.consumer`,
# `launcher.deadline_tick`, `core.turn`, `messaging.reposo_macos`,
# `core.sweep_primitives`). Every op is pure over the payload (window
# clipping, lease decisions, log parsing, notice line shape); effects stay
# in the Python callers. Mirrors `crates/relay-engine/src/puente.rs` op by
# op, so a unitario asserts the same answers the binary gives, without
# spawning it (protocolo-tests). Anything the double does not know fails
# closed like the binary (`op desconocida`).
_VENTANA_CACHE_S = 48.0 * 3600.0


def _pares(payload):
    """`[[ini, fin], …]` of the payload; shapeless pairs are dropped."""
    fuera = []
    for par in payload.get("pares") or ():
        try:
            ini, fin = float(par[0]), float(par[1])
        except (IndexError, TypeError, ValueError):
            continue
        fuera.append((ini, fin))
    return fuera


def _recortar(pares, desde, hasta):
    """Sleep clipped to the window; `[]` with no data."""
    return [(max(ini, desde), min(fin, hasta)) for ini, fin in pares
            if fin > ini and fin > desde and ini < hasta]


def _numero(valor):
    """JSON `u64` or 0; bools are never counts."""
    return valor if isinstance(valor, int) and not isinstance(valor, bool) and valor >= 0 else 0


def _texto(valor):
    return valor if isinstance(valor, str) else ""


def _epoch(fecha: str, hora: str, zona: str):
    """`YYYY-MM-DD HH:MM:SS ±ZZZZ` to epoch seconds; None on bad shape."""
    import datetime as _dt
    try:
        if len(fecha) != 10 or len(hora) != 8 or len(zona) != 5:
            return None
        if fecha[4] != "-" or zona[0] not in ("+", "-"):
            return None
        base = _dt.datetime(int(fecha[0:4]), int(fecha[5:7]), int(fecha[8:10]),
                            int(hora[0:2]), int(hora[3:5]), int(hora[6:8]),
                            tzinfo=_dt.timezone.utc).timestamp()
        signo = 1 if zona[0] == "+" else -1
        return base - signo * (int(zona[1:3]) * 3600 + int(zona[3:5]) * 60)
    except (ValueError, OverflowError):
        return None


def _pelar(token: str) -> str:
    """Trim non-alphanumeric ends, like the binary's `trim_matches`."""
    i, j = 0, len(token)
    while i < j and not token[i].isalnum():
        i += 1
    while j > i and not token[j - 1].isalnum():
        j -= 1
    return token[i:j]


def _duracion(resto: str):
    """Trailing `N secs` of a Sleep line; None without it."""
    previo = None
    for token in resto.split():
        if _pelar(token) == "secs" and previo is not None:
            i, j = 0, len(previo)
            _digito = lambda c: c.isascii() and c.isdigit()
            while i < j and not _digito(previo[i]):
                i += 1
            while j > i and not _digito(previo[j - 1]):
                j -= 1
            crudo = previo[i:j]
            if crudo and all(c.isascii() and c.isdigit() for c in crudo):
                return float(crudo)
            return None
        previo = token
    return None


def _parse_log(texto: str):
    """Epoch pairs of a fixed `pmset -g log` text (same rules as the binary)."""
    pares, abierto = [], None
    for linea in (texto or "").split("\n"):
        partes = linea.split(" ", 3)
        if len(partes) != 4:
            continue
        fecha, hora, zona, cola = partes
        if len(fecha) != 10 or len(hora) != 8 or len(zona) != 5:
            continue
        evento = cola.split(" ", 1)
        if len(evento) != 2:
            continue
        nombre, resto = evento
        if nombre not in ("Sleep", "Wake", "DarkWake"):
            continue
        if len(fecha) < 5 or fecha[4] != "-":
            continue
        momento = _epoch(fecha, hora, zona)
        if momento is None:
            continue
        if nombre == "Sleep":
            secs = _duracion(resto)
            if secs is not None:
                if abierto is not None and momento > abierto:
                    pares.append([abierto, momento])
                fin = momento + secs
                if fin > momento:
                    pares.append([momento, fin])
                abierto = None
            elif abierto is None:
                abierto = momento
        elif abierto is not None:
            if momento > abierto:
                pares.append([abierto, momento])
            abierto = None
    return pares


def _resumen_gate(payload, entrada, datos):
    """`gate <resultado> <corridos>/<fallidos>/<errores>` of the head row."""
    filas = payload.get("filas") or []
    if not isinstance(filas, list):
        filas = []
    proyecto = _texto(entrada.get("project"))
    nombre = proyecto.rsplit("/", 1)[-1]
    pr, head = _numero(datos.get("pr")), _texto(datos.get("pr_head"))
    fila = None
    for candidata in reversed(filas):
        if not isinstance(candidata, dict):
            continue
        sha = candidata.get("sha")
        hv = sha if isinstance(sha, str) else candidata.get("head")
        hv = hv if isinstance(hv, str) else None
        pruebas = candidata.get("junit")
        if pruebas is None:
            pruebas = candidata.get("tests")
        if (candidata.get("proyecto") == nombre and candidata.get("pr") == pr
                and hv == head and isinstance(pruebas, dict)):
            fila = candidata
            break
    if fila is None:
        return "gate sin fila"
    pruebas = fila.get("junit")
    if pruebas is None:
        pruebas = fila.get("tests")
    if isinstance(pruebas, dict):
        primero = pruebas.get("tests")
        if primero is None:
            primero = pruebas.get("corridos")
        return (f"gate {_texto(fila.get('resultado'))} "
                f"{_numero(primero)}/{_numero(pruebas.get('fallidos'))}"
                f"/{_numero(pruebas.get('errores'))}")
    return f"gate {_texto(fila.get('resultado'))} 0/0/0"


def _linea_aviso(payload):
    """One-line notice body; same truncation ladder as the binary."""
    import os as _os
    TOPE = 300
    margen = payload.get("margen") or 0
    tope = TOPE - (margen if isinstance(margen, int) and not isinstance(margen, bool) else 0)
    entrada = payload.get("entrada")
    entrada = entrada if isinstance(entrada, dict) else {}
    datos = payload.get("datos")
    datos = datos if isinstance(datos, dict) else {}
    firmas = [f for f in (payload.get("firmas") or []) if isinstance(f, str)]
    pr = _numero(datos.get("pr"))
    url = f"https://github.com/{_texto(datos.get('pr_repo'))}/pull/{pr}"
    cabeza = _texto(datos.get("pr_head"))
    cabeza12, cabeza7 = cabeza[:12], cabeza[:7]
    billete = _texto(entrada.get("ticket")) or (_texto(entrada.get("id")).split("--")[0])
    pm = _texto(entrada.get("pm")) or "?"
    partes = [f"PR #{pr}", cabeza12, billete, f"PM {pm}",
              _resumen_gate(payload, entrada, datos),
              f"firma {'+'.join(firmas)}"]
    candados = _texto(payload.get("candados"))
    if candados:
        partes.append(candados)
    alcance = _texto(payload.get("alcance"))
    # El puente real serializa la carga a JSON antes de enviarla (`_serializable`):
    # las rutas llegan como texto. El doble recibe la carga cruda, así que una
    # `Path` se lee igual aquí, en un solo punto.
    reporte = payload.get("reporte")
    reporte = _os.fspath(reporte) if isinstance(reporte, _os.PathLike) else reporte
    reporte = reporte if isinstance(reporte, str) else ""
    corto = _os.path.basename(reporte) or ("?" if not reporte else reporte)
    largo = reporte or "?"
    mirar = _texto(payload.get("mirar"))
    decisiones = payload.get("decisiones")
    decisiones = decisiones if isinstance(decisiones, str) else None
    atrasada = payload.get("atrasada")
    atrasada = atrasada if isinstance(atrasada, str) else None
    testigo = _texto(payload.get("token"))
    partes.append(alcance)
    partes.append(f"ver reporte {largo}")
    partes.append(url)
    if decisiones is not None:
        partes.append(f"{'Decisiones fuera del ticket' if mirar else 'decisiones'}: {decisiones}")
    if atrasada:
        partes.append(atrasada)
    if mirar:
        partes.insert(0, "PR listo para revisión:")
        partes.append(f"Qué mirar con sesión: {mirar}")
        raiz = payload.get("root")
        raiz = _os.fspath(raiz) if isinstance(raiz, _os.PathLike) else raiz
        raiz = raiz if isinstance(raiz, str) else ""
        if raiz:
            partes.append(f"Preview: python3 {_texto(payload.get('barrido'))} preview {raiz} --pr {pr}")
        partes.append(testigo)
        return " ".join(partes)
    partes.append(testigo)
    cuerpo = " ".join(partes)
    if len(cuerpo) > tope:
        cuerpo = cuerpo.replace(f" {alcance}", "", 1)
    if len(cuerpo) > tope:
        cuerpo = cuerpo.replace(largo, corto, 1)
    if len(cuerpo) > tope and decisiones is not None:
        cuerpo = cuerpo.replace(f" decisiones: {decisiones}", "", 1)
    if len(cuerpo) > tope:
        cuerpo = cuerpo.replace(cabeza12, cabeza7, 1)
    if len(cuerpo) > tope:
        if candados:
            cola = f"{candados} {url} {testigo}"
            if len(cola) > tope:
                cola = f"{candados} {testigo}"
            cabecera = cuerpo.split(f" {candados} ", 1)[0]
            cuerpo = cabecera[:max(0, tope - len(cola) - 1)].rstrip() + " " + cola
        else:
            cola = f"{url} {testigo}"
            cuerpo = cuerpo[:max(0, tope - len(cola) - 1)].rstrip() + " " + cola
    return cuerpo[:tope]


def _cola(texto, tope):
    """Last log entries, reading at most the tail of `tope` bytes."""
    import json as _json
    crudo = (texto or "").encode("utf-8")
    if len(crudo) > tope:
        corte = len(crudo) - tope
        pos = crudo.find(b"\n", corte)
        crudo = crudo[pos + 1:] if pos >= 0 else b""
    filas = []
    for linea in crudo.decode("utf-8", "replace").split("\n"):
        linea = linea.strip()
        if not linea or len(linea.encode("utf-8")) > tope:
            continue
        try:
            valor = _json.loads(linea)
        except ValueError:
            continue
        if isinstance(valor, dict):
            filas.append(valor)
    return filas


def _arriendo_de(carga):
    """Lease of the payload; None on missing or shapeless content."""
    mapa = carga.get("arriendo")
    if not isinstance(mapa, dict):
        return None
    pid, fin = mapa.get("pid"), mapa.get("fin")
    if not isinstance(pid, int) or isinstance(pid, bool):
        return None
    if not isinstance(fin, (int, float)) or isinstance(fin, bool):
        return None
    return {"pid": pid, "fin": float(fin)}


def _motor(carga: dict) -> dict:
    """Pure projection of the `relay motor` ops (same answers as the binary)."""
    import json as _json
    op = (carga or {}).get("op", "")
    flotar = lambda v: float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else 0.0
    if op == "reloj.minutos":
        desde, hasta = flotar(carga.get("desde")), flotar(carga.get("hasta"))
        dormido = sum(fin - ini for ini, fin in _recortar(_pares(carga), desde, hasta))
        return {"minutos": max(0.0, (hasta - desde - dormido) / 60.0)}
    if op == "reloj.intervalos":
        desde, hasta = flotar(carga.get("desde")), flotar(carga.get("hasta"))
        return {"pares": [list(par) for par in _recortar(_pares(carga), desde, hasta)]}
    if op == "reloj.despertar":
        desde, hasta = flotar(carga.get("desde")), flotar(carga.get("hasta"))
        fines = [fin for _, fin in _recortar(_pares(carga), desde, hasta)]
        return {"despertar": max(fines) if fines else None}
    if op == "plazo.decidir":
        arriendo = _arriendo_de(carga)
        if arriendo is None:
            return {"decision": "sin", "causa": None}
        ahora, vivo = flotar(carga.get("ahora")), bool(carga.get("vivo"))
        vencido = ahora >= arriendo["fin"]
        if not vencido and vivo:
            return {"decision": "vigente", "causa": None}
        return {"decision": "relevo",
                "causa": "plazo vencido" if vencido else "dueño muerto"}
    if op == "plazo.adquirir":
        decision = _motor({"op": "plazo.decidir", "arriendo": carga.get("arriendo"),
                           "ahora": carga.get("ahora"), "vivo": carga.get("vivo")})
        if decision["decision"] == "vigente":
            return {"fin": None}
        return {"fin": flotar(carga.get("ahora")) + flotar(carga.get("plazo_s"))}
    if op == "plazo.renovar":
        actual = _arriendo_de(carga)
        yo = carga.get("yo")
        yo = yo if isinstance(yo, int) and not isinstance(yo, bool) else 0
        if actual is None or actual["pid"] != yo or actual["fin"] != flotar(carga.get("fin")):
            return {"nuevo": None}
        return {"nuevo": flotar(carga.get("ahora")) + flotar(carga.get("plazo_s"))}
    if op == "reposo.parse":
        texto = carga.get("texto")
        return {"pares": _parse_log(texto if isinstance(texto, str) else "")}
    if op == "reposo.seleccionar":
        ahora = flotar(carga.get("ahora"))
        pares = _pares(carga)
        guardado = carga.get("guardado")
        actual = carga.get("waketime")
        actual = actual if isinstance(actual, str) else None
        if actual is not None and isinstance(guardado, dict):
            intervalos = guardado.get("intervalos")
            if isinstance(guardado.get("waketime"), str) and isinstance(intervalos, list):
                limpios = []
                for par in intervalos:
                    try:
                        limpios.append([float(par[0]), float(par[1])])
                    except (IndexError, TypeError, ValueError):
                        continue
                if guardado["waketime"] == actual:
                    return {"pares": limpios, "refrescar": False}
        recientes = _recortar([(float(a), float(b)) for a, b in pares],
                              ahora - _VENTANA_CACHE_S, ahora)
        return {"pares": [list(par) for par in recientes], "refrescar": True}
    if op == "json.acotado":
        texto = carga.get("texto")
        texto = texto if isinstance(texto, str) else ""
        tope = carga.get("tope")
        tope = tope if isinstance(tope, int) and not isinstance(tope, bool) else 0
        if len(texto.encode("utf-8")) > tope:
            return {"valor": None}
        try:
            return {"valor": _json.loads(texto)}
        except ValueError:
            return {"valor": None}
    if op == "json.cola":
        texto = carga.get("texto")
        tope = carga.get("tope")
        tope = tope if isinstance(tope, int) and not isinstance(tope, bool) else 0
        return {"filas": _cola(texto if isinstance(texto, str) else "", tope)}
    if op == "aviso.linea":
        return {"texto": _linea_aviso(carga)}
    if op == "argv.relay":
        if bool(carga.get("negado")):
            return {"argv": None}
        ruta, modulo = carga.get("ruta"), carga.get("modulo")
        import os as _os
        ruta = _os.fspath(ruta) if isinstance(ruta, _os.PathLike) else ruta
        if not isinstance(ruta, str) or not isinstance(modulo, str):
            return {"argv": None}
        args = [a for a in (carga.get("args") or []) if isinstance(a, str)]
        return {"argv": ["python3", ruta, modulo] + args}
    if op == "pid.clasificar":
        return {"viva": _pid_viva(carga)}
    if op == "procesos.parsear_tabla":
        return {"tabla": _tabla_de(carga.get("texto") if isinstance(carga.get("texto"), str) else "")}
    if op == "procesos.script_en":
        return {"dentro": _script_en(carga)}
    if op == "procesos.por_ejecutable":
        return {"pid": _por_ejecutable(carga)}
    if op == "procesos.base":
        return {"base": _base_de(carga.get("comando") if isinstance(carga.get("comando"), str) else "")}
    if op == "reserva.titulo":
        return {"titulo": _reserva_titulo(carga)}
    if op == "reserva.vencida":
        return {"vencida": _reserva_vencida(carga)}
    if op == "reserva.accion":
        return {"accion": _reserva_accion(carga)}
    if op == "reserva.motivo_incierto":
        return {"motivo": _reserva_motivo(carga)}
    if op == "worktree.gitdir_de":
        return {"sufijo": _gitdir_de(carga)}
    if op == "worktree.validar":
        return _worktree_validar(carga)
    if op == "worktree.barrido":
        return _worktree_barrido(carga)
    if op == "cupo.puede_lanzar":
        return _cupo_puede(carga)
    if op == "procesos.contar_relay":
        return {"n": _contar_relay(carga)}
    if op == "adoptar.filtrar":
        return {"adoptadas": _adoptar_filtrar(carga)}
    if op == "skill.decidir":
        return _skill_decidir(carga)
    if op == "skill.destino":
        return _skill_destino(carga)
    if op == "skill.texto":
        return {"texto": _skill_texto(carga.get("sha") or "", carga.get("mds") or [])}
    if op == "skill.mds":
        return {"mds": _skill_mds(carga.get("diff") or "")}
    if op == "skill.binario_viejo":
        return {"mensaje": _skill_binario_viejo(carga.get("detalle") or "")}
    if op == "skill.cambio_ajeno":
        cargados = set(carga.get("cargados") or [])
        tocados = set(str(carga.get("diff") or "").splitlines())
        return {"ajeno": bool(carga.get("ok")) and not (cargados & tocados)}
    if op == "skill.vigentes":
        puntero = carga.get("puntero") or ""
        return {"vigentes": [_skill_vigente(it, puntero) for it in (carga.get("items") or [])]}
    if op == "skill.snapshot":
        return {"existe": False, "ruta": "", "podados": 0}
    if op == "skill.publicar":
        return {"ok": True}
    if op == "caza.rojo":
        return {"rojo": _caza_rojo(carga.get("campos") or [])}
    if op == "caza.hash":
        import hashlib as _hl
        return {"head": _hl.sha256(str(carga.get("literal") or "").encode()).hexdigest()}
    if op == "caza.veredicto":
        return _caza_veredicto(carga.get("texto") or "")
    if op == "caza.suprimido":
        texto = str(carga.get("texto") or "")
        return {"suprimido": any(t in texto for t in (carga.get("tickets") or []))}
    if op == "caza.texto":
        return {"texto": "[bloqueo] caza %s: %s (%s)" % (carga.get("clave") or "",
                                                         carga.get("sintoma") or "",
                                                         carga.get("causa") or "")}
    if op == "caza.recortar":
        ev = list(carga.get("evidencias") or [])
        tope = carga.get("tope") or 0
        n = len(ev)
        if n > tope:
            ev = ev[n - tope:]
        return {"evidencias": ev,
                "recorte": "Delta recortado a las %d filas más recientes de %d." % (tope, n)}
    if op == "despertar.registrar":
        return _despertar_registrar(carga)
    if op == "despertar.anunciados":
        return _despertar_anunciados(carga)
    if op == "despertar.ultimo":
        return _despertar_ultimo(carga)
    if op == "despertar.ronda":
        return _despertar_ronda(carga)
    if op == "despertar.cuota_atender":
        return _despertar_cuota_atender(carga)
    raise RuntimeError(f"motor: op desconocida ({op})")


def _despertar_cuota_atender(carga):
    """Mirror of `despertar_cuota::cuota_atender`: one mark per episode."""
    if isinstance(carga.get("marca"), dict):
        return {"creada": False}
    sesiones = list(carga.get("sesiones") or [])
    vistos = [s for s in sesiones if s]
    reanudar = carga.get("reanudar") or ""
    texto = (f"[aviso] cuota de {carga.get('harness')} agotada; se reanuda "
             f"{_iso_segundos(reanudar)}; {len(sesiones)} devs murieron sin entregar: "
             f"{', '.join(vistos) if vistos else '(ninguno)'}")
    return {"creada": True, "texto": texto,
            "marca": {"harness": carga.get("harness"), "hasta": reanudar, "sesiones": sesiones}}


def _iso_segundos(iso):
    """Mirror of `despertar_cuota::iso_segundos`: drop the fraction of seconds."""
    fecha, t, cuerpo = iso.partition("T")
    if not t:
        return iso
    z = max(cuerpo.rfind("+"), cuerpo.rfind("-"))
    if z < 8:
        z = cuerpo.rfind("Z")
    if z < 0:
        return iso
    return f"{fecha}T{cuerpo[:z].split('.')[0]}{cuerpo[z:]}"


# RUST-56 (SKILL-AL-DIA): projection of the skill/caza decisions the thin
# bridges call in unit tests. Mirrors `relay-dist::skill/entradas` and
# `relay-engine::caza` op by op; the real binary stays the source of truth.
def _skill_vigente(item: dict, puntero: str) -> bool:
    texto = (item or {}).get("texto")
    if texto is None:
        return False
    if (item or {}).get("es_proyecto"):
        return any(l.strip() == puntero.strip() for l in str(texto).splitlines())
    return str(texto).strip() == str((item or {}).get("contenido") or "").strip()


def _skill_mds(diff: str) -> list:
    vistos = sorted({l.strip() for l in str(diff).splitlines()
                     if l.strip() and l.strip().endswith(".md")})
    return vistos


def _skill_texto(sha: str, mds) -> str:
    mds = [str(m) for m in (mds or [])]
    resto = [m for m in mds if m != "SKILL.md"]
    if resto:
        return "[aviso] skill actualizada a %s: relee SKILL.md y %s" % (sha, ", ".join(resto))
    if "SKILL.md" in mds:
        return "[aviso] skill actualizada a %s: relee SKILL.md" % sha
    return ""


def _skill_binario_viejo(detalle: str) -> str:
    primera = str(detalle).splitlines()[0].strip() if str(detalle).strip() else "falló"
    return "binario de la skill viejo: %s" % primera


def _skill_decidir(carga: dict) -> dict:
    foto = carga.get("foto") or {}
    marca = carga.get("marca") or None
    if marca == "":
        marca = None
    head = foto.get("head") or ""
    remoto = foto.get("remoto") or ""
    rama = foto.get("rama") or ""
    limpio = foto.get("limpio", True)
    atras = foto.get("atras") or 0
    adelante = foto.get("adelante") or 0
    esperado = foto.get("esperado")
    if atras == 0:
        return {"decision": "al_dia", "recompilar": marca != head}
    if rama != "main" and esperado == remoto:
        return {"decision": "al_dia", "recompilar": False}
    if rama != "main":
        nombre = "detached HEAD" if rama == "HEAD" else rama
        causa = "otra rama %s" % nombre
        return {"decision": "rechazo", "causa": causa,
                "mensaje": "[bloqueo] skill atrasada en %d commits y no se puede avanzar: %s" % (atras, causa)}
    if not limpio:
        return {"decision": "rechazo", "causa": "cambios locales",
                "mensaje": "[bloqueo] skill atrasada en %d commits y no se puede avanzar: cambios locales" % atras}
    if adelante and adelante > 0:
        return {"decision": "rechazo", "causa": "divergencia",
                "mensaje": "[bloqueo] skill atrasada en %d commits y no se puede avanzar: divergencia" % atras}
    return {"decision": "avanzar"}


def _skill_merge_ok(filas, sha: str) -> bool:
    propias = [f for f in (filas or [])
               if isinstance(f, dict) and f.get("sha") == sha and f.get("etapa") == "mergear"]
    if not propias:
        return False
    if any(f.get("resultado") == "ok" for f in propias):
        return True
    totales = {(str(f.get("ticket")), str(f.get("pr")))
               for f in (filas or [])
               if isinstance(f, dict) and f.get("etapa") == "mergear-total"
               and f.get("resultado") == "ok"
               and (f.get("ticket") is not None or f.get("pr") is not None)}
    return any((str(f.get("ticket")), str(f.get("pr"))) in totales for f in propias)


def _skill_destino(carga: dict) -> dict:
    head = carga.get("head") or ""
    remoto = carga.get("remoto") or ""
    if carga.get("forzar") or not (carga.get("cadena") or []):
        return {"destino": remoto, "retenida": None, "mensaje": ""}
    for sha in (carga.get("cadena") or []):
        if _skill_merge_ok(carga.get("filas") or [], sha):
            retenida = None if sha == remoto else sha
            if retenida is None:
                return {"destino": sha, "retenida": None, "mensaje": ""}
            corto_r = str(retenida)[:12]
            corto_m = str(remoto)[:12]
            return {"destino": sha, "retenida": retenida,
                    "mensaje": "skill retenida en %s: main %s sin veredicto de `mergear`; "
                               "`relay skill_al_dia --forzar` o el próximo `mergear` la instalan"
                               % (corto_r, corto_m)}
    return {"destino": head, "retenida": head,
            "mensaje": "skill retenida en %s: main %s sin veredicto de `mergear`; "
                       "`relay skill_al_dia --forzar` o el próximo `mergear` la instalan"
                       % (str(head)[:12], str(remoto)[:12])}


def _caza_rojo(campos) -> bool:
    texto = " ".join(str(c) for c in (campos or [])).lower()
    return any(p in texto for p in ("rojo", "error", "interrumpido", "interrumpida", "failed", "fallo"))


def _caza_veredicto(texto: str) -> dict:
    import json as _json
    try:
        valor = _json.loads(texto)
    except ValueError:
        return {"valido": False, "hallazgos": [], "detalle": "veredicto ausente o inválido"}
    if not isinstance(valor, list):
        return {"valido": False, "hallazgos": [], "detalle": "el veredicto debe ser una lista"}
    for h in valor:
        if not isinstance(h, dict) or any(h.get(c) is None for c in
                                          ("clave", "sintoma", "evidencia_literal",
                                           "causa_probable", "nuevo_o_repetido")):
            return {"valido": False, "hallazgos": [], "detalle": "hallazgo incompleto"}
    return {"valido": True, "hallazgos": valor, "detalle": ""}



# Bounded D-329 exception (owner decision 2026-12-07-d329-excepcion-lote-preview.md, decision 1): these 4 trivially-pure despertar ops stay as a temporary bridge while the tramo lasts; removed at RUST-55 close. Mirrors `relay-engine` (`despertar.rs`, `despertar_log.rs`) op by op (same wire names, same pure answers); the real binary stays the source of truth. The log append/read of `registrar`, `anunciados` and `ultimo` runs here over tempdir fixtures, like the binary over the real mailbox; `ronda` is pure over the payload.
_DESPERTAR_COLA_BYTES = 256 * 1024
_DESPERTAR_ETIQUETA = re.compile(r"^\[([^\]]+)\]")
_DESPERTAR_AGRUPABLES = frozenset({"aviso", "oportunidades"})


def _despertar_estampa(ahora, desplazamiento) -> str:
    import datetime as _dt
    try:
        zona = _dt.timezone(_dt.timedelta(seconds=int(desplazamiento)))
    except (TypeError, ValueError):
        zona = _dt.timezone.utc
    try:
        momento = _dt.datetime.fromtimestamp(float(ahora), tz=zona)
    except (TypeError, ValueError, OverflowError, OSError):
        momento = _dt.datetime.fromtimestamp(0, tz=zona)
    return momento.strftime("%Y-%m-%d %H:%M %z")


def _despertar_parsear_estampa(texto):
    import datetime as _dt
    try:
        momento = _dt.datetime.strptime(texto, "%Y-%m-%d %H:%M %z")
    except (TypeError, ValueError):
        return None
    return momento.timestamp()


def _despertar_ruta_log(root) -> str | None:
    if not isinstance(root, str) or not root:
        return None
    return os.path.join(root, ".wakes.log")


def _despertar_registrar(carga: dict) -> dict:
    ruta = _despertar_ruta_log(carga.get("root"))
    if ruta is None:
        raise RuntimeError("despertar: no registra (raíz vacía)")
    try:
        desplazamiento = int(carga.get("desplazamiento") or 0)
    except (TypeError, ValueError):
        desplazamiento = 0
    linea = (f"{_despertar_estampa(carga.get('ahora') or 0.0, desplazamiento)}"
             f" {carga.get('pm') or ''} {carga.get('que') or ''}\n")
    with open(ruta, "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(linea)
        f.flush()
    return {"ok": True}


def _despertar_contenido(carga: dict) -> str:
    ruta = _despertar_ruta_log(carga.get("root"))
    if ruta is None:
        return ""
    try:
        with open(ruta, encoding="utf-8") as f:
            return f.read()
    except OSError:
        return ""


def _despertar_anunciados(carga: dict) -> dict:
    pm, sid = carga.get("pm") or "", carga.get("sid") or ""
    ids: set[str] = set()
    no_despertable = False
    for linea in _despertar_contenido(carga).splitlines():
        partes = linea.split()
        if len(partes) <= 6 or partes[3] != pm:
            continue
        if partes[4] == "woke" and partes[5] == sid:
            ids.update(partes[7:])
        elif partes[4] == "skipped:" and partes[5] == sid and partes[6] == "no":
            no_despertable = True
    return {"ids": sorted(ids), "no_despertable": no_despertable}


def _despertar_ultimo(carga: dict) -> dict:
    pm = carga.get("pm") or ""
    crudo = _despertar_contenido(carga).encode("utf-8", "replace")
    cola = crudo if len(crudo) <= _DESPERTAR_COLA_BYTES else crudo[len(crudo) - _DESPERTAR_COLA_BYTES:]
    for linea in cola.decode("utf-8", "replace").splitlines()[::-1]:
        partes = linea.split()
        if len(partes) > 6 and partes[3] == pm and partes[4] == "woke":
            ts = _despertar_parsear_estampa(" ".join(partes[:3]))
            if ts is not None:
                return {"ts": ts}
    return {"ts": None}


def _despertar_es_agrupable(texto) -> bool:
    m = _DESPERTAR_ETIQUETA.match(texto or "")
    return (m.group(1).lower() if m else "") in _DESPERTAR_AGRUPABLES


def _despertar_ronda(carga: dict) -> dict:
    mensajes = carga.get("mensajes") if isinstance(carga.get("mensajes"), list) else []
    if not mensajes:
        return {"directiva": "NadaNuevo", "nuevos": []}
    sid = carga.get("sid")
    if not isinstance(sid, str):
        return {"directiva": "SinSesion", "nuevos": []}
    anunciados = {a for a in (carga.get("anunciados") or []) if isinstance(a, str)}
    nuevos = [m.get("id") for m in mensajes
              if isinstance(m, dict) and isinstance(m.get("id"), str)
              and m.get("id") not in anunciados]
    contenido = _despertar_contenido(carga)
    pm = carga.get("pm") or ""
    no_ya = any(len(p := linea.split()) > 6 and p[3] == pm and p[4] == "skipped:"
                and p[5] == sid and p[6] == "no"
                for linea in contenido.splitlines())
    try:
        ahora = float(carga.get("ahora") or 0.0)
    except (TypeError, ValueError):
        ahora = 0.0
    try:
        ventana_s = float(carga.get("ventana_s") or 0.0)
    except (TypeError, ValueError):
        ventana_s = 0.0
    desp = carga.get("despertable", True)
    if not isinstance(desp, bool):
        desp = True
    if not desp:
        return {"directiva": "NoDespertableYa" if no_ya else "NoDespertable",
                "nuevos": nuevos}
    if not nuevos:
        return {"directiva": "NadaNuevo", "nuevos": []}
    ultimo = _despertar_ultimo({**carga, "pm": pm}).get("ts")
    if (ventana_s > 0.0 and ultimo is not None and ahora - ultimo < ventana_s
            and all(_despertar_es_agrupable(m.get("texto") if isinstance(m, dict) else "")
                    for m in mensajes)):
        return {"directiva": "Agrupado", "nuevos": nuevos}
    if carga.get("ocupada") is True:
        return {"directiva": "Ocupada", "nuevos": nuevos}
    return {"directiva": "Entregar", "nuevos": nuevos}


# RUST-51 (PUENTE-DOBLE-SUPERVISOR): projection of the supervisor/quota/adopt
# ops the live Python bridges call in unit tests. Mirrors `relay-engine`
# (`supervisor.rs`, `cupo.rs`, `adoptar.rs`) op by op (same wire names, same
# pure answers); the real binary stays the source of truth. Anything that
# touches disk or processes (kill, `ps`, pid files, the mtime) lives in the
# Python bridges, never here: this only decides over the given payload.
def _pid_viva(carga: dict) -> bool:
    pid = carga.get("pid")
    if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0:
        return False
    kill = carga.get("kill")
    if kill == "ausente":
        return False
    if kill == "permiso":
        return True
    estado = carga.get("estado")
    return not (isinstance(estado, str) and estado.startswith("Z"))


def _tabla_de(texto: str) -> dict:
    tabla = {}
    for linea in texto.splitlines():
        partes = linea.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        tabla[str(pid)] = [ppid, partes[2]]
    return tabla


def _base_de(comando: str) -> str:
    trozos = (comando or "").split()
    if not trozos:
        return ""
    base = trozos[0].replace("\\", "/").rsplit("/", 1)[-1].lower()
    return base[:-4] if base.endswith(".exe") else base


def _script_en(carga: dict) -> bool:
    comando = carga.get("comando")
    top = carga.get("top")
    if not isinstance(comando, str) or not isinstance(top, str):
        return False
    trozos = comando.split()
    if not trozos or not top:
        return False
    candidatos = [trozos[0]]
    for trozo in trozos[1:]:
        if not trozo.startswith("-"):
            candidatos.append(trozo)
            break
    reales = carga.get("reales")
    reales = dict(reales) if isinstance(reales, dict) else {}
    import os as _os
    for trozo in candidatos:
        if not trozo.startswith("/"):
            continue
        real = reales.get(trozo, trozo)
        if not isinstance(real, str):
            continue
        if real == top or real.startswith(top + _os.sep):
            return True
    return False


def _por_ejecutable(carga: dict) -> int | None:
    propios = frozenset(a for a in (carga.get("ejecutables") or []) if isinstance(a, str))
    tabla = carga.get("tabla")
    if isinstance(tabla, list):
        tabla = _tabla_de("\n".join(l for l in tabla if isinstance(l, str)))
    if not isinstance(tabla, dict) or not propios:
        return None
    yo = carga.get("yo")
    if isinstance(yo, bool) or not isinstance(yo, int) or yo <= 1:
        return None
    pid, vistos = yo, set()
    while isinstance(pid, int) and not isinstance(pid, bool) and pid > 1 and pid not in vistos:
        vistos.add(pid)
        try:
            entrada = tabla.get(str(pid))
        except AttributeError:
            return None
        if not isinstance(entrada, (list, tuple)) or len(entrada) != 2:
            return None
        ppid, comando = entrada
        if _base_de(comando if isinstance(comando, str) else "") in propios:
            return pid
        if isinstance(ppid, bool) or not isinstance(ppid, int) or ppid <= 1 or ppid == pid:
            return None
        pid = ppid
    return None


def _reserva_titulo(carga: dict) -> str:
    base = f"dev {carga.get('ticket')} [{carga.get('id')}]"
    intentos = carga.get("intentos")
    intentos = intentos if isinstance(intentos, int) and not isinstance(intentos, bool) else 0
    return f"{base} #{intentos}" if intentos >= 1 else base


def _reserva_vencida(carga: dict) -> bool:
    def numero(valor):
        return valor if isinstance(valor, (int, float)) and not isinstance(valor, bool) else None
    ahora, limite = numero(carga.get("ahora")), numero(carga.get("limite"))
    ahora = ahora if ahora is not None else 0.0
    limite = limite if limite is not None else 0.0
    inicio = numero(carga.get("cli_desde"))
    if inicio is not None:
        return ahora - inicio >= limite
    if carga.get("fase") in ("reservado", "preparado"):
        return True
    mtime = numero(carga.get("mtime"))
    return False if mtime is None else ahora - mtime >= limite


def _reserva_accion(carga: dict) -> str:
    seguro = bool(carga.get("seguro"))
    intentos = carga.get("intentos")
    intentos = intentos if isinstance(intentos, int) and not isinstance(intentos, bool) else 0
    maximos = carga.get("maximos")
    maximos = maximos if isinstance(maximos, int) and not isinstance(maximos, bool) else 0
    if not seguro or intentos >= maximos or not bool(carga.get("vencida")):
        return "retener"
    return "devolver"


def _reserva_motivo(carga: dict) -> str:
    fase = carga.get("fase")
    fase = fase if isinstance(fase, str) and fase else "desconocida"
    return (f"el lanzador terminó en fase {fase} sin sesión; "
            "reserva retenida, requiere reconciliación")


def _gitdir_de(carga: dict) -> str | None:
    texto = carga.get("texto")
    if not isinstance(texto, str) or not texto.startswith("gitdir: "):
        return None
    return texto[8:]


def _worktree_validar(carga: dict) -> dict:
    directory = carga.get("directory")
    datos = carga.get("datos")
    valida = isinstance(datos, dict) and datos.get("directory") == directory
    if valida:
        return {"valida": True, "error": None}
    return {"valida": False, "error": "metadata de worktree inconsistente"}


def _worktree_barrido(carga: dict) -> dict:
    estado = carga.get("estado") or ""
    terminal = carga.get("terminal") is True
    integrada = carga.get("integrada") is True
    if not terminal:
        accion = "keep"
    elif estado == "delivered" and integrada:
        accion = "close"
    elif estado == "superseded":
        accion = "discard"
    elif estado in ("closed", "descartado", "dropped"):
        accion = "remove"
    else:
        accion = "keep"
    return {"accion": accion}


def _cupo_puede(carga: dict) -> dict:
    tope = carga.get("tope")
    tope = tope if isinstance(tope, int) and not isinstance(tope, bool) else 0
    conteo = carga.get("conteo")
    conteo = {k: v for k, v in conteo.items() if isinstance(v, int)} \
        if isinstance(conteo, dict) else {}
    yo = carga.get("yo")
    yo = yo if isinstance(yo, str) else ""
    demanda = carga.get("demanda")
    demanda = set(a for a in demanda if isinstance(a, str)) \
        if isinstance(demanda, list) else set()
    disco = carga.get("disco_libre_gb")
    disco = disco if type(disco) in (int, float) else float("inf")
    piso = carga.get("disco_min_gb")
    piso = piso if type(piso) in (int, float) else 20
    if disco < piso:
        return {"puede": False, "razon": f"free disk {disco:g} GB < {piso:g} GB"}
    if bool(carga.get("memoria_baja")):
        return {"puede": False, "razon": "low memory"}
    total = sum(conteo.values())
    if total >= tope:
        return {"puede": False, "razon": f"sin cupo de máquina ({total}/{tope})"}
    proyectos = max(len(conteo), 1)
    parte = tope / proyectos
    propios = conteo.get(yo, 0)
    if propios < parte:
        return {"puede": True, "razon": None}
    for otra, vivos in conteo.items():
        if otra != yo and vivos < parte and otra in demanda:
            return {"puede": False,
                    "razon": f"parte justa llena ({propios:g}/{parte:g}) y {_corto_nombre(otra)} espera"}
    return {"puede": True, "razon": None}


def _corto_nombre(ruta: str) -> str:
    return ruta.rsplit("/", 1)[-1].removesuffix("-gestion")


def _contar_relay(carga: dict) -> int:
    return sum(isinstance(c, str) and any(t.endswith("relay.py") or _base_de(t) == "relay"
                                          for t in c.split())
               for c in carga.get("comandos") or [])


def _adoptar_filtrar(carga: dict) -> list:
    candidatos = carga.get("candidatos")
    candidatos = [c for c in candidatos if isinstance(c, dict)] \
        if isinstance(candidatos, list) else []
    vivos = carga.get("vivos")
    vivos = {str(k): bool(v) for k, v in vivos.items()} \
        if isinstance(vivos, dict) else {}
    conocidos = carga.get("conocidos")
    conocidos = set(a for a in conocidos if isinstance(a, str)) \
        if isinstance(conocidos, list) else set()
    adoptadas = []
    for candidato in candidatos:
        sesion = candidato.get("sesion")
        pid = candidato.get("pid")
        if not isinstance(sesion, str) or not sesion:
            continue
        if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 0:
            continue
        if sesion in conocidos or sesion in adoptadas:
            continue
        if vivos.get(str(pid)):
            adoptadas.append(sesion)
    return adoptadas


# RUST-43 (PUENTE-DOBLE-RULES): projection of the `relay rules` ops the live
# Python bridges call in unit tests. Mirrors `relay-rules` op by op (same wire
# names, same pure answers); the real binary stays the source of truth.
# Anything that gathers (git, thresholds, lock scan) lives in the Python
# bridges, never here: this only decides over the given payload.
# `presign.chequear` and `files.nucleo` have no unit double: the former is
# covered by `@integracion` tests with the real binary, the latter needs git.
# RUST-84B (R6): `signatures.py` delega cada detector en el binario.
# Los dobles de unidad NO calculan firmas: responden "sin firma" para que
# archivar (`_firmas_sesion`) no lance procesos. `guard_unparsed` se borró
# (R6, sin llamadores en producción); la paridad de los detectores vive en
# `crates/relay-observe/tests/firmas.rs` (tests en línea, sin snapshots).
_FIRMAS_CONTEO = frozenset({"signatures guard_first_seen"})


def _signatures(subcomando: str) -> dict:
    return {"n": 0} if subcomando in _FIRMAS_CONTEO else {"firmas": []}


def _rules(carga: dict) -> dict:
    import fnmatch as _fnmatch

    op = (carga or {}).get("op", "")
    if op == "files.neto":
        neto = 0
        for linea in (carga.get("numstat") or "").splitlines():
            partes = linea.split("\t")
            if len(partes) != 3 or not partes[2].endswith(".py"):
                continue
            if "-" in partes[0] or "-" in partes[1]:
                continue
            if "tests" in partes[2].split("/"):
                continue
            try:
                neto += int(partes[0]) - int(partes[1])
            except ValueError:
                continue
        return {"neto": neto}
    if op == "files.renames":
        base = {}
        for linea in (carga.get("name_status") or "").splitlines():
            partes = linea.split("\t")
            if (len(partes) == 3 and partes[0][:1] == "R"
                    and partes[0][1:].isdigit()):
                base[partes[1]] = partes[2]
        agregados, presentes = set(), set()
        for linea in (carga.get("movidos_status") or "").splitlines():
            partes = linea.split("\t")
            if len(partes) == 2:
                (agregados if partes[0] == "A" else presentes).add(partes[1])
        tabla = carga.get("tabla") or {}
        for viejo, destino in tabla.items():
            paquete, nuevo = destino[0], destino[1]
            vieja = "scripts/" + viejo.replace(".", "/") + ".py"
            nueva = f"scripts/{paquete}/{'__init__' if nuevo == '__init__' else nuevo}.py"
            if nueva in agregados and vieja in presentes and vieja not in base:
                base[vieja] = nueva
        return {"renames": base}
    if op == "diff.parsear":
        archivos: dict = {}
        actual = None
        for linea in (carga.get("diff") or "").splitlines():
            if linea.startswith("diff --git "):
                resto = linea[len("diff --git "):]
                i = resto.find(" a/")
                tras = resto[i + 3:] if i >= 0 else resto
                j = tras.find(" b/")
                actual = tras[:j] if j >= 0 else tras
                archivos.setdefault(actual, {"added": [], "removed": [], "hunks": []})
            elif actual is not None and linea.startswith("+") and not linea.startswith("+++"):
                archivos[actual]["added"].append(linea[1:])
            elif actual is not None and linea.startswith("-") and not linea.startswith("---"):
                archivos[actual]["removed"].append(linea[1:])
        return {"archivos": archivos}
    if op == "red.solo_prosa":
        cambiados = list(carga.get("cambiados") or [])
        return {"solo_prosa": bool(cambiados) and all(p.endswith(".md") for p in cambiados)}
    if op == "red.es_test":
        globs = [g.strip() for g in (carga.get("globs") or "").split(",") if g.strip()]
        return {"es_test": any(_fnmatch.fnmatchcase(carga.get("ruta") or "", g) for g in globs)}
    if op == "red.pruebas_en_diff":
        globs = [g.strip() for g in (carga.get("globs") or "").split(",") if g.strip()]
        rutas = []
        for linea in (carga.get("diff") or "").splitlines():
            if not linea.startswith("diff --git "):
                continue
            resto = linea[len("diff --git "):]
            i = resto.find(" a/")
            tras = resto[i + 3:] if i >= 0 else resto
            j = tras.find(" b/")
            ruta = tras[:j] if j >= 0 else tras
            if ruta not in rutas and any(_fnmatch.fnmatchcase(ruta, g) for g in globs):
                rutas.append(ruta)
        return {"rutas": rutas}
    if op == "red.tests_del_pr":
        globs = [g.strip() for g in (carga.get("globs") or "").split(",") if g.strip()]
        en_head = set(carga.get("en_head") or [])
        soporte = lambda p: p.rsplit("/", 1)[-1].startswith(("__init__.", "conftest."))
        candidatos = sorted({p for p in (carga.get("cambiados") or [])
                             if any(_fnmatch.fnmatchcase(p, g) for g in globs)
                             and not soporte(p)})
        return {"tests": [p for p in candidatos if p in en_head]}
    if op == "red.ruta_solo_tests":
        globs = [g.strip() for g in (carga.get("globs") or "").split(",") if g.strip()]
        cambiados = list(carga.get("cambiados") or [])
        ok = (bool(carga.get("hay_tests_glob")) and bool(cambiados)
              and all(any(_fnmatch.fnmatchcase(p, g) for g in globs) for p in cambiados))
        return {"solo_tests": ok}
    if op == "deuda.topes":
        import gate.boundary as frontera
        topes = [[ruta, int(detalle)]
                 for (regla, ruta, detalle) in frontera.parse_deuda(carga.get("deuda_txt") or "")
                 if regla == "R5" and str(detalle).isdigit()]
        return {"topes": topes}
    if op == "locks.veredicto":
        if not carga.get("hay_borrados"):
            return {"veredicto": "verde"}
        motivo = (carga.get("motivo") or "").strip()
        if not motivo:
            resumen = carga.get("resumen") or ""
            return {"veredicto": "rechazo",
                    "texto": f"candados: el PR borra {resumen} sin justificación. "
                             "Si la baja es intencional (refactor, limpieza, cambio de "
                             "comportamiento), repite con --candados-ok \"<motivo>\" "
                             "y el motivo queda en el recibo"}
        return {"veredicto": "con_motivo", "motivo": motivo}
    raise RuntimeError(f"rules op without unit double: {op} (mark the test @integracion)")


# RUST-62 (PUENTE-DOBLE-REGISTER-PR): projection of the `relay request
# register-pr` ops the live Python bridges call in unit tests. Mirrors the
# ported decision core op by op (same wire names, same pure answers); the real
# binary stays the source of truth (behavioral parity in
# `crates/relay-request/tests/register_pr.rs`). Anything that gathers (git,
# gh, receipts, launch log, line state) lives in the Python bridges, never
# here: this only decides over the given payload.
_FINAL_PR = frozenset({"descartado", "superseded", "dropped", "closed"})
_SIN_ENTREGA_PR = frozenset({"descartado", "superseded", "dropped"})
_ILEGIBLE_PR = "<ilegible>"
_MOTIVO_SHA_REVISADO = "el SHA revisado no corresponde al head real del PR"
_REGLA_REINTENTABLE = "registrar"


def _ticket_lite(recibo: dict, por_id: dict):
    if recibo.get("ticket"):
        return recibo["ticket"]
    return por_id.get(recibo.get("id"))


def _rama_de_recibos(recibos: list, por_id: dict, ticket):
    for datos in recibos or []:
        if _ticket_lite(datos, por_id) != ticket or datos.get("estado") in _FINAL_PR:
            continue
        pr = datos.get("pr") or datos.get("pr_abierta")
        rama = (datos.get("pr_rama") or datos.get("pr_abierta_rama")
                or datos.get("rama"))
        if pr and rama:
            return rama, pr
    return None


def _ajenas_de(carga: dict) -> list:
    lanzamientos = {e["id"]: e for e in (carga.get("lanzamientos") or [])
                    if e.get("id")}
    por_id = {pid: e["ticket"] for pid, e in lanzamientos.items()
              if e.get("ticket")}
    pid = carga.get("pid")
    por_recibo = {d.get("id"): d for d in (carga.get("recibos") or [])
                  if d.get("id")}
    propios = por_recibo.get(pid, {})
    ticket = propios.get("ticket") or por_id.get(pid) or pid
    propia_rama = lanzamientos.get(pid, {}).get("rama") or propios.get("rama")
    malos = set(carga.get("ilegibles") or [])
    por_rama = {}
    for otro, e in lanzamientos.items():
        rama = e.get("rama")
        if otro == pid or not rama:
            continue
        et = e.get("ticket")
        if et == ticket or (et or por_id.get(otro)) == ticket:
            estado = por_recibo.get(otro, {}).get("estado")
            por_rama[rama] = (otro, _ILEGIBLE_PR if otro in malos else estado)
    for otro, d in por_recibo.items():
        rama = d.get("rama")
        if (otro != pid and otro not in lanzamientos and rama
                and d.get("ticket") == ticket):
            por_rama[rama] = (otro, d.get("estado"))
    encontradas = []
    for pr in (carga.get("pulls") or []):
        rama, cabeza = pr.get("rama"), pr.get("cabeza")
        if propia_rama and rama == propia_rama:  # la propia PR nunca es ajena
            continue
        pedido, estado = por_rama.get(rama, (None, None))
        if pedido is None and cabeza != carga.get("sha"):
            continue
        encontradas.append({"numero": pr["numero"], "rama": rama,
                            "pedido": pedido, "estado": estado})
    return encontradas


def _exigir_pr(carga: dict) -> dict:
    ticket, sha, propia = carga.get("ticket"), carga.get("sha"), carga.get("propia")
    cierres = []
    for a in (carga.get("ajenas") or []):
        pr, pedido, estado = a["numero"], a.get("pedido"), a.get("estado")
        if propia is not None and pr == propia:
            continue
        if estado == _ILEGIBLE_PR:
            return {"error":
                    f"no se pudo leer el estado del pedido {pedido} del ticket {ticket}; "
                    "no se cierra ni se abre otra PR"}
        if pedido is not None and estado in _SIN_ENTREGA_PR:
            cierres.append({"pr": pr, "pedido": pedido})
            continue
        if pedido is not None:
            return {"error":
                    f"el ticket {ticket} ya tiene la PR #{pr} abierta por el pedido {pedido}, "
                    "que sigue vivo; descarta uno de los dos pedidos; no se abre otra PR"}
        return {"error":
                f"la PR #{pr} ya tiene la cabeza {sha}; ciérrala o registra esa; "
                "no se abre otra PR"}
    return {"cierres": cierres}


def _motivo_espera_pr(carga: dict) -> dict:
    if carga.get("estado") != "delivered" or carga.get("pr"):
        return {"ninguno": True}
    linea = carga.get("linea")
    if not linea:
        return {"ninguno": True}  # PR por pedido: `aplica` siempre da verdadero
    pendientes = int(carga.get("pendientes_sin_este") or 0)
    if pendientes:
        n = pendientes
        return {"motivo": f"línea {linea} con {n} pedido{'s' if n > 1 else ''} sin integrar",
                "pm": False}
    if carga.get("linea_pr") is not None and not carga.get("linea_corrige"):
        return {"ninguno": True}  # la línea está congelada por su PR
    if not carga.get("linea_existe"):
        return {"motivo": f"pedido huérfano: línea {linea} sin registro", "pm": True}
    if carga.get("linea_estado") in ("closed", "discarded"):
        return {"motivo": f"línea {linea} cerrada sin PR", "pm": True}
    if not carga.get("integrada"):
        return {"motivo": f"pedido {carga.get('pid')} sin integrar en la línea {linea}",
                "pm": False}
    return {"ninguno": True}


def _register_pr(carga: dict) -> dict:
    op = (carga or {}).get("op", "")
    if op == "es_reintentable":
        regla, motivo = carga.get("regla"), carga.get("motivo")
        return {"reintentable": bool(regla == _REGLA_REINTENTABLE
                                    and isinstance(motivo, str)
                                    and motivo.startswith(_MOTIVO_SHA_REVISADO))}
    if op == "ticket_de":
        if carga.get("recibo_ticket"):
            return {"ticket": carga["recibo_ticket"]}
        return {"ticket": (carga.get("por_id") or {}).get(carga.get("pid"))}
    if op == "rama_de_pr":
        hallada = _rama_de_recibos(carga.get("recibos"), carga.get("por_id") or {},
                                   carga.get("ticket"))
        if hallada is None:
            return {"ninguna": True}
        rama, pr = hallada
        return {"rama": rama, "pr": pr}
    if op == "reusar_rama":
        if carga.get("linea") or not carga.get("retry"):
            return {"ninguno": True}
        hallada = _rama_de_recibos(carga.get("recibos"), carga.get("por_id") or {},
                                   carga.get("ticket"))
        if hallada is None:
            return {"ninguno": True}
        rama, pr = hallada
        return {"rama_pr": rama, "branch": rama, "pr_retry": pr}
    if op == "ajenas":
        return {"ajenas": _ajenas_de(carga)}
    if op == "exigir":
        return _exigir_pr(carga)
    if op == "motivo_espera":
        return _motivo_espera_pr(carga)
    raise RuntimeError(f"register-pr op without unit double: {op} (mark the test @integracion)")


# RUST-52 (PUENTE-DOBLE-LANZABLES): projection of the `relay lanzables`
# bridge ops. Pure file reads answer here with the same rules as the binary
# (no subprocess, no git): deps, headers, prompts, sessions, lanes, demand.
# The gathers that touch git (`plan.lanzables`, `plan.sin_cupo`,
# `plan.oportunidades`, `plan.entregas_abiertas`, `plan.diff_linea`,
# `plan.diff_pedido`) have no unit double: evaluating rows end to end runs
# the real binary under `@integracion`. `cola.pedido_abierto` decides purely
# over the payload rows with the same open sets as `cola_lanzar`
# (fail-closed like the binary on unknown ops). Anything that resolves
# states or clocks lives in the callers, never here.
_ABIERTOS = frozenset({"lanzado", "en_gate", "encolado", "bloqueado"})
_CON_RECIBO = frozenset({"entregado", "integrado", "registrado", "firmado",
                         "mergeado", "cerrado", "descartado", "superseded",
                         "excepcion"})
_TERMINALES = frozenset({"cerrado", "sin_entrega", "descartado", "superseded"})
_LEGADO = frozenset({"vivo", "desconocido"})

_DEP_RE = re.compile(r"\b[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b")
_DEP_CAMPO_RE = re.compile(r"\bdepende\s*:\s*(.+)", re.IGNORECASE)
_LINEA_DECLARADA_RE = re.compile(r"\*\*Línea:\*\*\s*([A-Za-z0-9][A-Za-z0-9._-]*)")
_TO_RE = re.compile(r"^TO:[ \t]+\S", re.IGNORECASE)
_PROMPT_DEV_RE = re.compile(r"^##\s+Prompt\s+dev\s*$", re.IGNORECASE)


def _abierto(estado: str, retry: bool) -> bool:
    """Whether a request in `estado` still blocks its ticket (fail-closed)."""
    if estado in _TERMINALES:
        return False
    return (estado in _ABIERTOS or estado in _LEGADO
            or (not retry and estado in _CON_RECIBO))


def _pedido_abierto(cola: list, registros: list, ticket: str, retry: bool):
    """Id of the first open request for `ticket`, queue files first."""
    for entrada in list(cola) + list(registros):
        if not isinstance(entrada, dict):
            continue
        if entrada.get("ticket") == ticket and _abierto(entrada.get("estado") or "", retry):
            return entrada.get("id")
    return None


def _lanzables(carga: dict) -> dict:
    """Pure projection of the `relay lanzables` ops (same answers as the binary)."""
    op = (carga or {}).get("op", "")
    if op == "plan.entregas_abiertas":
        return {"abiertas": _doble_entregas_abiertas(str(carga.get("root") or ""))}
    if op in ("plan.lanzables", "plan.sin_cupo", "plan.oportunidades",
              "plan.diff_linea", "plan.diff_pedido"):
        raise RuntimeError(f"lanzables op {op!r} has no unit double: mark the test @integracion")
    if op == "plan.deps_fila":
        return {"deps": _doble_deps(list(carga.get("celdas") or []),
                                    str(carga.get("ticket") or ""))}
    if op == "plan.dependencias":
        return {"abiertas": _doble_dependencias(str(carga.get("gestion") or ""),
                                               str(carga.get("ticket") or ""))}
    if op in ("plan.datos_ticket", "plan.archivos", "plan.linea"):
        encontrado, archivos, linea = _doble_datos(str(carga.get("gestion") or ""),
                                                   str(carga.get("ticket") or ""),
                                                   carga.get("casa"))
        if op == "plan.datos_ticket":
            return {"encontrado": encontrado, "archivos": sorted(archivos), "linea": linea}
        if op == "plan.archivos":
            return {"encontrado": encontrado, "archivos": sorted(archivos)}
        return {"linea": linea}
    if op == "plan.ruta_relativa":
        return {"ruta": _doble_relativa(str(carga.get("gestion") or ""),
                                        str(carga.get("ruta") or ""),
                                        carga.get("repo"), carga.get("casa"))}
    if op == "plan.prompt_dev":
        return {"prompt": _doble_prompt(str(carga.get("gestion") or ""),
                                        str(carga.get("ticket") or ""))}
    if op == "plan.sesion_pm":
        return {"exigir": _doble_sesion(str(carga.get("root") or ""),
                                        str(carga.get("pm") or ""))}
    if op == "plan.pm_de_lane":
        return {"pm": _doble_lane(str(carga.get("lane") or ""),
                                  [str(p) for p in (carga.get("pms") or [])])}
    if op == "plan.demanda":
        return {"demanda": _doble_demanda(carga)}
    if op == "cola.pedido_abierto":
        cola = [e for e in (carga.get("cola") or []) if isinstance(e, dict)]
        registros = [e for e in (carga.get("registros") or []) if isinstance(e, dict)]
        ticket = carga.get("ticket") or ""
        ticket = ticket if isinstance(ticket, str) else ""
        return {"id": _pedido_abierto(cola, registros, ticket, bool(carga.get("retry")))}
    raise RuntimeError(f"lanzables: op desconocida ({op})")


def _doble_sin_campos(texto: str) -> str:
    """`depende:` reads deps only: `espera:`/`al-cumplirse:` never leak in."""
    partes = []
    for segmento in texto.split(";"):
        t = segmento.strip()
        bajo = t.lower()
        es_campo = False
        for nombre in ("espera", "al-cumplirse"):
            if bajo.startswith(nombre):
                resto = t[len(nombre):].strip()
                if resto.startswith(":"):
                    es_campo = True
        if not es_campo:
            partes.append(segmento)
    return ";".join(partes)


def _doble_deps(celdas: list, ticket: str) -> list[str]:
    """Raw deps of one row (same rules as `_deps_fila`, no subprocess)."""
    texto = _doble_sin_campos(str(celdas[2]) if len(celdas) > 2 else "")
    m = _DEP_CAMPO_RE.search(texto)
    if m:
        deps = []
        for parte in re.split(r"[,;]", m.group(1)):
            tok = re.match(r"\s*([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*)\b", parte)
            if tok and tok.group(1) != ticket:
                deps.append(tok.group(1))
        return sorted(set(deps))
    return sorted({d for d in _DEP_RE.findall(texto) if d != ticket})


def _doble_filas(gestion: str) -> dict[str, list[list[str]]]:
    """Board rows by ticket (`filas_status`, no subprocess)."""
    from messaging.mailbox import filas_status
    por_ticket: dict[str, list[list[str]]] = {}
    for _epic, ticket, celdas in filas_status(gestion):
        por_ticket.setdefault(ticket, []).append(celdas)
    return por_ticket


def _doble_estado(celdas: list[str]) -> str:
    """Written state of a row (`closed (auto: …)` → `closed`): `_estado` takes the whole row."""
    import messaging.mailbox as inbox
    return inbox._estado(celdas)


def _doble_cerrados(gestion: str) -> tuple[dict[str, list[list[str]]], set[str]]:
    """Tickets closed for launching (rows + archive, no subprocess)."""
    from board.archive import tickets_de_status
    por_ticket = _doble_filas(gestion)

    def cerrada(celdas: list[str]) -> bool:
        e = _doble_estado(celdas)
        return e.startswith("closed")

    cerrados = {t for t, cs in por_ticket.items() if all(cerrada(c) for c in cs)}
    cerrados |= set(tickets_de_status(gestion)[0]) - set(por_ticket)
    return por_ticket, cerrados


def _doble_entregas_abiertas(root: str) -> list:
    """`[id, ruta, recibo, pm, ticket]` per non-final receipt (same rules as the binary).

    Without git a line counts as active, like the binary on a project it cannot observe.
    """
    import glob as _glob
    import json as _json
    from core.records import FINAL, launch_records, recibos
    registros = {e.get("id"): e for e in launch_records(root)}
    duenas: dict[str, str] = {}
    for ruta in sorted(_glob.glob(os.path.join(root, ".lineas", "*.json"))):
        try:
            with open(ruta, encoding="utf-8") as f:
                datos = _json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("linea") and datos.get("pm"):
            duenas[datos["linea"]] = datos["pm"]
    abiertas = []
    for pid, datos, ruta in recibos(root):
        if datos.get("status") in FINAL:
            continue
        entry = registros.get(datos.get("id", pid)) or {}
        abiertas.append([pid, str(ruta), datos,
                         entry.get("pm") or duenas.get(datos.get("linea")), entry.get("ticket")])
    return abiertas


def _doble_dependencias(gestion: str, ticket: str) -> list[str]:
    """Still-open deps of a ticket (same rules as `dependencias_abiertas`)."""
    por_ticket, cerrados = _doble_cerrados(gestion)
    vivas = [c for c in por_ticket.get(ticket, [])
             if _doble_estado(c).startswith(("open", "pending"))]
    if not vivas:
        return []
    return [d for d in _doble_deps(vivas[0], ticket) if d not in cerrados]


def _doble_ticket(gestion: str, ticket: str) -> str | None:
    """Ticket file (`epic-*/tickets/<T>.md`), first sorted match."""
    import glob as _glob
    rutas = sorted(_glob.glob(os.path.join(gestion, "epic-*", "tickets", ticket + ".md")))
    return rutas[0] if rutas else None


def _doble_datos(gestion: str, ticket: str, casa) -> tuple[bool, set[str], str | None]:
    """(found, Files, `**Línea:**`) in one read (same rules as `_datos_ticket`)."""
    ruta = _doble_ticket(gestion, ticket)
    if ruta is None:
        return False, set(), None
    try:
        with open(ruta, encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return False, set(), None
    repo = _doble_repo(gestion, casa)
    dentro, archivos, declarada = False, set(), None
    for linea in texto.splitlines():
        if declarada is None:
            m = _LINEA_DECLARADA_RE.search(linea)
            if m:
                declarada = m.group(1)
        if re.match(r"##\s+", linea):
            dentro = bool(re.match(r"##\s+Files\b", linea))
            continue
        if not dentro:
            continue
        primero = re.match(r"\s*[-*]\s+`([^`\s]+)`", linea)
        for m in re.findall(r"`([^`]+)`", linea):
            if "/" in m or (primero and m == primero.group(1)):
                archivos.add(_doble_relativa_con_repo(m.strip(), repo))
    return True, archivos, declarada


def _doble_repo(gestion: str, casa) -> str:
    """Repo registered for this gestion, or '' (same rules as `_repo_de`)."""
    import core.projects as proyectos
    if not casa:
        return ""
    g = os.path.realpath(gestion)
    try:
        regs = proyectos.leer(str(casa))
    except Exception:  # noqa: BLE001 -- sin registro no hay repo
        return ""
    vals = regs.values() if isinstance(regs, dict) else regs
    for e in vals:
        if isinstance(e, dict) and os.path.realpath(e.get("gestion", "")) == g:
            return e.get("repo", "")
    return ""


def _doble_relativa_con_repo(ruta: str, repo: str) -> str:
    """Relative to the repo (same rules as `ruta_relativa`)."""
    from core import receipt_contract
    limpia = receipt_contract.ruta_normal(ruta)
    if not os.path.isabs(limpia):
        return limpia
    if repo:
        try:
            rel = os.path.relpath(os.path.realpath(limpia), os.path.realpath(repo))
            if rel != ".." and not rel.startswith("../"):
                return receipt_contract.ruta_normal(rel)
        except (OSError, ValueError):
            pass
    return limpia.lstrip("/")


def _doble_relativa(gestion: str, ruta: str, repo, casa) -> str:
    """Files and diffs share the repo root (same rules as `_ruta_relativa`)."""
    if not isinstance(repo, str) or not repo:
        repo = _doble_repo(gestion, casa)
    return _doble_relativa_con_repo(str(ruta), repo)


def _doble_prompt(gestion: str, ticket: str) -> str | None:
    """`## Prompt dev` body (same rules as `prompt_dev`, no subprocess)."""
    ruta = _doble_ticket(gestion, ticket)
    if ruta is None:
        return None
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    dentro, cuerpo = False, []
    for linea in lineas:
        if _PROMPT_DEV_RE.match(linea.strip()):
            dentro = True
            continue
        if dentro and re.match(r"^##\s+", linea.strip()):
            break
        if dentro:
            cuerpo.append(linea)
    while cuerpo and not cuerpo[0].strip():
        cuerpo.pop(0)
    while cuerpo and not cuerpo[-1].strip():
        cuerpo.pop()
    if not cuerpo or not _TO_RE.match(cuerpo[0].strip()):
        return None
    if not any(linea.strip() for linea in cuerpo[1:]):
        return None
    return "\n".join(cuerpo) + "\n"


def _doble_sesion(root: str, pm: str) -> bool:
    """Whether this PM still needs its session (same rules, no subprocess)."""
    try:
        with open(os.path.join(root, ".pm-sessions.json"), encoding="utf-8") as f:
            registradas = json.load(f)
    except FileNotFoundError:
        return False
    except (OSError, ValueError):
        raise
    return bool(registradas) and pm not in registradas


def _doble_lane(lane: str, pms: list[str]) -> str | None:
    """Owning mailbox of a lane cell (same rules as `_pm_de_lane`)."""
    token = re.split(r"[\s(]", (lane or "").strip(), maxsplit=1)[0]
    m = re.match(r"(?i)pm[/-](.+)", token)
    candidatos = [f"PM-{m.group(1)}"] if m else [token]
    bajos = {p.lower(): p for p in pms}
    for cand in candidatos:
        if cand.lower() in bajos:
            return bajos[cand.lower()]
    return None


def _doble_demanda(carga: dict) -> bool:
    """Another gestion's sweep demand (same fail-closed rules, no subprocess)."""
    import hashlib as _hash
    import tempfile as _tmp
    import core.projects as proyectos
    gestion = str(carga.get("gestion") or "")
    ahora = carga.get("ahora")
    ahora = float(ahora) if isinstance(ahora, (int, float)) else time.time()
    turno = carga.get("turno")
    turno = int(turno) if isinstance(turno, int) else proyectos.turno_actual()
    memo_dir = carga.get("memo_dir") or os.path.join(_tmp.gettempdir(),
                                                     "agent-relay-demanda-memo")
    digesto = _hash.sha256(os.path.realpath(gestion).encode()).hexdigest()
    try:
        with open(os.path.join(memo_dir, digesto[:24] + ".json"), encoding="utf-8") as f:
            dato = json.load(f)
    except (OSError, ValueError):
        return True
    if (dato.get("gestion") != os.path.realpath(gestion)
            or not isinstance(dato.get("ts"), (int, float))
            or not isinstance(dato.get("turno"), int)):
        return True
    if ahora - dato["ts"] > 120 or turno - dato["turno"] > 1:
        return True
    return bool(dato.get("demanda"))
