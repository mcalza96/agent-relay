//! Common double for tests: a fake session driver with no harness behind it.
//!
//! The implementation lives in [`crate::ficticio::Ficticio`]; this module
//! keeps the historical name so existing callers (`relay-engine` tests)
//! do not churn. New code uses `ficticio::Ficticio` directly.
//!
//! The contract runner lives here too so every adapter test shares it:
//! `tests/contrato.rs` (the reference double) and `tests/opencode.rs` (the
//! real adapter over [`ServicioFalso`]) run the same cases, no twin.

#![forbid(unsafe_code)]

use std::collections::HashMap;

pub use crate::ficticio::Ficticio as FalsoHarness;
use crate::ficticio::Ficticio;
use crate::harness_opencode::ApiOpencode;
use crate::Harness;

/// Fake service behind [`ApiOpencode`]: scripted per-operation failures,
/// success with no payload otherwise; records every call in order.
#[derive(Debug, Default)]
pub struct ServicioFalso {
    errores: HashMap<String, String>,
    llamadas: Vec<(String, Option<String>)>,
}

impl ServicioFalso {
    /// Service that answers success with no payload to every operation.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Makes `operacion` fail with `mensaje` (quota or service error: the
    /// notice reads as unsent).
    pub fn con_error(mut self, operacion: &str, mensaje: &str) -> Self {
        self.errores
            .insert(operacion.to_string(), mensaje.to_string());
        self
    }

    /// Every `(operacion, sesion)` call so far, in order.
    #[must_use]
    pub fn llamadas(&self) -> &[(String, Option<String>)] {
        &self.llamadas
    }
}

impl ApiOpencode for ServicioFalso {
    fn api(
        &mut self,
        operacion: &str,
        sid: Option<&str>,
        _datos: Option<&str>,
        _params: &[(&str, &str)],
    ) -> Result<Option<String>, String> {
        self.llamadas
            .push((operacion.to_string(), sid.map(str::to_string)));
        match self.errores.get(operacion) {
            Some(e) => Err(e.clone()),
            None => Ok(None),
        }
    }
}

/// Adapter under contract, preloaded as the contract requires.
#[must_use]
pub fn ficticio_para_contrato() -> Ficticio {
    Ficticio::nuevo()
        .con_sesion("buzon-1", "ses-1")
        .con_ocupada("ses-ocupada")
        .con_no_despertable("ses-quieta")
        .con_compactada("ses-1")
        .con_fallida("ses-caida", "boom")
}

