//! `relay dev_worktree fusionar <root> --project P --pr N --head H [--base B]
//! [--fila G] [--ticket T] [--vista JSON] [--candados-ok M]`: the merge chain
//! of one PR, native. It refuses deleted assertions without a reason first.
//! Prints `{"fusion": F}` (exit 0); a red exits 1, a gate past its timeout 3,
//! a text conflict 4, anything else 2, reason on stderr. After the push it
//! polls GitHub until the PR reads MERGED; unconfirmed exits 2. Without
//! `--base` the start is the F of the queue row ahead, else main.

use crate::args::tomar;
use relay_engine::merge_cadena::{
    base_inicial, fusionar, puerta_completa, turno, Fin, Mundo, Paso, Puerta, PuertaMerge, Turno,
};
use relay_git::arbol::{Git, GitCli};
use relay_git::fusion::{traer_main, VistaPr};
use relay_git::github::{pulls, GhCli};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Real {
    project: PathBuf,
    gestion: PathBuf,
    tool: PathBuf,
    numero: u64,
    fila: Option<String>,
    ticket: Option<String>,
    tope: Duration,
    /// The `--candados-ok` motive, when the caller brought one.
    candados_ok: Option<String>,
}

impl Real {
    fn filas_merge(&self) -> Vec<Value> {
        let filas = relay_gate::cola_io::leer(&self.gestion).unwrap_or_default();
        let orden = relay_gate::cola::orden_por_defecto(&filas);
        let por_id = |id: &String| filas.iter().find(|f| &f.id == id && f.tipo == "merge");
        orden
            .iter()
            .filter_map(por_id)
            .filter_map(|f| serde_json::to_value(f).ok())
            .collect()
    }

    /// `turno_fila` without a base, waiting at most the gate timeout.
    fn base(&self) -> Result<String, String> {
        let inicio = Instant::now();
        let elegida = match self.fila.as_deref() {
            None => None,
            Some(id) => loop {
                if let Some(b) = base_inicial(&self.filas_merge(), id) {
                    break b;
                }
                if inicio.elapsed() >= self.tope {
                    break self.base_de_adelante(id);
                }
                std::thread::sleep(Duration::from_millis(10));
            },
        };
        let base = elegida
            .or_else(|| self.main())
            .ok_or("no se pudo traer main")?;
        self.publicar(json!({"base": base}));
        Ok(base)
    }

    fn base_de_adelante(&self, id: &str) -> Option<String> {
        let filas = self.filas_merge();
        let pos = filas.iter().position(|f| f["id"] == id).unwrap_or(0);
        let anterior = pos.checked_sub(1).map(|i| &filas[i])?;
        anterior["base"].as_str().map(str::to_string)
    }

    fn main(&self) -> Option<String> {
        traer_main(&GitCli, &self.project)
            .ok()
            .map(|s| s.as_str().to_string())
    }
}

impl Mundo for Real {
    fn puerta(&self, fusion: &str, base: &str, desde: Option<&str>) -> Puerta {
        let g = PuertaMerge {
            project: &self.project,
            gestion: &self.gestion,
            tool: &self.tool,
            numero: self.numero,
            ticket: self.ticket.clone(),
            candados_ok: self.candados_ok.clone(),
        };
        puerta_completa(&g, fusion, base, desde)
    }

    fn head_actual(&self) -> Option<String> {
        let repo = self.project.to_str()?;
        let id = pulls::identidad(&GhCli, repo, self.numero, false).ok()?;
        Some(id.head.as_str().to_string())
    }

