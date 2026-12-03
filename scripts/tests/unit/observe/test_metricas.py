"""METRICAS-SINCERAS: una métrica por test, con git temporal y gh simulado.

La ventana se fija en `AHORA` para que el corte sea determinista; ningún test
usa red, subscriptions ni procesos largos (solo git local en un tmpdir).
"""
import io
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

from integracion import integracion
from observe import metricas
from worktree_fixture import lento

TZ = timezone(timedelta(hours=-3))
AHORA = datetime(2026, 11, 30, 21, 0, tzinfo=TZ)
DENTRO = datetime(2026, 11, 30, 12, 0, tzinfo=TZ)
FUERA = datetime(2026, 11, 20, 12, 0, tzinfo=TZ)


class Escenario:
    """Gestión y repo mínimos pero reales: git temporal, gh simulado."""

    def __init__(self, tmp, gh_salida="[]"):
        self.raiz = Path(tmp)
        self.gestion = self.raiz / "gestion"
        self.repo = self.raiz / "repo"
        self.skill = self.raiz / "skill"
        for ruta in (self.gestion / "observabilidad", self.gestion / "inbox" / ".lanzar",
                     self.gestion / ".sesiones", self.repo, self.skill):
            ruta.mkdir(parents=True, exist_ok=True)
        self.gh_salida = gh_salida
        self.comandos = []
        self._git(self.repo, "init", "-q", "-b", "main")
        self._git(self.repo, "config", "user.email", "dev@example.test")
        self._git(self.repo, "config", "user.name", "Dev")
        self._commit(self.repo, "base", AHORA - timedelta(days=12))
        self._git(self.gestion, "init", "-q", "-b", "main")
        self._git(self.gestion, "config", "user.email", "dev@example.test")
        self._git(self.gestion, "config", "user.name", "Dev")
        self._commit(self.gestion, "base", AHORA - timedelta(days=12))

    @staticmethod
    def _git(ruta, *argv, env=None):
        r = subprocess.run(["git", "-C", str(ruta), *argv], capture_output=True,
                           text=True, env=env)
        if r.returncode:
            raise AssertionError("git %s: %s" % (argv, r.stderr.strip()))
        return r.stdout.strip()

    @staticmethod
    def _commit(ruta, texto, cuando):
        env = os.environ.copy()
        env.update({"GIT_AUTHOR_DATE": cuando.isoformat(),
                    "GIT_COMMITTER_DATE": cuando.isoformat()})
        Escenario._git(ruta, "commit", "-q", "--allow-empty", "-m", texto, env=env)

    def alta(self, ticket, cuando=DENTRO - timedelta(hours=2)):
        self._commit(self.gestion, "gestion: status.py alta " + ticket, cuando)

    def merge(self, numero, ticket, cuando=DENTRO):
        rama = "dev/%s--PM-tests--%s-1" % (ticket, cuando.strftime("%Y%m%d%H%M%S"))
        self._git(self.repo, "checkout", "-q", "-b", rama)
        self._commit(self.repo, "cambio de " + ticket, cuando - timedelta(minutes=30))
        sha = self._git(self.repo, "rev-parse", "HEAD")
        self._git(self.repo, "checkout", "-q", "main")
        self._commit(self.repo, "pre-merge", cuando - timedelta(minutes=1))
        env = os.environ.copy()
        env.update({"GIT_AUTHOR_DATE": cuando.isoformat(),
                    "GIT_COMMITTER_DATE": cuando.isoformat()})
        self._git(self.repo, "merge", "--no-ff", "-q", "-m",
                  "Merge pull request #%d from mcalza96/%s" % (numero, rama),
                  rama, env=env)
        return sha, rama

    def entrega(self, ticket, numero, sha, rama, cuando, *, veredicto="ok",
                motivo="", retry=False):
        (self.gestion / "inbox" / ".lanzar" / (ticket + "--1.delivery")).write_text(
            json.dumps({
                "ticket": ticket, "pr": numero, "branch": rama,
                "created": cuando.strftime("%Y-%m-%d %H:%M %z"),
                "commit": sha, "project": str(self.repo), "retry": retry,
                "revision": {"veredicto": veredicto, "motivo": motivo,
                             "fecha": (cuando + timedelta(hours=1)).isoformat()},
            }, ensure_ascii=False), encoding="utf-8")

    def reporte_r2(self, ticket):
        (self.gestion / "epic-tests" / "reports").mkdir(parents=True, exist_ok=True)
        (self.gestion / "epic-tests" / "reports" / (ticket + "-R2.md")).write_text(
            "ronda 2", encoding="utf-8")

    def gates(self, filas):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        with ruta.open("a", encoding="utf-8") as fh:
            for fila in filas:
                fh.write(json.dumps(fila) + "\n")

    def mensaje(self, clase, cuando, texto="aviso"):
        archivo = self.gestion / "inbox" / "PM-tests.md"
        with archivo.open("a", encoding="utf-8") as fh:
            fh.write("| M-%d | PM-tests | %s | [%s] %s | %s |\n" % (
                len(archivo.read_text(encoding="utf-8").splitlines()) + 1,
                cuando.strftime("%Y-%m-%d %H:%M %z"), clase, texto,
                cuando.strftime("%Y-%m-%d %H:%M %z")))

    def marca_skill(self):
        head = self._git(self.repo, "rev-parse", "HEAD")
        (self.skill / head[:12]).mkdir(parents=True, exist_ok=True)
        return head[:12]

    def runner(self, argv, *, cwd=None, timeout=10):
        self.comandos.append(list(argv))
        if argv and argv[0] == "gh":
            if self.gh_salida is None:
                raise RuntimeError("gh sin respuesta")
            return self.gh_salida
        return metricas.ejecutar(argv, cwd=cwd, timeout=timeout)

    def informe(self, dias=7, ahora=AHORA):
        return metricas.medir(self.gestion, dias, ahora, self.runner,
                              self.repo, self.skill)

    def medida(self, nombre, dias=7, ahora=AHORA):
        return next(m for m in self.informe(dias, ahora).medidas
                    if m.nombre.startswith(nombre))

    @classmethod
    def copia(cls, tmp, gh_salida="[]"):
        """Escenario sobre un árbol ya construido (copia de la plantilla de
        la clase): no lanza ningún proceso git, solo cablea las rutas."""
        yo = cls.__new__(cls)
        yo.raiz = Path(tmp)
        yo.gestion = yo.raiz / "gestion"
        yo.repo = yo.raiz / "repo"
        yo.skill = yo.raiz / "skill"
        yo.gh_salida = gh_salida
        yo.comandos = []
        return yo


