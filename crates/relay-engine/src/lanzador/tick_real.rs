//! The tick's real world (RUST-91A-LANZADOR L3): the `Tick` and
//! `Reconcilio` the launcher runs with outside tests, each method one of
//! `launch.try_launch_one`'s effects.

use super::comprobar::skill;
use super::elegir::{
    cola_pendiente, modelo_dev, prompt_dev, rechazo_entrega_en_cola, rechazo_harness,
    rechazo_modelo, Candidato,
};
use super::lanzar::lanzar;
use super::real::Real;
use super::reconciliar::{pid_vivo, reconciliar, Reconcilio};
use super::uno::Tick;
use super::vivos::{corriendo, vivos_en};
use crate::consumidor::ahora_iso;
use relay_core::json::texto as campo;
use relay_git::arbol::Git;
use relay_harness::fabrica::Tienda;
use relay_request::recibo_escritor::{actualizar, Cambio};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The real world of one launcher tick.
pub struct TickReal<'a, G: Git> {
    pub root: &'a Path,
    pub gestion: PathBuf,
    /// The project the tick runs for (`--repo`), if any.
    pub project: Option<PathBuf>,
    pub relay: Option<&'a Path>,
    pub git: &'a G,
    pub tienda: Option<Tienda>,
    pub candado: Option<relay_request::candado::Guardia>,
    pub candado_maquina: Option<relay_request::candado::Guardia>,
    /// Live handles of this inbox, filled by [`Tick::vivos`]: devs,
    /// reviewers, and both.
    pub vivos_revisores: usize,
}

impl<G: Git> TickReal<'_, G> {
    fn corriendo(&self) -> impl Fn(&Value) -> Option<bool> + '_ {
        let puerto = super::encolar::PuertoHarness::new(self.root, self.tienda.clone());
        move |e: &Value| corriendo(Some(&puerto), e)
    }

    fn project_path(&self, c: &Candidato) -> PathBuf {
        c.campo("project")
            .map(PathBuf::from)
            .or_else(|| self.project.clone())
            .unwrap_or_else(|| self.root.into())
    }

    fn defecto(&self, c: &Candidato) -> String {
        super::elegir::default_dev_harness(&self.project_path(c))
    }

    /// Asks the adapter of `harness` whether it offers `modelo`; the same
    /// adapter choice `lanzar` makes.
    fn ofrece_modelo(&self, harness: &str, modelo: &str) -> Option<bool> {
        let binario = relay_harness::fabrica::binario_de(harness);
        relay_harness::fabrica::lanzar_con(harness, &binario, &skill()).ofrece_modelo(modelo)
    }

    fn avisar_po_disco(&self, motivo: &str, libre: f64, minimo: f64) {
        let texto = format!(
            "[lanzador] disco bajo: {motivo}; se limpiaron huérfanos y el target de la skill \
             ({libre:.1} GB libres < {minimo:.0} GB), el lanzador no arranca devs hasta recuperar."
        );
        let envio = relay_avisos::envio::Envio {
            clase: "tecnico",
            remitente: "lanzador",
            texto: &texto,
            ticket: None,
            pm: None,
            ..relay_avisos::envio::Envio::default()
        };
        let entorno = crate::avisos_real::EntornoReal {
            root: self.root.to_path_buf(),
            relay: self.relay.map(Path::to_path_buf),
        };
        let _ = relay_avisos::envio::enviar(self.root, &envio, &entorno);
    }

    fn enviar(&self, clase: &str, entry: &Value, texto: &str) {
        let envio = relay_avisos::envio::Envio {
            clase,
            remitente: "lanzador",
            texto,
            ticket: Some(campo(entry, "ticket")).filter(|t| !t.is_empty()),
            pm: Some(campo(entry, "pm")).filter(|p| !p.is_empty()),
            ..relay_avisos::envio::Envio::default()
        };
        let entorno = crate::avisos_real::EntornoReal {
            root: self.root.into(),
            relay: self.relay.map(Path::to_path_buf),
        };
        let _ = relay_avisos::envio::enviar(self.root, &envio, &entorno);
    }

    /// One `[decisión]` to the supervisor for a waiting order whose
    /// predecessor was discarded. Keyed by the order and the discarded set,
    /// so the same wait never asks twice. `true` only when the send landed:
    /// a failed send is retried on the next pass.
    fn notify_discard(&self, c: &Candidato, discarded: &[String]) -> bool {
        let ticket = c.campo("ticket").unwrap_or("");
        let pedido = c.campo("id").unwrap_or("");
        let texto = super::waiting::decision_text(ticket, pedido, discarded);
        let head = discarded.join(",");
        let envio = relay_avisos::envio::Envio {
            clase: "decision",
            remitente: "lanzador",
            texto: &texto,
            ticket: Some(ticket),
            hecho: Some("espera-dep"),
            objeto: Some(ticket),
            head: Some(&head),
            ..relay_avisos::envio::Envio::default()
        };
        let entorno = crate::avisos_real::EntornoReal {
            root: self.root.to_path_buf(),
            relay: self.relay.map(Path::to_path_buf),
        };
        relay_avisos::envio::enviar(self.root, &envio, &entorno).is_ok()
    }
}

