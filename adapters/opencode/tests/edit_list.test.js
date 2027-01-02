// A plugin may redefine `edit` to take a list of changes (`edits: [{ path }]`)
// and rewrite a single change into a list of one. Every rule that looks at the
// edited path must block the same file in both forms, wherever it is listed.
import { strict as assert } from "node:assert";
import { join } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import { scratch } from "../../lib/tests/guard_scratch.js";

async function beforeHook(skill, project) {
  const { crear } = await import(pathToFileURL(join(skill, "adapters", "opencode", "guard.js")).href);
  const hooks = {};
  await crear(project).setup({
    location: { directory: project },
    tool: { hook: async (name, fn) => { hooks[name] = fn; } },
  });
  return hooks["execute.before"];
}

const change = (path) => ({ path, oldString: "x", newString: "y" });
const edit = (input) => ({ tool: "edit", sessionID: "ses-old", input });
// The forms that reach the guard with `path` among the edited files.
const forms = (path, allowed) => ({
  "one change": change(path),
  "a list of one": { edits: [change(path)] },
  "last of a list": { edits: [change(allowed), change(path)] },
});

test("an edit list cannot reach a file that a single edit cannot", async (t) => {
  const { skill, gestion, repo, dev } = scratch();
  const fromDev = await beforeHook(skill, dev);
  const fromMain = await beforeHook(skill, repo);
  const cases = [
    ["escritura-principal", fromDev, join(repo, "a.rs"), join(dev, "a.rs")],
    ["status-solo-statuspy", fromDev, join(gestion, "epic-a", "STATUS.md"), join(dev, "a.rs")],
    ["sesion-relevada", fromMain, join(gestion, "notes.md"), join(repo, "a.rs")],
  ];
  for (const [rule, before, path, allowed] of cases) {
    for (const [form, input] of Object.entries(forms(path, allowed))) {
      await t.test(`${rule}: ${form}`, () => assert.rejects(before(edit(input)),
        (err) => err.message.startsWith(`bloqueado: ${rule}`)));
    }
    await t.test(`${rule}: a list of allowed files passes`, () =>
      before(edit({ edits: [change(allowed), change(allowed)] })));
  }
});

test("a malformed list never breaks the guard", async () => {
  const { skill, dev } = scratch();
  const before = await beforeHook(skill, dev);
  for (const edits of [[], [null], [{}], [{ path: 3 }], "a.rs"]) await before(edit({ edits }));
});