def copiar_arbol(origen, destino):
    """Copia aislada del árbol del escenario, sin procesos (los commits de
    una copia nunca aparecen en otra: cada copia tiene su propio `.git`)."""
    for hijo in Path(origen).iterdir():
        meta = Path(destino) / hijo.name
        if hijo.is_dir():
            shutil.copytree(hijo, meta, symlinks=True)
        else:
            shutil.copy2(hijo, meta)


@lento('git temporal real con recibos; gh se simula, sin red ni subprocesos largos')
@integracion  # git temporal real; gh se simula en el runner inyectado
class MetricasTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Un solo escenario construido con git; cada test copia su árbol.
        cls._base_tmp = tempfile.TemporaryDirectory()
        cls._base = Escenario(cls._base_tmp.name)

    @classmethod
    def tearDownClass(cls):
        cls._base_tmp.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        copiar_arbol(self._base_tmp.name, self.tmp.name)
        self.x = Escenario.copia(self.tmp.name)

    # 1 — lead time -------------------------------------------------------
    def test_m1_lead_time_con_tramos(self):
        self.x.alta("T1", DENTRO - timedelta(hours=3))
        sha, rama = self.x.merge(10, "T1")
        self.x.entrega("T1", 10, sha, rama, DENTRO - timedelta(hours=2))
        m = self.x.medida("1.")
        self.assertIn("p50", m.valor)
        self.assertIn("n=1", m.valor)
        for tramo in ("alta→lanzamiento", "lanzamiento→entrega",
                      "entrega→firma", "firma→merge"):
            self.assertIn(tramo, m.valor)
        self.assertIn("n=1 de 1", m.denominador)
        self.assertIn("git log", m.fuente)

    def test_m1_sin_alta_dice_sin_dato(self):
        self.x.merge(10, "T1")
        m = self.x.medida("1.")
        self.assertIn(metricas.SIN + ":", m.valor)
        self.assertIn("sin alta en 1 tickets", m.valor)

    # 2 — rondas ----------------------------------------------------------
    def test_m2_rendimiento_a_la_primera_y_causas(self):
        for ticket, numero in (("T1", 10), ("T2", 11)):
            sha, rama = self.x.merge(numero, ticket)
            self.x.alta(ticket, DENTRO - timedelta(hours=2))
            self.x.entrega(ticket, numero, sha, rama, DENTRO - timedelta(hours=1),
                           veredicto="devuelve" if ticket == "T2" else "ok",
                           motivo="PREFIRMA-MECANICA" if ticket == "T2" else "")
        self.x.reporte_r2("T2")
        m = self.x.medida("2.")
        self.assertIn("50.0 % (1/2)", m.valor)
        self.assertIn("PREFIRMA-MECANICA=1", m.valor)
        self.assertIn("T1=1", m.valor)
        self.assertIn("T2=2", m.valor)

    # 3 — rojos por PR ----------------------------------------------------
    def test_m3_rojos_agrupados_por_pr_y_head(self):
        for ticket, numero in (("T1", 10), ("T2", 11), ("T3", 12)):
            self.x.merge(numero, ticket)
        self.x.gates([
            {"inicio": "2026-11-30T11:00:00-03:00", "pr": 10, "head": "aaa",
             "etapa": "mergear", "resultado": "rojo"},
            {"inicio": "2026-11-30T11:01:00-03:00", "pr": 10, "head": "aaa",
             "etapa": "rojo-sin-fix", "resultado": "rojo"},
            {"inicio": "2026-11-30T11:02:00-03:00", "pr": 11, "head": "bbb",
             "etapa": "mergear", "resultado": "ok"},
            {"inicio": "2026-11-30T11:03:00-03:00", "pr": 12, "head": "ccc",
             "etapa": "mergear-total", "resultado": "rojo"},
            {"inicio": "2026-11-30T11:10:00-03:00", "pr": None, "head": "ddd",
             "etapa": "mergear", "resultado": "rojo"},
        ])
        m = self.x.medida("3.")
        self.assertIn("rojos por PR 66.7 % (2/3)", m.valor)
        self.assertIn("PRs con gate de merge", m.denominador)

    def test_m3_fallas_de_cambio_y_recuperacion(self):
        self.x.merge(10, "T1")
        Escenario._commit(self.x.repo, "Revert T1 por main rojo",
                          DENTRO + timedelta(hours=1))
        self.x.gates([
            {"inicio": "2026-11-30T13:00:00-03:00", "pr": 10, "head": "aaa",
             "etapa": "main-post-merge", "resultado": "rojo"},
            {"inicio": "2026-11-30T14:00:00-03:00", "pr": 10, "head": "aaa",
             "etapa": "main-post-merge", "resultado": "ok"},
        ])
        m = self.x.medida("3.")
        self.assertIn("fallas de cambio 100.0 % (1/1)", m.valor)
        self.assertIn("recuperación 1.00 h", m.valor)

    # 4 — costo -----------------------------------------------------------
    def test_m4_costo_sin_dato_por_dependencia(self):
        m = self.x.medida("4.")
        self.assertIn(metricas.SIN + ":", m.valor)
        self.assertIn("TOKENS-SIN-HUECO", m.valor)
        self.assertIn("se agrega cuando ese ticket mergee", m.valor)

    # 5 — despliegue ------------------------------------------------------
    def test_m5_dos_niveles_sin_mezclar(self):
        self.x.merge(10, "T1")
        self.x.marca_skill()
        informe = self.x.informe()
        filas = [m for m in informe.medidas if m.nombre.startswith("5")]
        self.assertEqual(len(filas), 2)
        self.assertIn("skill local en head: sí", filas[0].valor)
        self.assertIn("n=%d" % informe.ventana.calendario(), filas[0].denominador)
        self.assertIn("0 releases: sin despliegue externo", filas[1].valor)
        self.assertNotIn("releases", filas[0].valor)

    def test_m5_gh_sin_respuesta_dice_sin_dato(self):
        self.x.gh_salida = None
        externo = self.x.medida("5b")
        self.assertIn(metricas.SIN + ": releases externas", externo.valor)

    def test_gh_solo_lee(self):
        self.x.merge(10, "T1")
        self.x.informe()
        gh = [c for c in self.x.comandos if c and c[0] == "gh"]
        self.assertTrue(gh)
        for cmd in gh:
            self.assertEqual(cmd[1], "release")
            self.assertEqual(cmd[2], "list")
            self.assertIsNone(metricas.VERBOS_ESCRITURA.search(" ".join(cmd)))
        self.assertFalse(any("write" in arg for cmd in gh for arg in cmd))

    # 6 — decisiones ------------------------------------------------------
    def test_m6_decisiones_por_fecha_del_mensaje(self):
        self.x.mensaje("al-dueño", DENTRO)
        self.x.mensaje("decisión-dueño", DENTRO - timedelta(hours=1))
        self.x.mensaje("al-dueño", FUERA)
        m = self.x.medida("6.")
        self.assertIn("a dueño 0.12/día", m.valor)
        self.assertIn("decisión dueño 0.12/día", m.valor)
        self.assertIn("'al-dueño': 1", m.valor)
        self.assertNotIn("2026-11-20", m.valor)

    # corte único ---------------------------------------------------------
    def test_ventana_corta_igual_en_todas(self):
        self.x.alta("DENTRO", DENTRO - timedelta(hours=2))
        sha, rama = self.x.merge(10, "DENTRO", DENTRO)
        self.x.entrega("DENTRO", 10, sha, rama, DENTRO - timedelta(hours=1))
        self.x.mensaje("al-dueño", DENTRO)
        self.x.gates([{"inicio": "2026-11-30T11:00:00-03:00", "pr": 10,
                       "head": "aaa", "etapa": "mergear", "resultado": "ok"}])
        self.x.alta("FUERA", FUERA - timedelta(hours=2))
        sha2, rama2 = self.x.merge(11, "FUERA", FUERA)
        self.x.entrega("FUERA", 11, sha2, rama2, FUERA - timedelta(hours=1))
        self.x.mensaje("decisión-dueño", FUERA)
        informe = self.x.informe(7)
        self.assertEqual({m.desde for m in informe.medidas},
                         {informe.ventana.desde()})
        for m in informe.medidas[:-1]:  # m4 no mide eventos, solo declara sin dato
            self.assertNotIn("FUERA", m.valor)
        corto = self.x.informe(1)
        self.assertEqual({m.desde for m in corto.medidas}, {corto.ventana.desde()})
        self.assertNotEqual(informe.ventana.desde(), corto.ventana.desde())
        self.assertNotIn("DENTRO", self.x.medida("5a", 1).valor)

    # escritura y registro ------------------------------------------------
    def test_solo_escribe_en_observabilidad(self):
        self.x.merge(10, "T1")
        informe = self.x.informe()
        antes = {p.relative_to(self.x.raiz) for p in self.x.raiz.rglob("*") if p.is_file()}
        with mock.patch.object(metricas, "medir", return_value=informe):
            salida = io.StringIO()
            with redirect_stdout(salida):
                rc = metricas.main([str(self.x.gestion), "--dias", "7"])
        self.assertEqual(rc, 0)
        despues = {p.relative_to(self.x.raiz) for p in self.x.raiz.rglob("*") if p.is_file()}
        nuevos = sorted(str(p) for p in despues - antes)
        self.assertEqual(len(nuevos), 1, "escribió fuera de observabilidad: %r" % nuevos)
        self.assertTrue(nuevos[0].startswith("gestion/observabilidad/METRICAS-"))
        texto = (self.x.gestion / "observabilidad" / nuevos[0].split("/")[-1]).read_text(
            encoding="utf-8")
        self.assertIn("Comando: `relay metricas", texto)
        self.assertIn("Ventana:", texto)
        self.assertIn("sin dato: tokens y US$/PR", texto)

    def test_cli_registra_subcomando(self):
        import cli.relay as relay
        self.assertIn("metricas", relay.PROPIOS)
        self.assertTrue(callable(relay.cmd_metricas))
        parser = relay.build_parser(mods={})
        args = parser.parse_args(["metricas", str(self.x.gestion), "--dias", "3"])
        self.assertEqual(args.resto, [str(self.x.gestion), "--dias", "3"])
        self.assertIs(args.func, relay.cmd_metricas)

    def test_sin_fuentes_no_estima(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        copiar_arbol(self._base_tmp.name, temporal.name)
        vacio = Escenario.copia(temporal.name, gh_salida="")
        informe = vacio.informe()
        for m in informe.medidas:
            if m.nombre.startswith("5b"):
                self.assertIn("0 releases: sin despliegue externo", m.valor)
            else:
                self.assertIn(metricas.SIN + ":", m.valor)


if __name__ == "__main__":
    unittest.main()
