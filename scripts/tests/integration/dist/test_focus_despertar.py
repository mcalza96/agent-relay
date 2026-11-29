"""Candados de FOCUS-DESPERTAR: el ancla nace en el núcleo y llega al turno.

Seis hechos verificables, sin harness real: (1) todo adapter registrado
implementa `conectar_ancla`, (2) una sesión falsa con `linea` recibe el ancla
de su línea por el despertar común, (3) la frontera de `adapters/` no copia el
formato ni la identidad, (4) una línea inexistente avisa `[focus]` y no bloquea,
(5) los hooks generados no fijan buzón, (6) el diff no borra aserciones.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parents[2]
SCRIPTS = HERE.parent
RAIZ = SCRIPTS.parent
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(HERE))


# r2 (rojo-sin-fix): el descubrimiento por ruta mete los paquetes `dist` de
# tests en sys.path y tapan el namespace `dist` de scripts/, del que `install`
# reexporta. Restauramos las rutas reales antes de importar produccion; bajo
# `discover -s scripts/tests` este bloque no cambia nada.
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path if not p.endswith(("/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> dist.install

import candados  # noqa: E402
import despertar  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import install  # noqa: E402
import pm_sessions  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

ADAPTERS = RAIZ / "adapters"

PROJECT = """# Objetivo del proyecto
**Level:** project
**State:** active

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-1 | objective | project | objetivo-del-proyecto | 2026-11-23 | in force |

## Archived
texto-archivado-que-no-debe-aparecer
"""

LINEA = """# Mandato de mando
**Level:** line
**State:** active
**PM:** PM-mando

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-2 | objective | line | ancla-de-la-linea-mando | 2026-11-23 | in force |

