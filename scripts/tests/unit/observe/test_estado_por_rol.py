"""ESTADO-POR-ROL: una pantalla de firmas, decisiones y salud, sin mensajes.

Candados del ticket (rojos sin el fix):
1. Dos PR registradas y una mergeada: solo la pendiente, con su head de 12.
2. PR sin UI con `merge_autoriza_sin_ui = ["tecnica"]`: sale con `--rol tecnica`,
   no con `--rol po`.
3. PR ya firmada por el rol sobre ese head: no aparece.
4. Tope de 40 líneas; con 60 firmas corta y dice cuántas quedan fuera.
5. Sin rutas absolutas; sin gestión resoluble sale con 2 y no escribe nada.
6. `oportunidades_items` sigue usando la misma función de firma pendiente.

Todo con dobles: sin gh, sin subprocesos, sin buzones reales.
"""
import contextlib
import datetime
import io
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import tests  # noqa: E402,F401 — aísla el candado global, el turno y los procesos
import observe.role_status as estado  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.pending as pendientes  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import merged_pr as pr_mergeada  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

HOY = datetime.datetime(2026, 11, 27, 23, 0, tzinfo=datetime.timezone.utc)
HEAD_A = "a" * 40
HEAD_B = "b" * 40
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class EstadoPorRolTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir()
        (self.gestion / "epic-A").mkdir()
        (self.gestion / "epic-A" / "STATUS.md").write_text(CABECERA, encoding="utf-8")
        self.project = self.base / "app"
        self.project.mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n'
            'merge_autoriza_sin_ui = ["tecnica"]\n', encoding="utf-8")

        self.estados_pr = {}
        vistas = patch.object(pr_mergeada, "_vista_pr",
                              side_effect=lambda project, pr: self.estados_pr.get(
                                  pr, {"state": "OPEN"}))
        vistas.start()
        self.addCleanup(vistas.stop)
        vivos = patch.object(wake_nucleo, "vivos_en", return_value=(2, []))
        vivos.start()
        self.addCleanup(vivos.stop)
        decisiones = patch.object(inbox, "_decisiones_pendientes", return_value=[])
        decisiones.start()
        self.addCleanup(decisiones.stop)

    def _config(self, texto):
        cfg = self.root / ".agent-relay" / "proyecto.toml"
        cfg.parent.mkdir(exist_ok=True)
        cfg.write_text(texto, encoding="utf-8")

    def _recibo(self, pid, pr, head, *, ticket="ESTADO", preview="__sin_clave__"):
        datos = {"id": pid, "status": "delivered", "pr": pr, "pr_head": head,
                 "commit": head, "project": str(self.project), "ticket": ticket}
        if preview != "__sin_clave__":
            datos["preview"] = preview
        path = self.root / ".lanzar" / f"{pid}.delivery"
        path.write_text(json.dumps(datos), encoding="utf-8")
        viejo = (HOY - datetime.timedelta(minutes=45)).timestamp()
        os.utime(path, (viejo, viejo))
        return datos

    def _gate(self, pr, head):
        fila = {"proyecto": self.project.name, "pr": pr, "sha": head,
                "resultado": "ok", "tests": {"corridos": 12, "fallidos": 0, "errores": 0}}
        (self.gestion / ".sesiones" / "gates.jsonl").write_text(
            json.dumps(fila) + "\n", encoding="utf-8")

    def _corre(self, *argv):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = estado.main([str(self.root), *argv])
        return rc, salida.getvalue()

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_dos_prs_una_mergeada_lista_solo_la_pendiente_con_head_de_12(self):
        self._recibo("E--1", 7, HEAD_A, ticket="PENDIENTE")
        self._recibo("E--2", 8, HEAD_B, ticket="MERGEADA")
        self.estados_pr[8] = {"state": "MERGED"}
        self._gate(7, HEAD_A)
        rc, salida = self._corre("--rol", "po")
        self.assertEqual(rc, 0)
        self.assertIn(HEAD_A[:12], salida)
        self.assertNotIn(HEAD_B[:12], salida)
        self.assertIn("PENDIENTE", salida)
        self.assertNotIn("MERGEADA", salida)
        self.assertIn("gate ok 12/0/0", salida)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pr_sin_ui_solo_aparece_con_el_rol_de_la_politica(self):
        self._recibo("E--3", 9, HEAD_A, ticket="SIN-UI", preview="")
        rc, salida = self._corre("--rol", "tecnica")
        self.assertEqual(rc, 0)
        self.assertIn(HEAD_A[:12], salida)
        self.assertIn("SIN-UI", salida)
        _, salida_po = self._corre("--rol", "po")
        self.assertNotIn(HEAD_A[:12], salida_po)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_firma_del_rol_sobre_el_head_saca_la_firma(self):
        self._recibo("E--4", 10, HEAD_A, ticket="FIRMADA")
        ruta = self.gestion / ".sesiones" / "aprobaciones.jsonl"
        ruta.write_text(json.dumps({"pr": 10, "sha": HEAD_A, "por": "po"}) + "\n",
                        encoding="utf-8")
        _, salida_po = self._corre("--rol", "po")
        self.assertNotIn(HEAD_A[:12], salida_po)
        _, salida_tec = self._corre("--rol", "tecnica")
        self.assertIn(HEAD_A[:12], salida_tec)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tope_de_40_lineas_dice_cuántas_quedan_fuera(self):
        for n in range(60):
            self._recibo(f"E--{n:03}", 100 + n, f"{n + 1:040x}", ticket=f"T{n:03}")
        rc, salida = self._corre("--rol", "po")
        self.assertEqual(rc, 0)
        lineas = salida.splitlines()
        self.assertLessEqual(len(lineas), estado.TOPE_LINEAS)
        self.assertIn("líneas más fuera del tope", lineas[-1])
        self.assertNotIn("T059", salida)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_rutas_absolutas_incluida_la_decision(self):
        self._recibo("E--5", 11, HEAD_A, ticket="SIN-RUTAS")
        mensaje = SimpleNamespace(id="M-777",
                                  sent=(HOY - datetime.timedelta(minutes=5)).strftime(inbox.FMT),
                                  text=f"autoriza cambios en {self.project}")
        with patch.object(inbox, "_decisiones_pendientes", return_value=[("PM-x", mensaje)]):
            rc, salida = self._corre("--rol", "po")
        self.assertEqual(rc, 0)
        self.assertIn("M-777", salida)
        self.assertRegex(salida, r"M-777 \d+ min:")
        for ruta in (str(self.root), str(self.gestion), str(self.project)):
            self.assertNotIn(ruta, salida)

    def test_sin_gestion_resoluble_sale_2_y_no_escribe(self):
        suelta = self.base / "suelta"
        suelta.mkdir()
        antes = sorted(str(p.relative_to(suelta)) for p in suelta.rglob("*"))
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida), contextlib.redirect_stderr(salida):
            rc = estado.main([str(suelta), "--rol", "po"])
        self.assertEqual(rc, 2)
        self.assertIn("sin gestión resoluble", salida.getvalue())
        self.assertEqual(antes, sorted(str(p.relative_to(suelta)) for p in suelta.rglob("*")))

    def test_rol_sin_vista_definida_sale_2(self):
        salida = io.StringIO()
        with contextlib.redirect_stderr(salida):
            rc = estado.main([str(self.root), "--rol", "otro"])
        self.assertEqual(rc, 2)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pm_reutiliza_la_proyeccion_del_buzon(self):
        with patch.object(pendientes, "_pm", return_value=["PM-x:", "no leidos: ninguno"]) as pm:
            rc, salida = self._corre("--rol", "pm", "--buzon", "PM-x")
        self.assertEqual(rc, 0)
        pm.assert_called_once()
        self.assertIn("no leidos: ninguno", salida)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_linea_salud_publica_y_oportunidades_comparten_firma(self):
        self._recibo("E--6", 12, HEAD_A, ticket="COMPARTIDA")
        self._gate(12, HEAD_A)
        self._config('[roles.po]\nbuzon = "claude"\n')
        (self.gestion / ".sesiones" / "gate-cola.jsonl").write_text(
            json.dumps({"id": "G-1", "estado": "corriendo", "tipo": "registro"}) + "\n"
            + json.dumps({"id": "G-2", "estado": "encolado", "tipo": "entrega"}) + "\n",
            encoding="utf-8")
        salud = estado.linea_salud(str(self.root), str(self.gestion), HOY)
        self.assertIn("1 corriendo 1 en espera", salud)
        self.assertIn("cupo 2/", salud)
        self.assertIn("lanzables", salud)

        firmas = pendientes.firmas_pendientes(str(self.root), HOY)
        self.assertEqual(len(firmas), 1)
        with patch.object(pr_watch, "oportunidades_lineas_quietas", return_value=([], [])):
            salida = pendientes.oportunidades_items(
                str(self.root), str(self.gestion), HOY, filas=[], lanz=[], estado={})
        # AVISOS-SOLO-CON-ACCION: la base devuelve 3 valores y el fix agrega
        # `_rutas`. Afirmar el conteo aquí deja el rojo sobre la base por
        # aserción, no por error de carga al desempaquetar.
        self.assertEqual(len(salida), 4, salida)
        items, _quietas, _flags, _rutas = salida
        self.assertEqual(items, [(firmas[0]["texto"], firmas[0]["etiqueta"])])


if __name__ == "__main__":
    unittest.main()
