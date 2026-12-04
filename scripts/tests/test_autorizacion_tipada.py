"""AUTORIZACION-TIPADA: los once candados del ticket, sobre buzones reales.

Las filas se leen del archivo del buzón; la CLI se prueba por `inbox.main`,
que debe salir con 2 y no escribir cuando el pedido es inválido.
"""
import contextlib
import datetime
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
ROOT_REPO = os.path.dirname(SCRIPTS)
CANDADO_GLOBAL = True  # recorre adapters/ buscando importaciones de autorizacion
sys.path.insert(0, SCRIPTS)

import tests  # noqa: E402,F401 — aísla reloj, turno y procesos
import messaging.authorization as autorizacion  # noqa: E402
import observe.role_status as estado  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.roles as roles  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # RUST-30 R9: los pedidos --pide envían por el puente outbox (G-2720)
from worktree_fixture import lento  # RUST-30 R9: frontera T3 lee integración vía @lento (igual que R8)

HOY = datetime.datetime(2026, 11, 28, 12, 0, tzinfo=datetime.timezone.utc)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class AutorizacionBase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.proyecto = self.base / "app"
        (self.proyecto / ".agent-relay").mkdir(parents=True, exist_ok=True)
        self.root = self.proyecto / "inbox"
        self.root.mkdir()
        (self.proyecto / "epic-A").mkdir()
        (self.proyecto / "epic-A" / "STATUS.md").write_text(CABECERA, encoding="utf-8")
        self.suelto = mock.patch.object(inbox.proyectos, "suelto")
        self.suelto.start()
        self.addCleanup(self.suelto.stop)
        vivos = mock.patch.object(wake_nucleo, "vivos_en", return_value=(0, []))
        vivos.start()
        self.addCleanup(vivos.stop)
        decisiones = mock.patch.object(inbox, "_decisiones_pendientes", return_value=[])
        decisiones.start()
        self.addCleanup(decisiones.stop)
        self.config()

    def config(self, acciones_tecnica=(), con_dueno=True, asistente="asistente"):
        config_local(self.proyecto).write_text(
            f'gestion = "{self.proyecto}"\nasistente_dueno = "{asistente}"\n',
            encoding="utf-8")
        lineas = ['[roles.po]', 'buzon = "PO"', '[roles.tecnica]', 'buzon = "claude"']
        if acciones_tecnica:
            lineas.append("acciones = [" + ", ".join(f'"{a}"' for a in acciones_tecnica) + "]")
        if con_dueno:
            lineas += ['[roles.dueno]', 'buzon = "dueno"',
                       'acciones = ["sin-rojo", "candados-ok"]']
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            "\n".join(lineas) + "\n", encoding="utf-8")

    def filas(self, buzon):
        return inbox.messages(str(self.root), buzon)

    def cli(self, tipo, ticket, motivo, *opciones):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            code = inbox.main(["send", str(self.root), "--from", "PM-x",
                               "--pide", tipo, "--ticket", ticket,
                               *opciones, motivo])
        return code, err.getvalue()

    def bytes_totales(self):
        return {p.name: p.read_bytes() for p in self.root.glob("*.md")}

    def estado(self, rol="tecnica"):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            codigo = estado.main([str(self.root), "--rol", rol])
        return codigo, salida.getvalue()


