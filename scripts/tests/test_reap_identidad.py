"""Candados de identidad por pasada del reap."""
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
import harness as puerto  # noqa: E402
import vigilar  # noqa: E402


def cargar(nombre):
    return puerto.cargar(ADAPTERS, nombre)


class ReapIdentidadTest(unittest.TestCase):
    def test_ciclo_lee_sesiones_una_vez_y_reusa_la_lista(self):
        sesiones = [{"id": "s1", "buzon": "PM-x"}, {"id": "s2", "buzon": "PM-x"}]

        class Harness:
            llamadas = 0
            firmantes = {}

            def sesiones(self, _root):
                self.llamadas += 1
                for s in sesiones:
                    self.firmantes[s["id"]] = self.firmantes.get(s["id"], 0) + 1
                return sesiones

        h = Harness()
        recibidas = []

        def paso(_h, _root, sesiones=None, **_kwargs):
            if sesiones is None:
                sesiones = _h.sesiones(_root)
            recibidas.append(sesiones)
            return []

        with (patch.object(vigilar, "avisar_terminados", paso),
              patch.object(vigilar, "reap_borrados", paso),
              patch.object(vigilar, "vigilar_turnos", paso),
              patch.object(vigilar, "barrer_forms_colgados", paso),
              patch.object(vigilar, "avisar_busy_largo", paso)):
            vigilar.ciclo(h, tempfile.gettempdir(), en_seco=True)
        self.assertEqual(h.llamadas, 1)
        self.assertEqual(h.firmantes, {"s1": 1, "s2": 1})
        self.assertEqual(len(recibidas), 5)
        self.assertTrue(all(lista is sesiones for lista in recibidas))

    def test_estado_inexistente_es_keyerror_en_todos_los_adapters(self):
        with tempfile.TemporaryDirectory() as root:
            for nombre in ("claude", "codex", "falso", "opencode"):
                with self.subTest(adapter=nombre):
                    kwargs = {}
                    if nombre == "opencode":
                        import sqlite3
                        db = os.path.join(root, "opencode.db")
                        con = sqlite3.connect(db)
                        con.executescript(
                            "create table session_v2 (id text, parent_id text, title text, "
                            "directory text, time_archived int, time_busy int, time_idle int);")
                        con.commit()
                        con.close()
                        kwargs["db_path"] = db
                    h = cargar(nombre).crear(root, **kwargs)
                    with self.assertRaises(KeyError):
                        h.estado("sesion-inexistente")

    def test_sesiones_comparte_identidad_entre_buzones(self):
        import sqlite3
        import json
        with tempfile.TemporaryDirectory() as root:
            project = os.path.join(root, "project")
            inbox_root = os.path.join(root, "inbox")
            os.makedirs(inbox_root)
            os.makedirs(os.path.join(project, ".git"))
            with open(os.path.join(project, ".scrum.toml"), "w") as f:
                f.write('gestion = "../inbox"\n')
            for pm in ("PM-a", "PM-b"):
                with open(os.path.join(inbox_root, pm + ".md"), "w") as f:
                    f.write("# " + pm + "\n")
            db = os.path.join(root, "opencode.db")
            con = sqlite3.connect(db)
            con.executescript(
                "create table session_v2 (id text, parent_id text, title text, directory text, "
                "time_archived int, time_busy int, time_idle int, time_created int);"
                "create table session_message (session_id text, type text, time_created int, "
                "time_updated int, data text);")
            con.execute("insert into session_v2 values (?, null, ?, ?, null, 0, 1, 1)",
                        ("ses_candidata_real", "PM", project))
            for t, pm in enumerate(("PM-a", "PM-b"), 1):
                data = {"content": [{"type": "tool", "state": {"input": {
                    "command": f"python3 inbox.py read {inbox_root} {pm}"}}}]}
                con.execute("insert into session_message values (?, 'assistant', ?, ?, ?)",
                            ("ses_candidata_real", t, t, json.dumps(data)))
            con.commit()
            con.close()
            adapter = cargar("opencode")
            h = adapter.crear(inbox_root, db_path=db)
            llamadas = []
            consultas = []
            busquedas = []
            wake = adapter._wake()
            original_rows = wake._read_rows
            original_signers = wake.signers
            original_find_all = wake.find_all_sessions

            def contar(db_conn, sid):
                llamadas.append(sid)
                return original_signers(db_conn, sid)

            def contar_busqueda(db_conn, repo, pm, _rows=None, _ident=None):
                busquedas.append(pm)
                return original_find_all(db_conn, repo, pm, _rows=_rows, _ident=_ident)

            def contar_rows(db_conn):
                consultas.append("lecturas-inbox")
                return original_rows(db_conn)

            with patch.object(wake, "signers", contar), \
                    patch.object(wake, "find_all_sessions", contar_busqueda), \
                    patch.object(wake, "_read_rows", contar_rows):
                sesiones = h.sesiones(inbox_root)
            self.assertEqual([s["id"] for s in sesiones], ["ses_candidata_real"])
            self.assertEqual(busquedas, ["PM-a", "PM-b"])
            self.assertEqual(llamadas, ["ses_candidata_real"])
            self.assertEqual(consultas, ["lecturas-inbox"])

    def test_reap_omite_archivado_de_dev_ausente(self):
        class Harness:
            archivadas = []
            borradas = []

            def sesiones(self, _root):
                return []

            def estado(self, _sid):
                raise KeyError("sesion desconocida")

            def ultimo_turno(self, _sid):
                raise AssertionError("no debe consultar el historial")

            def encontrar(self, _root, _buzon):
                return None

            def archivar(self, sid, _destino):
                self.archivadas.append(sid)

            def borrar(self, sid):
                self.borradas.append(sid)
                return True

        h = Harness()
        with tempfile.TemporaryDirectory() as root:
            os.makedirs(os.path.join(root, ".lanzar"))
            with patch.object(vigilar, "_gestion", return_value=root), \
                    patch("inbox.devs_procesados", return_value={"dev-ausente"}):
                resultado = vigilar.reap_borrados(h, root, en_seco=False)
        self.assertEqual(resultado, [])
        self.assertEqual(h.archivadas, [])
        self.assertEqual(h.borradas, [])


if __name__ == "__main__":
    unittest.main()
