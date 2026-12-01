"""Candados de `scripts/auditoria.py` (fase0, validar, muestrear).

Por qué (2026-11-17, TEMPORIZADORES en costos): tres conteos corregidos a mano («19» eran 18,
«9 Bajas» eran 10, el piso contaba archivos y no líneas) y una fila citada una línea más abajo
(TMP-1, `cotizacionTab.test.tsx:474` en vez de 473) que nadie vio.
"""
import os
import shlex
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from worktree_fixture import lento  # noqa: E402

import observe.audit as auditoria  # noqa: E402

COMANDO = "git grep -nE 'setTimeout\\(|sleep\\(' origin/main -- . ':(exclude)vendor'"


@salta_en_rapido
@lento('git real: comandos sobre el repo temporal de la auditoría')
class AuditoriaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.repo, origin = str(base / "app"), str(base / "origin.git")
        archivos = {
            "components/a.tsx": "x\nconst t = setTimeout(() => {\n  hacer()\n}, 500)\n",
            "components/b.tsx": "setTimeout(f, 0)\nsetTimeout(g, 1)\n",
            "scripts/s.sh": "sleep(2)\n",
            "vendor/v.js": "setTimeout(z)\n",
        }
        for ruta, texto in archivos.items():
            Path(self.repo, ruta).parent.mkdir(parents=True, exist_ok=True)
            Path(self.repo, ruta).write_text(texto)
        run = lambda *a, cwd=self.repo: subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True)
        run("init", "-q", "-b", "main"); run("add", "-A")
        run("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base")
        run("init", "-q", "--bare", origin, cwd=self.tmp.name)
        run("remote", "add", "origin", origin); run("push", "-q", "origin", "main")
        self.sha = subprocess.run(["git", "-C", self.repo, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        self.epic = base / "EPIC.md"
        self.epic.write_text(f"## Línea base\n\nComando:\n`{COMANDO}`\n")

    def reporte(self, filas, criticidad):
        r = Path(self.tmp.name, "reporte.md")
        r.write_text(f"**Criticidad:** {criticidad}\n\n| # | archivo:línea (origin/main) | fragmento | clase | crit. |\n"
                     "|---|---|---|---|---|\n" + "".join(f"| {i} | {f} |\n" for i, f in enumerate(filas, 1)))
        return str(r)

    def test_fase0_cuenta_lineas_y_archivos_por_carpeta_sobre_origin_main(self):
        salida = auditoria.fase0(self.repo, str(self.epic))
        self.assertIn(self.sha, salida)
        self.assertIn("**Piso:** 4 líneas en 3 archivos.", salida)  # vendor excluido por el comando
        self.assertIn("| `components` | 3 | 2 |", salida)
        self.assertIn("| `scripts` | 1 | 1 |", salida)
        self.assertIn("| 1 | `components/a.tsx:2` | `const t = setTimeout(() => {` |  |  |", salida)
        self.assertIn("**Criticidad:** ? Crítica", salida)
        self.assertIn("**Piso:** 1 líneas en 1 archivos.", auditoria.fase0(self.repo, str(self.epic), ["scripts"]))

    def test_fase0_rechaza_opciones_que_ejecutan_programas(self):
        marca = Path(self.tmp.name, "ejecutado")
        for opcion in (f"-Otouch {marca}", f"--open-files-in-pager=touch {marca}", "-nO", "--no-index"):
            self.epic.write_text(f"`git grep -n {shlex.quote(opcion)} -e setTimeout origin/main`\n")
            with self.assertRaisesRegex(ValueError, "no permitida"):
                auditoria.fase0(self.repo, str(self.epic))
        self.assertFalse(marca.exists())
        self.epic.write_text("`git grep -nEiw -e -x origin/main -- . ':(exclude)vendor'`\n")
        self.assertIn("**Piso:**", auditoria.fase0(self.repo, str(self.epic)))

    def test_validar_acepta_un_reporte_que_cuadra(self):
        r = self.reporte(["`components/a.tsx:2` | `const t = setTimeout(() => {…}, 500)` | P | Media",
                          "`components/b.tsx:1,2` | `setTimeout(g, 1)` | P | **Alta** (escenario)"],
                         "0 Crítica · 1 Alta · 1 Media · 0 Baja")
        self.assertEqual(auditoria.validar(self.repo, r, self.sha), [])

    def test_validar_detecta_linea_corrida_fuera_de_rango_y_conteo_falso(self):
        r = self.reporte(["`components/a.tsx:3` | `const t = setTimeout(() => {` | P | Media",  # corrida en 1
                          "`components/b.tsx:9` | `setTimeout(f, 0)` | P | Baja",
                          "`scripts/no.sh:1` | `sleep(2)` | T | Baja",
                          "`scripts/s.sh:1` | `sleep(2)` | T | Leve"],
                         "0 Crítica · 0 Alta · 1 Media · 3 Baja")
        problemas = "\n".join(auditoria.validar(self.repo, r, self.sha))
        self.assertIn(":5: el fragmento «const t = setTimeout(() => {» no está", problemas)
        self.assertIn("components/b.tsx:9 fuera del archivo", problemas)
        self.assertIn("scripts/no.sh no existe", problemas)
        self.assertIn("criticidad «Leve»", problemas)
        self.assertIn("**Criticidad:** dice 3 Baja, la tabla tiene 2", problemas)
        self.assertEqual(auditoria.main(["validar", self.repo, r, "--base", self.sha]), 1)

    def test_muestrear_muestra_la_linea_real_de_la_base(self):
        r = self.reporte(["`components/a.tsx:2` | `const t` | P | Media", "`scripts/s.sh:1` | `sleep(2)` | T | Baja"],
                         "1 Media · 1 Baja")
        salida = auditoria.muestrear(self.repo, r, 5, self.sha, semilla=0)
        self.assertIn(f"components/a.tsx:2 @ {self.sha[:8]}: const t = setTimeout(() => {{", salida)
        self.assertIn(f"scripts/s.sh:1 @ {self.sha[:8]}: sleep(2)", salida)
        self.assertEqual(auditoria.muestrear(self.repo, r, 1, self.sha, semilla=3).count("## "), 1)


class DeudaTObserveTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de observe/ está saldada en los 6 archivos."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_observe(self):
        # Higiene del repo, no comportamiento (familia de BOARD-T/WAKEUP-T).
        # Sin sys.path/sys.modules en la cabecera: stdlib y rutas resueltas aquí.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombres = (
            "test_auditoria.py", "test_check_report.py", "test_dream.py",
            "test_dream_observa.py", "test_dream_umbrales.py", "test_tablero_dream.py",
        )
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            "_frontera_observe", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in nombres:
            ruta = (raiz / "scripts/tests/integration/observe" / nombre).resolve()
            rel = ruta.relative_to(raiz).as_posix()
            violaciones.update(v for v in frontera._violaciones_test(rel, ruta)
                               if v[0] in ("T1", "T2", "T3"))
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 en observe/"
            % (len(lineas_t), len(violaciones)))


if __name__ == "__main__":
    unittest.main()