    fn turno(&self, base: &str) -> Option<String> {
        let id = self.fila.as_deref()?;
        let inicio = Instant::now();
        loop {
            match turno(&self.filas_merge(), id, base) {
                Turno::Empujar => return None,
                Turno::Rearmar(b) => return b.or_else(|| self.main()),
                Turno::Esperar if inicio.elapsed() >= self.tope => {
                    return self.base_de_adelante(id).or_else(|| self.main());
                }
                Turno::Esperar => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    fn veto(&self) -> Option<String> {
        relay_engine::merge_veto::veto_merge(
            &self.gestion.join("inbox"),
            &self.gestion,
            self.numero,
            self.fila.as_deref(),
        )
    }

    fn publicar(&self, campos: Value) {
        let (Some(id), Value::Object(campos)) = (self.fila.as_deref(), campos) else {
            return;
        };
        let g = &self.gestion;
        let _ = relay_gate::cola_io::con_bloqueo(g, || {
            let mut filas = relay_gate::cola_io::leer(g)?;
            for f in filas.iter_mut().filter(|f| f.id == id) {
                f.resto.extend(campos.clone());
            }
            relay_gate::cola_io::escribir(g, &filas)
        });
    }
}

/// `args` start at `fusionar`.
pub fn run(args: &[String]) -> i32 {
    match ejecutar(args) {
        Ok(fin) => {
            let (d, code) = match fin {
                Fin::Empujado(f) => {
                    println!("{}", json!({"fusion": f}));
                    return 0;
                }
                Fin::Rojo(d) => (d, 1),
                Fin::Tope(d) => (d, 3),
                Fin::Conflicto(d) => (d, 4),
            };
            eprintln!("error: {d}");
            code
        }
        Err((code, e)) => {
            eprintln!("error: {e}");
            code
        }
    }
}

/// Whether `a` and `b` name the same commit (an abbreviated `--head`
/// resolves to the row's full sha, never the other way round silently).
fn mismo_head(project: &Path, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let resuelve = |x: &str| {
        GitCli
            .correr(
                project,
                &["rev-parse", "--verify", &format!("{x}^{{commit}}")],
            )
            .map(|s| s.trim().to_string())
    };
    matches!((resuelve(a), resuelve(b)), (Ok(x), Ok(y)) if x == y)
}

/// The typed walk of a manual merge over its judged head: `Firmada{head}`
/// (when uncovered) + `EncoladaMerge` before the push, `Mergeada` after
/// GitHub confirms it, so the recorded merge names the fused head — the
/// same walk `encolar_merge` records. Without an event store it is a no-op.
fn registrar_eventos(root: &Path, numero: u64, head: &str, mergeada: bool) -> Result<(), String> {
    let en = relay_engine::consumidor::ahora_iso();
    if mergeada {
        relay_engine::cohorte_eventos::registrar(
            root,
            numero,
            "fusionar",
            &en,
            |pedido, actor, en| relay_core::evento::Evento::Mergeada {
                pedido,
                actor,
                en,
                nota: None,
            },
        )?;
    } else {
        relay_engine::cohorte_eventos::registrar_firmada_y_encolada(
            root, numero, head, "fusionar", &en, None,
        )?;
    }
    Ok(())
}

fn ejecutar(args: &[String]) -> Result<Fin, (i32, String)> {
    let need = |n: &str| tomar(args, n).ok_or((2, format!("falta {n}")));
    let dos = |e: String| (2, e);
    let project = PathBuf::from(need("--project")?);
    let numero = need("--pr")?
        .parse::<u64>()
        .map_err(|e| dos(e.to_string()))?;
    let head = need("--head")?;
    let vista: VistaPr = tomar(args, "--vista")
        .map(|v| serde_json::from_str(&v).map_err(|e| dos(e.to_string())))
        .transpose()?
        .unwrap_or_default();
    let config = relay_config::proyecto::leer(&project).map_err(|e| dos(e.to_string()))?;
    let globs = (config.tests_glob.clone())
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    let motivo = tomar(args, "--candados-ok");
    match relay_gate::borrados::revisar(&GitCli, &project, &head, motivo.as_deref(), &globs) {
        Ok(relay_gate::borrados::Salida::Pasa(_)) => {}
        Ok(relay_gate::borrados::Salida::Rechazo(t)) | Err(t) => return Err((2, t)),
    }
    let gestion = relay_config::gestion_declarada(&project);
    let fila = tomar(args, "--fila");
    // The row's head is the head that was judged and queued: a manual
    // `--head` over another commit is not that merge, however it is signed.
    if let Some(id) = fila.as_deref() {
        let filas = relay_gate::cola_io::leer(&gestion).unwrap_or_default();
        if let Some(f) = filas
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.head.clone().or_else(|| f.sha.clone()))
            .filter(|h| !h.is_empty())
        {
            if !mismo_head(&project, &f, &head) {
                return Err((
                    2,
                    format!(
                        "--fila {id} tiene head {f} y --head pide {head}: \
                         no se fusiona un head distinto al de la fila"
                    ),
                ));
            }
        }
    }
    // Judge the head to be merged with the same `juzgar` as `mergear`, over
    // `--head` itself: a queue row already judged is no excuse for merging
    // an unsigned head by hand. The refusal is the exact recipe, exit 2.
    let root = gestion.join("inbox");
    relay_engine::firma_nativa::juzgar(&relay_engine::firma_nativa::Juicio {
        project: &project,
        root: &root,
        gestion: &gestion,
        pr: numero,
        sha: &head,
        ui: None,
        git: &GitCli,
    })
    .map_err(dos)?;
    registrar_eventos(&root, numero, &head, false).map_err(dos)?;
    let real = Real {
        tool: crate::raiz::raiz_repo().unwrap_or_else(|| project.clone()),
        project: project.clone(),
        gestion: gestion.clone(),
        numero,
        fila,
        ticket: tomar(args, "--ticket"),
        tope: Duration::from_secs_f64(config.topes.gate_tope_s.max(0.0)),
        candados_ok: motivo,
    };
    let base = match tomar(args, "--base") {
        Some(b) => b,
        None => real.base().map_err(dos)?,
    };
    let paso = Paso {
        project: &project,
        gestion: &gestion,
        numero,
        head: &head,
        vista: &vista,
    };
    let fin = fusionar(&GitCli, &paso, base, &real).map_err(dos)?;
    if let Fin::Empujado(_) = fin {
        relay_git::confirm_merged(&GhCli, &project, numero).map_err(dos)?;
        registrar_eventos(&root, numero, &head, true).map_err(dos)?;
    }
    Ok(fin)
}
