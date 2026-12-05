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
from worktree import approvals as _aprobaciones
from worktree import integrable as _integrable
from worktree import lines as _lineas
from worktree import preview as _preview
from worktree import register as _registro
# Puente para lectores en tiempo de ejecución que no se tocan en este corte:
# adapters/opencode/lanzar.py (prepare, metadata, lane, SOLO_LECTURA,
# close_sin_merge_command), scripts/relay.py inbox (pm_line, line),
# scripts/relay.py gestion y scripts/stale_worktrees.py (metadata).
# No son superficie para tests: test_corte_dw.py prohíbe parchear dev_worktree.
from worktree.delivery import prepare  # noqa: F401
from worktree.lines import pm_line  # noqa: F401
from worktree.state import SOLO_LECTURA, close_sin_merge_command, lane, line, metadata  # noqa: F401
import core.roles as _roles


def main(argv: list[str] | None = None) -> int:
    # Local: el corte de test_corte_dw solo expone argparse/json/os/sys y el
    # puente dw; `core` se resuelve aquí, sin ensuciar la superficie del módulo.
    from core import main as refmain
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="action", required=True)
    for action in ("entregar", "reubicar", "cerrar", "descartar", "registrar-pr", "registrar-preview", "integrar",
                   "retener", "soltar"):
        parser = sub.add_parser(action)
        parser.add_argument("root", help="directorio inbox, no su carpeta padre")
        parser.add_argument("--completo", action="store_true",
                            help="imprime el objeto entero, como antes del resumen corto")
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
            parser.add_argument("--candados-ok", metavar="MOTIVO", default=None,
                                help='OK del dueño ("OK del dueño M-NNN: <motivo>") para deuda que '
                                "crece; el motivo queda en el recibo")
            parser.add_argument("--regate", metavar="MOTIVO", default=None,
                                help="fuerza correr la suite aunque haya rojo cacheado; el motivo queda en la fila")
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
        elif action == "retener":
            parser.add_argument("--motivo", required=True,
                                help="por qué no avanza todavía el pedido")
        elif action == "integrar":
            parser.add_argument("--candados-ok", metavar="MOTIVO", default=None,
                                help='acepta que el commit entregado borre asserts; el motivo '
                                "queda en el recibo y se comprueba al integrar")
    parser = sub.add_parser("aprobar", help="registra la firma propia sobre un HEAD exacto")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    parser.add_argument("--pr", type=int, required=True)
    parser.add_argument("--sha", required=True, help="head exacto que se aprueba")
    parser.add_argument("--nota")
    parser.add_argument("--candados-ok", metavar="MOTIVO", default=None,
                        help="acepta que el PR borre aserciones; el motivo queda en el recibo")
    parser.add_argument("--sin-preview", action="store_true",
                        help="registra el preview vacío del PR en el mismo aprobar; sin aviso de olvido")
    parser = sub.add_parser("revisar", help="PM/PO: deja escrito el veredicto de la revisión")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    parser.add_argument("id", help="pedido revisado")
    parser.add_argument("veredicto", choices=("ok", "devuelve"))
    parser.add_argument("--root", default=None, help="directorio inbox; por defecto el de la gestión")
    parser.add_argument("--motivo", default=None, help="obligatorio con devuelve")
    parser = sub.add_parser("mergear", help="PO: merge del head revisado, cierre y aviso al PM en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR; "
                     "sin entrega registrada rechaza: el PO pide el cambio a un PM, que lo lanza, "
                     "verifica y registra")
    parser.add_argument("--candados-ok", metavar="MOTIVO", help="acepta que el PR borre aserciones; el motivo "
                        "queda en el recibo")
    parser.add_argument("--sin-rojo", metavar="MOTIVO", help="el rojo-sin-fix pasa sin probar nada o en verde "
                        "en la base (solo con pedido registrado); el motivo queda en la salida")
    parser.add_argument("--head", default=None, help="head exacto firmado (merge automático desde aprobar)")
    parser.add_argument("--merge-auto", action="store_true", help="merge automático tras firma completa")
    parser = sub.add_parser("preview", help="PO: levanta y registra el preview de una entrega en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR")
    parser.add_argument("--espera", type=float, default=120, help="segundos máximos hasta que responda")
    parser = sub.add_parser("detener-preview", help="baja un servidor next de cualquier sesión, con motivo")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    parser.add_argument("--pid", type=int, required=True, help="PID del listener")
    parser.add_argument("--puerto", type=int, required=True)
    parser.add_argument("--por", required=True, help="tu buzón: quién lo baja")
    parser.add_argument("--motivo", required=True, help="por qué lo bajas")
    parser = sub.add_parser("linea", help="rama de integración del PM: un PR por lote")
    parser.add_argument("op", choices=("abrir", "sincronizar", "descartar", "podar-remotas"))
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--completo", action="store_true",
                        help="imprime el objeto entero, como antes del resumen corto")
    parser.add_argument("--linea")
    parser.add_argument("--pm", help="abrir: PM dueño de la línea")
    parser.add_argument("--repo", help="abrir: checkout principal de la aplicación")
    parser.add_argument("--motivo", help="descartar: por qué se abandona esta línea")
    argv = list(sys.argv[1:] if argv is None else argv)
    # Las dos formas son la misma acción: `revisar <root> <id> <veredicto>` y la
    # del ticket, `revisar <id> <veredicto>` con `--root` (o la gestión del cwd).
    if len(argv) >= 4 and argv[0] == "revisar" and argv[3] in ("ok", "devuelve"):
        argv = ["revisar", argv[2], argv[3], "--root", argv[1], *argv[4:]]
    args = ap.parse_args(argv)
    if getattr(args, "root", None):  # entrada única: la raíz del buzón se resuelve al parsear
        try:
            _gestion.buzon(args.root)  # valida; conserva la ruta que entregó el CLI
        except ValueError as e:
            print(f"error: {e}", file=sys.stderr)
            return 2
    # ROLES-CONFIG: `--sin-rojo` y `--candados-ok` son del dueño. Cada uno exige
    # una decisión registrada que lo cite; sin permiso declarado rige el
    # comportamiento histórico (proyectos sin migrar).
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    pares = []
    if args.action in ("registrar-pr", "mergear"):
        pares.append(("sin-rojo", getattr(args, "sin_rojo", None)))
    if args.action in ("registrar-pr", "aprobar", "mergear"):
        pares.append(("candados-ok", getattr(args, "candados_ok", None)))
    for accion, motivo in pares:
        if (motivo or "").strip():
            _roles.exigir_decision_dueno(buzon, accion, motivo,
                                         root=args.root, base=args.root,
                                         tipo=accion, ticket=getattr(args, "pedido", None))
    each = lambda fn: [fn(d["id"]) for d in _lineas.line_requests(args.root, args.linea) if d.get("linea_integrada")]
    try:
        if args.action == "entregar":
            result = _entrega.deliver(args.root, args.pedido, args.commit, os.getcwd(), regate=args.regate, revisar=args.revisar)
        elif args.action == "aprobar":
            result = _aprobaciones.aprobar(args.root, args.pr, args.sha, args.nota,
                                                 args.candados_ok, sin_preview=args.sin_preview)
        elif args.action == "revisar":
            import core.config as gestion
            from worktree import review as _revision
            result = _revision.revisar(args.root or gestion.inbox_root(os.getcwd()),
                                       args.id, args.veredicto, args.motivo or "", buzon)
        elif args.action == "reubicar":
            result = _cierre.rebase(args.root, args.pedido, "",
                "continuar" if args.continuar else "abortar" if args.abortar else None)
        elif args.action == "integrar":
            if (args.candados_ok or "").strip():
                from messaging.store import proyectar_recibo
                proyectar_recibo(args.root, args.pedido, None, candados_ok=args.candados_ok)
            result = _lineas.integrate(args.root, args.pedido, "")
        elif args.action == "linea":
            if args.op == "podar-remotas":
                result = _lineas.prune_closed_remote_branches(args.root, args.linea)
            elif args.op == "abrir":
                if not args.linea or not args.pm or not args.repo:
                    raise ValueError("linea abrir requiere --pm y --repo")
                result = _lineas.open_line(args.root, args.linea, args.pm, args.repo)
            elif args.op == "sincronizar":
                if not args.linea:
                    raise ValueError("linea sincronizar requiere --linea")
                result = _lineas.sync_line(args.root, args.linea)
            else:
                if not args.linea:
                    raise ValueError("linea descartar requiere --linea")
                if not args.motivo:
                    raise ValueError("linea descartar exige --motivo no vacío")
                result = _cierre.descartar_linea(args.root, args.linea, args.motivo, "")
        elif args.action == "registrar-pr":
            fn = lambda pedido: _registro.register_pr(args.root, pedido, args.pr, args.sha, via_linea=bool(args.linea),
                                             sin_rojo=args.sin_rojo, candados_ok=args.candados_ok, regate=args.regate)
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
            result = _aprobaciones._mergear_encolado(
                args.root, args.pedido, args.pr, args.candados_ok,
                sin_rojo=args.sin_rojo, head=args.head, merge_auto=args.merge_auto)
        elif args.action == "preview":
            result = _preview.preview(args.root, args.pedido, args.pr, args.espera)
        elif args.action == "detener-preview":
            result = _preview.stop_preview(args.root, args.pid, args.puerto, args.motivo, args.por)
        elif args.action == "descartar":
            result = _cierre.descartar(args.root, args.pedido, args.motivo, "", detener=args.detener)
        elif args.action == "retener":
            result = _integrable.retener(args.root, args.pedido, args.motivo)
        elif args.action == "soltar":
            result = _integrable.soltar(args.root, args.pedido)
        elif args.sin_merge:
            if not args.pedido or not args.reporte or args.integrado:
                raise ValueError("--sin-merge exige --pedido y --reporte, y no lleva --integrado")
            result = _cierre.close_sin_merge(args.root, args.pedido, args.reporte, "")
        elif not args.integrado:
            raise ValueError("cerrar exige --integrado (o --sin-merge para Lane «solo lectura»)")
        elif args.linea:
            result = _lineas.close_line(args.root, args.linea, args.integrado, "", args.sincronizar)
        else:
            result = _cierre.close(args.root, args.pedido, args.integrado, "", args.sincronizar)
    except (ValueError, OSError, KeyError) as exc:
        ap.exit(2, f"error: {exc}\nNo retires manualmente la entrega. "
                   f"Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).\n")
    if args.action in ("mergear", "cerrar", "descartar"):  # FONDO-A-EVENTOS: el cierre libera cupo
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
