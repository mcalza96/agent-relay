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

    def test_ciclo_comparte_estado_e_historial_por_sesion(self):
        class Harness:
            estados = 0
            turnos = 0

            def sesiones(self, _root):
                return [{"id": "s1"}]

            def estado(self, _sid):
                self.estados += 1
                return {"estado": "inactiva"}

            def ultimo_turno(self, _sid):
                self.turnos += 1
                return {"cuando": "t"}

        h = Harness()

        def paso(puerto_p, _root, **_kwargs):
            puerto_p.estado("s1")
            puerto_p.ultimo_turno("s1")
            return []

        with (patch.object(vigilar, "avisar_terminados", paso),
              patch.object(vigilar, "reap_borrados", paso),
              patch.object(vigilar, "vigilar_turnos", paso),
              patch.object(vigilar, "barrer_forms_colgados", paso),
              patch.object(vigilar, "avisar_busy_largo", paso)):
            vigilar.ciclo(h, tempfile.gettempdir(), en_seco=True)
        self.assertEqual(h.estados, 1)
        self.assertEqual(h.turnos, 1)

    def test_estado_inexistente_conserva_contrato_de_cada_adapter(self):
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
                    if nombre == "opencode":
                        self.assertEqual(h.estado("sesion-inexistente")["estado"], "muerta")
                    else:
                        with self.assertRaises(KeyError):
                            h.estado("sesion-inexistente")

    def test_sesiones_consulta_solo_ids_confiables(self):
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
            con.execute("insert into session_v2 values (?, null, ?, ?, null, 0, 1, 1)",
                        ("ses_sin_registro", "PM", project))
            con.commit()
            con.close()
            with open(os.path.join(inbox_root, ".pm-sessions.json"), "w") as f:
                json.dump({"PM-a": {"harness": "opencode", "id": "ses_candidata_real"}}, f)
            adapter = cargar("opencode")
            h = adapter.crear(inbox_root, db_path=db)
            wake = adapter._wake()
            with patch.object(wake, "_read_rows", side_effect=AssertionError("historial no permitido")), \
                    patch.object(wake, "_resolve_pm", side_effect=AssertionError("historial no permitido")), \
                    patch.object(wake, "_ticket_from_prompt", side_effect=AssertionError("historial no permitido")):
                sesiones = h.sesiones(inbox_root)
            self.assertEqual([s["id"] for s in sesiones], ["ses_candidata_real"])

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


    def test_reap_omite_archivado_de_dev_ausente_con_adapter_real(self):
        import sqlite3
        from unittest.mock import patch as _patch
        adapter = cargar("opencode")
        with tempfile.TemporaryDirectory() as temporal:
            os.makedirs(os.path.join(temporal, ".lanzar"))
            db_path = os.path.join(temporal, "sesiones.db")
            db = sqlite3.connect(db_path)
            db.execute("create table session_v2 (id text, parent_id text, title text,"
                       " directory text, time_archived int, time_busy int,"
                       " time_idle int, time_updated int)")
            db.commit()
            db.close()
            with open(os.path.join(temporal, ".lanzar", ".aviso-dev"), "w") as f:
                f.write("ses_ausente\n")
            harness = adapter.crear(temporal, db_path=db_path)
            with (_patch.object(harness, "archivar",
                                wraps=harness.archivar) as archivar,
                  _patch.object(harness, "borrar",
                                wraps=harness.borrar) as borrar):
                salida = vigilar.reap_borrados(harness, temporal)
            self.assertEqual(harness.estado("ses_ausente")["estado"], "muerta")
            self.assertEqual(archivar.call_count, 0)
            self.assertEqual(borrar.call_count, 0)
            self.assertEqual(salida, [])

    def test_aviso_reintenta_dev_pendiente_entre_pasadas(self):
        import json
        import sqlite3
        from unittest.mock import patch as _patch
        adapter = cargar("opencode")
        wake = adapter._wake()
        with tempfile.TemporaryDirectory() as temporal:
            root = os.path.join(temporal, "inbox")
            os.makedirs(os.path.join(root, ".lanzar"))
            sid = "ses_terminada"
            with open(os.path.join(root, ".lanzar", "log"), "w") as f:
                f.write(json.dumps({"id": "synthetic", "session": sid,
                                    "pm": "PM-prueba"}) + "\n")
            db_path = os.path.join(temporal, "sesiones.db")
            db = sqlite3.connect(db_path)
            db.execute("create table session_v2 (id text, parent_id text,"
                       " time_archived int, time_busy int, time_idle int,"
                       " time_updated int)")
            db.execute("insert into session_v2 values (?, ?, null, 1000, 2000, 2000)",
                       (sid, "ses_pm"))
            db.commit()
            db.close()

            class HarnessAviso:
                def sesiones(self, _root):
                    return [{"id": sid, "ticket": "TICKET-PRUEBA",
                             "buzon": "PM-prueba"}]

                def estado(self, _sid):
                    return {"estado": "idle"}

                def ultimo_turno(self, _sid):
                    return {"cuando": "1970-01-01T00:00:02+00:00", "shell": []}

            harness = HarnessAviso()
            estados = []
            with _patch.object(vigilar.inbox, "send",
                               side_effect=[OSError("fallo transitorio"), "M-1"]) as send:
                for _ in (1, 2):
                    wake.ciclo_incremental(
                        "repo-sintetico", root,
                        lambda: vigilar.avisar_terminados(harness, root),
                        db_path=db_path, ahora=86400,
                        registrar=lambda *_: None, avisar=lambda *_, **__: None)
                    estados.append((send.call_count,
                                    sid in vigilar.inbox.devs_procesados(root)))
            self.assertEqual(estados[0], (1, False))
            self.assertTrue(os.path.exists(
                os.path.join(root, ".lanzar", ".aviso-pendiente")))
            self.assertEqual(estados[1], (2, True))

    def test_sesiones_incluye_relevo_acreditado_sin_historial(self):
        import sqlite3
        import json
        from unittest.mock import patch as _patch
        adapter = cargar("opencode")
        with tempfile.TemporaryDirectory() as temporal:
            root = os.path.join(temporal, "inbox")
            project = os.path.join(temporal, "app")
            os.makedirs(root)
            os.makedirs(project)
            os.makedirs(os.path.join(project, ".git"))
            with open(os.path.join(project, ".scrum.toml"), "w") as f:
                f.write('gestion = ".."\n')
            with open(os.path.join(root, "PM-prueba.md"), "w") as f:
                f.write("# PM-prueba\n")
            with open(os.path.join(root, ".pm-sessions.json"), "w") as f:
                json.dump({"PM-prueba": {"id": "ses_pm_nueva",
                                         "harness": "opencode"}}, f)
            adapter.pm_sessions._anotar_relevo(root, "PM-prueba", "ses_pm_vieja",
                                              "ses_pm_nueva")
            db_path = os.path.join(temporal, "sesiones.db")
            db = sqlite3.connect(db_path)
            db.execute("create table session_v2 (id text, parent_id text, title text,"
                       " directory text, time_archived int, time_busy int,"
                       " time_idle int, time_updated int)")
            db.execute("create table session_message (session_id text, type text,"
                       " time_created int, time_updated int, data text)")
            for vieja_o_nueva in ("ses_pm_vieja", "ses_pm_nueva"):
                db.execute("insert into session_v2 values (?, null, ?, ?, null,"
                           " 0, 2000, 2000)",
                           (vieja_o_nueva, "PM-prueba", project))
                comando = {"type": "tool",
                           "state": {"input": {"command": f"inbox.py read {root} PM-prueba"}}}
                db.execute("insert into session_message values (?, ?, 2000, 2000, ?)",
                           (vieja_o_nueva, "assistant", json.dumps({"content": [comando]})))
            db.commit()
            db.close()
            h = adapter.crear(root, db_path=db_path)
            wake = adapter._wake()
            with (_patch.object(wake, "_read_rows",
                                side_effect=AssertionError("historial no permitido")),
                  _patch.object(wake, "_resolve_pm",
                                side_effect=AssertionError("historial no permitido")),
                  _patch.object(wake, "_ticket_from_prompt",
                                side_effect=AssertionError("historial no permitido"))):
                sesiones = h.sesiones(root)
            self.assertEqual([s["id"] for s in sesiones],
                             ["ses_pm_nueva", "ses_pm_vieja"])
            secos = vigilar.reap_borrados(h, root, en_seco=True, ahora_ms=86400000)
            self.assertTrue(any("borraría PM ses_pm_vieja" in line for line in secos),
                            secos)


if __name__ == "__main__":
    unittest.main()
