"""Candados de la prioridad estricta en la fila del gate."""
import fcntl
import json
import os
import sys
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from test_dev_worktree import DevWorktreeFixture
from integracion import salta_en_rapido
from dw import entrega as dw_entrega, nucleo as dw_nucleo
import focus
import suite_semaforo as sem


class PreferenciaTest(unittest.TestCase):
    def setUp(self):
        self.directorio = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, {sem.DIR_ENV: str(self.directorio)}))

    def marcas(self):
        return list(self.directorio.glob("espera-bug-*"))

    def test_bug_pasa_primero_y_los_cupos_activos_siguen(self):
        activos = [sem.intentar() for _ in range(sem.TOPE_SUITES)]
        self.assertEqual(activos, list(range(sem.TOPE_SUITES)))

        def liberar_uno(intervalo):
            self.assertEqual(intervalo, 0.2)
            self.assertEqual(len(self.marcas()), 1)
            self.assertEqual([sem._dueno_de(i) for i in activos], [os.getpid()] * len(activos))
            sem.liberar(activos[0])
            # La mejora vuelve a intentar primero tras la liberación.
            self.assertIsNone(sem.intentar())

        def llega_bug(intervalo):
            self.assertEqual(intervalo, 0.2)
            self.assertEqual(self.marcas(), [])
            with patch.object(sem.time, "sleep", side_effect=liberar_uno) as espera_bug:
                cupo, _ = sem.adquirir(preferente=True)
            espera_bug.assert_called_once()
            self.assertEqual(cupo, activos[0])
            self.assertEqual(self.marcas(), [])
            self.assertIsNone(sem.intentar())
            sem.liberar(cupo)

        with patch.object(sem.time, "sleep", side_effect=llega_bug) as espera_mejora:
            cupo, _ = sem.adquirir()
        espera_mejora.assert_called_once()
        self.assertEqual(cupo, activos[0])
        self.assertEqual([sem._dueno_de(i) for i in activos], [os.getpid()] * len(activos))

    def test_mejora_sin_bug_usa_el_mismo_polling_y_limpia_pid_muerto(self):
        activos = [sem.intentar() for _ in range(sem.TOPE_SUITES)]
        muerta = self.directorio / "espera-bug-999999999-anterior"
        muerta.touch()
        with patch.object(sem.time, "sleep", side_effect=lambda _: sem.liberar(activos[0])) as espera:
            cupo, _ = sem.adquirir()
        espera.assert_called_once_with(0.2)
        self.assertEqual(cupo, activos[0])
        self.assertFalse(muerta.exists())

    def test_interrupcion_quita_solo_la_marca_de_esa_espera(self):
        for _ in range(sem.TOPE_SUITES):
            sem.intentar()
        otra = self.directorio / f"espera-bug-{os.getpid()}-otra"
        otra.touch()

        def cancelar(_):
            self.assertEqual(len(self.marcas()), 2)
            raise KeyboardInterrupt

        with patch.object(sem.time, "sleep", side_effect=cancelar):
            with self.assertRaises(KeyboardInterrupt):
                sem.adquirir(preferente=True)
        self.assertEqual(self.marcas(), [otra])

    def test_publicacion_y_toma_usan_el_mismo_candado(self):
        tocar, tomar = Path.touch, sem._tomar
        with (self.directorio / ".turno").open("a") as competidor:
            def verificar(operacion, ruta, **kwargs):
                with self.assertRaises(BlockingIOError):
                    fcntl.flock(competidor, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return operacion(ruta, **kwargs)

            with patch.object(Path, "touch", lambda ruta, **kw: verificar(tocar, ruta, **kw)):
                with patch.object(sem, "_tomar", lambda ruta: verificar(tomar, ruta)):
                    cupo, _ = sem.adquirir(preferente=True)
        self.assertEqual(cupo, 0)
        self.assertEqual(self.marcas(), [])


class ClaseTicketTest(unittest.TestCase):
    def test_clase_y_lint_usan_la_misma_cabecera(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            focus_dir = root / "focus"
            focus_dir.mkdir()
            ticket = root / "epic-ejemplo" / "tickets" / "DEMO.md"
            ticket.parent.mkdir(parents=True)
            self.assertEqual(focus.clase_ticket(ticket), "mejora")
            for cabecera, clase, errores in (
                ("clase: bug\nclase-validada: PO", "bug", 0),
                ("**clase:** bug\n**clase-validada:** PO", "bug", 0),
                ("clase: bug", "mejora", 0),
                ("clase: mejora", "mejora", 0),
                ("", "mejora", 0),
                ("clase: urgente\nclase-validada: pm", "mejora", 2),
                ("clase: bug\nclase-validada: PO (nota)", "mejora", 1),
                ("clase: bug\nclase: mejora\nclase-validada: PO", "mejora", 1),
                ("clase: bug\n\nEjemplo de cabecera\nclase-validada: PO", "mejora", 0),
            ):
                with self.subTest(cabecera=cabecera):
                    ticket.write_text(f"# DEMO\n\n{cabecera}\n\n## Alcance\nclase: ejemplo\n")
                    self.assertEqual(focus.clase_ticket(ticket), clase)
                    flags = focus.check_dir(str(focus_dir), 60)
                    self.assertEqual(len(flags), errores)
                    self.assertTrue(all(str(ticket) in flag for flag in flags))


@salta_en_rapido
class RegistroPreferenteTest(DevWorktreeFixture, unittest.TestCase):
    def test_registrar_pr_reintenta_y_registra_la_clase_de_cada_corrida(self):
        self.enterContext(patch.dict(os.environ, {sem.DIR_ENV: str(self.base / "sem")}))
        entry = self.launch()
        sha = self.commit(entry)
        dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"])
        ticket = self.root.parent / "epic-ejemplo" / "tickets" / "T-1.md"
        ticket.parent.mkdir(parents=True)
        ticket.write_text("# T-1\n\nclase: bug\n")
        rojo = self.base / "gate-red"
        rojo.touch()
        with patch.object(sem, "_intentar", wraps=sem._intentar) as admision:
            with self.assertRaisesRegex(ValueError, "gate en rojo"):
                self.register_pr(entry, sha)
            self.assertIsNone(admision.call_args.args[0])
            self.assertNotIn("pr", json.loads(dw_nucleo.receipt(str(self.root), entry["id"]).read_text()))
            rojo.unlink()
            ticket.write_text("# T-1\n\nclase: bug\nclase-validada: PO\n")
            self.assertEqual(self.register_pr(entry, sha)["pr_head"], sha)
            self.assertIsNotNone(admision.call_args.args[0])
            self.assertFalse(admision.call_args.args[0].exists())
            previas = admision.call_count
            self.assertEqual(self.register_pr(entry, sha)["pr_head"], sha)
            self.assertEqual(admision.call_count, previas)
        filas = [json.loads(linea) for linea in
                 (self.root.parent / ".sesiones" / "gates.jsonl").read_text().splitlines()]
        self.assertEqual([(f["clase"], f["resultado"]) for f in filas if "clase" in f],
                         [("mejora", "rojo"), ("bug", "ok")])
