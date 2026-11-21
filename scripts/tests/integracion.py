"""Marca de integración (QTEST-6, decisión del dueño M-747).

Un test de integración usa git, node o CLI reales (repos temporales,
worktrees, gates, binarios del harness): es lo que hace lento el gate y lo
que el gate rápido (GATE-RAPIDO) excluye; mergear corre siempre la suite
completa, así que nada deja de probarse.

Mecanismo (lo aprueba el dueño): decorador `@salta_en_rapido` sobre cada
clase de integración (a método solo donde la clase mezcla puro e
integración). Con `SCRUM_GATE_RAPIDO=1` esas clases se reportan como
omitidas; sin la variable la suite corre igual que siempre (mismo Nº de
tests y aserciones). Criterio verificable: /tmp/spawn_count.py cuenta
`subprocess.Popen` por test (los mocks no cuentan porque reemplazan el
atributo): toda clase marcada genera subprocesos reales. `test_merge_etapas`
queda fuera porque ese archivo es territorio del R2 en curso.
"""
import os
import unittest

RAPIDO = os.environ.get("SCRUM_GATE_RAPIDO") == "1"

_saltar = unittest.skipIf(RAPIDO, "gate rápido: test de integración (usa git, node o CLI reales)")


def integracion(obj):
    """Marca una clase o método como integración (protocolo de tests, dueño 2026-11-20).

    Solo lo marcado puede lanzar procesos reales: el guard de `__init__.py` hace
    fallar a un test unitario que lo intente. Con `SCRUM_GATE_RAPIDO=1` se omite.
    """
    obj._integracion = True
    return _saltar(obj)


salta_en_rapido = integracion  # nombre histórico: misma marca