/// Runs every case of the contract over `harness`.
///
/// Fixture the adapter needs before calling: mailbox `buzon-1` bound to
/// session `ses-1`, session `ses-ocupada` busy, session `ses-quieta`
/// opted out of wakes, session `ses-1` compacted (anchor-once condition c
/// fires), session `ses-caida` failed with `boom`, session `ses-libre`
/// plain. [`ficticio_para_contrato`] preloads exactly that.
///
/// Returns one message per violated case; every message starts with
/// `nombre`, the adapter under test. Empty means the adapter passes.
pub fn verificar_contrato<H: Harness>(nombre: &str, harness: &mut H) -> Vec<String> {
    let mut fallos = Vec::new();
    let mut falla = |metodo: &str, detalle: String| {
        fallos.push(format!("{nombre} [{metodo}]: {detalle}"));
    };

    if harness.encontrar_sesion("buzon-1").as_deref() != Some("ses-1") {
        falla(
            "encontrar_sesion",
            format!(
                "buzon-1 had to give ses-1, gave {:?}",
                harness.encontrar_sesion("buzon-1")
            ),
        );
    }
    if harness.encontrar_sesion("buzon-nadie").is_some() {
        falla(
            "encontrar_sesion",
            format!(
                "mailbox without session had to give None, gave {:?}",
                harness.encontrar_sesion("buzon-nadie")
            ),
        );
    }

    if !harness.ocupada("ses-ocupada") {
        falla("ocupada", "ses-ocupada is busy and had to say true".into());
    }
    if harness.ocupada("ses-1") {
        falla("ocupada", "ses-1 is free and had to say false".into());
    }

    if !harness.despertable("ses-1") {
        falla(
            "despertable",
            "ses-1 takes notices and had to say true".into(),
        );
    }
    if harness.despertable("ses-quieta") {
        falla(
            "despertable",
            "ses-quieta takes no notices and had to say false".into(),
        );
    }

    if !harness.entregar("ses-1", "aviso-1") {
        falla("entregar", "delivering to ses-1 had to say true".into());
    }

    if harness.compacto_desde("ses-1", 1.0) != Some(true) {
        falla(
            "compacto_desde",
            format!(
                "ses-1 is compacted and had to give Some(true), gave {:?}",
                harness.compacto_desde("ses-1", 1.0)
            ),
        );
    }
    if harness.compacto_desde("ses-libre", 1.0) == Some(true) {
        falla(
            "compacto_desde",
            "ses-libre is not compacted and had to not give Some(true)".into(),
        );
    }

    if harness.sesion_fallida("ses-caida").as_deref() != Some("boom") {
        falla(
            "sesion_fallida",
            format!(
                "ses-caida failed with boom, gave {:?}",
                harness.sesion_fallida("ses-caida")
            ),
        );
    }
    if harness.sesion_fallida("ses-1").is_some() {
        falla(
            "sesion_fallida",
            "a live session is not failed and had to give None".into(),
        );
    }
    if harness.sesion_fallida("ses-desconocida").is_some() {
        falla(
            "sesion_fallida",
            "an unknown session is not failed and had to give None".into(),
        );
    }

    if harness.despertar("buzon-1", "ses-ocupada", "aviso-2") {
        falla(
            "despertar",
            "waking a busy session had to say false and not deliver".into(),
        );
    }
    if !harness.despertar("buzon-1", "ses-1", "aviso-3") {
        falla("despertar", "waking a free session had to say true".into());
    }

    fallos
}

/// A fake `orca` in `dir`: every call appends `--- <argv one per line>` to
/// `argv.log`; `terminal create` runs its `--command` in the background like
/// the Orca daemon (its pid is the `processId`) and remembers the title;
/// `terminal list` lists the remembered titles as live; `status` fails when
/// `estado_falla` is set.
///
/// Returns `(binary, argv log)`. Unix only (a `sh` script).
///
/// # Panics
/// When the temp dir cannot hold the script.
#[cfg(unix)]
#[allow(clippy::expect_used)]
#[must_use]
pub fn orca_falso(
    dir: &std::path::Path,
    estado_falla: bool,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = dir.join("argv.log");
    let titulos = dir.join("titulos");
    let bin = dir.join("orca");
    let status = if estado_falla {
        "exit 1"
    } else {
        "echo '{\"ok\":true}'"
    };
    std::fs::write(
        &bin,
        format!(
            r#"#!/bin/sh
echo --- >> '{log}'
for a in "$@"; do echo "$a" >> '{log}'; done
case "$1 $2" in
  "status --json") {status} ;;
  "terminal create")
    shift 2
    while [ $# -gt 0 ]; do
      case "$1" in
        --command) cmd="$2"; shift ;;
        --title) titulo="$2"; shift ;;
      esac
      shift
    done
    echo "$titulo" >> '{titulos}'
    /bin/sh -c "$cmd" </dev/null >/dev/null 2>&1 &
    echo "{{\"ok\":true,\"result\":{{\"terminal\":{{\"handle\":\"term_prueba\",\"processId\":$!}}}}}}"
    ;;
  "terminal list")
    printf '{{"ok":true,"result":{{"terminals":['
    sep=""
    if [ -f '{titulos}' ]; then
      while IFS= read -r t; do
        printf '%s{{"title":"%s","verdict":"live"}}' "$sep" "$t"; sep=","
      done < '{titulos}'
    fi
    printf ']}}}}\n'
    ;;
  "terminal close") echo '{{"ok":true}}' ;;
  *) exit 2 ;;
esac
"#,
            log = log.display(),
            titulos = titulos.display(),
        ),
    )
    .expect("write the orca double");
    relay_core::fs::make_executable(&bin).expect("make the orca double executable");
    (bin, log)
}
