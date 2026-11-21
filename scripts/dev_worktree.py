#!/usr/bin/env python3
"""Un worktree por pedido; una entrega por commit; retiro solo tras gate del integrado."""
from __future__ import annotations

import argparse
import json
import os
import sys  # guarda __main__: sys.exit
from dw import cierre as _cierre
from dw import entrega as _entrega
from dw import lineas as _lineas
from dw import preview as _preview
from dw import registro as _registro
from dw import revision as _revision
# Puente para lectores en tiempo de ejecución que no se tocan en este corte:
# adapters/opencode/lanzar.py (prepare, metadata, lane, SOLO_LECTURA,
# close_sin_merge_command), scripts/inbox.py (pm_line, line),
# scripts/gestion.py y scripts/stale_worktrees.py (metadata), y el hijo
# detached de dw.cierre._lanzar_main_post_merge (gate_main_post_merge).
# No son superficie para tests: test_corte_dw.py prohíbe parchear dev_worktree.
from dw.entrega import prepare  # noqa: F401
from dw.gate import gate_main_post_merge  # noqa: F401
from dw.lineas import pm_line  # noqa: F401
from dw.nucleo import SOLO_LECTURA, close_sin_merge_command, lane, line, metadata  # noqa: F401

def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="action", required=True)
    db = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
    for action in ("entregar", "reubicar", "cerrar", "descartar", "registrar-pr", "registrar-preview", "integrar"):
        parser = sub.add_parser(action)
        parser.add_argument("root", help="directorio inbox, no su carpeta padre")
        if action in ("cerrar", "registrar-pr", "registrar-preview"):
            who = parser.add_mutually_exclusive_group(required=True)
            who.add_argument("--pedido")
            who.add_argument("--linea", help="todos los pedidos integrados a la línea")
        else:
            parser.add_argument("--pedido", required=True)
        if action == "registrar-pr":
            parser.add_argument("--pr", type=int, required=True)
            parser.add_argument("--sha", required=True, help="head revisado por el PM")
            parser.add_argument("--sin-rojo", metavar="MOTIVO", default=None,
                                help="excepción de refactor sin cambio de comportamiento: queda en el "
                                "recibo y en gates.jsonl; mergear exige el OK del dueño")
        elif action == "reubicar":
            mode = parser.add_mutually_exclusive_group()
            mode.add_argument("--continuar", action="store_true", help="tras resolver conflictos y git add")
            mode.add_argument("--abortar", action="store_true", help="vuelve a la entrega original")
        elif action == "registrar-preview":
            parser.add_argument("--pr", type=int, help="opcional; debe coincidir con el registro del PM")
            mode = parser.add_mutually_exclusive_group(required=True)
            mode.add_argument("--pid", type=int)
            mode.add_argument("--sin-preview", action="store_true")
            mode.add_argument("--preparar", action="store_true",
                              help="comprueba el preview antes de arrancar; no escribe ni inicia procesos")
            parser.add_argument("--puerto", type=int)
            parser.add_argument("--directorio")
            parser.add_argument("--sha")
            parser.add_argument("--rama-pr", help="rama real del PR si el PM transplantó el commit")
        elif action in ("entregar", "cerrar"):
            parser.add_argument("--commit" if action == "entregar" else "--integrado", required=action == "entregar")
            if action == "cerrar":
                parser.add_argument("--sincronizar", action="store_true")
                parser.add_argument("--sin-merge", action="store_true",
                                    help="ticket con Lane «solo lectura»: retira worktree y rama sin merge")
                parser.add_argument("--reporte", help="con --sin-merge: el reporte en gestión")
        elif action == "descartar":
            parser.add_argument("--motivo", required=True)
    parser = sub.add_parser("mergear", help="PO: merge del head revisado, cierre y aviso al PM en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR; "
                     f"sin entrega, es un retoque del PO (hasta +{_cierre.TOPE_RETOQUE} líneas, gate sobre el head)")
    parser.add_argument("--candados-ok", metavar="MOTIVO", help="SOLO retoque del PO: acepta que el PR borre "
                        "aserciones y el motivo queda en el recibo. En el camino registrado (pedido o línea) "
                        "lo autoriza la aceptación del PO en revisiones, no este flag")
    parser.add_argument("--sin-rojo", metavar="MOTIVO", help="el rojo-sin-fix pasa sin probar nada o en verde "
                        "en la base (solo retoque); el motivo queda en la salida")
    parser = sub.add_parser("revision", help="PO/claude: registra la aceptación o la técnica de un PR")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--pr", type=int, required=True)
    parser.add_argument("--head", required=True, help="sha completo del head revisado")
    parser.add_argument("--parte", choices=("aceptacion", "tecnica"), required=True,
                        help="aceptacion solo la registra el PO; tecnica solo claude, tras una aceptacion ok")
    parser.add_argument("--veredicto", choices=("ok", "devuelto"), required=True)
    parser.add_argument("--nota", default=None, help="aceptación: nombra los candados que autoriza, si el PR "
                        "borra aserciones")
    parser.add_argument("--por", default=None, help="tu buzón (PO o claude); debe ser coherente con "
                        "AGENT_RELAY_BUZON si está fijado")
    parser = sub.add_parser("preview", help="PO: levanta y registra el preview de una entrega en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR")
    parser.add_argument("--espera", type=float, default=120, help="segundos máximos hasta que responda")
    parser = sub.add_parser("detener-preview", help="baja un servidor next de cualquier sesión, con motivo")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--pid", type=int, required=True, help="PID del listener")
    parser.add_argument("--puerto", type=int, required=True)
    parser.add_argument("--por", required=True, help="tu buzón: quién lo baja")
    parser.add_argument("--motivo", required=True, help="por qué lo bajas")
    parser = sub.add_parser("linea", help="rama de integración del PM: un PR por lote")
    parser.add_argument("op", choices=("abrir", "sincronizar"))
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--linea", required=True)
    parser.add_argument("--pm", help="abrir: PM dueño de la línea")
    parser.add_argument("--repo", help="abrir: checkout principal de la aplicación")
    args = ap.parse_args(argv)
    each = lambda fn: [fn(d["id"]) for d in _lineas._line_requests(args.root, args.linea) if d.get("linea_integrada")]
    try:
        if args.action == "entregar":
            result = _entrega.deliver(args.root, args.pedido, args.commit, os.getcwd())
        elif args.action == "reubicar":
            result = _cierre.rebase(args.root, args.pedido, db,
                "continuar" if args.continuar else "abortar" if args.abortar else None)
        elif args.action == "integrar":
            result = _lineas.integrate(args.root, args.pedido, db)
        elif args.action == "linea":
            if args.op == "abrir":
                if not args.pm or not args.repo:
                    raise ValueError("linea abrir requiere --pm y --repo")
                result = _lineas.open_line(args.root, args.linea, args.pm, args.repo)
            else:
                result = _lineas.sync_line(args.root, args.linea)
        elif args.action == "registrar-pr":
            fn = lambda pedido: _registro.register_pr(args.root, pedido, args.pr, args.sha, via_linea=bool(args.linea),
                                             sin_rojo=args.sin_rojo)
            result = each(fn) if args.linea else fn(args.pedido)
        elif args.action == "registrar-preview":
            if args.preparar:
                fn = lambda pedido: _preview.prepare_preview(args.root, pedido, args.pr, args.puerto,
                                                     args.directorio, args.sha, args.rama_pr)
            else:
                fn = lambda pedido: _preview.register_preview(args.root, pedido, args.pr, args.pid, args.puerto,
                                                     args.directorio, args.sha, args.rama_pr)
            result = each(fn) if args.linea else fn(args.pedido)
        elif args.action == "mergear":
            result = _cierre.mergear(args.root, args.pedido, args.pr, db, args.candados_ok, sin_rojo=args.sin_rojo)
        elif args.action == "revision":
            result = _revision.registrar(args.root, args.pr, args.head, args.parte, args.veredicto,
                                         por=args.por, nota=args.nota)
        elif args.action == "preview":
            result = _preview.preview(args.root, args.pedido, args.pr, args.espera)
        elif args.action == "detener-preview":
            result = _preview.stop_preview(args.root, args.pid, args.puerto, args.motivo, args.por)
        elif args.action == "descartar":
            result = _cierre.descartar(args.root, args.pedido, args.motivo, db)
        elif args.sin_merge:
            if not args.pedido or not args.reporte or args.integrado:
                raise ValueError("--sin-merge exige --pedido y --reporte, y no lleva --integrado")
            result = _cierre.close_sin_merge(args.root, args.pedido, args.reporte, db)
        elif not args.integrado:
            raise ValueError("cerrar exige --integrado (o --sin-merge para Lane «solo lectura»)")
        elif args.linea:
            result = _lineas.close_line(args.root, args.linea, args.integrado, db, args.sincronizar)
        else:
            result = _cierre.close(args.root, args.pedido, args.integrado, db, args.sincronizar)
    except (ValueError, OSError, KeyError) as exc:
        ap.exit(2, f"error: {exc}\nNo retires manualmente la entrega. "
                   f"Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).\n")
    print(json.dumps(result, ensure_ascii=False))
    return 0

if __name__ == "__main__":
    sys.exit(main())
