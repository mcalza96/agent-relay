"""REGISTROS-POR-LINEA · las entradas de una línea no bloquean lanzamientos.

Criterios 1 a 3 del ticket, más el lector único (4) y el congelamiento al
lanzar (punto 3 de la solución). Sin la clave en `proyecto.toml` el resultado
es el de hoy: dos tickets que solo comparten `frontera.txt` siguen chocando.
"""
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import core.projects as proyectos  # noqa: E402
from worktree import freeze as congela  # noqa: E402
import board.launchable as modulo  # noqa: E402 -- alias de board/launchable

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lineas").mkdir(parents=True)
        (self.root / ".lanzar").mkdir()
        (self.gestion / "epic-Q" / "tickets").mkdir(parents=True)
        self.project = base / "repo"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.gestion / "epic-Q" / "STATUS.md").write_text(
            CABECERA + self.fila("QQ-A") + self.fila("QQ-B"), encoding="utf-8")
        (self.root / ".pm-sessions.json").write_text(
            json.dumps({"PM-a": {"id": "ses-A", "harness": "opencode"}}),
            encoding="utf-8")
        registro = {str(self.project): {"repo": str(self.project),
                                        "gestion": str(self.gestion)}}
        parche = patch.object(proyectos, "leer", lambda casa=None: registro)
        parche.start()
        self.addCleanup(parche.stop)

    def fila(self, ticket):
        return (f"| {ticket} algo | pm/a | - | pending | - | - | "
                "2026-11-29 12:00 -0300 |\n")

    def config(self, texto):
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            texto, encoding="utf-8")

    def ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(
            f"- `{a}`\n" for a in archivos)
        (self.gestion / "epic-Q" / "tickets" / (ticket + ".md")).write_text(
            cuerpo, encoding="utf-8")

    def pedido_vivo(self, ticket):
        linea = {"linea": "l-b", "pm": "PM-a", "branch": "pm/l-b"}
        (self.root / ".lineas" / "l-b.json").write_text(
            json.dumps(linea), encoding="utf-8")
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": "ped-b", "pm": "PM-a", "ticket": ticket,
                        "session": "ses-b", "status": "pending",
                        "linea": "l-b"}) + "\n", encoding="utf-8")
        (self.root / ".lanzar" / ".aviso-dev").write_text("ses-b\n", encoding="utf-8")
        (self.root / ".lanzar" / "ped-b.delivery").write_text(
            json.dumps({"id": "ped-b", "status": "delivered", "linea": "l-b"}),
            encoding="utf-8")

    def motivos(self):
        return {r["ticket"]: r["motivo"]
                for r in modulo.lanzables(str(self.gestion))}


class RegistrosPorLineaTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_criterio_1_solo_frontera_compartida_no_bloquea(self):
        self.config('registros_por_linea = ["scripts/frontera.txt"]\n')
        self.ticket("QQ-A", ["./scripts/frontera.txt"])
        self.ticket("QQ-B", ["./scripts/frontera.txt"])
        self.pedido_vivo("QQ-B")
        self.assertIsNone(self.motivos()["QQ-A"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_rutas_normalizadas_en_la_config_y_en_los_files(self):
        self.config('registros_por_linea = ["./scripts/frontera.txt"]\n')
        self.ticket("QQ-A", ["scripts/frontera.txt"])
        self.ticket("QQ-B", ["scripts/frontera.txt"])
        self.pedido_vivo("QQ-B")
        self.assertIsNone(self.motivos()["QQ-A"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_criterio_2_otra_ruta_compartida_sigue_bloqueando(self):
        self.config('registros_por_linea = ["scripts/frontera.txt"]\n')
        self.ticket("QQ-A", ["scripts/frontera.txt", "scripts/otro.py"])
        self.ticket("QQ-B", ["scripts/frontera.txt", "scripts/otro.py"])
        self.pedido_vivo("QQ-B")
        self.assertEqual(self.motivos()["QQ-A"], "espera a QQ-B en la línea l-b")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_criterio_3_sin_la_clave_igual_que_hoy(self):
        self.config('gate = "true"\n')
        self.ticket("QQ-A", ["scripts/frontera.txt"])
        self.ticket("QQ-B", ["scripts/frontera.txt"])
        self.pedido_vivo("QQ-B")
        self.assertEqual(self.motivos()["QQ-A"], "espera a QQ-B en la línea l-b")

    def test_criterio_4_sin_open_nuevo_y_clave_por_el_lector_unico(self):
        src = Path(modulo.__file__).read_text(encoding="utf-8")
        self.assertIn("receipt_contract.registros_por_linea", src)
        self.assertNotIn("proyecto.toml", src)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_congela_por_ruta_no_frena_el_lanzamiento_pero_si_el_registro(self):
        self.config('registros_por_linea = ["scripts/frontera.txt"]\n')
        self.ticket("QQ-A", ["scripts/frontera.txt"])
        self.ticket("QQ-B", ["scripts/otro.py"])
        (self.gestion / "decisiones").mkdir()
        (self.gestion / "decisiones" / "D.md").write_text(
            "estado: vigente\n\ncongela: scripts/frontera.txt\n", encoding="utf-8")
        self.assertIsNone(self.motivos()["QQ-A"])
        # El lanzamiento mismo ya no congela por esa ruta.
        congela.exigir_descongelado(
            str(self.root), str(self.project), "QQ-A",
            lambda g, t: (True, {"scripts/frontera.txt"}))
        # El registro de la PR sigue congelando: solo cambia el lanzamiento.
        self.assertIn("congela", congela._congelado(
            str(self.gestion), {"scripts/frontera.txt"}, "QQ-B") or "")


if __name__ == "__main__":
    unittest.main()