class Candados(AutorizacionBase):
    # 1
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_01_files_a_tecnica_y_cero_en_po(self):
        self.config(acciones_tecnica=["autoriza:files"])
        codigo, err = self.cli("files", "AX-1", "/repo/a.py\n/repo/b.py")
        self.assertEqual((codigo, err), (0, ""))
        self.assertEqual(len(self.filas("claude")), 1)
        self.assertEqual(self.filas("PO"), [])
        texto = self.filas("claude")[0].text
        self.assertIn("{clase:autorizacion}", texto)
        self.assertIn("tipo=files", texto)
        self.assertIn("ticket=AX-1", texto)
        self.assertIn("/repo/a.py", texto)
        self.assertIn("/repo/b.py", texto)

    # 2
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_02_tope_sin_rol_va_al_asistente_con_al_dueno(self):
        self.config(acciones_tecnica=["autoriza:files"])
        codigo, err = self.cli("tope", "AX-2", "hay que crecer")
        self.assertEqual((codigo, err), (0, ""))
        self.assertEqual(self.filas("PO"), [])
        self.assertEqual(self.filas("claude"), [])
        filas = self.filas("asistente")
        self.assertEqual(len(filas), 1)
        self.assertTrue(filas[0].text.startswith("[al-dueño]"), filas[0].text)
        self.assertIn("módulo nuevo", filas[0].text)
        self.assertIn("Files", filas[0].text)

    # 3
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_03_candados_sin_reemplazo_al_dueno_con_reemplazo_a_tecnica(self):
        self.config(acciones_tecnica=["autoriza:candados-ok"])
        codigo, _ = self.cli("candados-ok", "AX-3", "borra una aserción")
        self.assertEqual(codigo, 0)
        filas = self.filas("asistente")
        self.assertEqual(len(filas), 1)
        self.assertTrue(filas[0].text.startswith("[al-dueño]"))
        self.assertIn("sin reemplazo", filas[0].text)
        codigo, _ = self.cli("candados-ok", "AX-4", "borra otra aserción",
                             "--reemplazo", "test_x::test_y")
        self.assertEqual(codigo, 0)
        self.assertEqual(len(self.filas("claude")), 1)
        self.assertIn("ticket=AX-4", self.filas("claude")[0].text)

    # 4
    def test_04_pide_otra_cosa_sale_dos_sin_escribir(self):
        self.config(acciones_tecnica=["autoriza:files"])
        antes = self.bytes_totales()
        codigo, err = self.cli("otra-cosa", "AX-5", "motivo")
        self.assertEqual(codigo, 2)
        self.assertIn("desconocido", err)
        self.assertEqual(self.bytes_totales(), antes)

    # 5
    def test_05_files_sin_rutas_completas_sale_dos_sin_escribir(self):
        self.config(acciones_tecnica=["autoriza:files"])
        antes = self.bytes_totales()
        codigo, err = self.cli("files", "AX-6", "hay que tocar scripts/relay.py inbox")
        self.assertEqual(codigo, 2)
        self.assertIn("rutas completas", err)
        self.assertEqual(self.bytes_totales(), antes)

    # 6
    def test_06_config_sin_acciones_no_autoriza_sin_rojo(self):
        self.config(acciones_tecnica=(), con_dueno=False)
        self.assertFalse(roles.puede("PM-x", "sin-rojo", str(self.proyecto)))
        self.assertFalse(roles.puede("PM-x", "candados-ok", str(self.proyecto)))

    # 7
    def test_07_autoriza_files_no_depende_de_la_raiz(self):
        self.config(acciones_tecnica=["autoriza:files"])
        self.assertFalse(roles.puede("PM-x", "autoriza:files", str(self.root)))
        self.assertFalse(roles.puede("PM-x", "autoriza:files", str(self.proyecto)))
        self.assertTrue(roles.puede("claude", "autoriza:files", str(self.root)))
        self.assertTrue(roles.puede("claude", "autoriza:files", str(self.proyecto)))

    # 8
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_08_exigir_acepta_autorizacion_de_tecnica_no_de_un_pm(self):
        self.config(acciones_tecnica=["autoriza:sin-rojo"])
        self.cli("sin-rojo", "AX-8", "rojo sin fix")
        mid = self.filas("claude")[0].id
        inbox.send(str(self.root), "PM-x", "claude", f"[respuesta] {mid} autorizado")
        roles.exigir_decision_dueno("dueno", "sin-rojo", mid, root=str(self.root),
                                    base=str(self.root), tipo="sin-rojo", ticket="AX-8")
        self.config(acciones_tecnica=["autoriza:sin-rojo"])
        self.cli("sin-rojo", "AX-9", "otro rojo")
        mid2 = [m for m in self.filas("claude") if m.id != mid][0].id
        inbox.send(str(self.root), "claude", "PM-x", f"[respuesta] {mid2} autorizado")
        with self.assertRaisesRegex(ValueError, "sin-respuesta|autoriza"):
            roles.exigir_decision_dueno("dueno", "sin-rojo", mid2, root=str(self.root),
                                        base=str(self.root), tipo="sin-rojo", ticket="AX-9")

    # 9
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_09_cita_de_otro_ticket_o_tipo_falla(self):
        self.config(acciones_tecnica=["autoriza:sin-rojo", "autoriza:candados-ok"])
        self.cli("sin-rojo", "AX-10", "rojo sin fix")
        mid = self.filas("claude")[0].id
        inbox.send(str(self.root), "PM-x", "claude", f"[respuesta] {mid} autorizado")
        with self.assertRaisesRegex(ValueError, "otro ticket"):
            roles.exigir_decision_dueno("dueno", "sin-rojo", mid, root=str(self.root),
                                        base=str(self.root), tipo="sin-rojo", ticket="OTRO-1")
        with self.assertRaisesRegex(ValueError, "otro tipo"):
            roles.exigir_decision_dueno("dueno", "candados-ok", mid, root=str(self.root),
                                        base=str(self.root), tipo="candados-ok", ticket="AX-10")

    # 10
    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_10_estado_lista_y_deja_de_listar_al_cerrar(self):
        self.config(acciones_tecnica=["autoriza:files"])
        self.cli("files", "AX-11", "/repo/a.py")
        mid = self.filas("claude")[0].id
        codigo, salida = self.estado()
        self.assertEqual(codigo, 0)
        self.assertIn("Autorizaciones pendientes:", salida)
        self.assertIn(mid, salida)
        inbox.send(str(self.root), "PM-x", "claude", f"[respuesta] {mid} autorizado")
        _, salida2 = self.estado()
        self.assertNotIn(mid, salida2)

    # 11
    def test_11_tipos_salen_de_acciones_y_adapters_no_importan(self):
        fuente = Path(SCRIPTS, "messaging/authorization.py").read_text(encoding="utf-8")
        self.assertIn("roles.ACCIONES", fuente)
        self.assertEqual(set(autorizacion.TIPOS),
                         {a.split(":", 1)[1] for a in roles.ACCIONES
                          if a.startswith("autoriza:")})
        for base, dirs, archivos in os.walk(os.path.join(ROOT_REPO, "adapters")):
            dirs[:] = [d for d in dirs if not d.startswith(".")]
            for nombre in archivos:
                if not nombre.endswith((".py", ".js")):
                    continue
                ruta = os.path.join(base, nombre)
                self.assertNotIn("autorizacion",
                                 Path(ruta).read_text(encoding="utf-8"), ruta)
        fuente_inbox = Path(SCRIPTS, "messaging/mailbox.py").read_text(encoding="utf-8")
        self.assertIn('"--pide"', fuente_inbox)
        self.assertNotIn("def pedir(", fuente_inbox)

    def test_tope_que_pide_subir_el_tope_sale_dos(self):
        self.config(acciones_tecnica=["autoriza:tope"])
        antes = self.bytes_totales()
        codigo, err = self.cli("tope", "AX-12", "subir el tope de frontera.txt a 1700")
        self.assertEqual(codigo, 2)
        self.assertIn("frontera.txt", err)
        self.assertEqual(self.bytes_totales(), antes)


if __name__ == "__main__":
    unittest.main()
