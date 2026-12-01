"""RELOJ-SIN-REPOSO R8: candados del módulo propio de línea viva.

Sobre la base sin esta PR el archivo carga y los tests fallan por aserción:
`getattr(sweep, "lineas_vivas", None)` es None. Así el rojo-sin-fix del registro
no depende de un error de carga (un test que no carga no prueba nada).
"""
import datetime
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: F401,F403 — aísla el candado global y el turno de suite
import sweep.sweep as barrido  # noqa: E402 — presente en la base
import sweep  # noqa: E402 — el paquete existe en la base; el símbolo es nuevo

HOY = datetime.datetime(2026, 11, 30, 19, 0,
                        tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


def _lineas_vivas(caso):
    """R8: resuelve el símbolo nuevo y aserta antes de usarlo."""
    modulo = getattr(sweep, "lineas_vivas", None)
    caso.assertIsNotNone(modulo, "RELOJ-SIN-REPOSO: falta sweep.lineas_vivas")
    return modulo


class LineasVivasTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = Path(tmp.name)
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()

    def test_linea_con_recibo_en_gate_no_se_propone_para_descartar(self):
        """Criterio 3: pedido vivo en la línea, aunque el tip sea viejo."""
        lineas_vivas = _lineas_vivas(self)
        nombre = "l-demo"
        (self.root / ".lineas" / f"{nombre}.json").write_text(
            json.dumps({"linea": nombre, "branch": f"pm/{nombre}", "status": "open"}),
            encoding="utf-8")
        antiguo = (HOY - datetime.timedelta(days=6)).timestamp()
        os.utime(self.root / ".lineas" / f"{nombre}.json", (antiguo, antiguo))
        (self.root / ".lanzar" / "Q--PM-q--1.delivery").write_text(
            json.dumps({"id": "Q--PM-q--1", "ticket": "QUIETO-1", "linea": nombre,
                        "status": "en_gate"}), encoding="utf-8")

        def git_falso(project, *args):
            if args[:1] == ("branch",):
                return f"pm/{nombre}\n"
            if args[:3] == ("log", "-1", "--format=%ct"):
                return str(antiguo)
            if args[:1] == ("log",):
                return ""  # sin commits propios sobre main
            return None

        with patch.object(barrido, "_proyectos_con_lineas", return_value=[str(self.gestion)]), \
                patch.object(barrido, "_git", side_effect=git_falso), \
                patch.object(barrido.refmain, "sha", return_value="a" * 40), \
                patch.object(lineas_vivas, "launch_records", return_value=[]), \
                patch.object(barrido.inbox, "_linea_en_main", return_value=None), \
                patch.object(barrido.inbox, "devs_corriendo", return_value={}), \
                patch.object(barrido, "_dias_quieta", return_value=5.0):
            restos = barrido.restos_de_lineas(str(self.root), str(self.gestion))
        self.assertEqual(restos, [])

    def test_linea_viva_y_clave_estable_viven_en_el_modulo_propio(self):
        """R7: la extracción conserva conducta y deja bajo tope a `sweep.py`."""
        lineas_vivas = _lineas_vivas(self)
        self.assertEqual(
            lineas_vivas.clave_resto("linea l-demo sin commits propios sobre main desde hace 5 dias"),
            "linea:l-demo")
        self.assertEqual(
            lineas_vivas.clave_resto("rama huerfana pm/x en /repo (sin registro de linea)"),
            "rama:pm/x")
        (self.root / ".lanzar" / "Q--PM-q--1.delivery").write_text(
            json.dumps({"id": "Q--PM-q--1", "ticket": "QUIETO-1", "linea": "l-demo",
                        "status": "en_gate"}), encoding="utf-8")
        with patch.object(lineas_vivas.inbox, "devs_corriendo", return_value={}), \
                patch.object(lineas_vivas, "launch_records", return_value=[]):
            self.assertTrue(lineas_vivas.linea_con_pedido_vivo(str(self.root), "l-demo"))

    def test_dedup_por_clave_estable_vive_en_el_modulo_propio(self):
        """R9: el dedup con clave estable avisa una vez y calla al repetir el hecho."""
        lineas_vivas = _lineas_vivas(self)
        avisar = getattr(lineas_vivas, "avisar_nuevos", None)
        self.assertIsNotNone(avisar, "RELOJ-SIN-REPOSO: falta lineas_vivas.avisar_nuevos")
        enviados = []

        def enviar(_root, _destino, _origen, texto):
            enviados.append(texto)

        with patch.object(lineas_vivas.roles, "po", return_value="PO"), \
                patch.object(lineas_vivas.ruteo, "enviar", side_effect=enviar):
            primeros = avisar(
                str(self.root), ".aviso", ["linea l-demo sin commits propios desde hace 2 dias"],
                lambda nuevos: "\n".join(nuevos), lineas_vivas.clave_resto)
            segundos = avisar(
                str(self.root), ".aviso", ["linea l-demo sin commits propios desde hace 3 dias"],
                lambda nuevos: "\n".join(nuevos), lineas_vivas.clave_resto)
        self.assertEqual(primeros, ["linea l-demo sin commits propios desde hace 2 dias"])
        self.assertEqual(segundos, [])
        self.assertEqual(len(enviados), 1)
        self.assertTrue((self.root / ".aviso").is_file())


if __name__ == "__main__":
    unittest.main()
