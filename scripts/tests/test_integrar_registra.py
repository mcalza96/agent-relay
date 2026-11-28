"""Candado INTEGRAR-REGISTRA: integrar con PR abierta registra sobre la cabeza nueva
y el registro no repite la suite si la entrega ya fue gateada en verde.

- `integrate` detecta la PR de la línea en cualquier recibo (incluso
  cerrado/descartado) y llama al MISMO `registro.register_pr` que
  `registrar-pr --linea`; sin PR el recibo queda como hoy.
- `registro.register_pr` reutiliza `_via_sin_regate` (generalizado con el SHA
  cuyo gate se busca: el commit entregado) y el caché por árbol antes de
  encolar; si responden, deja fila `cache` y no corre suite.

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(repo plantilla creado una vez y clonado; por eso la fixture es `@integracion`):
`git`, `_ancestor`, `_entry`, `_idle`, `line`, `_commit`, `_pr_abierta_de_linea`,
`_pr_sigue_abierta`, `register_pr`, `pr_watch`, `despliegue`, `inbox.launch_lock`
y las demás funciones de registro son falsas; reales son `integrate`,
`_pr_abierta_de_linea`, `_via_sin_regate` y `_gate_reutilizado` (lectura de
gates.jsonl y scrum-gate-verde en archivos).
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import evidencia  # noqa: E402
from dw import gate as dw_gate, lineas as dw_lineas, nucleo as dw_nucleo, registro as dw_registro  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
from integracion import integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE = "a" * 40
G = "b" * 40          # main sobre el que pasó el gate de la entrega
MAIN = "c" * 40       # origin/main avanzado
HEAD = "d" * 40       # cabeza de la línea (integra + sync)
COMMIT = "e" * 40     # commit entregado con gate verde
TREE = "f" * 40
MB = "1" * 40         # merge-base(main, HEAD)


@integracion
@lento("worktree real del fixture (cp -cR)")
class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        Path(self.project, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\njunit = "reports/junit.xml"\n'
            'compartidos = ["scripts/dev_worktree.py"]\n')
        self.gitdir = str(base / "gitdir")
        Path(self.gitdir).mkdir()
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": BASE,
                      "gestion": str(self.gestion),
                      "directory": self.project, "status": "open"}
        (self.root / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": "T-1--PM-test--001", "project": self.project,
                      "branch": "dev/T-1", "base": BASE, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}
        ticket = self.gestion / "epic-x" / "tickets"
        ticket.mkdir(parents=True)
        (ticket / "T-1.md").write_text("# T-1\n\nclase: mejora\n\n## Files\n\n- x.py\n")
        self.gates = self.gestion / ".sesiones" / "gates.jsonl"

    def _fila_entrega(self, sha):
        """La fila la escribe el código real: dw_gate.gate(..., etapa='entrega')."""
        with patch.object(dw_gate, "git", side_effect=self._git_gate()), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verdes", return_value=False), \
             patch.object(dw_gate, "_carga_1m", return_value=0.0), \
             patch.object(dw_gate, "_verificar_gate",
                          return_value=(0, ({"tests": 10, "fallos": 0, "fallidos": 0, "errores": 0, "saltados": 0, "nombres": [], "flaky": 0, "lentos": []}, []), "Ran 10 tests in 0.001s\nOK\n")):
            dw_gate.gate(self.project, sha, ticket=self.entry["ticket"], etapa="entrega")

    def _recibo(self, **extra):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="delivered", commit=COMMIT, linea="n")
        data.update(extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.entry["id"])), data)
        return data

    def _git_gate(self, m="ajeno.txt\n", p="mio.txt\n", m_base=""):
        """`m`: cambios en main desde G; `m_base`: cambios entre la base
        atrasada de la entrega (MB) y G, que el tip de main esconde. D (lo que
        el head trae además de la entrega) son los avances de main
        (LINEA-GATE-COMBINADO: un solo pedido sincronizado no trae más)."""
        def falso(project, *args):
            if args[:1] == ("rev-parse",):
                if args[1].endswith("^{tree}"):
                    return TREE
                if args == ("rev-parse", "refs/remotes/origin/main^{commit}"):
                    return G
                if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
                    return self.gitdir
            if args[:1] == ("merge-base",):
                return MB
            if args[:2] == ("diff", "--name-only"):
                if args[-1] == MAIN:
                    return m if args[-2] == G else m + m_base
                if tuple(args[-2:]) == (COMMIT, HEAD):
                    return m + m_base
                return p
            raise AssertionError(f"git inesperado: {args}")
        return falso


class ViaSinRegateTest(Fixture):
    def test_gate_sha_generalizado_encuentra_la_base_de_la_entrega(self):
        self._fila_entrega(COMMIT)  # entrega verde con G
        with patch.object(dw_gate, "git", side_effect=self._git_gate()), \
             patch.object(dw_gate, "_ancestor", return_value=True):
            self.assertEqual(
                dw_gate._via_sin_regate(self.project, 7, HEAD, MAIN, gate_sha=COMMIT),
                (True, MB, ""))
            # sin gate_sha se mira el head (sin fila): sin-gate, como en mergear
            self.assertEqual(dw_gate._via_sin_regate(self.project, 7, HEAD, MAIN)[0], False)


class GateReutilizadoTest(Fixture):
    def _reutilizado(self, *, m="ajeno.txt\n", p="mio.txt\n", m_base="", con_gate=True):
        if con_gate:
            self._fila_entrega(COMMIT)
        with patch.object(dw_registro, "git", side_effect=self._git_gate(m, p, m_base)), \
             patch.object(dw_gate, "git", side_effect=self._git_gate(m, p, m_base)), \
             patch.object(dw_gate, "_ancestor", return_value=True):
            return dw_registro._gate_reutilizado(self.project, 7, HEAD, MAIN, COMMIT)

    def test_sync_limpia_no_corre_y_deja_fila_sin_regate(self):
        fila = self._reutilizado()
        self.assertIsNotNone(fila)
        self.assertEqual((fila["resultado"], fila["motivo"]), ("cache", "sin-regate"))
        self.assertEqual((fila["sha"], fila["origen"], fila["gate_base"]),
                         (HEAD, COMMIT, MB))
        self.assertEqual(fila["tests"],
                         {"corridos": 10, "fallidos": 0, "errores": 0, "saltados": 0})

    def test_solape_con_main_si_corre(self):
        self.assertIsNone(self._reutilizado(m="mio.txt\n", p="mio.txt\n"))

    def test_compartidos_si_corre(self):
        self.assertIsNone(self._reutilizado(m="scripts/dev_worktree.py\n"))

    def test_sin_gate_verde_de_la_entrega_si_corre(self):
        self.assertIsNone(self._reutilizado(con_gate=False))

    def test_arbol_ya_verde_no_corre_y_deja_fila_cache(self):
        self._fila_entrega(COMMIT)
        Path(self.gitdir, "scrum-gate-verde").write_text(TREE + "\n")
        with patch.object(dw_registro, "git", side_effect=self._git_gate()), \
             patch.object(dw_gate, "git", side_effect=self._git_gate()), \
             patch.object(dw_gate, "_via_sin_regate",
                          side_effect=AssertionError("el árbol responde antes")):
            fila = dw_registro._gate_reutilizado(self.project, 7, HEAD, MAIN, COMMIT,
                                                 evidencia.evidencia_verde(self.project, TREE))
        self.assertEqual((fila["resultado"], fila["motivo"], fila["origen"]),
                         ("cache", "cache-arbol", COMMIT))

    # R3 — gate_base es el merge-base que la entrega contiene, no el tip de main.

    def test_entrega_atrasada_guarda_merge_base_no_tip(self):
        self._fila_entrega(COMMIT)
        filas = [json.loads(linea) for linea in self.gates.read_text().splitlines()]
        entrega = next(f for f in filas if f.get("etapa") == "entrega")
        self.assertEqual(entrega["gate_base"], MB)
        self.assertNotEqual(entrega["gate_base"], G)
        self.assertEqual(dw_gate._gate_base_de(self.project, 7, COMMIT), MB)

    def test_main_avanza_sobre_archivo_de_la_pr_si_corre_gate(self):
        fila = self._reutilizado(m_base="mio.txt\n")
        self.assertIsNone(fila)


class IntegrarRegistraTest(Fixture):
    def _git_integrate(self, project, *args):
        if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
            return HEAD
        if args[:1] == ("log",) or args[:1] == ("push",):
            return ""
        raise AssertionError(f"git inesperado: {args}")

    def _integrate(self, pr):
        self._recibo()
        vistos = []

        def falso_registro(root, pedido, numero, sha, *, via_linea=False):
            vistos.append((pedido, numero, sha, via_linea))
            ruta = dw_nucleo.receipt(root, pedido)
            data = json.loads(ruta.read_text())
            data.update(pr=numero, pr_head=sha)
            inbox.write_request(str(ruta), data)
            return data

        with patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             patch.object(dw_lineas, "_entry", return_value=self.entry), \
             patch.object(dw_lineas, "_idle", return_value=None), \
             patch.object(dw_lineas, "line", return_value=self.linea), \
             patch.object(dw_lineas, "_commit", return_value=COMMIT), \
             patch.object(dw_lineas, "_ancestor", return_value=True), \
             patch.object(dw_lineas, "git", side_effect=self._git_integrate), \
             patch.object(dw_lineas, "_pr_abierta_de_linea", return_value=pr), \
             patch.object(dw_lineas, "_pr_sigue_abierta", return_value=True), \
             patch.object(dw_registro, "register_pr", side_effect=falso_registro):
            data = dw_lineas.integrate(self.root, self.entry["id"], "db")
        return data, vistos

    def test_integrar_con_pr_abierta_registra_la_cabeza_nueva(self):
        data, vistos = self._integrate(211)
        self.assertEqual(vistos, [(self.entry["id"], 211, HEAD, True)])
        self.assertEqual(data["pr"], 211)
        self.assertEqual((data["pr_head"], data["linea_integrada"]), (HEAD, HEAD))

    def test_integrar_sin_pr_abierta_deja_el_recibo_como_hoy(self):
        with patch.object(dw_registro, "register_pr",
                          side_effect=AssertionError("sin PR no se registra")):
            data, vistos = self._integrate(None)
        self.assertEqual(vistos, [])
        self.assertNotIn("pr", data)
        self.assertEqual(data["linea_integrada"], HEAD)

    def test_pr_de_linea_se_encuentra_en_recibo_cerrado(self):
        otro = dict(self.entry, id="T-0--PM-test--000")
        data = {k: otro[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="closed", pr=211, linea="n", commit=COMMIT)
        inbox.write_request(str(dw_nucleo.receipt(self.root, otro["id"])), data)
        self.assertEqual(dw_lineas._pr_abierta_de_linea(self.root, "n"), 211)

    def test_pr_abierta_de_linea_usa_el_recibo_mas_reciente(self):
        for pedido, pr, cuando in (("T-0--PM-test--000", 211, 1000),
                                   ("T-1--PM-test--001", 214, 2000)):
            data = {k: self.entry[k] for k in
                    ("id", "project", "branch", "base", "gestion", "directory", "session")}
            data.update(id=pedido, status="delivered", commit=COMMIT, linea="n", pr=pr)
            ruta = dw_nucleo.receipt(self.root, pedido)
            inbox.write_request(str(ruta), data)
            os.utime(ruta, (cuando, cuando))
        self.assertEqual(dw_lineas._pr_abierta_de_linea(self.root, "n"), 214)


class RegistroSinRegateTest(Fixture):
    def _registrar(self, reutilizado):
        self._recibo()
        observado = {"pr": 7, "pr_repo": "owner/app",
                     "pr_branch": "pm/n", "pr_head": HEAD}
        with patch.object(dw_registro, "_entry", return_value=self.entry), \
             patch.object(dw_registro, "_exigir_linea_solo_codigo", return_value=None), \
             patch.object(dw_registro, "_pedidos_de_pr", return_value=[]), \
             patch.object(dw_registro, "_pr_registration", return_value=observado), \
             patch.object(dw_registro, "git", return_value=""), \
             patch.object(dw_registro, "_traer_revision", return_value=None), \
             patch.object(dw_registro, "_cambia_matriz_harness", return_value=False), \
             patch.object(dw_registro, "_rechazo_congela", return_value=None), \
             patch.object(dw_registro, "_ancestor", return_value=True), \
             patch.object(dw_registro, "_solapado_con_otro_pr", return_value=None), \
             patch.object(dw_registro, "_rojo_sin_fix", return_value=None), \
             patch.object(dw_registro, "_gate_reutilizado", return_value=reutilizado) as consulta, \
             patch("gate_cola.encolar", return_value={"id": "G-9"}) as encola, \
             patch("despliegue.cupo", return_value=1), \
             patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}), \
             patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             patch("despliegue.aviso", return_value=""), \
             patch.object(dw_registro, "_avisar_pr_al_po", return_value=None):
            data = dw_registro.register_pr(self.root, self.entry["id"], 7, HEAD,
                                           via_linea=True)
        return data, consulta, encola

    def test_registro_reutiliza_y_no_encola_suite(self):
        fila = {"resultado": "cache", "motivo": "sin-regate", "origen": COMMIT}
        with patch.object(dw_registro, "_registrar_gate") as registrar:
            data, consulta, encola = self._registrar(fila)
        consulta.assert_called_once()
        self.assertEqual(consulta.call_args[0][:3], (self.project, 7, HEAD))
        self.assertEqual(consulta.call_args[0][4], COMMIT)  # gate del commit entregado
        encola.assert_not_called()
        registrar.assert_called_once()
        self.assertEqual(data["pr_head"], HEAD)

    def test_registro_sin_reutilizacion_encola_el_gate(self):
        # GATE-COLA: sin cache no corre la suite en el proceso; encola y el
        # worker completa el registro en verde.
        data, consulta, encola = self._registrar(None)
        consulta.assert_called_once()
        encola.assert_called_once()
        _args, kw = encola.call_args
        self.assertEqual((kw["tipo"], kw["sha"], kw["pr"]), ("registro", HEAD, 7))
        self.assertEqual((data["status"], data["gate_pedido"], data["pr_head"]),
                         ("gate-encolado", "G-9", HEAD))


if __name__ == "__main__":
    unittest.main()
