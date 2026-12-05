//! Lock verdict over deleted assertions (`_candados_borrados` decision).
//!
//! Ports the pure tail of `gate/runner.py::_candados_borrados`: the diff, the
//! merge-base and the scan stay caller-side (git plus the `relay gate`
//! binary, like `relay-gate::candados`); here only the decision. Spanish
//! wording stays byte-identical; identifiers are English (RUST-IDIOMA).

/// What the lock rule says about one PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Veredicto {
    /// No deleted assertions: nothing to justify.
    Verde,
    /// Deleted assertions covered by the owner's reason (kept as given).
    ConMotivo(String),
    /// Deleted assertions without reason: the exact rejection text.
    Rechazo(String),
}

/// Decide over deleted assertions and the `--candados-ok` reason.
///
/// `hay_borrados` is whether the scan found any; `motivo` is the raw flag
/// value (blank counts as absent); `resumen` is the one-line scan summary
/// the caller gathered. Mirrors `_candados_borrados` line for line.
pub fn veredicto(hay_borrados: bool, motivo: &str, resumen: &str) -> Veredicto {
    let motivo = motivo.trim();
    if !hay_borrados {
        return Veredicto::Verde;
    }
    if motivo.is_empty() {
        return Veredicto::Rechazo(format!(
            "candados: el PR borra {resumen} sin justificación. \
             Si la baja es intencional (refactor, limpieza, cambio de comportamiento), \
             repite con --candados-ok \"<motivo>\" y el motivo queda en el recibo"
        ));
    }
    Veredicto::ConMotivo(motivo.to_string())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn verde_sin_borrados() {
        assert_eq!(veredicto(false, "", "x"), Veredicto::Verde);
    }

    #[test]
    fn rechazo_sin_motivo() {
        let v = veredicto(true, "  ", "2 asserts borrados en 1 archivo");
        let Veredicto::Rechazo(texto) = v else {
            panic!("esperaba rechazo");
        };
        assert!(texto.starts_with("candados: el PR borra 2 asserts borrados en 1 archivo"));
        assert!(texto.contains("--candados-ok"));
    }

    #[test]
    fn motivo_recorta_espacios() {
        assert_eq!(
            veredicto(true, "  OK del dueño M-1: limpieza  ", "r"),
            Veredicto::ConMotivo("OK del dueño M-1: limpieza".to_string())
        );
    }
}