impl<G: Git> Reconcilio for TickReal<'_, G> {
    fn respaldo(&mut self, entry: &Value) -> (Option<String>, bool) {
        // A reviewer claim already carries its session: it is never
        // requeued as a launch that lost it.
        if crate::revisores::es_entrada(entry) {
            return (
                entry
                    .get("session")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                true,
            );
        }
        match (campo(entry, "harness"), &self.tienda) {
            (h, Some(o)) if relay_harness::tienda::propia(h) => (
                o.sesion_por_titulo(campo(entry, "title")).ok().flatten(),
                true,
            ),
            _ => (None, false),
        }
    }
    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String> {
        let harness = Some(campo(entry, "harness"))
            .filter(|h| !h.is_empty())
            .map_or_else(
                || super::elegir::default_dev_harness(Path::new(campo(entry, "project"))),
                str::to_string,
            );
        super::registrar::registrar(self.root, entry, sid, &harness, None, &ahora_iso())
    }
    fn pid_vivo(&self, pid: u64) -> bool {
        pid_vivo(pid)
    }
    fn escribir(&mut self, ruta: &Path, entry: &Value) -> Result<(), String> {
        super::reserva::escribir(self.root, ruta, entry, &ahora_iso()).map(|_| ())
    }
    fn avisar_pm(&mut self, entry: &Value, texto: &str) {
        self.enviar("resultado", entry, texto);
    }
    fn avisar_error(&mut self, entry: &Value, msg: &str) {
        super::aviso::avisar(self.root, self.relay, entry, msg);
    }
}

