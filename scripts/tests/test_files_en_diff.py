"""Candados FILES-EN-DIFF (dueño M-3121): registrar-pr rechaza un diff fuera de los `## Files`.

Se prueba el chokepoint `_exigir_files_en_diff`, que `register_pr` llama antes
del gate con los tickets de todos los pedidos de la PR (una línea puede traer
varios). Seis conductas:

1. Rojo sin el fix: el diff toca un archivo fuera de Files → rechaza y lo nombra.
2. Una línea con dos tickets: basta que Files de cualquiera lo cubra.
3. Un comodín (`adapters/*/harness.py`) cubre la ruta concreta.
4. Ticket sin `## Files` (o sin archivo de ticket) rechaza: fail-closed.
5. Ampliación con `[decisión-dueño] M-NNN` real pasa; con M-NNN inexistente o
   con otra etiqueta rechaza.
6. `candados.py` sigue conectado al gate (no se borraron aserciones): se verifica
   con el diff de la entrega, no con un test que reescriba ese archivo.

R2 (M-3146), además de los seis del ticket:
7. Una entrada de carpetas (`scripts/tests/`) cubre todo lo que esté debajo.
8. `removeprefix('./')` no se come el punto de `.codex/hooks.json` (no `lstrip`).
9. Candado sobre las PRs abiertas reales: #231 pasa; #232 rechaza
   `adapters/claude/harness.py` y `scripts/despertar.py`, y cubre las rutas bajo
   `adapters/codex/` y `adapters/opencode/` de sus Files.

R3 (M-3194):
10. Solo se valida la línea con `[decisión-dueño] M-NNN`: esa cita debe existir en
    el buzón. Un `M-NNN` sin la etiqueta es prosa y se ignora (no rechaza).
11. Si ningún ticket de la PR declara `## Files`, el chokepoint devuelve sin
    comparar (exención de legados); se fija con un doble que prohíbe llamar a `git`.
12. Candado sobre las PRs reales con el ticket **actual** (post M-3151): #232
    (3b51587) y #239 (b5b3766) **pasan** pese a la prosa `M-3151`/`M-2096`;
    `[decisión-dueño] M-999999` inexistente rechaza. El test R2 de #232 usa el
    snapshot anterior (sin esas líneas) y sigue rechazando por archivos fuera de Files.

Dobles: `dw_registro.git` para el diff `main...head`; el buzón y los tickets
viven en un directorio temporal con la forma que esperan `_ruta_ticket`,
`_archivos_ticket` e `inbox`.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dw import registro as dw_registro  # noqa: E402
import inbox  # noqa: E402

MAIN = "c" * 40
HEAD = "b" * 40


class FilesEnDiffTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        (self.root / "archivo").mkdir(parents=True)
        self._buzon("PO", "M-3121", "[decisión-dueño] aprobado")
        self.proyecto = "/repo"

    def _buzon(self, pm: str, mid: str, texto: str) -> None:
        ruta = self.root / f"{pm}.md"
        ruta.write_text(
            inbox.HEADER.format(pm=pm)
            + f"| {mid} | claude | 2026-11-23 12:00 -0300 | {texto} | unread |\n",
            encoding="utf-8",
        )

    def _ticket(self, nombre: str, lineas: list[str], *, seccion: bool = True) -> dict:
        ruta = self.gestion / "epic-x" / "tickets" / f"{nombre}.md"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        cuerpo = f"# {nombre}\n\n"
        cuerpo += "## Files\n\n" if seccion else ""
        cuerpo += "\n".join(lineas) + "\n"
        ruta.write_text(cuerpo, encoding="utf-8")
        return {"id": f"{nombre}--PM-test--001", "project": self.proyecto,
                "ticket": nombre, "gestion": str(self.gestion)}

    @staticmethod
    def _git(cambios: list[str]):
        def falso(project, *args):
            if args[:2] == ("diff", "--name-only"):
                return "\n".join(cambios)
            raise AssertionError(f"git inesperado: {args}")
        return falso

    def _exigir(self, entries: list[dict], cambios: list[str]):
        with mock.patch.object(dw_registro, "git", side_effect=self._git(cambios)):
            return dw_registro._exigir_files_en_diff(
                entries, str(self.root), self.proyecto, MAIN, HEAD)

    def test_rechaza_y_nombra_archivo_fuera_de_files(self):
        entry = self._ticket("T-FD", ["- `docs/algo.md`"])
        with self.assertRaises(ValueError) as ctx:
            self._exigir([entry], ["docs/algo.md", "scripts/dw/registro.py"])
        texto = str(ctx.exception)
        self.assertIn("scripts/dw/registro.py", texto)
        self.assertIn("## Files", texto)

    def test_linea_con_dos_tickets_files_de_cualquiera_pasa(self):
        e1 = self._ticket("T-A", ["- `docs/a.md`"])
        e2 = self._ticket("T-B", ["- `scripts/dw/registro.py`"])
        self.assertIsNone(self._exigir([e1, e2], ["scripts/dw/registro.py"]))

    def test_comodin_cubre_ruta_concreta(self):
        entry = self._ticket("T-C", ["- `adapters/*/harness.py`"])
        self.assertIsNone(self._exigir([entry], ["adapters/opencode/harness.py"]))

    def test_ticket_sin_seccion_files_rechaza(self):
        entry = self._ticket("T-D", ["- `docs/algo.md`"], seccion=False)
        with self.assertRaisesRegex(ValueError, r"no tiene `## Files`"):
            self._exigir([entry], ["docs/algo.md"])

    def test_ticket_sin_archivo_rechaza(self):
        entry = {"id": "T-NONE--PM-test--001", "project": self.proyecto,
                 "ticket": "T-NONE", "gestion": str(self.gestion)}
        with self.assertRaisesRegex(ValueError, "no tiene archivo de ticket"):
            self._exigir([entry], ["docs/algo.md"])

    def test_ampliacion_con_decision_real_pasa(self):
        entry = self._ticket("T-E", ["- `scripts/nuevo.py` [decisión-dueño] M-3121"])
        self.assertIsNone(self._exigir([entry], ["scripts/nuevo.py"]))

    def test_ampliacion_con_m_inexistente_rechaza(self):
        entry = self._ticket("T-F", ["- `scripts/nuevo.py` [decisión-dueño] M-999999"])
        with self.assertRaisesRegex(ValueError, "no existe en el buzón"):
            self._exigir([entry], ["scripts/nuevo.py"])

    def test_mencion_con_otra_etiqueta_es_prosa_y_pasa(self):
        # M-3194: sin `[decisión-dueño]` la mención es prosa, se ignora. El
        # archivo sigue declarado en Files, así que `files ⊆ declarados` pasa.
        entry = self._ticket("T-G", ["- `scripts/nuevo.py` [encargo] M-3121"])
        self.assertIsNone(self._exigir([entry], ["scripts/nuevo.py"]))

    def test_entrada_de_carpeta_cubre_descendientes(self):
        entry = self._ticket("T-H", ["- `scripts/tests/`"])
        self.assertIsNone(self._exigir(
            [entry], ["scripts/tests/test_files_en_diff.py", "scripts/tests/hijos/otro.py"]))

    def test_removeprefix_no_se_come_el_punto(self):
        entry = self._ticket("T-I", ["- `.codex/hooks.json`"])
        # Quitar el prefijo literal './' deja `.codex/hooks.json`; `lstrip('./')`
        # se comía también el punto y lo volvía `codex/hooks.json` (M-3146).
        self.assertIsNone(self._exigir([entry], ["./.codex/hooks.json"]))

    def test_prs_reales_231_pasa_y_232_rechaza_fuera_de_files(self):
        # Datos literales de las PRs abiertas (M-3146), tomados de `main...head`:
        # #231 LANZAR-DEPENDENCIAS, head 48ed3084:
        #   scripts/dw/entrega.py, scripts/tests/test_lanzar_dependencias.py
        # #232 FOCUS-DESPERTAR, head 733b2f9b:
        #   .codex/hooks.json, adapters/claude/harness.py, adapters/codex/harness.py,
        #   adapters/opencode/harness.py, scripts/despertar.py, scripts/harness.py,
        #   scripts/install.py, scripts/relay.py, scripts/tests/test_focus_despertar.py
        # Las líneas de Files son las literales de los tickets de gestión.
        e231 = self._ticket("LANZAR-DEPENDENCIAS", [
            "- `scripts/dw/entrega.py`, `scripts/inbox.py` (solo para exponer la lectura de dependencias si hace falta)",
            "- `scripts/tests/test_lanzar_dependencias.py` (nuevo)",
        ])
        self.assertIsNone(self._exigir([e231], [
            "scripts/dw/entrega.py", "scripts/tests/test_lanzar_dependencias.py"]))

        e232 = self._ticket("FOCUS-DESPERTAR", [
            "- núcleo: el despertar común (el que sea vigente tras DESPERTAR-DISPARO), "
            "`scripts/relay.py` (subcomando `ancla`), `scripts/harness.py` (puerto) y "
            "`scripts/install.py` (llamar a `conectar_ancla`, sin lógica de ningún harness)",
            "- adapters: `conectar_ancla` en `adapters/codex/`, `adapters/opencode/` y el adapter claude",
            "- tests nuevos: `scripts/tests/test_focus_despertar.py`",
            "- `agent-relay/.codex/hooks.json`: lo regenera el adapter codex (autorizado por el dueño)",
        ])
        with self.assertRaises(ValueError) as ctx:
            self._exigir([e232], [
                ".codex/hooks.json", "adapters/claude/harness.py",
                "adapters/codex/harness.py", "adapters/opencode/harness.py",
                "scripts/despertar.py", "scripts/harness.py", "scripts/install.py",
                "scripts/relay.py", "scripts/tests/test_focus_despertar.py"])
        texto = str(ctx.exception)
        self.assertIn("adapters/claude/harness.py", texto)
        self.assertIn("scripts/despertar.py", texto)
        # Cubiertos por las entradas de carpeta de sus Files: no son sobrantes.
        self.assertNotIn("adapters/codex/harness.py", texto)
        self.assertNotIn("adapters/opencode/harness.py", texto)

    def test_sin_files_en_toda_la_pr_se_acepta_sin_comparar(self):
        # M-3194: el chokepoint devuelve sin comparar si ningún ticket de la PR
        # declara `## Files` (exención de los legados). Se prohíbe llamar a `git`
        # para fijar que no se hizo la comparación.
        entry = self._ticket("T-LEGADO", ["- `docs/algo.md`"], seccion=False)

        def git_prohibido(project, *args):
            raise AssertionError(f"no se debe comparar el diff: {args}")

        with mock.patch.object(dw_registro, "_entry", return_value=entry), \
             mock.patch.object(dw_registro, "git", side_effect=git_prohibido):
            self.assertIsNone(dw_registro._exigir_files_en_diff_de_pr(
                str(self.root), entry, MAIN, HEAD))

    def test_pr_real_232_pasa_con_prosa_m_3151_y_cita_real(self):
        # PR #232 FOCUS-DESPERTAR, head 3b51587; diff 53234c5...3b51587 (literal).
        # Files literales del ticket actual: la línea con `M-3151` es prosa sin
        # etiqueta y se ignora; `M-3163` sí lleva `[decisión-dueño]` y existe.
        self._buzon("claude", "M-3163", "[decisión-dueño] ampliación .gitignore")
        e232 = self._ticket("FOCUS-DESPERTAR", [
            "- núcleo: `scripts/despertar.py` (el despertar común), `scripts/relay.py` "
            "(subcomando `ancla`), `scripts/harness.py` (puerto) y `scripts/install.py` "
            "(llamar a `conectar_ancla`, sin lógica de ningún harness)",
            "- adapters: `conectar_ancla` en `adapters/codex/`, `adapters/opencode/` y `adapters/claude/`",
            "- tests nuevos: `scripts/tests/test_focus_despertar.py`",
            "- .codex/hooks.json: lo genera install.py; no se commitea (sin backticks a propósito)",
            "- Precisión de rutas ya declaradas en prosa, no ampliación (claude M-3151).",
            "- `./.gitignore` (solo agrega la línea .codex/) [decisión-dueño] M-3163",
        ])
        self.assertIsNone(self._exigir([e232], [
            ".gitignore", "adapters/claude/harness.py", "adapters/codex/harness.py",
            "adapters/opencode/harness.py", "scripts/despertar.py", "scripts/harness.py",
            "scripts/install.py", "scripts/relay.py", "scripts/tests/test_focus_despertar.py"]))

    def test_pr_real_239_pasa_con_prosa_m_2096(self):
        # PR #239, head b5b3766, línea recibo-pr-terminal: dos tickets. Diff literal
        # main...b5b3766. La mención `M-2096` en Files es prosa sin etiqueta: se ignora.
        e_lanzar = self._ticket("LANZAR-DEPENDENCIAS", [
            "- `scripts/dw/entrega.py`, `scripts/inbox.py` (solo para exponer la lectura de dependencias si hace falta)",
            "- `scripts/tests/test_lanzar_dependencias.py` (nuevo)",
        ])
        e_recibo = self._ticket("RECIBO-PR-TERMINAL", [
            "- `scripts/pr_watch.py`: el punto de cierre que observa el estado terminal de la PR registrada y actualiza su recibo.",
            "- `scripts/tests/test_pr_watch.py`: `ClosureWatchTest` y candados sintéticos de transiciones MERGED/CLOSED/OPEN.",
            "- `scripts/inbox.py`, `scripts/umbrales.py` y `scripts/tests/test_inbox.py`: aviso de líneas quietas de la ampliación M-2096. El aviso utiliza el estado disponible, sin consultas nuevas a GitHub.",
        ])
        self.assertIsNone(self._exigir([e_lanzar, e_recibo], [
            "scripts/dw/entrega.py", "scripts/inbox.py", "scripts/pr_watch.py",
            "scripts/tests/test_lanzar_dependencias.py", "scripts/tests/test_pr_watch.py",
            "scripts/umbrales.py"]))


if __name__ == "__main__":
    unittest.main()
