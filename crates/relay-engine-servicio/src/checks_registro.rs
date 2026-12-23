//! Tree checks of `registrar-pr` (RUST-66 B, owner 2026-12-07: «frontera y
//! freno como checks»). The project declares them in `checks_registro`; the
//! binary runs them in a clean tree of the head, like the gate runs its
//! phases, but as a dev run: no slot is held and no gate priority is
//! exported, so a check that neither compiles nor tests never waits on a
//! held slot. A red one stops the registration with its own words.

use relay_gate::tree::{run, Disco, Setup};
use relay_git::arbol::Git;
use std::collections::BTreeMap;
use std::path::Path;

/// What the checks see besides the tree.
#[derive(Debug, Clone)]
pub struct Contexto<'a> {
    pub base: &'a str,
    pub head: &'a str,
    pub inbox: &'a Path,
    pub candados_ok: Option<&'a str>,
    /// Free-disk measurement and floor of the tree run: the queue passes
    /// [`Disco::Maquina`]; tests inject, so no test reads the host disk.
    pub disco: Disco,
    /// A green result the delivery already left for this same tree and
    /// configuration, when the caller found one: [`exigir`] reuses it
    /// instead of paying the tree run again. Any doubt (absent, red,
    /// another tree, another list, another base) runs the checks.
    pub previo: Option<PrevioVerde>,
}

/// A finished result of the declared checks, as the delivery left it:
/// over tree `arbol`, against work base `base`, running exactly
/// `checks`, green or red (`verde`). `huerfanos` is the orphan datum
/// the delivery preserved in its report (`Some(vec![])` when mcview
/// marked none); `None` means the report carries no such datum, and
/// [`exigir`] then runs the checks instead of reusing the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrevioVerde {
    pub arbol: String,
    pub base: String,
    pub checks: Vec<String>,
    pub verde: bool,
    pub huerfanos: Option<Vec<Huerfano>>,
}

/// Marker the optional orphan warning prints before mcview's JSON report.
/// A project declares that check in `checks_registro`; a green check is not
/// a rejection, so registration continues and this chokepoint prints the
/// section after the marker as a warning.
pub const AVISO_MARCA: &str = "[huerfanos-registro]";

/// One orphan mark of mcview's report: the symbol and the file defining it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Huerfano {
    pub nombre: String,
    pub archivo: String,
}

impl Huerfano {
    /// `crate::module` of the defining file, for the warning line:
    /// `crates/relay-gate/src/verdict.rs` -> `relay_gate::verdict`. A path
    /// outside a crate's `src/` is shown as it comes.
    #[must_use]
    pub fn modulo(&self) -> String {
        let partes: Vec<&str> = self.archivo.split('/').collect();
        let Some(pos) = partes.iter().position(|p| *p == "src") else {
            return self.archivo.clone();
        };
        if pos != 2 || partes[0] != "crates" {
            return self.archivo.clone();
        }
        let mut modulo = partes[1].replace('-', "_");
        let resto = &partes[pos + 1..];
        for (i, parte) in resto.iter().enumerate() {
            let ultima = i + 1 == resto.len();
            let nombre = if ultima {
                parte.strip_suffix(".rs").unwrap_or(parte)
            } else {
                parte
            };
            if ultima && matches!(nombre, "lib" | "main" | "mod") {
                continue;
            }
            modulo.push_str("::");
            modulo.push_str(nombre);
        }
        modulo
    }
}

/// Orphan marks in the warning section of a checks run's captured output:
/// the JSON mcview prints after [`AVISO_MARCA`]. `None` when the run
/// declares no warning check or its report is not readable JSON.
#[must_use]
pub fn huerfanos_de(salida: &str) -> Option<Vec<Huerfano>> {
    let (_, resto) = salida.rsplit_once(AVISO_MARCA)?;
    let informe: serde_json::Value = serde_json::from_str(resto.trim()).ok()?;
    let lista = informe.get("huerfanos_nuevos")?.as_array()?;
    Some(
        lista
            .iter()
            .filter_map(|m| {
                Some(Huerfano {
                    nombre: m.get("name")?.as_str()?.to_string(),
                    archivo: m.get("file")?.as_str()?.to_string(),
                })
            })
            .collect(),
    )
}

/// The warning lines for a known set of orphan marks: a header and one
/// line per mark with its module path. Empty when there are no marks.
/// Never a rejection: the caller prints these and registration continues.
#[must_use]
pub fn aviso_de(marcas: &[Huerfano]) -> Vec<String> {
    if marcas.is_empty() {
        return Vec::new();
    }
    let mut lineas = vec![format!(
        "{AVISO_MARCA} aviso: {} símbolo(s) de producto sin uso de producto en el head (no bloquea)",
        marcas.len()
    )];
    lineas.extend(
        marcas
            .iter()
            .map(|m| format!("  - {}::{} ({})", m.modulo(), m.nombre, m.archivo)),
    );
    lineas
}

/// The warning lines to print after a green checks run. Empty when the
/// project declares no warning check, the report is clean, or it has no
/// marks.
#[must_use]
pub fn aviso_de_huerfanos(salida: &str) -> Vec<String> {
    if !salida.contains(AVISO_MARCA) {
        return Vec::new();
    }
    let Some(marcas) = huerfanos_de(salida) else {
        return vec![format!(
            "{AVISO_MARCA} aviso: mcview no dejó un informe legible; revísalo a mano (no bloquea)"
        )];
    };
    aviso_de(&marcas)
}

