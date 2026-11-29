"""Split del fixture de dev_worktree: módulo gate. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from dw import gate as dw_gate  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeGateTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    @worktree_fixture.lento('git real: worktree de entrega, origin bare local y recibo en disco')
    def test_registrar_pr_no_encola_y_el_recibo_ya_trae_la_pr(self):
        # REGISTRO-SIN-SUITE: registrar-pr no corre suite ni agrega pedidos a la
        # cola del gate; al volver, el recibo ya trae la PR.
        e, sha = self.prefijo_entregado()
        gestion = str(self.root.parent)
        antes = list(gate_cola._leer(gestion))
        with patch.object(dw_gate, 'gate', side_effect=AssertionError('registrar-pr no corre suite')):
            resultado = self.register_pr(e, sha)
        self.assertEqual(list(gate_cola._leer(gestion)), antes)
        self.assertNotEqual(resultado.get('status'), 'gate-encolado')
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual((recibo['pr'], recibo['pr_head']), (1, sha))

    def test_registro_siempre_completo_aunque_diff_de_un_modulo(self):
        # SUITE-AL-MERGEAR (invierte GATE-DOS-NIVELES): el registro corre la
        # selección de la entrega sobre el head exacto; la completa en mergear.
        self._proyecto_descubrimiento()
        e, sha = self._entrega_solo_py()
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('registro: suite completa')) as completa, \
             patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(e, sha)
        completa.assert_not_called()
        self.assertEqual(vigente['pr_head'], sha)
        # REGISTRO-SIN-SUITE: tampoco hay corrida incremental en el registro.
        self.assertFalse((self.root.parent / '.sesiones' / 'gates.jsonl').exists() and any(
            f.get('sha') == sha and f.get('etapa') == 'incremental' for f in self._filas_gate()))

    def test_registro_completo_aunque_main_avance_con_ajeno(self):
        # Main avanzó con algo ajeno y la rama lo trajo: el registro corre la
        # selección sobre el head ya sincronizado; la completa queda en mergear.
        self._proyecto_descubrimiento()
        e, _ = self._entrega_solo_py()
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('merge', '-q', '--no-edit', 'origin/main', repo=e['directory'])
        head = self.git('rev-parse', 'HEAD', repo=e['directory'])
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('registro: suite completa')) as completa, \
             patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(e, head)
        completa.assert_not_called()
        self.assertEqual(vigente['pr_head'], head)
        # REGISTRO-SIN-SUITE: tampoco hay corrida incremental en el registro.
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        self.assertFalse(sesiones.exists() and any(
            f.get('sha') == head and f.get('etapa') == 'incremental' for f in self._filas_gate()))

    def test_seleccion_gate_solo_importadores_directos(self):
        # Paso 8: el cierre transitivo elegía 60 de 71 archivos. test_baz importa
        # prod_baz, que importa prod_foo: un cambio en prod_foo no lo corre.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'prod_baz.py').write_text('import prod_foo\n')
        (self.project / 'scripts' / 'tests' / 'test_baz.py').write_text(
            'import unittest\nimport prod_baz\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'transitivo')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        head = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 2\n')
        seleccion = dw_gate._seleccion_gate(str(self.project), None, head, 1)
        self.assertEqual(seleccion[0], 'incremental')
        self.assertEqual(seleccion[2], ['test_foo'])

    def test_seleccion_gate_incluye_el_bootstrap_de_la_suite(self):
        # Protocolo de tests: `unittest mod...` no carga scripts/tests/__init__.py (aislamiento
        # del candado, tope, guard de procesos) si ningún módulo elegido importa `tests`. El
        # test que lo importa corre siempre que el gate sea selectivo.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'tests' / 'test_00_boot.py').write_text('import tests\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'bootstrap')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        head = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 2\n')
        seleccion = dw_gate._seleccion_gate(str(self.project), None, head, 1)
        self.assertEqual(seleccion[0], 'incremental')
        self.assertEqual(seleccion[2], ['test_00_boot', 'test_foo'])

    def test_seleccion_gate_no_py_siempre_completa(self):
        # M-181 (bloqueante): los tests leen guard.js, shell_guard.js,
        # umbrales.json, SKILL.md y references/*.md, invisibles al grafo de
        # imports de .py. Base con fallo identificado + corrección solo en
        # guard.js → ENTREGA-PREVIA-SIMPLE: sin selección (nunca escala a la completa); el nombre del test queda por la deuda congelada.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'guard.js').write_text('export default 1;\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'guard rastreado')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch(); base = self.commit(e)
        head = self._corregir_en_rama(e, 'scripts/guard.js', 'export default 2;\n')
        fila = {"inicio": "2026-11-20T00:00:00-03:00", "proyecto": "app", "ticket": "T-1",
                "pr": 1, "sha": base, "espera_s": 0.0, "duracion_s": 300,
                "resultado": "rojo", "fallos": ["test_foo"], "carga_1m": 0.0}
        sesiones = self.root.parent / '.sesiones'
        sesiones.mkdir(parents=True, exist_ok=True)
        with open(sesiones / 'gates.jsonl', 'a', encoding='utf-8') as f:
            f.write(json.dumps(fila) + "\n")
        self.assertEqual(dw_gate._seleccion_gate(str(self.project), base, head, 1),
                         ("sin-seleccion", "sin módulos afectados identificables"))

    def test_registrar_pr_linea_atrasada_con_conflicto_rechaza_sin_gate(self):
        # Punto 7.1, candado 2: head atrasado con conflicto → rechazo rápido
        # con la lista de archivos, sin gate.
        e, base = self._linea_con_entrega('repost', 'T-1--PM-test--001', 'comun.txt', 'línea\n')
        self._mock_varios_prs({1: {'branch': 'pm/repost',
                                   'sha': lambda: self.git('rev-parse', 'pm/repost')}})
        # ROJO-EN-REGISTRO: el primer registro es preparación (el doble deja
        # pasar el rojo); el candado es el rechazo por conflicto sin gate.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.register_pr(e, base, branch='pm/repost', linea=True)
        (self.project / 'comun.txt').write_text('main dice otra cosa\n')
        self.git('add', 'comun.txt')
        self.git('commit', '-qm', 'main toca lo mismo')
        self.git('push', '-q', 'origin', 'main')
        head_viejo = self.git('rev-parse', 'pm/repost')
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('conflicto: 0 llamadas a gate')), \
             patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('conflicto: 0 llamadas a incremental')):
            with self.assertRaisesRegex(ValueError, r'con conflicto en \(comun\.txt\)'):
                self.register_pr(e, head_viejo, branch='pm/repost', linea=True)
        data = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(data['pr_head'], base)  # el rechazo no registra

    def test_registrar_pr_solapa_con_otro_abierto_rechaza_sin_gate(self):
        # Punto 7.2, candado 3: otro PR registrado y abierto toca los mismos
        # archivos → rechazo rápido «espera el merge de PR N (archivos: …)»,
        # sin gate (suite simulada: 0 llamadas).
        ea, head_a = self._linea_con_entrega('alfa', 'T-1--PM-test--001', 'comun.txt', 'alfa\n')
        eb, head_b = self._linea_con_entrega('beta', 'T-2--PM-test--002', 'comun.txt', 'beta\n')
        self._mock_varios_prs({1: {'branch': 'pm/alfa', 'sha': head_a},
                               2: {'branch': 'pm/beta', 'sha': head_b}})
        # ROJO-EN-REGISTRO: el primer registro es preparación (el doble deja
        # pasar el rojo); el candado es el rechazo por solape sin gate.
        # El rechazo por solape corre antes que el rojo: el segundo registro
        # no necesita el doble.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.assertEqual(self.register_pr(ea, head_a, pr=1, branch='pm/alfa', linea=True)['pr_head'],
                             head_a)
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('solape: 0 llamadas a gate')), \
             patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('solape: 0 llamadas a incremental')):
            with self.assertRaisesRegex(ValueError, r'espera el merge de PR 1 \(archivos: .*comun\.txt.*\)'):
                self.register_pr(eb, head_b, pr=2, branch='pm/beta', linea=True)

    def test_registrar_pr_sin_solapamiento_gatea_normal(self):
        # Punto 7.2, candado 4: sin archivos en común con otro PR abierto →
        # gate normal y registro.
        ea, head_a = self._linea_con_entrega('alfa', 'T-1--PM-test--001', 'comun.txt', 'alfa\n')
        eb, head_b = self._linea_con_entrega('beta', 'T-2--PM-test--002', 'otro.txt', 'beta\n')
        self._mock_varios_prs({1: {'branch': 'pm/alfa', 'sha': head_a},
                               2: {'branch': 'pm/beta', 'sha': head_b}})
        # ROJO-EN-REGISTRO: estos registros son preparación para el candado de
        # solape (cubierto el rojo en test_rojo_en_registro.py): el doble lo
        # deja pasar y el gate corre de verdad.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.register_pr(ea, head_a, pr=1, branch='pm/alfa', linea=True)
        with patch.object(dw_gate, 'gate', wraps=dw_gate.gate) as g, \
                patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(eb, head_b, pr=2, branch='pm/beta', linea=True)
        self.assertEqual(g.call_count, 0)  # REGISTRO-SIN-SUITE: el registro no corre gate
        self.assertEqual(vigente['pr_head'], head_b)

@salta_en_rapido
class GateDescartarTest(DevWorktreeFixture, unittest.TestCase):
    """Candados 2026-11-11: gate configurable por proyecto y descarte de no integradas."""

    def worktrees(self):
        return [line[9:] for line in self.git('worktree', 'list', '--porcelain').splitlines()
                if line.startswith('worktree ')]

    def con_gate(self, comando):
        with open(self.project/'.scrum.toml', 'a', encoding='utf-8') as f:
            f.write(f"gate = '{_junit_falso.comando()}; {comando}'\n")

    def test_gate_declarado_verde_cierra_sin_dejar_temporal(self):
        e = self.launch(); sha = self.commit(e)
        self.con_gate(f'test "$(git rev-parse HEAD)" = {sha}')
        self.deliver(e, sha); self.integrate(e)
        with patch.dict(os.environ, {'VERIFICAR_COMMIT_LOCK_DIR': str(self.base/'candado')}):
            result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(self.worktrees(), [str(self.project)])
        self.assertFalse((self.base/'candado').exists())
        self.assertFalse((self.base/'gate.log').exists())

    def test_gate_declarado_rojo_ya_no_bloquea_el_cierre(self):
        # M-154: cerrar no corre suites; el gate declarado (aunque esté rojo)
        # ya corrió en registrar-pr y no se re-corre al cerrar.
        e, sha = self.prefijo_registrado(); self.integrate(e)
        self.con_gate('exit 3')
        with patch.dict(os.environ, {'VERIFICAR_COMMIT_LOCK_DIR': str(self.base/'candado')}):
            result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        self.assertFalse((self.base/'candado').exists())

    def test_cerrar_no_exige_gate_ni_script(self):
        # M-154: cerrar no corre suites; cierra aunque el gate ya no exista.
        e, sha = self.prefijo_registrado(); self.integrate(e)
        (self.project/'scripts/verificar-commit.sh').unlink()
        result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertFalse(Path(e['directory']).exists())

    def test_descartar_retira_y_marca_recibo_idempotente(self):
        e, sha = self.prefijo_registrado()
        result = dw_cierre.descartar(str(self.root), e['id'], 'reemplazada por D-2', str(self.database))
        self.assertEqual(result['status'], 'descartado')
        self.assertEqual(result['motivo'], 'reemplazada por D-2')
        self.assertTrue(result['fecha'])
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        guardado = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(guardado['status'], 'descartado')
        segundo = dw_cierre.descartar(str(self.root), e['id'], 'otro motivo', str(self.database))
        self.assertEqual(segundo, guardado)
        self.assertEqual(segundo['motivo'], 'reemplazada por D-2')

    def test_descartar_exige_motivo(self):
        e, sha = self.prefijo_registrado()
        with self.assertRaisesRegex(ValueError, 'motivo'):
            dw_cierre.descartar(str(self.root), e['id'], '   ', str(self.database))
        self.assertTrue(Path(e['directory']).exists())

    def test_descartar_integrada_pide_cerrar(self):
        e, sha = self.prefijo_registrado(); self.integrate(e)
        with self.assertRaisesRegex(ValueError, 'usa cerrar'):
            dw_cierre.descartar(str(self.root), e['id'], 'ya entró', str(self.database))
        self.assertTrue(Path(e['directory']).exists())

    def test_descartar_retira_entrega_superada_aunque_su_commit_este_en_main(self):
        e, sha = self.prefijo_registrado(); self.integrate(e)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        path.write_text(json.dumps(dict(json.loads(path.read_text()), status='superseded', superseded_by='T-1--PM-test--002')))
        with self.assertRaisesRegex(ValueError, 'superada por T-1--PM-test--002.*descartar'):
            self.close(e)
        result = dw_cierre.descartar(str(self.root), e['id'], 'superada por el reintento', str(self.database))
        self.assertEqual((result['status'], result['superseded_by']), ('descartado', 'T-1--PM-test--002'))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))

    def test_descartar_apaga_preview_registrado(self):
        e, sha = self.prefijo_registrado()
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = {'pid': 999999, 'started': 'x', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path.write_text(json.dumps(data))
        with patch('preview_process.stop') as stop:
            result = dw_cierre.descartar(str(self.root), e['id'], 'no va', str(self.database))
            stop.assert_called_once_with(data['preview'])
        self.assertEqual(result['status'], 'descartado')
        self.assertFalse(Path(e['directory']).exists())
