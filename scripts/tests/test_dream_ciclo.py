"""DREAM-CICLO: lanzar -> main por ticket con 4 tramos.

Cada test es rojo sin el cambio (verificado: `dream.ciclo` no existe y el
CLI rechaza `ciclo`), verde con el subcomando implementado.
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import dream  # noqa: E402


def _epoch(iso):
    import datetime
    return int(datetime.datetime.fromisoformat(iso).timestamp())


def _fila_dev(sid, ticket, inicio, duracion_s):
    return {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket}",
            "rol": "dev", "ticket": ticket, "inicio": inicio,
            "duracion_s": duracion_s,
            "firmas": [], "archivo": f".sesiones/2026-11/{sid}.jsonl.gz",
            "esquema": 1}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(self.gestion)

    def tearDown(self):
        self.tmp.cleanup()

    def metricas(self, filas):
        base = os.path.join(self.gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "metricas.jsonl"), "a",
                  encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def lanzar(self, entradas):
        qdir = os.path.join(self.gestion, "inbox", ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        with open(os.path.join(qdir, "log"), "a", encoding="utf-8") as f:
            for e in entradas:
                f.write(json.dumps(e, ensure_ascii=False) + "\n")

    def recibo(self, rid, status="closed", mtime_iso=None, extras=None):
        qdir = os.path.join(self.gestion, "inbox", ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        path = os.path.join(qdir, f"{rid}.delivery")
        datos = {"id": rid, "status": status,
                 "project": "/tmp/inexistente"}
        if extras:
            datos.update(extras)
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        if mtime_iso is not None:
            epoch = _epoch(mtime_iso)
            os.utime(path, (epoch, epoch))
        return path


class Candado1TramosExactos(Base):
    """Ticket con lanzar + recibo -> los 4 tramos exactos."""

    def test_un_ticket_una_ronda(self):
        # L 09:00, S 09:05+420s (fin 09:12), recibo 12:00.
        # dev=420, espera=0, rework=0, merge=12:00-09:12=10080,
        # total=12:00-09:00=10800, relanz=0.
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T1",
                       "session": "s1", "id": "T1--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T1", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T1--PM-x--1",
                    mtime_iso="2026-11-18T12:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T1 |")][0]
        self.assertEqual(
            fila, "T1 | 420 | 0 | 0 | 10080 | 10800 | 0")

    def test_dos_rondas_espera_y_rework(self):
        # L1 09:00, S1 09:05+420 (fin 09:12), L2 10:00,
        # S2 10:05+300 (fin 10:10), recibo 11:00.
        # dev=420, espera=10:00-09:12=2880, rework=300,
        # merge=11:00-10:10=3000, total=11:00-09:00=7200, relanz=1.
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T2",
                       "session": "s1", "id": "T2--PM-x--1"},
                      {"ts": "2026-11-18T10:00:00-03:00", "ticket": "T2",
                       "session": "s2", "id": "T2--PM-x--2"}])
        self.metricas([_fila_dev("s1", "T2", "2026-11-18T09:05:00-03:00",
                                  420),
                        _fila_dev("s2", "T2", "2026-11-18T10:05:00-03:00",
                                  300)])
        self.recibo("T2--PM-x--2",
                    mtime_iso="2026-11-18T11:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T2 |")][0]
        self.assertEqual(
            fila, "T2 | 420 | 2880 | 300 | 3000 | 7200 | 1")

    def test_mediana_y_p90_por_tramo(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T1",
                       "session": "s1", "id": "T1--PM-x--1"},
                      {"ts": "2026-11-18T09:00:00-03:00", "ticket": "T2",
                       "session": "s2", "id": "T2--PM-x--1"},
                      {"ts": "2026-11-18T10:00:00-03:00", "ticket": "T2",
                       "session": "s3", "id": "T2--PM-x--2"}])
        self.metricas([_fila_dev("s1", "T1", "2026-11-18T09:05:00-03:00",
                                  420),
                        _fila_dev("s2", "T2", "2026-11-18T09:05:00-03:00",
                                  420),
                        _fila_dev("s3", "T2", "2026-11-18T10:05:00-03:00",
                                  300)])
        self.recibo("T1--PM-x--1",
                    mtime_iso="2026-11-18T12:00:00-03:00")
        self.recibo("T2--PM-x--2",
                    mtime_iso="2026-11-18T11:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        # dev [420,420], espera [0,2880], rework [0,300],
        # merge [10080,3000].
        self.assertIn("dev: mediana 420 s, p90 420 s\n", salida)
        self.assertIn("espera: mediana 1440 s, p90 2880 s\n", salida)
        self.assertIn("rework: mediana 150 s, p90 300 s\n", salida)
        self.assertIn("merge: mediana 6540 s, p90 10080 s\n", salida)

    def test_cli_ciclo_ok(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T1",
                       "session": "s1", "id": "T1--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T1", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T1--PM-x--1",
                    mtime_iso="2026-11-18T12:00:00-03:00")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = dream.main(["dream.py", "ciclo", self.gestion])
        self.assertEqual(rc, 0)
        self.assertIn("T1 | 420 | 0 | 0 | 10080 | 10800 | 0",
                      buf.getvalue())


class Candado2SinRecibo(Base):
    """Sin recibo cerrado -> tramos y total sin dato."""

    def test_sin_recibo_todo_sin_dato(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T3",
                       "session": "s9", "id": "T3--PM-x--1"}])
        self.metricas([_fila_dev("s9", "T3", "2026-11-18T09:05:00-03:00",
                                  420)])
        # Sin .delivery: el ciclo lanzar->main no tiene fin medido.
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T3 |")][0]
        celdas = [c.strip() for c in fila.split("|")]
        self.assertEqual(celdas[0], "T3")
        self.assertEqual(celdas[1:6],
                         ["sin dato"] * 5)
        # relanz sale de lanzar: 1 lanzamiento -> 0.
        self.assertEqual(celdas[6], "0")

    def test_recibo_no_cerrado_es_sin_dato(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T3",
                       "session": "s9", "id": "T3--PM-x--1"}])
        self.metricas([_fila_dev("s9", "T3", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T3--PM-x--1", status="delivered",
                    mtime_iso="2026-11-18T12:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T3 |")][0]
        celdas = [c.strip() for c in fila.split("|")]
        self.assertEqual(celdas[1:6], ["sin dato"] * 5)

    def test_sin_lanzar_todo_sin_dato(self):
        # Métricas sin lanzar: no hay inicio del ciclo.
        self.metricas([_fila_dev("s9", "T4", "2026-11-18T09:05:00-03:00",
                                  420)])
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T4 |")][0]
        celdas = [c.strip() for c in fila.split("|")]
        self.assertEqual(celdas[1:6], ["sin dato"] * 5)


class ReworkSoloLectura(Base):
    """Rework M-680 fix 1: `ciclo` por CLI no toca cursor ni
    `.sesiones/dream` (solo lectura). En v1 el `if` de `ciclo` caía al
    bloque de `preparar` y escribía el paquete + movía el cursor."""

    def _arbol(self, raiz):
        snap = {}
        for dirpath, _, nombres in os.walk(raiz):
            for n in nombres:
                p = os.path.join(dirpath, n)
                with open(p, "rb") as f:
                    snap[os.path.relpath(p, raiz)] = f.read()
        return snap

    def test_cli_ciclo_no_muta_sesiones(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T1",
                       "session": "s1", "id": "T1--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T1", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T1--PM-x--1",
                    mtime_iso="2026-11-18T12:00:00-03:00")
        ses = os.path.join(self.gestion, ".sesiones")
        antes = self._arbol(ses)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = dream.main(["dream.py", "ciclo", self.gestion])
        self.assertEqual(rc, 0)
        self.assertIn("T1 | 420 | 0 | 0 | 10080 | 10800 | 0",
                      buf.getvalue())
        self.assertEqual(self._arbol(ses), antes)


class ReworkEsperaNoNegativa(Base):
    """Rework M-680 fix 2: relanzamiento antes del fin del dev previo
    (solape o skew) espera 0 desde el fin real, nunca negativo."""

    def test_relanzamiento_antes_del_fin_espera_cero(self):
        # L1 09:00, S1 09:05+3600 (fin 10:05), L2 09:30 (antes del fin),
        # S2 09:35+300 (fin 09:40), recibo 11:00.
        # v1: espera = 09:30-10:05 = -3300.
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T5",
                       "session": "s1", "id": "T5--PM-x--1"},
                      {"ts": "2026-11-18T09:30:00-03:00", "ticket": "T5",
                       "session": "s2", "id": "T5--PM-x--2"}])
        self.metricas([_fila_dev("s1", "T5", "2026-11-18T09:05:00-03:00",
                                  3600),
                        _fila_dev("s2", "T5", "2026-11-18T09:35:00-03:00",
                                  300)])
        self.recibo("T5--PM-x--2",
                    mtime_iso="2026-11-18T11:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T5 |")][0]
        # merge = 11:00 - max(10:05, 09:40) = 3300.
        self.assertEqual(
            fila, "T5 | 3600 | 0 | 300 | 3300 | 7200 | 1")

    def test_ningun_tramo_negativo(self):
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T5",
                       "session": "s1", "id": "T5--PM-x--1"},
                      {"ts": "2026-11-18T09:30:00-03:00", "ticket": "T5",
                       "session": "s2", "id": "T5--PM-x--2"}])
        self.metricas([_fila_dev("s1", "T5", "2026-11-18T09:05:00-03:00",
                                  3600),
                        _fila_dev("s2", "T5", "2026-11-18T09:35:00-03:00",
                                  300)])
        self.recibo("T5--PM-x--2",
                    mtime_iso="2026-11-18T11:00:00-03:00")
        salida = dream.ciclo(self.gestion)
        for linea in salida.splitlines():
            if " | " not in linea:
                continue
            celdas = [c.strip() for c in linea.split("|")]
            if len(celdas) != 7 or celdas[0] == "ticket":
                continue
            for celda in celdas[1:]:
                if celda == "sin dato":
                    continue
                self.assertGreaterEqual(int(celda), 0, linea)


class ReworkMergeGitLog(Base):
    """Rework M-680 fix 3: el merge sale de la hora del merge en main
    (`git log` del commit verificado) si está disponible; si no, del
    mtime del recibo (que cambia con copia/retoque)."""

    def _repo_con_merge(self, cuando_iso):
        repo = os.path.join(self.tmp.name, "repo")
        env = dict(os.environ, GIT_AUTHOR_DATE=cuando_iso,
                   GIT_COMMITTER_DATE=cuando_iso)
        subprocess.run(["git", "init", "-q", repo], check=True)
        subprocess.run(["git", "-C", repo, "-c", "user.email=t@t.cl",
                        "-c", "user.name=t", "commit", "--allow-empty",
                        "-m", "Merge pull request #9 from t/rama"],
                       check=True, env=env, capture_output=True)
        sha = subprocess.run(
            ["git", "-C", repo, "rev-parse", "HEAD"], check=True,
            capture_output=True, text=True).stdout.strip()
        return repo, sha

    def test_merge_prefiere_git_log(self):
        # S1 09:05+420 (fin 09:12), merge real 12:00 en main,
        # recibo retocado con mtime 15:00.
        # v1 (solo mtime): merge = 15:00-09:12 = 20880, total 21600.
        repo, sha = self._repo_con_merge("2026-11-18T12:00:00-03:00")
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T6",
                       "session": "s1", "id": "T6--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T6", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T6--PM-x--1", mtime_iso="2026-11-18T15:00:00-03:00",
                    extras={"project": repo, "verified": sha})
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T6 |")][0]
        self.assertEqual(
            fila, "T6 | 420 | 0 | 0 | 10080 | 10800 | 0")

    def test_merge_cae_a_mtime_sin_git(self):
        # sha inexistente en un proyecto inexistente: mtime manda.
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T6",
                       "session": "s1", "id": "T6--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T6", "2026-11-18T09:05:00-03:00",
                                  420)])
        self.recibo("T6--PM-x--1", mtime_iso="2026-11-18T12:00:00-03:00",
                    extras={"project": "/tmp/inexistente",
                            "verified": "0" * 40})
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T6 |")][0]
        self.assertEqual(
            fila, "T6 | 420 | 0 | 0 | 10080 | 10800 | 0")


if __name__ == "__main__":
    unittest.main()
