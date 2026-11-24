"""Candado 2026-11-04: un commit que borra un assert de un test llega al PM antes del cierre, aunque
el mensaje del commit diga «sin debilitar candados» y aunque el dev ya le haya avisado (regla 4)."""
import json
import os
import subprocess
import sys
import unittest
from integracion import salta_en_rapido

sys.path.insert(0, os.path.dirname(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import candados  # noqa: E402
import inbox  # noqa: E402
from test_cal27_reap import ReapFinishedTest, wake  # noqa: E402


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout.strip()


def commit(repo, files, msg):
    for path, text in files.items():
        full = os.path.join(repo, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(text)
        git(repo, "add", path)
    git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)
    return git(repo, "rev-parse", "--short", "HEAD")


TEST = "test('a', () => {\n  assert.ok(x > 0, 'positivo');\n  expect(y).toBe(1);\n});\n"


@salta_en_rapido
class CandadosTest(ReapFinishedTest):
    def setUp(self):
        super().setUp()
        git(self.project, "init", "-q")
        self.base = commit(self.project, {"lib/a.test.ts": TEST, "lib/a.ts": "assert(x)\n"}, "base")

    def test_lista_asserts_borrados_y_cambiados_solo_en_tests(self):
        sha = commit(self.project, {
            "lib/a.test.ts": TEST.replace("  assert.ok(x > 0, 'positivo');\n", "")
                                 .replace("toBe(1)", "toBeDefined()") + "assert.equal(z, 2);\n",
            "lib/a.ts": "// sin assert\n"}, "SIM-1 sin debilitar candados")
        found = candados.removed(self.project, [sha])
        self.assertEqual([(p, line) for _, p, line in found],
                         [("lib/a.test.ts", "assert.ok(x > 0, 'positivo');"),
                          ("lib/a.test.ts", "expect(y).toBe(1);")])
        self.assertEqual(candados.summary(found), "2 assert borrados en lib/a.test.ts")
        self.assertEqual(candados.main([self.project, sha]), 1)

    def test_neto_rework_del_propio_test_nuevo_no_cuenta(self):
        # CANDADOS-NETO candado 1: agrega un test y luego cambia una aserción de
        # ese test: el diff neto base..head no borra nada, entra sin --candados-ok.
        c1 = commit(self.project, {"lib/nuevo.test.ts":
                                   "test('n', () => {\n  assert.ok(x > 0, 'positivo');\n});\n"},
                    "agrega test")
        c2 = commit(self.project, {"lib/nuevo.test.ts":
                                   "test('n', () => {\n  assert.ok(x >= 0, 'corregido');\n});\n"},
                    "rework: corrige su aserción")
        self.assertEqual(candados.removed_net(self.project, self.base, c2), [])
        self.assertNotEqual(candados.removed(self.project, [c1, c2]), [])

    def test_neto_borra_asercion_de_la_base_sigue_rechazado(self):
        # CANDADOS-NETO candado 2: borrar una aserción que existe en la base
        # sigue contado aunque el PR toque más archivos.
        sha = commit(self.project, {"lib/a.test.ts": TEST.replace("  expect(y).toBe(1);\n", "")},
                     "borra assert de la base")
        self.assertEqual([(p, line) for _, p, line in candados.removed_net(self.project, self.base, sha)],
                         [("lib/a.test.ts", "expect(y).toBe(1);")])

    def test_neto_merge_de_sincronizacion_sin_borrados_falsos(self):
        # CANDADOS-NETO candado 3: main refactoriza un test (cambia una aserción,
        # ya gateado en main) y el PR —que no toca ese test— lo fusiona. El neto
        # merge-base..head no borra nada; con la punta de main como base, la
        # propia aserción de main se leería borrada (borrado falso).
        rama = git(self.project, "branch", "--show-current")
        git(self.project, "checkout", "-qb", "pr-neto")
        commit(self.project, {"lib/nuevo.test.ts":
                              "test('n', () => {\n  assert.ok(1);\n});\n"}, "PR agrega test")
        pr = git(self.project, "rev-parse", "HEAD")
        git(self.project, "checkout", "-q", rama)
        commit(self.project, {"lib/a.test.ts": TEST.replace("toBe(1)", "toBeDefined()")},
               "main refactoriza aserción")
        main = git(self.project, "rev-parse", "HEAD")
        base = git(self.project, "merge-base", main, pr)
        self.assertEqual(candados.removed_net(self.project, base, pr), [])
        self.assertNotEqual(candados.removed_net(self.project, main, pr), [])
        git(self.project, "checkout", "-q", "pr-neto")
        git(self.project, "-c", "user.name=t", "-c", "user.email=t@t",
            "merge", "-q", "-m", "sync con main", rama)
        head = git(self.project, "rev-parse", "HEAD")
        base2 = git(self.project, "merge-base", main, head)
        self.assertEqual(candados.removed_net(self.project, base2, head), [])

    def test_neto_integra_revert_reintegra_cero_borrados(self):
        # CANDADOS-NETO candado 4 (caso real PR 113): integra + revert + reintegra
        # exige 0 asserts borrados en el neto, aunque el recorrido por commit ve
        # el revert (55 asserts en el PR 113: revert cc52c7c + re-stack).
        nuevo = ("import unittest\nclass Nuevo(unittest.TestCase):\n"
                 "    def test_a(self):\n        self.assertEqual(1, 1)\n"
                 "    def test_b(self):\n        self.assertTrue(True)\n"
                 "    def test_c(self):\n        self.assertIn(1, [1])\n")
        commit(self.project, {"scripts/tests/test_nuevo.py": nuevo}, "integra")
        git(self.project, "rm", "-q", "scripts/tests/test_nuevo.py")
        git(self.project, "-c", "user.name=t", "-c", "user.email=t@t",
            "commit", "-qm", "revert")
        full = os.path.join(self.project, "scripts/tests/test_nuevo.py")
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(nuevo)
        git(self.project, "add", "scripts/tests/test_nuevo.py")
        git(self.project, "-c", "user.name=t", "-c", "user.email=t@t",
            "commit", "-qm", "reintegra")
        head = git(self.project, "rev-parse", "HEAD")
        self.assertEqual(candados.removed_net(self.project, self.base, head), [])
        agregados = subprocess.run(["git", "-C", self.project, "diff", "--unified=0",
                                    self.base, head, "--"],
                                   capture_output=True, text=True, check=True).stdout
        self.assertEqual(sum(1 for l in agregados.splitlines()
                             if l.startswith("+") and not l.startswith("+++")
                             and candados.ASSERTION.search(l)), 3)

    def test_agregar_asserts_no_es_tocar_candados(self):
        sha = commit(self.project, {"lib/a.test.ts": TEST + "assert.ok(w);\n",
                                    "scripts/tests/test_x.py": "assert 1\n"}, "más candados")
        self.assertEqual(candados.removed(self.project, [sha]), [])
        self.assertEqual(candados.removed(self.project, ["noexiste"]), [])

    def dev_que_borra(self, with_send):
        sha = commit(self.project, {"lib/a.test.ts": TEST.replace("  expect(y).toBe(1);\n", "")}, "x")
        self.add_session("ses_dev_gate", title="dev CAL-27", with_commit=False, with_send=with_send)
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        tool = {"type": "tool", "state": {"input": {"command": "git commit --only lib/a.test.ts -m x"},
                                          "content": [{"type": "text", "text": f"[main {sha}] x"}]}}
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_dev_gate", "assistant", 8, json.dumps({"content": [tool]})))
        self.db.commit()
        wake.detectar_terminados(self.project, self.db_path)
        return sha, [m.text for m in inbox.messages(self.root, "PM-calidad")]

    def test_dev_que_avisa_no_duplica_aviso_el_pm_ya_tiene_su_mensaje(self):
        # Retirado el texto «Candados tocados»: el puerto no trae commits y el aviso
        # común no los cita (interfaz aprobada). Si el dev ya le escribió a su PM,
        # el núcleo solo marca: el PM tiene el mensaje del dev, no un duplicado.
        sha, msgs = self.dev_que_borra(with_send=True)
        self.assertEqual(msgs, [], msgs)
        self.assertIn("ses_dev_gate", inbox.devs_procesados(self.root))

    def test_dev_que_no_avisa_genera_aviso_comun_sin_shas(self):
        # Sin send propio ni reported ni artefacto, el aviso común dice
        # «terminó sin entregar» aunque la sesión haya corrido git commit:
        # los shas no cruzan el puerto. La evidencia es el último mensaje.
        _, msgs = self.dev_que_borra(with_send=False)
        self.assertEqual(len(msgs), 1, msgs)
        self.assertIn("terminó sin entregar", msgs[0])
        self.assertIn("ses_dev_gate", msgs[0])


for _name in [n for n in dir(ReapFinishedTest) if n.startswith("test_")]:
    setattr(CandadosTest, _name, None)  # corren en su propio módulo, no dos veces
del ReapFinishedTest

if __name__ == "__main__":
    unittest.main()
