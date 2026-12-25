//! The launch's real effects (RUST-91A-LANZADOR L3): the `Mundo` the
//! launcher runs with outside tests. Each method is one of
//! `launch._launch_entry`'s side effects, delegated to the module that
//! already ports it.

use crate::lanzador::comprobar::{skill, Reales};
use relay_core::evento::CausaCaida;
use relay_core::json::texto;
use relay_engine_base::consumidor::ahora_iso;
use relay_engine_base::lanzador::lanzar::{FallaCli, Mundo};
use relay_engine_base::lanzador::prompt::{armar, Contexto};
use relay_engine_base::lanzador::tick::qdir;
use relay_git::arbol::Git;
use relay_harness::arrancar::{arrancar_en, LIMITE_CLI};
use relay_harness::fabrica::Tienda;
use relay_harness::lanzar_opencode::{Arranque, Lanzar};
use relay_harness::superficie::Superficie;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Minutes a harness stays paused after a quota refusal (`cuota_reanudar`).
pub const CUOTA_REANUDAR_MIN: u64 = 60;

/// The `relay` command a dev or PM types: the installed skill's native
/// `bin/relay`.
#[must_use]
pub fn relay_para() -> String {
    relay_gate::runner::citar(&relay_core::fs::ruta_programa_instalado(&skill()).to_string_lossy())
}

/// Declared dev environment with the thread caps filled in: the caps of
/// this machine at the declared `[dev_limits]` (or the computed default)
/// under the project's `[entorno_dev]` (declared keys win per variable).
/// This is the `declarado` map for `relay_engine_base::lanzador::entorno_dev`, which then applies
/// the harness allowlist (launcher values win per key, credentials and
/// foreign model keys never pass). The gate never goes through here, so its
/// config and priority stay as they are.
#[must_use]
pub fn dev_child_env(project: &Path) -> BTreeMap<String, String> {
    relay_config::proyecto::dev_launch_env_en(
        project,
        relay_core::dev_limits::machine_cores(),
        crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev),
    )
}

/// ENTREGAR-UNA-PASADA: the report exists from the launch, written from
/// the shared template when the ticket has none yet. The delivered SHA
/// and the diff do not exist yet, so the launcher creates the pending
/// template (`corto: None`): it cites no SHA and no generated evidence,
/// and `entregar` completes both in place. Creation failure never blocks
/// the launch, `entregar` recreates the template as fallback.
fn crear_reporte_inicial(entry: &Value) {
    let gestion = texto(entry, "gestion");
    let ticket = texto(entry, "ticket");
    if gestion.is_empty() || ticket.is_empty() {
        return;
    }
    let _ = crate::delivery_check::crear_reporte_si_falta(Path::new(gestion), ticket, None, &[]);
}

pub(crate) fn cita(partes: &[&str]) -> String {
    partes
        .iter()
        .map(|p| relay_gate::runner::citar(p))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The real world of one launch.
pub struct Real<'a, G: Git> {
    pub root: &'a Path,
    /// `relay` binary for notices and the dev watcher.
    pub relay: Option<&'a Path>,
    pub git: &'a G,
    pub adapter: &'a dyn Lanzar,
    pub harness: &'a str,
    /// CLI of the harness, as `relay_harness::fabrica::binario_de` resolves it.
    pub binario: &'a str,
    pub modelo: Option<&'a str>,
    pub tienda: Option<Tienda>,
    pub corriendo: &'a dyn Fn(&Value) -> Option<bool>,
    /// The dev process `arrancar` started, recorded by `registrar`.
    pub dev: Option<u32>,
    /// Surface the dev role runs on (`[roles.dev].superficie`), if any.
    pub superficie: Option<&'a dyn Superficie>,
    /// The surface tab `arrancar` opened, recorded by `registrar` in the
    /// receipt so the stop closes it.
    pub hospedado: Option<Value>,
}