impl<G: Git> Tick for TickReal<'_, G> {
    fn acquire(&mut self) {
        self.candado = relay_request::candado::candado_lanzar(self.root).ok();
    }
    fn candado_maquina(&mut self) {
        self.candado_maquina = relay_request::candado::candado_maquina(self.root).ok();
    }
    fn soltar(&mut self) {
        self.candado = None;
    }
    fn soltar_maquina(&mut self) {
        self.candado_maquina = None;
    }
    fn espera_servicio(&mut self) -> Option<String> {
        super::reintento::servicio_esperando(self.root, relay_core::entorno::epoch_now())
            .then(|| super::reintento::SERVICIO_CAIDO.to_string())
    }
    fn reconciliar(&mut self) {
        let stamp = ahora_iso()
            .replace(['-', ':', 'T'], "")
            .chars()
            .take(14)
            .collect::<String>();
        for h in super::cuota::marcas(self.root) {
            let n = super::cuota::reanudar(
                self.root,
                &h,
                relay_core::entorno::epoch_now(),
                &stamp,
                &ahora_iso(),
            )
            .len();
            if n > 0 {
                super::tick::omitido(self.root, &format!("reanudado {h}; reencolados {n}"));
            }
        }
        reconciliar(
            self,
            self.root.to_path_buf().as_path(),
            relay_core::entorno::epoch_now(),
        );
        // REVISORES-AL-REGISTRAR: the reviewer lane is drained here too. A
        // finished verdict is recorded and noticed; a dead one is noticed as
        // unavailable. Nothing of it blocks the dev queue.
        // The one liveness owner (VIVEZA-INACTIVA-NO-ES-MUERTA): the claim's
        // own harness first, the process its launch recorded behind it.
        let puerto = super::encolar::PuertoHarness::new(self.root, self.tienda.clone());
        let viveza = |e: &Value| {
            crate::reacciones::viveza_de(
                e,
                Some(&puerto),
                relay_core::proceso::viva,
                relay_core::proceso::sigue,
            )
        };
        let entorno = crate::avisos_real::EntornoReal {
            root: self.root.to_path_buf(),
            relay: self.relay.map(std::path::Path::to_path_buf),
        };
        crate::revisores::procesar(
            self.root,
            &viveza,
            &crate::revisores::detener_sesion,
            &entorno,
            &relay_git::arbol::GitCli,
            relay_core::entorno::epoch_now(),
        );
    }
    fn vivos(&mut self) -> (usize, usize) {
        let (total, desconocidos, revisores) = {
            let corriendo = self.corriendo();
            let vivos = vivos_en(self.root, &corriendo);
            let desconocidos = vivos.iter().filter(|e| corriendo(e).is_none()).count();
            let revisores = vivos
                .iter()
                .filter(|e| crate::revisores::es_revision(e))
                .count();
            (vivos.len(), desconocidos, revisores)
        };
        self.vivos_revisores = revisores;
        (total, desconocidos)
    }
    fn cupo(&mut self, c: &Candidato, _vivos: usize) -> (bool, Option<String>) {
        // REVISION-ANTES-DE-FIRMA (addendum): a review round launches outside
        // the dev fair share, under its own small cap and the machine cap.
        if crate::revisores::es_entrada(&c.datos) {
            let project = self.project_path(c);
            let cap = super::cupo_maquina::cupo_revisores(&project);
            if self.vivos_revisores >= cap {
                return (
                    false,
                    Some(format!(
                        "cupo de revisores lleno ({}/{cap})",
                        self.vivos_revisores
                    )),
                );
            }
            return (true, None);
        }
        let corriendo = self.corriendo();
        let vivos = |g: &Path| vivos_en(&g.join("inbox"), &corriendo);
        super::cupo_maquina::reparto_dev(
            super::cupo_maquina::tope(),
            &super::cupo_maquina::gestiones(),
            &self.gestion,
            &vivos,
            &super::cupo_maquina::demanda(),
        )
    }
    fn puede(&mut self, vivos_local: usize) -> (bool, Option<String>) {
        // Low disk cleans before refusing (MAQUINA-DESPIERTA-DISCO): orphan
        // gate/dev trees and foreign skill-target profiles go first; the PO
        // hears once per episode with the measurement.
        let minimo = relay_avisos::disco::minimo();
        if relay_avisos::disco::libre_gb(&self.gestion) < minimo {
            let proyectos = super::cupo_maquina::proyectos();
            let casa = relay_core::entorno::agent_relay_dir();
            let tmp_roots = relay_avisos::disco::temp_roots();
            for linea in crate::recursos::relieve_disk(
                casa.as_deref().unwrap_or(&self.gestion),
                &proyectos,
                &super::comprobar::skill(),
                &tmp_roots,
            ) {
                self.omitir(&linea);
            }
        }
        let corriendo = self.corriendo();
        let recursos = crate::cupo::sondear(&self.gestion);
        let (puede, razon) =
            super::cupo_maquina::puede(&self.gestion, vivos_local, &corriendo, &recursos);
        if recursos.disco_libre_gb < minimo {
            if !puede {
                let motivo = razon.clone().unwrap_or_else(|| "disco bajo".to_string());
                if super::tick::disco_bajo(self.root, &motivo).is_some() {
                    self.avisar_po_disco(&motivo, recursos.disco_libre_gb, minimo);
                }
            }
        } else {
            // The disk recovered: the next low-disk episode notifies again,
            // even when the quota stays full for another reason.
            super::tick::disco_ok(self.root);
        }
        (puede, razon)
    }
    fn cupo_lleno(&mut self, vivos: usize, desconocidos: usize, razon: Option<&str>) {
        super::tick::cupo_lleno(
            self.root,
            vivos,
            desconocidos,
            super::cupo_maquina::tope(),
            razon,
        );
        if let Some(razon) = razon {
            super::reintento::registrar(self.root, razon, relay_core::entorno::epoch_now());
        }
    }
    fn cupo_libre(&mut self) {
        super::tick::cupo_libre(self.root);
        super::tick::disco_ok(self.root);
        super::reintento::limpiar(self.root);
    }
    fn cola(&mut self) -> Vec<Candidato> {
        cola_pendiente(self.root)
    }
    fn pausa(&mut self) -> Option<Option<String>> {
        super::cuota::pausa(self.root)
    }
    fn harness(&self, c: &Candidato) -> String {
        c.campo("harness")
            .filter(|h| !h.is_empty())
            .map_or_else(|| self.defecto(c), str::to_string)
    }
    fn cuota_agotada(&self, harness: &str) -> bool {
        super::cuota::marcas(self.root).iter().any(|m| m == harness)
    }
    fn omitir(&mut self, motivo: &str) {
        println!("{}", super::tick::omitido(self.root, motivo));
    }
    fn rechazo(&mut self, c: &mut Candidato, harness: &str) -> Option<String> {
        // RUST-94: the port constants are frozen in the core
        // (`relay_rules::capacidades::FUENTE_NATIVA`); no installed skill
        // ships `scripts/harness.py` anymore.
        let puerto = relay_rules::capacidades::FUENTE_NATIVA;
        let project = self.project_path(c);
        if let Some(e) = rechazo_harness(
            &skill().join("adapters"),
            puerto,
            c.campo("harness"),
            harness,
            &project,
        ) {
            return Some(e);
        }
        // A reviewer of an already registered PR is not a new dev delivery:
        // the gate queue of the ticket does not hold it.
        if !crate::revisores::es_entrada(&c.datos) {
            let gate: Vec<Value> = relay_gate::cola_io::leer(&self.gestion)
                .unwrap_or_default()
                .iter()
                .filter_map(|e| serde_json::to_value(e).ok())
                .collect();
            if let Some(e) = rechazo_entrega_en_cola(c.campo("ticket"), &gate) {
                return Some(e);
            }
        }
        // Board order and open predecessors, before the claim: a refused
        // request leaves no reservation. The check used to run after
        // `reclamar`, inside `preparar`, and the blocked row kept its
        // `fase` (84 zombies in `fase reservado`).
        let retry = c
            .datos
            .get("retry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(e) = crate::launch_check::check_launch(
            &self.gestion,
            c.campo("id").unwrap_or(""),
            c.campo("ticket"),
            retry,
        ) {
            return Some(e);
        }
        let project = c
            .campo("project")
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.project
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
            });
        let Some(project) = project else {
            return Some(
                "pedido anterior sin proyecto: requiere --repo explícito; no se lanza en gestión"
                    .into(),
            );
        };
        // The app checkout is the one source; a gestión declaration kept for
        // compatibility is named when it disagrees, never read instead.
        let config = crate::avisos_real::config_de(Path::new(&project));
        let de_gestion = crate::avisos_real::config_de(&self.gestion);
        if let Some(aviso) = relay_config::proyecto::aviso_modelo_dev(&config, &de_gestion) {
            eprintln!("[lanzador] {aviso}");
        }
        // Before the claim and the worktree: a model the harness does not
        // offer refuses the launch, it never dies at the first turn.
        let modelo = modelo_dev(
            c.campo("modelo"),
            config.modelo_dev().as_deref(),
            config.modelo_claude.as_deref(),
            harness,
        );
        if let Some(e) = rechazo_modelo(
            harness,
            modelo.as_deref(),
            config.ruta.as_deref(),
            modelo
                .as_deref()
                .and_then(|m| self.ofrece_modelo(harness, m)),
        ) {
            return Some(e);
        }
        let ticket = c.campo("ticket").unwrap_or("").to_string();
        let revisor = crate::revisores::es_entrada(&c.datos);
        let texto = match std::fs::read_to_string(c.campo("prompt").unwrap_or("")) {
            // The reviewer prompt is the rendered template: it already
            // carries its own destination, no `TO: dev-` is prepended.
            Ok(t) if revisor => t,
            Ok(t) => prompt_dev(&t, &ticket),
            Err(e) => return Some(e.to_string()),
        };
        if let Some(m) = c.datos.as_object_mut() {
            m.insert("project".into(), json!(project));
            m.insert("_prompt_text".into(), json!(texto));
        }
        None
    }
    fn waiting(&mut self, c: &mut Candidato) -> bool {
        let ticket = c.campo("ticket").unwrap_or("").to_string();
        let retry = c
            .datos
            .get("retry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // The one launch check decides: an open predecessor waits, a missing
        // dependency or any other refusal falls through to `rechazo`, which
        // blocks it with the same message.
        match crate::launch_check::rechazo_de(&self.gestion, &ticket, retry) {
            Some(crate::launch_check::Rechazo::Abiertos(abiertos)) => {
                let vista = crate::proyeccion::vista(&self.gestion);
                let discarded: Vec<String> = abiertos
                    .into_iter()
                    .filter(|t| vista.descartado(t))
                    .collect();
                if !discarded.is_empty() {
                    // One decision per order and discarded set: the mark is
                    // written only when the send landed, so a failed send is
                    // retried on the next pass.
                    let mark = discarded.join(",");
                    if c.datos.get(super::waiting::NOTICED).and_then(Value::as_str) != Some(&mark)
                        && self.notify_discard(c, &discarded)
                    {
                        if let Some(m) = c.datos.as_object_mut() {
                            m.insert(super::waiting::NOTICED.into(), json!(mark));
                        }
                        let _ =
                            super::reserva::escribir(self.root, &c.ruta, &c.datos, &ahora_iso());
                    }
                }
                true
            }
            _ => {
                // Released (or refused for another reason): no stale notice.
                if c.datos.get(super::waiting::NOTICED).is_some() {
                    if let Some(m) = c.datos.as_object_mut() {
                        m.remove(super::waiting::NOTICED);
                    }
                    let _ = super::reserva::escribir(self.root, &c.ruta, &c.datos, &ahora_iso());
                }
                false
            }
        }
    }
    fn bloquear(&mut self, c: &mut Candidato, error: &str) -> bool {
        let hecho = super::reserva::bloquear(self.root, c, error, &ahora_iso()).unwrap_or(false);
        if hecho {
            super::aviso::avisar(self.root, self.relay, &c.datos, error);
        }
        hecho
    }
    fn reclamar(&mut self, c: &mut Candidato) -> Result<(), String> {
        super::reserva::reclamar(self.root, c, std::process::id(), &ahora_iso()).map(|_| ())
    }
    fn proyectar(&mut self, id: &str, cambio: &str) {
        let _ = actualizar(
            self.root,
            id,
            &Cambio {
                a: Some(cambio.into()),
                ..Cambio::default()
            },
            "lanzador",
        );
    }
    fn reap(&mut self) {
        let Some(o) = self.tienda.as_ref() else {
            return;
        };
        for m in super::reap::muertos(self.root, &|sid| o.ultimo_fallo(sid)) {
            let _ = actualizar(
                self.root,
                &m.id,
                &Cambio {
                    a: Some("sin_entrega".into()),
                    ..Cambio::default()
                },
                "lanzador",
            );
            self.enviar(
                "resultado",
                &json!({"ticket": m.ticket, "pm": m.pm}),
                &m.aviso(),
            );
        }
    }
    fn lanzar(&mut self, c: Candidato) -> Option<String> {
        let mut entry = c.datos.clone();
        if let Some(m) = entry.as_object_mut() {
            m.insert("_path".into(), json!(c.ruta.to_string_lossy()));
        }
        let harness = self.harness(&c);
        let project = PathBuf::from(campo(&entry, "project"));
        let config = crate::avisos_real::config_de(&project);
        // A request that names its own harness does not inherit the dev
        // role's model: that model belongs to the default harness.
        let del_rol = c
            .campo("harness")
            .filter(|h| !h.is_empty())
            .map_or_else(|| config.modelo_dev(), |_| None);
        let modelo = modelo_dev(
            Some(campo(&entry, "modelo")),
            del_rol.as_deref(),
            config.modelo_claude.as_deref(),
            &harness,
        );
        let binario = relay_harness::fabrica::binario_de(&harness);
        let adapter = relay_harness::fabrica::lanzar_con(&harness, &binario, &skill());
        let superficie = config
            .superficie_dev()
            .and_then(|n| relay_harness::fabrica::superficie_con(&n));
        let corriendo = self.corriendo();
        let mut real = Real {
            root: self.root,
            relay: self.relay,
            git: self.git,
            adapter: adapter.as_ref(),
            harness: &harness,
            binario: &binario,
            modelo: modelo.as_deref(),
            tienda: self.tienda.clone(),
            corriendo: &corriendo,
            dev: None,
            superficie: superficie.as_deref(),
            hospedado: None,
        };
        let ahora = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        )
        .unwrap_or(0);
        let sid = lanzar(&mut real, &mut entry, ahora);
        // Un `ps` por pasada con memoria: el lanzamiento invalida la
        // lectura cacheada para que la pasada siguiente cuente al dev
        // recién lanzado en el cupo en vez de esperar la ventana.
        if sid.is_some() {
            relay_harness::sesion::invalidar_corridas();
        }
        sid
    }
}
