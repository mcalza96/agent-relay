"""Prefirma mecánica de una PR: siete chequeos que deciden antes de avisar al PO.

Puente fino (RUST-43): el git y los umbrales se recogen aquí; las reglas
viven en `relay rules` (`presign.chequear`, `diff.parsear`). `chequear` es
la única entrada: devuelve los hallazgos separados en los que devuelven la
PR al PM (`devoluciones`) y los que solo se citan en el aviso (`avisos`).
"""
from __future__ import annotations

import os
import subprocess

import gate.lock_scan as candados
from core import rust_puente
from core.layout import MODULES
from core.receipt_contract import es_test
from worktree.state import git


def _texto(project: str, rev: str, ruta: str) -> str | None:
    """Contenido de un archivo en una revisión; None si no existe ahí."""
    try:
        return git(project, "show", f"{rev}:{ruta}")
    except Exception:
        return None


def _ruta_modulo(nombre: str) -> str | None:
    entrada = MODULES.get(nombre)
    if not entrada:
        return None
    paquete, modulo = entrada
    return f"scripts/{paquete}/{modulo}.py" if modulo != "__init__" else f"scripts/{paquete}/__init__.py"


def chequear(project: str, base: str, head: str, *, commits=()) -> dict:
    """Corre los siete chequeos sobre `base...head` en el binario.

    Devuelve `ok`, `detalles` (una línea por chequeo, para «prefirma: ok»),
    `devoluciones` (hallazgos que devuelven la PR al PM) y `avisos` (lo que se
    cita en el aviso al PO sin devolver).
    """
    vacio = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}
    if not os.path.exists(os.path.join(project, ".git")):
        return vacio
    try:  # dobles con repo real pero shas falsos: no hay diff que medir
        git(project, "rev-parse", "--verify", f"{base}^{{commit}}")
        git(project, "rev-parse", "--verify", f"{head}^{{commit}}")
    except Exception:
        return vacio
    bruto = git(project, "diff", "--unified=3", f"{base}...{head}", "--")
    archivos = rust_puente.llamar("rules", {"op": "diff.parsear", "diff": bruto})["archivos"]
    commits = list(commits) or [head]
    borrados = candados.borrados_por_shas(project, commits)

    fusion = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", base, head], capture_output=True, text=True)
    conflictos = [l for l in fusion.stdout.splitlines()[1:] if l.strip()] if fusion.returncode == 1 else []
    if fusion.returncode not in (0, 1):
        conflictos = [(fusion.stderr.strip() or "no se pudo pre-chequear la fusión")]

    try:
        deuda_txt = git(project, "show", f"{head}:scripts/frontera.txt")
    except Exception:
        deuda_txt = ""
    modulos = {}
    for nombre in MODULES:
        ruta = _ruta_modulo(nombre)
        if ruta is not None:
            modulos[nombre] = ruta
    entrada = {
        "archivos": archivos,
        "textos": {ruta: {"base": _texto(project, base, ruta),
                          "head": _texto(project, head, ruta)} for ruta in archivos},
        "deuda_txt": deuda_txt,
        "conflictos": conflictos,
        "borrados_resumen": candados._resumen(borrados),
        "borrados": [list(b) for b in borrados],
        "es_test": {ruta: es_test(project, ruta) for ruta in archivos},
        "modulos": modulos,
    }
    return rust_puente.llamar("rules", {"op": "presign.chequear", "entrada": entrada})


def aplicar(root: str, entry: dict, data: dict) -> tuple[dict | None, object]:
    """M-92236/M-92237: el hook completo de `registrar-pr`, fuera de `register.py`.

    Corre `prefirma_de_pr`, escribe detalles y avisos en el recibo **solo** a
    through `proyectar_recibo` (MOTOR-RECIBO-UNICO, M-5935), returns the PR to the PM
    con el hallazgo literal si hay devoluciones y entrega una función que
    envuelve el cuerpo con la marca compacta (M-92207), sumando su margen antes
    de armarlo. Sin devolución, el resultado es el dict de `chequear`; con
    devolución, `None` y el aviso al PO no se emite.
    """
    from worktree import approvals as aprobaciones
    from worktree.state import receipt
    from core.receipt_contract import proyectar_recibo, avisar as _avisar

    def _marca_prefirma(resultado: dict) -> str | None:
        if not (resultado.get("detalles") or resultado.get("avisos")
                or resultado.get("devoluciones")):
            return None
        n = len(resultado.get("avisos", []))
        return f"prefirma: ok, {n} avisos" if n else "prefirma: ok"

    def _texto_con_prefirma(texto: str, resultado: dict) -> str:
        marca = _marca_prefirma(resultado)
        if not marca:
            return texto
        partes = [texto.strip()] if texto and texto.strip() else []
        partes.append(marca)
        return " · ".join(partes)

    resultado = aprobaciones.prefirma_de_pr(root, entry, data)
    registro = {"detalles": list(resultado.get("detalles", [])),
                "avisos": list(resultado.get("avisos", []))}
    if (registro["detalles"] or registro["avisos"]) and receipt(root, entry["id"]).is_file():
        proyectar_recibo(root, entry["id"], None, prefirma=registro)
    if resultado["devoluciones"]:
        pr = data.get("pr")
        texto = (f"[bloqueo] prefirma: la PR #{pr} vuelve al PM; "
                 + " · ".join(resultado["devoluciones"]))
        pm = data.get("pm") or entry.get("pm")
        _avisar(root, "tecnico", "registrar-pr", texto, ticket=entry.get("id"),
                pr=pr, pm=pm, objeto=data.get("objeto") or f"#{pr}",
                head=data.get("pr_head") or data.get("commit"))
        return None, None
    etiqueta, marca = "[encargo] ", " {clase:firma}"  # la marca la agrega avisar
    marca_prefirma = _marca_prefirma(resultado)
    extra = len(" · ") + len(marca_prefirma) if marca_prefirma else 0
    margen = len(etiqueta) + len(marca) + extra

    def envolver(cuerpo, *args, **kwargs):
        """Arma el margen y envuelve el cuerpo con la marca; el constructor se pasa aparte."""
        if callable(cuerpo):
            kwargs["margen"] = kwargs.get("margen", 0) + margen
            cuerpo = etiqueta + cuerpo(*args, **kwargs)
        return _texto_con_prefirma(cuerpo, resultado)

    return resultado, envolver
