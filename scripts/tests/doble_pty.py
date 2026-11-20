#!/usr/bin/env python3
"""Doble del daemon `opencode-pty daemon` para test_zombis_pty: crea N hijos
zombis (fork + salida inmediata sin wait, igual que el daemon real) y
opcionalmente un hijo vivo (sleep), y duerme hasta recibir TERM.

Solo lo inician los tests, con pids propios: nunca toca el daemon real."""
import os
import sys
import time


def main(argv):
    n = int(argv[1]) if len(argv) > 1 else 3
    vivo_s = float(argv[2]) if len(argv) > 2 else 0
    for _ in range(n):
        pid = os.fork()
        if pid == 0:
            os._exit(0)
    if vivo_s > 0:
        pid = os.fork()
        if pid == 0:
            time.sleep(vivo_s)
            os._exit(0)
    while True:
        time.sleep(3600)


if __name__ == "__main__":
    main(sys.argv)