## Archived
"""


class Doble:
    """Puerto en memoria: captura el texto y la identidad vigente al entregar."""

    def __init__(self):
        self.entregados = []
        self.entornos = []

    def encontrar(self, root, buzon):
        return "sid-falso"

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.entregados.append((sid, texto))
        self.entornos.append((os.environ.get("AGENT_RELAY_BUZON"),
                              os.environ.get("PM_LINE")))
        return True


class FocusDespertarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.root = self.base / "inbox"
        self.root.mkdir()
        foco = self.base / "focus"
        (foco / "lines").mkdir(parents=True)
        (foco / "PROJECT.md").write_text(PROJECT, encoding="utf-8")
        (foco / "lines" / "mando.md").write_text(LINEA, encoding="utf-8")
        self.doble = Doble()
        self.previo = {k: os.environ.get(k) for k in ("AGENT_RELAY_BUZON", "PM_LINE")}
        self.addCleanup(self._restaura_entorno)

    def _restaura_entorno(self):
        for clave, valor in self.previo.items():
            if valor is None:
                os.environ.pop(clave, None)
            else:
                os.environ[clave] = valor

    def registra(self, buzon, linea=None):
        with pm_sessions.locked(str(self.root)):
            registros = pm_sessions.registry(str(self.root))
            entrada = {"harness": "doble", "id": "sid-falso"}
            if linea is not None:
                entrada["linea"] = linea
            registros[buzon] = entrada
            pm_sessions.save(str(self.root), registros)

    def despierta(self, buzon):
        inbox.send(str(self.root), buzon, "PO", "[encargo] M-1 haz X")
        return despertar.despertar(str(self.root), buzon, crear=lambda h, r: self.doble)

    def test_todo_adapter_registrado_implementa_conectar_ancla(self):
        nombres = puerto.registrados(str(ADAPTERS))
        for esperado in ("claude", "codex", "opencode"):
            self.assertIn(esperado, nombres)
        with tempfile.TemporaryDirectory() as repo:
            for nombre in nombres:
                modulo = puerto.cargar(str(ADAPTERS), nombre)
                self.assertTrue(callable(getattr(modulo, "conectar_ancla", None)),
                                f"{nombre} no implementa conectar_ancla")
                self.assertIsInstance(puerto.conectar_ancla(repo, "CMD", nombre), bool)

    def test_sesion_con_linea_recibe_el_ancla_de_su_linea(self):
        self.registra("PM-mando", "mando")
        rc, _ = self.despierta("PM-mando")
        self.assertEqual(rc, 0)
        self.assertEqual(len(self.doble.entregados), 1)
        texto = self.doble.entregados[0][1]
        self.assertIn("objetivo-del-proyecto", texto)
        self.assertIn("ancla-de-la-linea-mando", texto)
        self.assertIn("M-1", texto)
        self.assertNotIn("texto-archivado-que-no-debe-aparecer", texto)
        self.assertEqual(self.doble.entornos, [("PM-mando", "mando")])

    def test_adapters_no_copiamos_el_formato_ni_la_identidad(self):
        for ruta in ADAPTERS.rglob("*"):
            if not ruta.is_file():
                continue
            texto = ruta.read_text(encoding="utf-8", errors="ignore")
            for marcador in ("/Users/mcalzadilla/agent-relay-gestion/focus/", "Level:"):
                self.assertNotIn(marcador, texto, f"{ruta} contiene {marcador!r}")
        # Los dos unicos `AGENT_RELAY_BUZON=` de adapters/ son comentarios
        # historicos del guard; ninguno de los tres archivos de este ticket lo
        # introduce (los hooks generados se comprueban en el test siguiente).
        for nombre in ("claude", "codex", "opencode"):
            texto = (ADAPTERS / nombre / "harness.py").read_text(encoding="utf-8")
            self.assertNotIn("AGENT_RELAY_BUZON=", texto, f"{nombre} fija un buzón")

    def test_linea_inexistente_aviso_y_no_bloquea(self):
        self.registra("PM-mando", "no-existe")
        rc, _ = self.despierta("PM-mando")
        self.assertEqual(rc, 0)
        self.assertEqual(len(self.doble.entregados), 1)
        texto = self.doble.entregados[0][1]
        self.assertIn("[focus]", texto)
        self.assertIn("no-existe", texto)
        self.assertIn("M-1", texto)
        self.assertEqual(self.doble.entornos, [("PM-mando", "no-existe")])

    def test_hooks_generados_sin_buzon_literal(self):
        with tempfile.TemporaryDirectory() as repo:
            self.assertTrue(puerto.conectar_ancla(repo, "relay ancla", "codex"))
            hooks = (Path(repo) / ".codex" / "hooks.json").read_text(encoding="utf-8")
            self.assertIn("SessionStart", hooks)
            self.assertIn("relay ancla", hooks)
            self.assertNotIn("AGENT_RELAY_BUZON", hooks)
            self.assertTrue(puerto.conectar_ancla(repo, "relay ancla", "claude"))
            ajustes = (Path(repo) / ".claude" / "settings.json").read_text(encoding="utf-8")
            self.assertIn("SessionStart", ajustes)
            self.assertIn("relay ancla", ajustes)
            self.assertNotIn("AGENT_RELAY_BUZON", ajustes)
        # install.py genera .codex/hooks.json por proyecto con las rutas del
        # dueño: no se versiona (M-742/M-748). Validamos lo que escribe sobre
        # un repo temporal con el comando canónico de install.py, y que el repo
        # entregado no trae una copia versionada.
        self.assertFalse((RAIZ / ".codex" / "hooks.json").exists(),
                         ".codex/hooks.json no debe versionarse")

    def test_conectar_ancla_conserva_hooks_ajenos(self):
        previo = {
            "hooks": {
                "PreToolUse": [{"hooks": [{"type": "command", "command": "guard pre"}]}],
                "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "inbox.py hook"}]}],
            }
        }
        for nombre, carpeta, archivo in (
                ("codex", ".codex", "hooks.json"),
                ("claude", ".claude", "settings.json")):
            with self.subTest(adapter=nombre), tempfile.TemporaryDirectory() as repo:
                ruta = Path(repo) / carpeta / archivo
                ruta.parent.mkdir()
                ruta.write_text(json.dumps(previo, indent=2) + "\n", encoding="utf-8")
                original = json.loads(ruta.read_text(encoding="utf-8"))
                self.assertTrue(puerto.conectar_ancla(repo, "relay ancla", nombre))
                actual = json.loads(ruta.read_text(encoding="utf-8"))
                for evento in ("PreToolUse", "UserPromptSubmit"):
                    self.assertEqual(actual["hooks"][evento], original["hooks"][evento])
        with tempfile.TemporaryDirectory() as destino:
            self.assertTrue(puerto.conectar_ancla(
                destino, install.comando_ancla(), "codex"))
            versionado = (Path(destino) / ".codex" / "hooks.json").read_text(
                encoding="utf-8")
        self.assertIn("relay.py ancla", versionado)
        self.assertNotIn("AGENT_RELAY_BUZON", versionado)
        # El JSON regenerado es valido y no trae la identidad fija anterior.
        comando = json.loads(versionado)["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        self.assertIn("relay.py ancla", comando)
        self.assertNotIn("AGENT_RELAY_BUZON", comando)

    @integracion
    @lento("candados.removed_net lee dos commits reales del repo")
    def test_diff_no_borra_aserciones(self):
        # Fijado al commit FOCUS-DESPERTAR R2 contra su padre (dueño 2026-11-23,
        # opción (a)): con HEAD^..HEAD el veredicto dependía del último commit del
        # repo, no de este ticket, y dejó main en rojo tras la PR 253.
        self.assertEqual(candados.removed_net(str(RAIZ), "b40af400256fba3c42be8369f8170fb96d0304a1",
                                              "220282509ad974b39f0030ddda93bbfe3a0bc9b4"), [])


if __name__ == "__main__":
    unittest.main()


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
