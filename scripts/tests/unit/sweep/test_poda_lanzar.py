#!/usr/bin/env python3
"""PODA-LANZAR: archivar recibos terminales no cambia el estado derivado.

Candado rojo-sin-fix sobre una gestión de prueba:

1. El estado derivado de TODAS las filas (STATUS.md vivo + STATUS-archivo.md),
   el conteo de cupo y la salida de `lanzables` son idénticos antes y después
   de archivar, también con el puerto del harness caído (sin archivar la línea
   del log, ese caso sube el cupo).
2. Ningún archivo desaparece: recibos, líneas del log, `.blocked` y filas de
   STATUS se conservan vivos o archivados, con el mismo contenido.

Mover, nunca borrar. El fondo archiva también las `closed` de STATUS por
`status.py` (candado separado en `test_fondo_archiva_tableros`).
"""
from __future__ import annotations

import collections
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parents[2]
SCRIPTS = HERE.parent

import board.archive as archivar  # noqa: E402
import sweep.sweep as barrido  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import board.status as status  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402

NOW = datetime.datetime(2026, 11, 26, 12, 0).astimezone()
MES = "2026-11"
HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
        "|---|---|---|---|---|---|---|\n")


def _stamp(dias: float) -> str:
    return (NOW - datetime.timedelta(days=dias)).strftime(inbox.FMT)


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("binario `relay lanzables` real (puerto caído: el binario relee todo)")
class PodaLanzarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.repo = str(base / "repo")
        self.gr = base / "gestion"
        self.root = Path(self.gr) / "inbox"
        self.qdir = self.root / ".lanzar"
        self.qdir.mkdir(parents=True)
        (self.gr / "epic-x" / "tickets").mkdir(parents=True)
        self.proj = base / "app"
        (self.proj / ".git").mkdir(parents=True)

        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gr)})
        env.start()
        self.addCleanup(env.stop)

        self.en_main = set()
        self.contador = 0
        git = mock.patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)

        # Puerto caído: cualquier pedido sin recibo vivo da `desconocido`.
        self.puerto = mock.Mock()
        self.puerto.activas.side_effect = RuntimeError("puerto caído")
        for parche in (mock.patch.object(lanzar, "_puerto", return_value=self.puerto),
                       mock.patch.object(proyectos_mod(), "gestiones", return_value=[str(self.gr)]),
                       mock.patch.object(wake_nucleo, "MAX_GLOBAL", 1)):
            parche.start()
            self.addCleanup(parche.stop)

    def _git(self, args, **kw):
        self.assertIn("merge-base", args)
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def _commit(self):
        self.contador += 1
        sha = f"{self.contador:040x}"
        self.en_main.add(sha)
        return sha

    # --- construcción de la gestión ----------------------------------------

    def _recibo(self, ticket, estado="closed", *, commit=None, ts=None):
        self.contador += 1
        pid = f"{ticket}--PM-x--20261101{(self.contador):06d}"
        datos = {"id": pid, "ticket": ticket, "status": estado,
                 "commit": commit or self._commit(), "project": str(self.proj)}
        (self.qdir / f"{pid}.delivery").write_text(json.dumps(datos), encoding="utf-8")
        self._linea_log(pid, ticket, ts or "2026-11-01T00:00:00-03:00")
        return pid

    def _linea_log(self, pid, ticket, ts):
        entry = {"id": pid, "ticket": ticket, "pm": "PM-x", "harness": "falso",
                 "session": "ses-" + pid, "status": "launching", "ts": ts}
        with open(self.qdir / "log", "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        return entry

    def _bloqueado(self, name, ticket, dias):
        datos = {"id": name, "ticket": ticket, "status": "blocked",
                 "created": _stamp(dias)}
        (self.qdir / f"{name}.json.blocked").write_text(json.dumps(datos), encoding="utf-8")

    def _status(self, nombre, filas):
        (self.gr / "epic-x" / nombre).write_text(
            "# STATUS de prueba\n\n" + HEAD + "\n".join(filas) + "\n", encoding="utf-8")

    def _fila(self, ticket, estado):
        return f"| {ticket} título | pm/x | — | {estado} | PM-x | - | 2026-11-01 |"

    def _ticket_files(self, ticket):
        (self.gr / "epic-x" / "tickets" / f"{ticket}.md").write_text(
            f"# {ticket}\n\n## Files\n\n- `scripts/{ticket.lower()}.py`\n", encoding="utf-8")

    def construir(self):
        (self.root / "PM-x.md").write_text("# PM-x\n", encoding="utf-8")
        # Tres tickets terminales cuyo ticket NO está en STATUS.md.
        for t in ("ARCH-1", "ARCH-2", "ARCH-3"):
            self._recibo(t)
        # Un recibo terminal de un ticket que sigue vivo en STATUS.md: NO se mueve.
        self._recibo("VIG-1")
        # Un recibo no terminal: tampoco se mueve.
        self._recibo("VIG-2", estado="delivered")
        # Un pedido vivo sin recibo: cuenta cupo antes y después (debe quedar igual).
        self._linea_log("VIVO-1--PM-x--20261102", "VIG-2", "2026-11-02T00:00:00-03:00")
        # `.blocked`: uno con ticket archivado, uno viejo, uno reciente y vivo.
        self._bloqueado("BLK-ARCH", "ARCH-1", 1)
        self._bloqueado("BLK-VIEJO", "VIG-3", 10)
        self._bloqueado("BLK-NUEVO", "VIG-2", 1)

        # STATUS-archivo: tres filas closed (sus recibos son candidatos a poda).
        self._status("STATUS-archivo.md",
                     [self._fila(t, "closed") for t in ("ARCH-1", "ARCH-2", "ARCH-3")])
        # STATUS vivo: 6 closed (KEEP_CLOSED=5 → la más vieja sale) + 2 pendientes.
        filas = [self._fila(f"CERR-{n}", "closed") for n in range(1, 7)]
        filas += [self._fila("VIG-1", "closed"), self._fila("VIG-2", "in progress"),
                  self._fila("NEW-1", "pending")]
        self._status("STATUS.md", filas)
        for t in ("VIG-2", "NEW-1"):
            self._ticket_files(t)
        # Un recibo terminal del ticket que sale de STATUS.md en esta pasada.
        self._recibo("CERR-1")

    # --- observación -------------------------------------------------------

    def _tickets(self):
        vistos = []
        for nombre in ("STATUS.md", "STATUS-archivo.md"):
            for linea in (self.gr / "epic-x" / nombre).read_text(encoding="utf-8").splitlines():
                if not linea.startswith("| "):
                    continue
                celda = linea.split("|")[1].strip()
                if celda.startswith("Ticket") or set(celda) <= {"-"}:
                    continue
                vistos.append(celda.split(" ", 1)[0])
        return sorted(set(vistos))

    def _estados(self):
        return {t: status.estado_derivado(t, str(self.gr), str(self.root))
                for t in self._tickets()}

    def _cupo(self):
        return wake_nucleo.vivos_en(str(self.root), puerto=self.puerto)[0]

    def _lanzables(self):
        return lanzables.lanzables(str(self.gr))

    def _recibos(self):
        """(id, bytes) de todos los recibos, vivos o archivados."""
        return collections.Counter(
            (p.name, p.read_bytes())
            for p in self.qdir.rglob("*.delivery"))

    def _lineas_log(self):
        """Todas las líneas del log, vivo o archivado: el invariante vale sobre
        log + archivo (LANZAR-LOG-ARCHIVA archiva terminales viejas por diseño;
        los respaldos `log-respaldo-*` son copias, no decisiones)."""
        pistas = [self.qdir / "log", *sorted((self.qdir / "archivo").rglob("log")),
                  *sorted((self.qdir / "archivo").glob("log-*"))]
        return collections.Counter(
            linea
            for p in pistas
            if p.is_file() and not p.name.startswith("log-respaldo-")
            for linea in p.read_text(encoding="utf-8").splitlines() if linea.strip())

    def _bloqueados(self):
        return collections.Counter(
            (p.name, p.read_bytes()) for p in self.qdir.rglob("*.blocked"))

    def _filas_status(self):
        filas = []
        for nombre in ("STATUS.md", "STATUS-archivo.md"):
            for linea in (self.gr / "epic-x" / nombre).read_text(encoding="utf-8").splitlines():
                if linea.startswith("| ") and "Ticket" not in linea and not set(linea.strip("| -")) <= set("-"):
                    filas.append(linea)
        return collections.Counter(filas)

    def _foto(self):
        return {"recibos": self._recibos(), "log": self._lineas_log(),
                "blocked": self._bloqueados(), "filas": self._filas_status()}

    # --- candados ----------------------------------------------------------

    def test_estado_cupo_y_lanzables_invariantes_con_puerto_caido(self):
        self.assertEqual(archivar.KEEP_CLOSED, 5)
        self.construir()
        antes = (self._estados(), self._cupo(), self._lanzables())
        foto_antes = self._foto()

        hechos = archivar.archive(self.repo, NOW, tables=True)
        self.assertTrue(any(".lanzar" in h for h in hechos), hechos)

        self.assertEqual(self._estados(), antes[0])
        self.assertEqual(self._cupo(), antes[1])
        self.assertEqual(self._lanzables(), antes[2])

        # Ningún archivo desaparece: cada registro sigue vivo o archivado.
        foto_despues = self._foto()
        for clave in ("recibos", "log", "blocked", "filas"):
            self.assertEqual(foto_despues[clave], foto_antes[clave], clave)

    def test_recibos_y_log_de_tickets_archivados_se_mueven_no_se_borran(self):
        self.construir()
        archivar.archive(self.repo, NOW, tables=True)
        destino = self.qdir / "archivo" / MES
        movidos = {p.name for p in destino.glob("*.delivery")}
        for t in ("ARCH-1", "ARCH-2", "ARCH-3", "CERR-1"):
            vivos = [p.name for p in self.qdir.glob(f"{t}--*.delivery")]
            self.assertEqual(vivos, [], t)
            self.assertTrue(any(n.startswith(t + "--") and n.endswith(".delivery")
                                for n in movidos), t)
        # La línea del log se archiva con el recibo: el pedido deja de existir.
        log_vivo = (self.qdir / "log").read_text(encoding="utf-8") if (self.qdir / "log").is_file() else ""
        log_arch = (destino / "log").read_text(encoding="utf-8")
        for t in ("ARCH-1", "ARCH-2", "ARCH-3", "CERR-1"):
            self.assertNotIn(f'"ticket": "{t}"', log_vivo)
            self.assertIn(f'"ticket": "{t}"', log_arch)
        # Los recibos de tickets vivos siguen donde estaban.
        for t in ("VIG-1", "VIG-2"):
            self.assertEqual(len(list(self.qdir.glob(f"{t}--*.delivery"))), 1, t)
        self.assertEqual(len(list(self.qdir.rglob("*.delivery"))), 6)

    def test_blocked_se_archiva_por_ticket_o_antiguedad(self):
        self.construir()
        archivar.archive(self.repo, NOW, tables=True)
        movidos = {p.name for p in (self.qdir / "archivo" / MES).glob("*.blocked")}
        self.assertEqual(movidos, {"BLK-ARCH.json.blocked", "BLK-VIEJO.json.blocked"})
        self.assertTrue((self.qdir / "BLK-NUEVO.json.blocked").is_file())

    def test_el_lector_unico_ve_tambien_el_archivo(self):
        self.construir()
        archivar.archive(self.repo, NOW, tables=True)
        vistos = [d["ticket"] for _, d, _ in dw_nucleo.recibos(str(self.root))]
        for t in ("ARCH-1", "ARCH-2", "ARCH-3", "CERR-1", "VIG-1", "VIG-2"):
            self.assertIn(t, vistos)

    def test_fondo_archiva_tableros_por_status(self):
        vistos = []
        with mock.patch.object(barrido.archivar, "archive",
                               side_effect=lambda *a, **k: vistos.append(k) or []), \
             mock.patch.object(barrido.inbox, "main", return_value=0), \
             mock.patch.object(barrido, "marcar_barrido"):
            barrido.check_y_archivar(self.repo, str(self.root))
        self.assertEqual(len(vistos), 1)
        self.assertIs(vistos[0].get("tables"), True)


def proyectos_mod():
    import core.projects as proyectos
    return proyectos


if __name__ == "__main__":
    unittest.main()