/// Last non-empty lines of a red check: the rejection quotes the check.
fn cola(salida: &str, n: usize) -> String {
    let lineas: Vec<&str> = salida
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with("[fase-roja]"))
        .collect();
    lineas[lineas.len().saturating_sub(n)..].join(" · ")
}

/// The checks the head itself declares. They run in the head's tree, so
/// the head's list is the one that names its files: a PR that ports a
/// check (and deletes the module main's list calls) is judged by its own
/// port. `None` when the head declares no list: main's stands. A PR that
/// edits the list shows it in its diff, which the PO signs.
fn del_head(project: &Path, git: &dyn Git, head: &str) -> Option<Vec<String>> {
    let texto = git
        .correr(
            project,
            &["show", &format!("{head}:.agent-relay/proyecto.toml")],
        )
        .ok()?;
    let valor: toml::Value = toml::from_str(&texto).ok()?;
    let lista = valor
        .get("checks_registro")
        .or_else(|| valor.get("project").and_then(|t| t.get("checks_registro")))?;
    lista
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// The checks `head` itself declares (see [`del_head`]): the head's list
/// when it declares one, else the checkout's. The one resolver, so a
/// caller comparing a previous result against today's list never reads
/// the configuration a second way.
#[must_use]
pub fn declarados(project: &Path, git: &dyn Git, head: &str) -> Vec<String> {
    match del_head(project, git, head) {
        Some(checks) => checks,
        None => relay_config::proyecto::leer(project)
            .map(|cfg| cfg.checks_registro)
            .unwrap_or_default(),
    }
}

/// The one fail-open mcview diff check whose computation `entregar`
/// already runs over the delivered tree and leaves in the ticket report
/// (`mapa::diff_de_entrega`, in `--json` form so the orphan marks ride
/// along). Reuse recognizes this string and no other: a check that
/// merely mentions mcview, adds a command, or diffs another base is a
/// different check, and it runs here.
pub const CHECK_DIFF_CONOCIDO: &str =
    r#"printf "[huerfanos-registro]\n"; mcview --json --diff "$GATE_BASE" || true"#;

/// Whether every declared check is exactly [`CHECK_DIFF_CONOCIDO`]. A
/// blocking check is never reused from that report: it always runs here.
fn es_diff_reusable(checks: &[String]) -> bool {
    !checks.is_empty() && checks.iter().all(|c| c == CHECK_DIFF_CONOCIDO)
}

/// Whether `c.previo` proves these checks already ran green over this
/// same tree, work base and list. Every mismatch is a no.
fn previo_vigente(project: &Path, git: &dyn Git, c: &Contexto<'_>, checks: &[String]) -> bool {
    let Some(p) = &c.previo else {
        return false;
    };
    if !p.verde
        || p.arbol != c.head
        || p.checks != checks
        || !es_diff_reusable(checks)
        || p.huerfanos.is_none()
    {
        return false;
    }
    relay_git::base_de_trabajo(git, project, c.base, c.head).is_some_and(|b| b == p.base)
}

/// Runs the declared checks over `c.head`; `Ok(())` when none is declared
/// or all are green, `Err(motivo)` naming the red check otherwise. A
/// valid previous green result over the same tree, base and list stands
/// in for the run; anything else runs the checks as always.
pub fn exigir(project: &Path, git: &dyn Git, c: &Contexto<'_>) -> Result<(), String> {
    let checks = declarados(project, git, c.head);
    if checks.is_empty() {
        return Ok(());
    }
    if previo_vigente(project, git, c, &checks) {
        // The delivery preserved the orphan datum in its report: print
        // the same warning the run would have printed, from there.
        if let Some(marcas) = c.previo.as_ref().and_then(|p| p.huerfanos.as_ref()) {
            for linea in aviso_de(marcas) {
                eprintln!("{linea}");
            }
        }
        return Ok(());
    }
    let extra: BTreeMap<String, String> = [
        ("GATE_BASE", c.base),
        ("GATE_HEAD", c.head),
        ("RELAY_INBOX", &c.inbox.display().to_string()),
        ("RELAY_CANDADOS_OK", c.candados_ok.unwrap_or("")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let setup = Setup {
        project: project.to_path_buf(),
        gestion: relay_config::gestion_declarada(project),
        tool: project.to_path_buf(),
        tip: c.head.to_string(),
        phases: checks.clone(),
        extra,
        timeout_s: 600.0,
        disco: c.disco,
        ..Setup::default()
    };
    let corrida = run(&setup, git, false).map_err(|e| format!("checks: no corrió ({e})"))?;
    if corrida.run.code == 0 {
        // A declared warning check is green by construction; its section is
        // informative only, so registration continues and the marks go to
        // the terminal with their module path.
        for linea in aviso_de_huerfanos(&corrida.run.output) {
            eprintln!("{linea}");
        }
        return Ok(());
    }
    // Phases stop at the first red: the last timed one is the red check.
    let rojo = checks
        .get(corrida.run.timings.len().saturating_sub(1))
        .map_or("?", String::as_str);
    let nombre = rojo
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    Err(if corrida.run.timed_out {
        format!("check `{nombre}` sin veredicto: pasó el tope de 600 s")
    } else {
        format!("check `{nombre}` en rojo: {}", cola(&corrida.run.output, 6))
    })
}
