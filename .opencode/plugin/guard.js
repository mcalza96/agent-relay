// Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import { fileURLToPath } from "node:url";
import { load } from "../lib/scrum.js";
const { createGuard } = await load("adapters/opencode/guard.js");
export default createGuard(fileURLToPath(new URL("../../", import.meta.url)));
