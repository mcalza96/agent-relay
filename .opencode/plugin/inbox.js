// Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import { fileURLToPath } from "node:url";
import { load } from "../lib/scrum.js";
const { crear } = await load("adapters/opencode/inbox.js");
export default crear(fileURLToPath(new URL("../../", import.meta.url)));