impl<G: Git> Real<'_, G> {
    fn ruta(entry: &Value) -> PathBuf {
        PathBuf::from(texto(entry, "_path"))
    }

    /// Returns a failed launch to the queue for the normal relaunch. With
    /// `cuenta` the attempt counter grows and, past the bound, the claim is
    /// held `uncertain` with one notice (a broken CLI never spins); a
    /// service failure keeps the counter (it is not the dev's fault) and
    /// always requeues: its wait deadline paces the next try.
    fn devolver(&mut self, entry: &mut Value, detalle: &str, cuenta: bool) {
        let intentos = entry.get("intentos").and_then(Value::as_u64).unwrap_or(0);
        let retener =
            cuenta && intentos >= relay_engine_base::lanzador::reconciliar::REINTENTOS_INICIO;
        if let Some(m) = entry.as_object_mut() {
            for k in ["launcher_pid", "fase", "cli_desde"] {
                m.remove(k);
            }
            if retener {
                m.insert("status".into(), json!("uncertain"));
                m.insert("error".into(), json!(detalle));
            } else {
                if cuenta {
                    m.insert("intentos".into(), json!(intentos + 1));
                }
                m.insert("status".into(), json!("pending"));
                m.insert("error".into(), Value::Null);
            }
        }
        // `entry` no longer carries the claim keys, and `reserva::escribir`
        // removes whatever the stored row still has that the document does
        // not name; the `mover` write below then merges over the row this
        // write just cleaned (the trait's `mover` takes no removals).
        let _ = self.escribir(entry);
        if retener {
            self.avisar(
                entry,
                &format!(
                    "el lanzamiento falló {intentos} veces sin sesión ({detalle}); \
                     reserva retenida, requiere reconciliación"
                ),
            );
            return;
        }
        let _ = self.mover(entry, ".json");
    }

    /// Spawns `relay lanzar vigia` detached from the launcher; a reaper
    /// thread waits for it so it never lingers as a zombie.
    fn vigilar(&self, entry: &Value, sid: &str, pid: u32, salida: &Path) {
        let Some(relay) = self.relay else { return };
        let mut mando = Command::new(relay);
        mando
            .args(["lanzar", "vigia"])
            .arg(self.root)
            .args([
                "--sid",
                sid,
                "--pid",
                &pid.to_string(),
                "--harness",
                self.harness,
            ])
            .args([
                "--ticket",
                texto(entry, "ticket"),
                "--pedido",
                texto(entry, "id"),
                "--pm",
                texto(entry, "pm"),
            ])
            .arg("--salida")
            .arg(salida)
            .arg("--dir")
            .arg(texto(entry, "directory"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        relay_core::proceso::detach(&mut mando);
        let _ = relay_core::proceso::soltar(&mut mando);
    }
}

impl<G: Git> Mundo for Real<'_, G> {
    fn preparar(&mut self, entry: &Value) -> Result<Value, String> {
        // REVISORES-AL-REGISTRAR: a reviewer runs in the request's own
        // worktree at the registered head, already prepared by its dev. No
        // worktree is created or re-pointed here.
        if crate::revisores::es_entrada(entry) {
            return Ok(Value::Null);
        }
        let mut pedido = entry.clone();
        let extra = relay_engine_base::lanzador::rama_pr::reusar(self.root, entry);
        if let (Some(p), Some(e)) = (
            pedido.as_object_mut(),
            extra.as_ref().and_then(Value::as_object),
        ) {
            p.extend(e.clone());
        }
        let c = Reales {
            root: self.root,
            git: self.git,
        };
        let mut marca = crate::lanzador::preparar::preparar(
            self.git,
            &c,
            self.root,
            Path::new(texto(entry, "project")),
            &pedido,
        )
        .map_err(|e| {
            // A fetch the network did not answer keeps its mark in the
            // error text: `reintentar_preparacion` reads it back there.
            if relay_engine_base::lanzador::reintento::es_fallo_fetch(&e) {
                format!("fetch: {e}")
            } else {
                e
            }
        })?;
        if let (Some(m), Some(e)) = (
            marca.as_object_mut(),
            extra.as_ref().and_then(Value::as_object),
        ) {
            for (k, v) in e {
                m.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        // The fetch landed: a later fetch failure is a new episode, so
        // its automatic-retry count starts over (the caller merges this
        // marker back into the entry).
        if let Some(m) = marca.as_object_mut() {
            m.insert("fetch_intentos".into(), json!(0));
        }
        Ok(marca)
    }

    fn reintentar_preparacion(&mut self, entry: &mut Value, error: &str) -> bool {
        if !relay_engine_base::lanzador::reintento::es_fallo_fetch(error) {
            return false;
        }
        // Counted, never free: each fetch failure spends one automatic
        // retry of this request (`fetch_intentos`, separate from the CLI
        // counter, which a network fact must not burn). Past the tope
        // this returns `false` and the caller takes the blocked path
        // with its notice, so a permanent fetch error escalates instead
        // of requeueing in silence forever.
        if !relay_engine_base::lanzador::reintento::registrar_fallo_fetch(entry) {
            return false;
        }
        // The fetch did not land (network down): wait behind the growing
        // deadline and put the request back in the queue, keeping the
        // attempt. Nobody is told yet: a transient network fact is not a
        // request defect, and the deadline fires the launcher again.
        relay_engine_base::lanzador::reintento::registrar(
            self.root,
            relay_engine_base::lanzador::reintento::FETCH_FALLIDO,
            relay_core::entorno::epoch_now(),
        );
        self.devolver(entry, error, false);
        true
    }

    fn escribir(&mut self, entry: &Value) -> Result<(), String> {
        let _candado = relay_request::candado::candado_lanzar(self.root)?;
        crate::lanzador::reserva::escribir(self.root, &Self::ruta(entry), entry, &ahora_iso())
            .map(|_| ())
    }

    fn arrancar(&mut self, entry: &Value, prompt: &str) -> Result<String, FallaCli> {
        let buzon = if crate::revisores::es_entrada(entry) {
            format!("{}-{}", crate::revisores::ROL, texto(entry, "ticket"))
        } else {
            format!("dev-{}", texto(entry, "ticket"))
        };
        let proyecto = Path::new(texto(entry, "project"));
        let config = relay_config::leer(proyecto).ok();
        // MAPA-COMO-HERRAMIENTA: the declared map tools travel as names, from
        // `[mapa] herramientas`; the adapter decides how its harness
        // registers them (MCP servers) and no tool is named here.
        let herramientas = config
            .as_ref()
            .and_then(|c| c.mapa.as_ref())
            .map(|m| m.herramientas.as_slice())
            .unwrap_or_default();
        let a = Arranque {
            binario: self.binario,
            titulo: texto(entry, "title"),
            buzon: &buzon,
            modelo: self.modelo,
            directorio: entry.get("directory").and_then(Value::as_str),
            herramientas,
        };
        let cmd = self.adapter.comando(&a).map_err(FallaCli::Otra)?;
        let salida = relay_core::logs_dev::ruta_out(&qdir(self.root), texto(entry, "id"));
        // TARGET-COMPARTIDO + DEV-SIN-CREDENCIALES + DEV-RECURSOS-ACOTADOS:
        // the thread caps plus the project's `[entorno_dev]` reach the dev
        // child through the explicit allowlist of the harness's
        // `adapter.toml`; launcher credentials never do (known limit:
        // `~/.ssh` stays visible, no real sandbox).
        let mut entorno = relay_engine_base::lanzador::entorno_dev::entorno_dev_para(
            self.harness,
            self.relay,
            dev_child_env(proyecto),
        );
        if let Some(config) = config.as_ref() {
            let (recursos, avisos) = relay_config::proyecto::cache_env(config);
            for aviso in avisos {
                eprintln!("[aviso] {aviso}");
            }
            relay_engine_base::lanzador::entorno_dev::con_recursos(&mut entorno, recursos);
            let worktree = Path::new(texto(entry, "directory"));
            if let Some(tmp) = crate::recursos::dev_tmpdir(config, worktree) {
                relay_engine_base::lanzador::entorno_dev::con_recursos(
                    &mut entorno,
                    BTreeMap::from([("TMPDIR".to_string(), tmp.to_string_lossy().into_owned())]),
                );
            }
        }
        let adapter = self.adapter;
        let conocida = adapter.sesion_del_comando(&cmd);
        // IDENTIDAD-AGENTE: el token viaja en el entorno del agente; el id
        // del proveedor es un atributo que cambia con `/clear` o relanzamiento.
        relay_engine_base::lanzador::entorno_dev::con_agente(
            &mut entorno,
            entry.get("agente").and_then(Value::as_str),
        );
        let titulo = format!("dev {} [{}]", texto(entry, "ticket"), texto(entry, "id"));
        match arrancar_en(
            self.superficie,
            &titulo,
            &cmd,
            prompt,
            Path::new(texto(entry, "directory")),
            &salida,
            &entorno,
            &|l| adapter.sesion_de_linea(l),
            conocida.as_deref(),
            LIMITE_CLI,
        ) {
            Ok(arrancado) => {
                self.dev = Some(arrancado.pid);
                self.hospedado = arrancado.superficie;
                self.vigilar(entry, &arrancado.sid, arrancado.pid, &salida);
                Ok(arrancado.sid)
            }
            Err(f) if adapter.cuota_agotada(&f.salida) => {
                let ahora = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                Err(FallaCli::Cuota {
                    harness: self.harness.to_string(),
                    reanudar: Some(relay_gate::delivery::iso_utc(
                        ahora + CUOTA_REANUDAR_MIN * 60,
                    )),
                })
            }
            Err(f) => Err(FallaCli::SinSesion {
                causa: adapter.causa(&f),
                detalle: if f.salida.is_empty() {
                    format!("el CLI terminó sin sessionID (código {:?})", f.codigo)
                } else {
                    f.salida
                },
                sesion: f.sesion,
            }),
        }
    }

    fn sin_sesion(
        &mut self,
        entry: &mut Value,
        causa: CausaCaida,
        detalle: &str,
        sesion: Option<&str>,
    ) {
        let id = texto(entry, "id").to_string();
        let ahora = relay_core::entorno::epoch_now();
        // Service down is not the dev's failure: wait for it, tell the owner
        // once per episode and keep the attempt, never relaunch blindly.
        if causa.es_servicio() {
            relay_engine_base::lanzador::reintento::registrar(
                self.root,
                relay_engine_base::lanzador::reintento::SERVICIO_CAIDO,
                ahora,
            );
            if relay_engine_base::lanzador::reintento::avisar_servicio(self.root) {
                self.avisar(
                    entry,
                    &format!(
                        "el servicio del harness no responde: {detalle}. \
                         Reintento con espera; no se relanza a ciegas."
                    ),
                );
            }
            self.devolver(entry, detalle, false);
            return;
        }
        if let Some(sid) = sesion.filter(|s| !s.is_empty()) {
            // The session opened and died before its first message: record
            // it (Lanzado + Arrancado) and land the attempt `Caido` with the
            // adapter's cause as data, right away, never after a blind wait.
            if self.registrar(entry, sid).is_ok() {
                let mut datos = serde_json::Map::new();
                datos.insert("motivo".into(), json!(detalle));
                datos.insert("causa".into(), json!(causa.as_str()));
                let caido = relay_request::recibo_escritor::actualizar(
                    self.root,
                    &id,
                    &relay_request::recibo_escritor::Cambio {
                        a: Some("sin_entrega".into()),
                        datos,
                        ..relay_request::recibo_escritor::Cambio::default()
                    },
                    "lanzador",
                )
                .is_ok();
                // The session is recorded either way: never requeue it. If
                // the projection did not land, the stuck sweep takes the
                // receipt with its own notice.
                self.avisar(
                    entry,
                    &format!(
                        "el dev abrió la sesión {sid} y murió sin el primer mensaje{}{detalle}",
                        if caido {
                            ""
                        } else {
                            " (no se pudo marcar Caido; el barrido lo tomará): "
                        }
                    ),
                );
                return;
            }
        }
        // A dev failure without a usable session: back to the queue for the
        // normal relaunch (bounded, so a broken CLI never spins).
        self.devolver(entry, detalle, true);
    }

    fn sesion_recuperada(&mut self, entry: &Value) -> Option<String> {
        self.tienda
            .as_ref()?
            .sesion_por_titulo(texto(entry, "title"))
            .ok()
            .flatten()
    }

    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String> {
        // A reviewer is not a pedido: its claim keeps the session, no
        // receipt moves (the lens facts live in `Revisado` events
        // once the verdict arrives).
        if crate::revisores::es_entrada(entry) {
            return crate::revisores::registrar_lanzamiento(
                self.root,
                entry,
                sid,
                self.harness,
                self.dev,
                &ahora_iso(),
            );
        }
        let mut entry = entry.clone();
        if let (Some(m), Some(h)) = (entry.as_object_mut(), self.hospedado.clone()) {
            m.insert("superficie".into(), h);
        }
        let hecho = crate::lanzador::registrar::registrar(
            self.root,
            &entry,
            sid,
            self.harness,
            self.dev,
            &ahora_iso(),
        );
        if hecho.is_ok() {
            // A session really started: the service-down episode is over, so
            // the next one notifies again; a fetch went through too, so its
            // wait is over as well.
            relay_engine_base::lanzador::reintento::limpiar_servicio(self.root);
            relay_engine_base::lanzador::reintento::limpiar_fetch(self.root);
        }
        hecho
    }

    fn registrada(&mut self, id: &str) -> Option<String> {
        relay_log::launches_at(self.root)
            .into_iter()
            .find(|e| texto(e, "id") == id)
            .and_then(|e| e.get("session")?.as_str().map(str::to_string))
    }

    fn mover(&mut self, entry: &mut Value, sufijo: &str) -> Result<(), String> {
        let origen = Self::ruta(entry);
        let base = origen.to_string_lossy();
        let raiz = base.trim_end_matches(".claim").trim_end_matches(".json");
        let destino = if sufijo == ".json" {
            format!("{raiz}.json")
        } else {
            format!("{raiz}.json{sufijo}")
        };
        // The move is a transition, not a rename: the single writer lands
        // the destination row + file (the row suffix moves with it), then
        // the claim compat file is retired. A table-served entry may have
        // no origin file at all.
        let destino_ruta = PathBuf::from(&destino);
        crate::lanzador::reserva::escribir(self.root, &destino_ruta, entry, &ahora_iso())?;
        if origen != destino_ruta {
            let _ = std::fs::remove_file(&origen);
        }
        if let Some(m) = entry.as_object_mut() {
            m.insert("_path".into(), json!(destino));
        }
        Ok(())
    }

    fn pausar_harness(&mut self, harness: &str, reanudar: Option<&str>) {
        let _ = crate::lanzador::pausa::atender(
            self.root,
            self.relay,
            harness,
            reanudar.unwrap_or(""),
            self.corriendo,
        );
    }

    fn avisar(&mut self, entry: &Value, msg: &str) {
        crate::lanzador::aviso::avisar(self.root, self.relay, entry, msg);
    }

    fn omitir_tick(&mut self, motivo: &str) {
        println!(
            "{}",
            relay_engine_base::lanzador::tick::omitido(self.root, motivo)
        );
    }

    fn prompt(&mut self, entry: &Value) -> String {
        // The reviewer prompt is the rendered template, self-contained: no
        // dev delivery block, no path rewrite of a ticket text.
        if crate::revisores::es_entrada(entry) {
            return texto(entry, "_prompt_text").to_string();
        }
        crear_reporte_inicial(entry);
        let (root, project, id, ticket, pm) = (
            self.root.to_string_lossy().to_string(),
            texto(entry, "project"),
            texto(entry, "id"),
            texto(entry, "ticket"),
            texto(entry, "pm"),
        );
        let relay = relay_para();
        let helper = format!("{relay} dev_worktree");
        let cerrar = format!(
            "{relay} dev_worktree {}",
            cita(&[
                "cerrar",
                &relay_core::fs::canonical(self.root)
                    .unwrap_or_else(|_| self.root.to_path_buf())
                    .to_string_lossy(),
                "--pedido",
                id,
                "--sin-merge",
                "--reporte",
                "<ruta-del-reporte>"
            ])
        );
        let solo =
            relay_engine_base::proyeccion::status::lane(Path::new(texto(entry, "gestion")), ticket)
                .as_deref()
                == Some(relay_engine_base::proyeccion::status::SOLO_LECTURA);
        // MAPA-AREA-EN-ENCARGO + MAPA-LEE-EL-TICKET: el encargo trae el
        // mapa del área que cita el ticket (orient por objetivo citado,
        // fail-open con motivo), calculado sobre el contenido del
        // ticket leído por su único lector; sin ticket legible, sobre
        // el encargo, como hasta hoy.
        let texto_ticket = {
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::delivery_check::texto_del_ticket(Path::new(gestion), ticket)
                    .filter(|t| !t.trim().is_empty())
            }
        };
        let fuente_area = texto_ticket
            .as_deref()
            .unwrap_or_else(|| texto(entry, "_prompt_text"));
        let (area, medicion_area) =
            relay_engine_base::lanzador::mapa::generar_area(fuente_area, texto(entry, "directory"));
        relay_engine_base::lanzador::mapa::registrar_area(self.root, &medicion_area);
        // LANZAR-TRAE-DEVOLUCION: todo lanzamiento del ticket trae las
        // devoluciones vigentes (también sin `--retry`): la devolución
        // pertenece al ticket, no a la forma de lanzarlo. Lo ya integrado no
        // vuelve a aparecer (`previas` filtra por el corte de `Mergeada`).
        let propias = relay_engine_base::lanzador::devolucion::previas(self.root, ticket, Some(id));
        let vistas: Vec<relay_engine_base::lanzador::prompt::Devolucion<'_>> = propias
            .iter()
            .map(|d| relay_engine_base::lanzador::prompt::Devolucion {
                pedido: &d.pedido,
                por: &d.por,
                causa: &d.causa,
                fecha: &d.fecha,
                motivo: &d.motivo,
                sha: &d.sha,
            })
            .collect();
        // The ticket's points travel with the prompt, already extracted:
        // the dev fills one `## Criterios` row per point (`delivery_check`
        // refuses a missing row naming the point).
        let puntos = {
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::delivery_check::puntos_para_prompt(Path::new(gestion), ticket)
            }
        };
        // DICE-RESULTADO: the epic results this ticket contributes to
        // (`**Aporta a:**`), read now from the epic's `## Resultados`:
        // every launch path reaching `armar` (manual, automatic and a
        // relaunched rework prompt) carries them; a missing id is named
        // «no encontrado», never a refusal.
        let resultados = {
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::launch_check::resultados_para_prompt(Path::new(gestion), ticket)
            }
        };
        // `crear_reporte_inicial` above already ran: when the report
        // exists, its path (from `report_of`, the single path owner,
        // never a second builder) travels with the prompt so the dev
        // completes it in place. A launch carrying returns is a
        // rework: the report there is already filled. No file (the
        // creation failed) keeps the write-from-scratch wording.
        let reporte = {
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::delivery_check::report_of(Path::new(gestion), ticket)
                    .filter(|p| p.is_file())
                    .map(|p| p.to_string_lossy().to_string())
            }
        };
        // The approved mockup the ticket declares travels with the dev
        // prompt by its route: `maqueta_aprobada` is the same verdict
        // `check_launch` gates on, never a second reader.
        let maqueta = {
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::launch_check::maqueta_aprobada(Path::new(gestion), ticket)
            }
        };
        let extracto = crate::lanzador::extracto::del_lanzamiento(
            (!project.is_empty()).then(|| Path::new(project)),
            &skill(),
        );
        let crudo = crate::lanzador::extracto::con_extracto(
            texto(entry, "_prompt_text"),
            extracto.as_deref(),
        );
        // ENCARGO-PIDE-MAPAS: the project's `[entrega.mapas]` travels to
        // the common block, so the encargo itself asks for the map
        // queries (orient before editing, diff review at the end).
        let config = relay_config::leer(Path::new(project)).ok();
        let mapas = config
            .as_ref()
            .and_then(|c| c.entrega.as_ref())
            .and_then(|e| e.mapas.as_ref());
        // DUDAS-ANTES-DE-ENTREGAR: `[entrega] dudas` travels with the
        // same config read; absent reads as `0` (nothing asked).
        let dudas = config
            .as_ref()
            .and_then(|c| c.entrega.as_ref())
            .map_or(0, relay_config::proyecto::EntregaCfg::dudas_efectivas);
        let choque: Vec<String> = entry
            .get(crate::lanzador::preparar::CHOQUE_MAIN)
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut texto = armar(
            &crudo,
            &Contexto {
                id,
                ticket,
                pm,
                root: &root,
                project,
                gestion: texto(entry, "gestion"),
                directorio: texto(entry, "directory"),
                rama: texto(entry, "branch"),
                base: texto(entry, "base"),
                helper: &helper,
                area: area.as_deref(),
                puntos: puntos.as_deref(),
                resultados: resultados.as_deref(),
                maqueta: maqueta.as_deref(),
                solo_lectura: solo.then_some(cerrar.as_str()),
                report_path: reporte.as_deref(),
                report_is_filled: !vistas.is_empty(),
                mapas,
                dudas,
                devoluciones: &vistas,
            },
        );
        texto.push_str(&relay_engine_base::lanzador::prompt::primero_main(&choque));
        texto
    }
}

