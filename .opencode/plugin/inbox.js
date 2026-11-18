// Generado por scrum-kanban-agents/scripts/install.py. Lógica en la skill.
import { fileURLToPath } from "node:url";
import { load } from "../lib/scrum.js";
const { createInbox } = await load("adapters/opencode/inbox.js");
export default createInbox(fileURLToPath(new URL("../../", import.meta.url)));
