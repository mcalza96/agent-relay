# PR preview

Owner decision 2026-12-07 (PREVIEW-FUERA): agent-relay no longer starts, registers or stops
local previews. `worktree/preview.py` and `relay request preview` were deleted.

- `dev_worktree registrar-preview <inbox> --pedido <ID> | --linea <name> [--pr N] [--sin-preview]`
  records the only preview state left: «sin preview» (`preview: null`). A receipt that already
  holds a real preview from before keeps it; it is never overwritten.
- `aprobar --sin-preview` records the same empty preview for every request of the PR.
- `cerrar` still requires that record (or the tip already on main) before retiring a delivery.
- A spare `next dev` server is the PO's call: the guard (`tope-servidores`) asks for it with the
  pid and the reason.