#[cfg(test)]
mod tests {
    use super::dev_child_env;
    /// The dev and PM commands name the skill's native binary.
    #[test]
    fn relay_command_is_the_native_binary() {
        let relay = super::relay_para();
        assert!(
            std::path::Path::new(relay.trim_matches('\'')).ends_with(
                std::path::Path::new("bin").join(format!("relay{}", std::env::consts::EXE_SUFFIX))
            ),
            "{relay}"
        );
        assert!(!relay.contains("python"), "{relay}");
    }

    /// ENTREGAR-UNA-PASADA: at launch the report already exists, from the
    /// shared template, citing the ticket; a second launch never
    /// overwrites what the dev (or anyone) already wrote. Rework ronda 1:
    /// neither the delivered SHA nor the diff exist at launch, so the
    /// report carries pending markers — never the base short SHA posing
    /// as delivered and never a generated evidence over an empty diff.
    #[test]
    fn launch_creates_the_report_from_the_template_citing_the_ticket() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let gestion = dir.path().join("gestion");
        let tickets = gestion.join("epic-x").join("tickets");
        std::fs::create_dir_all(&tickets)?;
        std::fs::write(tickets.join("TX-9.md"), "# TX-9\n")?;
        let entry = serde_json::json!({
            "gestion": gestion.to_string_lossy(),
            "ticket": "TX-9",
            "base": "1234567890abcdef1234567890abcdef12345678",
        });
        super::crear_reporte_inicial(&entry);
        let ruta = crate::delivery_check::report_of(&gestion, "TX-9")
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "sin ruta"))?;
        let creado = std::fs::read_to_string(&ruta)?;
        assert!(creado.contains("TX-9"), "{creado}");
        assert!(creado.contains("# TX-9 · reporte del dev"), "{creado}");
        assert!(creado.contains("## Cambios"), "{creado}");
        assert!(creado.contains("<describe aquí qué cambió>"), "{creado}");
        assert!(!creado.contains("12345678"), "{creado}");
        assert!(!creado.contains("el diff no cambia archivos"), "{creado}");
        assert!(!creado.contains("Generada por `entregar`"), "{creado}");
        assert!(creado.contains("pendiente al entregar"), "{creado}");
        std::fs::write(&ruta, "contenido previo\n")?;
        super::crear_reporte_inicial(&entry);
        assert_eq!(std::fs::read_to_string(&ruta)?, "contenido previo\n");
        Ok(())
    }

    #[test]
    fn the_dev_child_without_limits_gets_the_computed_caps() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let env = dev_child_env(dir.path());
        let n = relay_core::dev_limits::threads_for(
            relay_core::dev_limits::machine_cores(),
            crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev),
        );
        for (k, v) in relay_core::dev_limits::thread_env(n) {
            assert_eq!(env.get(&k), Some(&v), "{k}");
        }
        Ok(())
    }

    #[test]
    fn declared_limits_rule_and_declared_keys_win_per_variable() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir_all(dir.path().join(".agent-relay"))?;
        std::fs::write(
            dir.path().join(".agent-relay/proyecto.toml"),
            "[dev_limits]\nthreads = 9\n[entorno_dev]\nCARGO_BUILD_JOBS = \"5\"\n",
        )?;
        let env = dev_child_env(dir.path());
        assert_eq!(env.get("RAYON_NUM_THREADS").map(String::as_str), Some("9"));
        assert_eq!(env.get("OMP_NUM_THREADS").map(String::as_str), Some("9"));
        assert_eq!(env.get("MAKEFLAGS").map(String::as_str), Some("-j9"));
        assert_eq!(env.get("UV_THREADPOOL_SIZE").map(String::as_str), Some("9"));
        assert_eq!(
            env.get("CARGO_BUILD_JOBS").map(String::as_str),
            Some("5"),
            "a declared key wins over the cap"
        );
        Ok(())
    }
}
