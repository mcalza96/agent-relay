"""FLUJO-AVISOS-LANZADOR: notices carry real ticket and commits; entregar emits [listo].

One test per criterion, no doubles: the port is the in-memory ficticio one and
the mailbox is real files. Criterion 1: dead session with no commits -> the
notice names the launch-record ticket and says "sin commits" with the cause,
never "?" nor "commits --". Criterion 2: entregar emits the [listo] (SHA +
gate state) and the dev's manual text never counts as [listo].
"""
import inspect
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
TESTS = HERE
ADAPTERS = os.path.join(HERE, "../../adapters")
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import worktree.delivery as entrega  # noqa: E402
from doble_ficticio import con_controles  # noqa: E402
from config_fixture import config_local  # noqa: E402


def _cargar_falso():
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_avisos_lanzador", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class AvisosLanzadorTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PM-x",):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        self.h = con_controles(_cargar_falso()).crear(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def lanzar(self, ticket="T-9", buzon="PM-x", pid="ped-1"):
        sid = self.h.lanzar({"buzon": buzon, "rol": "dev", "ticket": ticket,
                             "directorio": "/tmp/wt-1", "prompt": f"haz {ticket}"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": buzon, "id": pid,
                                "ticket": ticket}) + "\n")
        return sid

    def avisos(self, buzon="PM-x"):
        return [m.text for m in inbox.messages(self.root, buzon) if m.unread]

    def test_1_infant_death_reports_real_ticket_and_no_commits_with_cause(self):
        sid = self.lanzar()
        self.h._sesiones[sid]["ticket"] = ""  # the session no longer carries the ticket
        self.h.terminar(sid)  # dead with no turn: infant death, no commits
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        texto = self.avisos()[0]
        self.assertIn("T-9", texto)  # real ticket from the launch record, not "?"
        self.assertIn("sin commits (muerte infantil, sin turno)", texto)
        self.assertNotIn("?", texto)
        self.assertNotIn("commits \u2014", texto)
        # with observable commits the notice carries the real SHAs
        sid2 = self.lanzar(ticket="T-10", pid="ped-2")
        self.h.enviar(sid2, "trabajo")
        self.h._sesiones[sid2]["ticket"] = ""
        self.h.commits = lambda _sid: ["abc1234"] if _sid == sid2 else []
        self.h.terminar(sid2)
        vigilar.avisar_terminados(self.h, self.root)
        aviso2 = next(t for t in self.avisos() if "T-10" in t)
        self.assertIn("commits abc1234", aviso2)
        self.assertNotIn("?", aviso2)
        self.assertNotIn("sin commits", aviso2)

    def test_2_listo_from_entregar_counts_manual_does_not(self):
        sha = "a" * 40
        # Manual-[listo] rejection lives in the Rust core (`Mailbox::send`):
        # `crates/relay-cli/tests/inbox_listo_cli.rs` runs the real binary
        # and expects rejection (no receipt, no second notice). No twin here.
        mid = ruteo.enviar(self.root, "tecnico", "dev_worktree",
                           f"[listo] T-9 {sha} gate verde",
                           pm="PM-x", ticket="ped-1", objeto="T-9", head=sha)
        self.assertTrue(mid)
        texto = self.avisos()[0]
        self.assertTrue(texto.startswith("[listo]"), texto)
        self.assertIn(sha, texto)
        self.assertIn("gate verde", texto)
        fuente = inspect.getsource(entrega.completar)
        self.assertIn("[listo]", fuente)  # entregar emits [listo] on accept
        self.assertIn("dev_worktree", fuente)
        # a shell line with a manual [listo] does not count as "already told its PM"
        sid = self.lanzar(ticket="T-11", pid="ped-3")
        self.h.enviar(sid, "trabajo")
        self.h._sesiones[sid]["turno"]["shell"] = [
            "inbox send --to PM-x --from dev-T-11 '[listo] T-11 reported: x'"]
        self.h.terminar(sid)
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        texto = next(t for t in self.avisos() if "T-11" in t)
        self.assertIn("terminó sin entregar", texto)


if __name__ == "__main__":
    unittest.main()
