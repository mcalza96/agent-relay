import platform
import shutil
import sys
import unittest


class TestCIDiagnostico(unittest.TestCase):
    """Diagnóstico de plataforma para la matriz de CI (EJEC-0A, T1).

    No afirma nada sobre el entorno: solo imprime la foto
    (intérprete, SO, arquitectura, disponibilidad de `fcntl` y
    herramientas externas) para clasificar fallos por sistema.
    Siempre pasa; el diagnóstico vive en el log de la corrida.
    """

    def test_diagnostico_plataforma(self):
        try:
            import fcntl  # noqa: F401
            fcntl_ok = True
        except ImportError:
            fcntl_ok = False
        print(
            "CI-diagnostico "
            f"python={sys.version.split()[0]} "
            f"sistema={platform.system()} "
            f"maquina={platform.machine()} "
            f"fcntl={fcntl_ok} "
            + " ".join(
                f"{h}={shutil.which(h) is not None}"
                for h in ("git", "gh", "node", "npm")
            )
        )


if __name__ == "__main__":
    unittest.main()
