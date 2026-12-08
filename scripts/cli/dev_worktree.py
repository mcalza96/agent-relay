#!/usr/bin/env python3
"""Un worktree por pedido; una entrega por commit; retiro solo tras gate del integrado."""
from __future__ import annotations

import argparse
import json
import os
import sys  # guarda __main__: sys.exit
import core.config as _gestion
from worktree import close as _cierre
from worktree import delivery as _entrega
# Puente para lectores en tiempo de ejecución que no se tocan en este corte:
# adapters/opencode/lanzar.py (prepare, metadata, lane, SOLO_LECTURA,
# close_sin_merge_command), scripts/relay.py inbox (line),
# scripts/relay.py gestion y scripts/stale_worktrees.py (metadata).
# No son superficie para tests: test_corte_dw.py prohíbe parchear dev_worktree.
from worktree.delivery import prepare  # noqa: F401
from worktree.state import SOLO_LECTURA, close_sin_merge_command, lane, line, metadata  # noqa: F401


def main(argv: list[str] | None = None) -> int:
    # Local: el corte de test_corte_dw solo expone argparse/json/os/sys y el
    # puente dw; `core` se resuelve aquí, sin ensuciar la superficie del módulo.
    from core import main as refmain
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="action", required=True)
    # RUST-66 A2: `retener`/`soltar`, RUST-90-ESTADO: `integrar`, RUST-66 B: `registrar-pr` and `aprobar`, and paso 2a: `registrar-preview` are served by `relay dev_worktree` (Rust).
    for action in ("entregar", "reubicar", "cerrar", "descartar"):
        parser = sub.add_parser(action)
        parser.add_argument("root", help="directorio inbox, no su carpeta padre")
        parser.add_argument("--completo", action="store_true",
                            help="imprime el objeto entero, como antes del resumen corto")
        if action == "cerrar":
            who = parser.add_mutually_exclusive_group(required=True)
            who.add_argument("--pedido")
            who.add_argument("--linea", help="todos los pedidos integrados a la línea")
        else:
            parser.add_argument("--pedido", required=True)
        if action == "reubicar":
            mode = parser.add_mutually_exclusive_group()
            mode.add_argument("--continuar", action="store_true", help="tras resolver conflictos y git add")
            mode.add_argument("--abortar", action="store_true", help="vuelve a la entrega original")
        elif action in ("entregar", "cerrar"):
            parser.add_argument("--commit" if action == "entregar" else "--integrado", required=action == "entregar")
            if action == "entregar":
                parser.add_argument("--regate", metavar="MOTIVO", default=None,
                                    help="fuerza correr la suite aunque haya rojo cacheado; el motivo queda en la fila"); parser.add_argument("--revisar", action="store_true", help="every delivery rule at once; no gate, no receipt")
            if action == "cerrar":
                parser.add_argument("--sincronizar", action="store_true")
                parser.add_argument("--sin-merge", action="store_true",
                                    help="ticket con Lane «solo lectura»: retira worktree y rama sin merge")
                parser.add_argument("--reporte", help="con --sin-merge: el reporte en gestión")
        elif action == "descartar":
            parser.add_argument("--motivo", required=True)
            parser.add_argument("--detener", action="store_true",
                                help="interrumpe la sesión del dev por el puerto antes de descartar")
    argv = list(sys.argv[1:] if argv is None else argv)
    args = ap.parse_args(argv)
    if getattr(args, "root", None):  # entrada única: la raíz del buzón se resuelve al parsear
        try:
            _gestion.buzon(args.root)  # valida; conserva la ruta que entregó el CLI
        except ValueError as e:
            print(f"error: {e}", file=sys.stderr)
            return 2
    try:
        if args.action == "entregar":
            result = _entrega.deliver(args.root, args.pedido, args.commit, os.getcwd(), regate=args.regate, revisar=args.revisar)
        elif args.action == "reubicar":
            result = _cierre.rebase(args.root, args.pedido, "",
                "continuar" if args.continuar else "abortar" if args.abortar else None)
        elif args.action == "descartar":
            result = _cierre.descartar(args.root, args.pedido, args.motivo, "", detener=args.detener)
        elif args.sin_merge:
            if not args.pedido or not args.reporte or args.integrado:
                raise ValueError("--sin-merge exige --pedido y --reporte, y no lleva --integrado")
            result = _cierre.close_sin_merge(args.root, args.pedido, args.reporte, "")
        elif not args.integrado:
            raise ValueError("cerrar exige --integrado (o --sin-merge para Lane «solo lectura»)")
        else:
            result = _cierre.close(args.root, args.pedido, args.integrado, "", args.sincronizar)
    except (ValueError, OSError, KeyError) as exc:
        ap.exit(2, f"error: {exc}\nNo retires manualmente la entrega. "
                   f"Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).\n")
    if args.action in ("cerrar", "descartar"):  # FONDO-A-EVENTOS: el cierre libera cupo
        import core.projects as proyectos
        proyectos.suelto("lanzar", args.root)
    def resumir(valor):
        """Resumen corto de la salida: lo que leen los consumidores + recibo. Tope: 2 KB."""
        if isinstance(valor, list):
            return [resumir(v) for v in valor]
        if not isinstance(valor, dict):
            return valor
        claves = ("id", "status", "linea", "pr", "pr_head", "head", "commit",
                  "sha", "integrado", refmain.NOMBRE, "branch", "project", "directory",
                  "cwd", "gate_pedido", "merge_auto", "motivo", "aviso",
                  "avisos", "despliegue", "preview", "preview_current",
                  "accion", "url", "estado_portada", "log", "reporte", "firma",
                  "por", "harness", "sesion", "fecha", "nota", "sin_rojo",
                  "candados_ok", "retoque", "manual", "verified", "detenido",
                  "puerto", "borradas", "conservadas")
        corto = {k: valor[k] for k in claves if valor.get(k) is not None}
        if isinstance(corto.get("despliegue"), dict):
            corto["despliegue"] = corto["despliegue"].get("estado", "desconocido")
        if isinstance(corto.get("preview"), dict):
            previo = corto["preview"]
            corto["preview"] = {k: previo[k] for k in ("pid", "puerto", "port", "sha", "cwd")
                                if previo.get(k) is not None}
        if isinstance(corto.get("merge_auto"), dict):
            auto = corto["merge_auto"]
            corto["merge_auto"] = {k: auto[k] for k in ("estado", "aviso")
                                   if auto.get(k) is not None}
        pedido = corto.get("id")
        if isinstance(pedido, str) and pedido:
            from worktree.state import receipt  # local: la superficie del puente no crece
            corto["recibo"] = str(receipt(args.root, pedido))
        if "status" in corto and "estado" not in corto:
            corto["estado"] = corto["status"]
        if "pr_head" in corto and "head" not in corto:
            corto["head"] = corto["pr_head"]
        for k, v in list(corto.items()):
            if isinstance(v, str) and len(v) > 400:
                corto[k] = v[:397] + "..."
        texto = json.dumps(corto, ensure_ascii=False, separators=(",", ":"))
        while len(texto.encode("utf-8")) > 2048:
            for k in ("preview", "despliegue", "nota", "firma", "aviso", "avisos",
                      "motivo", "reporte", "log", "estado_portada", "url",
                      "accion", "preview_current", "candados_ok", "sin_rojo",
                      "fecha", "harness", "sesion", "por", "cwd", "directory",
                      "project", "branch", refmain.NOMBRE):
                if k in corto:
                    del corto[k]
                    break
            else:
                break
            texto = json.dumps(corto, ensure_ascii=False, separators=(",", ":"))
        return corto
    if args.completo:
        print(json.dumps(result, ensure_ascii=False))
    else:
        print(json.dumps(resumir(result), ensure_ascii=False, separators=(",", ":")))
    return 0

if __name__ == "__main__":
    sys.exit(main())
