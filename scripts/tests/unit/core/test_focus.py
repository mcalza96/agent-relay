import contextlib
import datetime
import json
import io
import os
import re
import shutil
import sys
import tempfile
import unittest
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

def _modulo_repo(nombre):
    """Carga hermética del .py junto a este archivo: gana a cualquier módulo
    pre-importado en sys.modules (el skill instalado trae su propio focus.py
    viejo sin CADUCA_CUMPLIDA; el gate lo pre-importa y el `import focus`
    servía ese rancio: gate 162)."""
    import importlib.util
    ruta = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../..", "board", nombre + ".py"))
    spec = importlib.util.spec_from_file_location(nombre, ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[nombre] = mod
    spec.loader.exec_module(mod)
    assert os.path.abspath(mod.__file__) == ruta, mod.__file__
    return mod


focus = _modulo_repo("focus")

GOOD = """# Focus of line X

**Level:** line
**State:** active

## Objective

> «ship A» (2026-10-01, D-1)

## Directives in force

| Id | Kind | Scope | Human's words | Date | Supersedes | Status |
|---|---|---|---|---|---|---|
| D-1 | objective | line | «ship A» | 2026-10-01 | — | in force |
| D-3 | nuance | T-07 | «tweak B differently» | 2026-10-03 | D-2 | in force |

## Archived

| D-2 | nuance | T-07 | «tweak B» | 2026-10-02 | — | superseded by D-3 |
| D-0 | nuance | T-01 | «old» | 2026-09-01 | closed |
"""

LEGACY_LOG = GOOD.replace("## Archived", "## Log\n\n### 2026-10-03 10:00 · a turn\n"
                          "- Objective: unchanged (D-1)\n\n## Archived")


def run(argv):
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = focus.main(argv)
    return code, out.getvalue()


class FocusTest(unittest.TestCase):
    def test_good_file_passes(self):
        self.assertEqual(focus.check(GOOD, 60), [])

    def test_anchor_stops_at_archived_or_legacy_log(self):
        for text in (GOOD, LEGACY_LOG):
            anchor = "\n".join(focus.anchor_lines(text))
            self.assertIn("## Directives in force", anchor)
            self.assertNotIn("«old»", anchor)
            self.assertNotIn("a turn", anchor)
        self.assertEqual(focus.check(LEGACY_LOG, 60), [])

    def test_directive_table_errors(self):
        text = GOOD.replace("superseded by D-3", "superseded by D-9").replace(
            "| D-3 | nuance |", "| D-1 | hint |")
        flags = focus.check(text, 60)
        self.assertTrue(any("D-9, which does not exist" in f for f in flags))
        self.assertTrue(any("D-1 repeats" in f for f in flags))
        self.assertTrue(any("kind 'hint'" in f for f in flags))

    def test_objectives_in_force(self):
        none = GOOD.replace("2026-10-01 | — | in force", "2026-10-01 | — | superseded by D-3")
        self.assertTrue(any("0 objectives in force" in f for f in focus.check(none, 60)))

    def test_anchor_too_long(self):
        self.assertTrue(any("anchor is" in f for f in focus.check(GOOD, 5)))

    def test_anchor_too_heavy_in_bytes(self):
        # One row can hold kilobytes: 60 lines is not a size limit by itself.
        self.assertTrue(any("bytes" in f for f in focus.check(GOOD, 60, max_anchor_bytes=200)))

    def test_one_directive_per_row(self):
        packed = GOOD.replace("«tweak B differently»", "«tweak B» · D-5 «x» " * 120)
        self.assertTrue(any("D-3 row is" in f for f in focus.check(packed, 60)))

    def test_status_vocabulary_and_executed_rows(self):
        bad = GOOD.replace("| 2026-10-03 | D-2 | in force |", "| 2026-10-03 | D-2 | done |")
        self.assertTrue(any("status 'done'" in f for f in focus.check(bad, 60)))
        paused = GOOD.replace("| 2026-10-03 | D-2 | in force |", "| 2026-10-03 | D-2 | suspended by D-1 |")
        self.assertEqual(focus.check(paused, 60), [])
        done = GOOD.replace("| 2026-10-03 | D-2 | in force |", "| 2026-10-03 | D-2 | executed (MIG-1, abc123) |")
        self.assertEqual([f for f in focus.check(done, 60) if "status" in f], [])
        self.assertTrue(any("D-3 is executed: move it to ## Archived" in f
                            for f in focus.check(done, 60)))

    # Candado 2026-11-04: una directiva nueva que contradice otra la deja obsoleta y la saca del
    # ancla; antes dependía de que el PM se acordara (comunidad.md: 121 en vigor, 2 reemplazadas).
    def test_supersedes_column(self):
        old = GOOD.replace(" Supersedes |", "").replace("|---|---|---|---|---|---|---|", "|---|---|---|---|---|---|")
        old = old.replace(" — | in force", " in force").replace(" D-2 | in force", " in force")
        self.assertTrue(any("no Supersedes column" in f for f in focus.check(old, 60)), old)
        empty = GOOD.replace("| 2026-10-03 | D-2 |", "| 2026-10-03 |  |")
        self.assertTrue(any("D-3 has an empty Supersedes" in f for f in focus.check(empty, 60)))
        still = GOOD.replace("| — | superseded by D-3 |", "| — | in force |")
        self.assertTrue(any("D-3 supersedes D-2, which is still 'in force'" in f
                            for f in focus.check(still, 60)))
        ghost = GOOD.replace("| 2026-10-03 | D-2 |", "| 2026-10-03 | D-7 |")
        self.assertTrue(any("supersedes D-7, which does not exist" in f
                            for f in focus.check(ghost, 60)))
        bad = GOOD.replace("| 2026-10-03 | D-2 |", "| 2026-10-03 | la anterior |")
        self.assertTrue(any("expected D-<n> ids or —" in f for f in focus.check(bad, 60)))

    def test_superseded_rows_leave_the_anchor(self):
        kept = GOOD.replace("| D-3 | nuance |",
                            "| D-2 | nuance | T-07 | «tweak B» | 2026-10-02 | — | superseded by D-3 |\n| D-3 | nuance |"
                            ).replace("| D-2 | nuance | T-07 | «tweak B» | 2026-10-02 | — | superseded by D-3 |\n| D-0", "| D-0")
        self.assertIn("D-2 is superseded: move it to ## Archived", "\n".join(focus.check(kept, 60)))

    def test_state_line(self):
        self.assertIn('no "**State:**" line',
                      focus.check(GOOD.replace("**State:** active\n", ""), 60)[0])
        self.assertIn("state 'done'", focus.check(GOOD.replace("active", "done", 1), 60)[0])
        closed = GOOD.replace("**State:** active", "**State:** closed (2026-10-20)")
        self.assertEqual(focus.check(closed, 60), [])

    def test_level_line(self):
        self.assertIn("level None", focus.check(GOOD.replace("**Level:** line\n", ""), 60)[0])
        self.assertIn("level 'team'", focus.check(GOOD.replace("line\n", "team\n", 1), 60)[0])
        epic = focus.check(GOOD.replace("**Level:** line", "**Level:** epic"), 60)
        self.assertIn("epic level is gone", epic[0])

    def test_cli(self):
        with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
            f.write(GOOD)
        try:
            code, out = run(["anchor", f.name])
            self.assertEqual(code, 0)
            self.assertIn("# Focus of line X", out)
            self.assertNotIn("## Archived", out)
            self.assertEqual(run(["check", f.name]), (0, "ok\n"))
        finally:
            os.unlink(f.name)
        code, out = run(["anchor", "/nonexistent/FOCUS.md"])
        self.assertEqual(code, 0)
        self.assertIn("not found", out)
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(run(["check", "/nonexistent/FOCUS.md"])[0], 2)


class AnchorDirTest(unittest.TestCase):
    """focus/PROJECT.md and focus/lines/*.md."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        os.mkdir(os.path.join(self.root, "lines"))

    def tearDown(self):
        self.tmp.cleanup()
        os.environ.pop("PM_LINE", None)

    def write(self, rel, level, state, objective, first=0):
        text = GOOD.replace("**Level:** line", f"**Level:** {level}").replace(
            "**State:** active", f"**State:** {state}").replace("ship A", objective)
        text = re.sub(r"D-(\d+)", lambda m: f"D-{int(m.group(1)) + first}", text)
        with open(os.path.join(self.root, rel), "w") as f:
            f.write(text)

    def project(self):
        self.write("PROJECT.md", "project", "active", "project goal")
        self.write("lines/ui.md", "line", "active", "ui mandate", first=10)
        self.write("lines/data.md", "line", "paused", "data mandate", first=20)

    def test_line_gets_project_and_itself(self):
        self.project()
        out = focus.anchor(self.root, "ui")
        self.assertIn("project goal", out)
        self.assertIn("ui mandate", out)
        for unwanted in ("data mandate", "[focus]", "## Archived"):
            self.assertNotIn(unwanted, out)
        self.assertLess(out.index("project goal"), out.index("ui mandate"))

    def test_no_line_gets_only_the_project(self):
        self.project()
        out = focus.anchor(self.root, None)
        self.assertIn("project goal", out)
        self.assertNotIn("mandate", out)
        self.assertNotIn("[focus]", out)

    def test_paused_line_warns(self):
        self.project()
        self.assertTrue(focus.anchor(self.root, "data").startswith("[focus] line 'data' is paused"))

    def test_missing_files_warn_without_failing(self):
        out = focus.anchor(self.root, "ui")
        self.assertIn("no " + os.path.join(self.root, "PROJECT.md"), out)
        self.assertIn("line 'ui' has no focus yet", out)

    def test_check_dir_flags_stale_active_lines_only(self):
        self.project()
        self.assertEqual(focus.check_dir(self.root, 60, today=datetime.date(2026, 10, 10)), [])
        flags = focus.check_dir(self.root, 60, today=datetime.date(2026, 11, 1))
        self.assertEqual(len(flags), 1, flags)
        self.assertIn("ui.md: active, but its newest directive is 29 days old", flags[0])

    def test_check_dir_flags_an_id_used_in_two_files_unless_grandfathered(self):
        self.project()
        self.write("lines/data.md", "line", "paused", "data mandate", first=10)
        today = datetime.date(2026, 10, 10)
        flags = focus.check_dir(self.root, 60, today=today)
        self.assertEqual(len(flags), 4, flags)
        self.assertTrue(all("lines/data.md, " in f and "lines/ui.md: renumber" in f for f in flags))
        with open(os.path.join(self.root, focus.REPEATED_OK), "w") as f:
            f.write("# antes de la regla\nD-10\nD-11\nD-12\nD-13\n")
        self.assertEqual(focus.check_dir(self.root, 60, today=today), [])

    def test_cli_line_from_env(self):
        self.project()
        os.environ["PM_LINE"] = "ui"
        code, out = run(["anchor", self.root])
        self.assertEqual(code, 0)
        self.assertIn("ui mandate", out)


class ClaimTest(unittest.TestCase):
    """An id is handed out once: two PMs asking for the next one never get the same number."""

    def setUp(self):
        self.repo = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.repo, True)
        for path in ["epic-a/tickets/SIM-77.md", "epic-b/reports/SIM-80b.md",
                     "db/migrations/126_search_cache.sql", "node_modules/x/SIM-999.md"]:
            os.makedirs(os.path.join(self.repo, os.path.dirname(path)), exist_ok=True)
            open(os.path.join(self.repo, path), "w").close()

    def test_next_ticket_skips_files_and_earlier_claims(self):
        self.assertEqual(focus.claim(self.repo, "SIM", "PM-a"), "SIM-81")
        self.assertEqual(focus.claim(self.repo, "SIM", "PM-b"), "SIM-82")
        self.assertEqual(focus.claim(self.repo, "GRU", "PM-a"), "GRU-1")

    def test_migration_numbers_come_from_the_files(self):
        pattern = "db/migrations/*.sql"
        self.assertEqual(focus.claim(self.repo, "migracion", "PM-a", pattern), "127")
        self.assertEqual(focus.claim(self.repo, "migracion", "PM-b", pattern), "128")

    def test_d_counts_the_focus_directives(self):
        os.makedirs(os.path.join(self.repo, "focus", "lines"))
        with open(os.path.join(self.repo, "focus", "PROJECT.md"), "w") as f:
            f.write(GOOD.replace("D-1 ", "D-229 "))
        self.assertEqual(focus.claim(self.repo, "D", "PM-a"), "D-230")

    def test_cli(self):
        code, out = run(["claim", "SIM", "--by", "PM-a", "--repo", self.repo])
        self.assertEqual((code, out.strip()), (0, "SIM-81"))


class HookTest(unittest.TestCase):
    """SessionStart (also after a compaction) prints the anchors; every other event is silent."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        os.mkdir(os.path.join(self.root, "lines"))
        with open(os.path.join(self.root, "PROJECT.md"), "w") as f:
            f.write(GOOD.replace("**Level:** line", "**Level:** project")
                    .replace("ship A", "project goal"))
        with open(os.path.join(self.root, "lines", "ui.md"), "w") as f:
            f.write(GOOD.replace("ship A", "ui mandate"))

    def tearDown(self):
        self.tmp.cleanup()
        os.environ.pop("PM_LINE", None)

    def hook(self, event):
        stdin = sys.stdin
        sys.stdin = io.StringIO(json.dumps(event))
        try:
            return run(["hook", self.root])
        finally:
            sys.stdin = stdin

    def test_session_start_prints_project_then_line(self):
        code, out = self.hook({"hook_event_name": "SessionStart", "source": "compact"})
        self.assertEqual(code, 0)
        self.assertIn("project goal", out)
        self.assertNotIn("ui mandate", out)
        os.environ["PM_LINE"] = "ui"
        self.assertIn("ui mandate", self.hook({"hook_event_name": "SessionStart"})[1])

    def test_other_events_are_silent(self):
        for name in ("UserPromptSubmit", "SessionEnd"):
            self.assertEqual(self.hook({"hook_event_name": name, "prompt": "hi"}), (0, ""))

    def test_bad_stdin_never_blocks(self):
        stdin = sys.stdin
        sys.stdin = io.StringIO("not json")
        try:
            code, out = run(["hook", self.root])
        finally:
            sys.stdin = stdin
        self.assertEqual(code, 0)
        self.assertIn("project goal", out)

    def test_hook_con_el_repo_o_su_focus_vacio_lee_la_carpeta_de_gestion(self):
        repo = os.path.join(self.root, "repo")
        os.makedirs(os.path.join(repo, "focus"))  # costos: carpeta vacía en el repo
        with open(str(config_local(repo)), "w") as f:
            f.write(f'[project]\ngestion = "{self.root}"\n')
        os.rename(os.path.join(self.root, "lines"), os.path.join(self.root, "lines-tmp"))
        os.makedirs(os.path.join(self.root, "focus"))
        os.rename(os.path.join(self.root, "PROJECT.md"), os.path.join(self.root, "focus", "PROJECT.md"))
        os.rename(os.path.join(self.root, "lines-tmp"), os.path.join(self.root, "focus", "lines"))
        env = os.environ.pop("SCRUM_GESTION", None)
        stdin = sys.stdin
        try:
            for path in (repo, os.path.join(repo, "focus")):
                sys.stdin = io.StringIO(json.dumps({"hook_event_name": "SessionStart"}))
                code, out = run(["hook", path])
                self.assertEqual(code, 0)
                self.assertIn("project goal", out, path)
        finally:
            sys.stdin = stdin
            if env is not None:
                os.environ["SCRUM_GESTION"] = env


class DecisionesTest(unittest.TestCase):
    """PODA-DECISIONES: la poda cubre tambien decisiones/, en el mismo chokepoint."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = self.tmp.name
        self.focus_root = os.path.join(self.base, "focus")
        self.dec = os.path.join(self.base, "decisiones")
        os.makedirs(os.path.join(self.focus_root, "lines"))
        os.makedirs(os.path.join(self.dec, "archivadas"))
        self.write_focus("PROJECT.md", "project", "D-1")
        self.write_focus("lines/ui.md", "line", "D-2")

    def tearDown(self):
        self.tmp.cleanup()

    def write_focus(self, rel, level, obj, words="«goal»"):
        text = ("# Focus\n\n**Level:** %s\n**State:** active\n\n## Directives in force\n\n"
                "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n"
                "|---|---|---|---|---|---|---|\n"
                "| %s | objective | %s | %s | 2026-11-20 | — | in force |\n" % (level, obj, level, words))
        with open(os.path.join(self.focus_root, rel), "w") as f:
            f.write(text)

    def write_dec(self, rel, estado=None, rp="-", cad="-", body="texto"):
        lines = ["# T", ""]
        if estado is not None:
            lines += ["estado: %s" % estado, "reemplazada-por: %s" % rp, "caduca: %s" % cad, ""]
        lines.append(body)
        with open(os.path.join(self.dec, rel), "w") as f:
            f.write("\n".join(lines) + "\n")

    def check(self):
        return focus.check_decisiones(self.dec, self.focus_root)

    def test_sin_estado_flag(self):
        self.write_dec("a.md")
        flags, _ = self.check()
        self.assertTrue(any("no 'estado:'" in f for f in flags), flags)

    def test_estado_invalido_flag(self):
        self.write_dec("a.md", estado="perdida")
        flags, _ = self.check()
        self.assertTrue(any("estado 'perdida'" in f for f in flags), flags)

    def test_reemplazada_en_raiz_flag(self):
        self.write_dec("b.md", estado="reemplazada", rp="c.md")
        flags, _ = self.check()
        self.assertTrue(any("outside decisiones/archivadas" in f for f in flags), flags)

    def test_reemplazada_sin_reemplazada_por_flag(self):
        self.write_dec("archivadas/c.md", estado="reemplazada", rp="-")
        flags, _ = self.check()
        self.assertTrue(any("without 'reemplazada-por:'" in f for f in flags), flags)

    def test_cumplida_en_raiz_flag(self):
        self.write_dec("d.md", estado="cumplida")
        flags, _ = self.check()
        self.assertTrue(any("cumplida outside decisiones/archivadas" in f for f in flags), flags)

    def test_temporal_caduca_cumplida_flag(self):
        self.write_dec("e.md", estado="temporal",
                       cad="ampliación caducada el 2026-11-20 (X ya está en main)")
        flags, avisos = self.check()
        self.assertTrue(any("caduca cumplida" in f for f in flags), flags)
        self.assertEqual(avisos, [])

    def test_vigente_caduca_cumplida_flag(self):
        self.write_dec("m.md", estado="vigente",
                       cad="ampliación caducada el 2026-11-20 (ROJO-EN-REGISTRO en main)",
                       body="texto")
        flags, avisos = self.check()
        self.assertTrue(any("caduca cumplida" in f for f in flags), flags)
        self.assertEqual(avisos, [])

    def test_temporal_sin_caduca_flag_y_con_caduca_aviso(self):
        self.write_dec("e.md", estado="temporal", cad="-")
        flags, avisos = self.check()
        self.assertTrue(any("without 'caduca:'" in f for f in flags), flags)
        self.assertEqual(avisos, [])
        self.write_dec("e.md", estado="temporal", cad="vale hasta que X esté en main")
        flags, avisos = self.check()
        self.assertEqual(flags, [])
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn("la verifica el PO", avisos[0])

    def test_directiva_cita_reemplazada_flag(self):
        self.write_dec("archivadas/old.md", estado="reemplazada", rp="nueva.md")
        self.write_dec("nueva.md", estado="vigente")
        self.write_focus("lines/ui.md", "line", "D-2", words="seguir decisiones/old.md al pie")
        flags, _ = self.check()
        self.assertTrue(any("cites reemplazada old.md" in f for f in flags), flags)

    def test_vigente_cita_reemplazada_flag(self):
        self.write_dec("archivadas/old.md", estado="reemplazada", rp="nueva.md")
        self.write_dec("nueva.md", estado="vigente", body="según decisiones/old.md, hacerlo así")
        flags, _ = self.check()
        self.assertTrue(any("cites reemplazada old.md" in f for f in flags), flags)

    def test_vigente_cita_id_reemplazado_flag(self):
        self.write_focus("PROJECT.md", "project", "D-1")
        with open(os.path.join(self.focus_root, "PROJECT.md"), "a") as f:
            f.write("\n## Archived\n\n| D-0 | decision | project | «viejo» | 2026-11-19 | — "
                    "| superseded by D-1 |\n")
        self.write_dec("nueva.md", estado="vigente", body="como dice D-0, hacerlo así")
        flags, _ = self.check()
        self.assertTrue(any("cites replaced D-0" in f for f in flags), flags)

    def test_declarar_el_reemplazo_no_es_cita(self):
        self.write_focus("PROJECT.md", "project", "D-1")
        with open(os.path.join(self.focus_root, "PROJECT.md"), "a") as f:
            f.write("\n## Archived\n\n| D-0 | decision | project | «viejo» | 2026-11-19 | — "
                    "| superseded by D-1 |\n")
        self.write_dec("nueva.md", estado="vigente", body="reemplaza a D-0 (lo viejo)")
        self.assertEqual(self.check(), ([], []))

    def test_objetivo_dqt5_cero_flags(self):
        qt = GOOD.replace("D-1 | objective", "D-QT5 | objective").replace("D-1 ", "D-QT5 ")
        qt = qt.replace("D-2", "D-QT2").replace("D-3", "D-QT3").replace("D-0", "D-QT0")
        qt = qt.replace("D-9", "D-QT9").replace("D-7", "D-QT7")
        self.assertEqual(focus.check(qt, 60), [])

    def test_arbol_verde_cero_flags(self):
        self.write_dec("nueva.md", estado="vigente")
        self.write_dec("archivadas/old.md", estado="reemplazada", rp="nueva.md")
        self.write_dec("archivadas/hecha.md", estado="cumplida")
        self.assertEqual(self.check(), ([], []))

    def test_arbol_real_caduca_cumplida_smoke(self):
        # Smoke sobre el árbol vivo, sin conteo exacto: el árbol lo editan otros
        # tickets (archivan el caso vivo, agregan decisiones) y un len(flags)==1
        # se rompería por ediciones ajenas (gate 162: skill-al-dia-3-capas sin
        # estado sumó un 2.º flag con el módulo nuevo). La regla queda pinada
        # por los candados sintéticos test_temporal/vigente_caduca_cumplida_flag.
        repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))))
        # `import` plano: `_modulo_repo` re-ejecuta y reemplaza sys.modules en
        # el proceso, y los tests que corren después (p. ej. GATE-ORIGEN, que
        # parchea `gestion.raiz_gestion`) verían el módulo sin parchar.
        import core.config as gestion
        dec = os.path.join(gestion.raiz_gestion(repo), "decisiones")
        if not os.path.isdir(dec):
            self.skipTest("sin gestion/decisiones en esta maquina")
        flags, _avisos = focus.check_decisiones(dec, os.path.join(os.path.dirname(dec), "focus"))
        vivo = os.path.join(dec, "merge-delegado-2026-11-19.md")
        if not os.path.isfile(vivo):
            self.skipTest("caso vivo archivado: la regla la cubren los candados sintéticos")
        with open(vivo, encoding="utf-8") as f:
            cad = focus.decision_header(f.read(), "caduca") or ""
        if not focus.CADUCA_CUMPLIDA.search(cad):
            self.skipTest("el PO actualizó la condición del caso vivo: nada que exigir")
        self.assertTrue(any("merge-delegado-2026-11-19.md" in f and "caduca cumplida" in f
                            for f in flags), flags)


if __name__ == "__main__":
    unittest.main()
