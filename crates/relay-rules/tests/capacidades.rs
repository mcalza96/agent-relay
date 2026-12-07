//! D-41 gate. Replaces `test_harness_matriz.py::CompuertaMergeTest` (same
//! fixtures, same assertions) and pins the real port/adapter shapes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_rules::capacidades::{exigir_capacidades_nuevas, firma_adapter, primitivas};
use std::collections::BTreeMap;

const PUERTO_BASE: &str = "\nBASICA = \"basica\"\nHISTORIAL = \"historial\"\nCONOCIDAS = frozenset({BASICA, HISTORIAL})\n";
const PUERTO_HEAD: &str = "\nBASICA = \"basica\"\nHISTORIAL = \"historial\"\nNUEVA = \"nueva\"\nCONOCIDAS = frozenset({BASICA, HISTORIAL, NUEVA})\n";
const PUERTO_MODIFICADO: &str = "\nBASICA = \"basica\"\nHISTORIAL = \"historial-v2\"\nCONOCIDAS = frozenset({BASICA, HISTORIAL})\n";
const ADAPTER_COMPLETO: &str =
    "\nimport harness as puerto\nCAPACIDADES = puerto.matriz({}, \"evidencia-test-real\")\n";
const ADAPTER_PENDIENTE: &str = "\nimport harness as puerto\nCAPACIDADES = puerto.matriz({puerto.NUEVA: \"T-NUEVA\"}, \"evidencia-test-real\")\n";
const ADAPTER_ANTIGUO: &str =
    "\nimport harness as puerto\nCAPACIDADES = frozenset({puerto.BASICA, puerto.HISTORIAL})\n";
const ADAPTER_SIN_HISTORIAL: &str =
    "\nimport harness as puerto\nCAPACIDADES = frozenset({puerto.BASICA})\n";
const ADAPTER_BASE_OK: &str = ADAPTER_COMPLETO;
const ADAPTER_HEAD_MODIFICADO: &str = "\nimport harness as puerto\nCAPACIDADES = puerto.matriz({puerto.HISTORIAL: \"T-HISTORIAL\"}, \"evidencia-test-real\")\n";
const PUERTO_RENOMBRE: &str =
    "\nBASICA = \"basica\"\nNUEVA = \"nueva\"\nCONOCIDAS = frozenset({BASICA, NUEVA})\n";

fn m(pares: &[(&str, &str)]) -> BTreeMap<String, String> {
    pares
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn gate(
    base: &str,
    head: &str,
    ad: &[(&str, &str)],
    bad: &[(&str, &str)],
    ren: &[(&str, &str)],
) -> Result<(), String> {
    exigir_capacidades_nuevas(base, head, &m(ad), &m(bad), &m(ren))
}

#[test]
fn a_new_capability_declared_complete_passes_and_pending_or_missing_is_refused() {
    assert!(gate(
        PUERTO_BASE,
        PUERTO_HEAD,
        &[("claude", ADAPTER_COMPLETO)],
        &[],
        &[]
    )
    .is_ok());
    for ad in [ADAPTER_PENDIENTE, ADAPTER_ANTIGUO] {
        let e = gate(PUERTO_BASE, PUERTO_HEAD, &[("claude", ad)], &[], &[]).unwrap_err();
        assert!(e.contains("claude: ") && e.contains("nueva"), "{e}");
    }
}

#[test]
fn a_capability_modified_in_the_port_or_in_the_adapter_is_refused() {
    let e = gate(
        PUERTO_BASE,
        PUERTO_MODIFICADO,
        &[("claude", ADAPTER_SIN_HISTORIAL)],
        &[],
        &[],
    )
    .unwrap_err();
    assert!(e.contains("claude: historial-v2"), "{e}");
    let e = gate(
        PUERTO_BASE,
        PUERTO_BASE,
        &[("claude", ADAPTER_HEAD_MODIFICADO)],
        &[("claude", ADAPTER_BASE_OK)],
        &[],
    )
    .unwrap_err();
    assert!(e.contains("claude: historial"), "{e}");
}

#[test]
fn a_previous_gap_does_not_block() {
    assert!(gate(
        PUERTO_BASE,
        PUERTO_BASE,
        &[("codex", ADAPTER_PENDIENTE)],
        &[],
        &[]
    )
    .is_ok());
}

#[test]
fn renames_pair_the_old_signature_and_a_real_new_adapter_still_counts() {
    let par = [
        ("ficticio", ADAPTER_PENDIENTE),
        ("claude", ADAPTER_PENDIENTE),
    ];
    let base = [("falso", ADAPTER_PENDIENTE), ("claude", ADAPTER_PENDIENTE)];
    assert!(gate(
        PUERTO_RENOMBRE,
        PUERTO_RENOMBRE,
        &par,
        &base,
        &[("ficticio", "falso")]
    )
    .is_ok());
    let e = gate(
        PUERTO_RENOMBRE,
        PUERTO_RENOMBRE,
        &[("claude", ADAPTER_PENDIENTE), ("nuevo", ADAPTER_PENDIENTE)],
        &[("claude", ADAPTER_PENDIENTE)],
        &[],
    )
    .unwrap_err();
    assert!(e.contains("nuevo") && e.contains("nueva"), "{e}");
    let e = gate(
        PUERTO_BASE,
        PUERTO_BASE,
        &[("ficticio", ADAPTER_HEAD_MODIFICADO)],
        &[("falso", ADAPTER_BASE_OK)],
        &[("ficticio", "falso")],
    )
    .unwrap_err();
    assert!(e.contains("historial") && !e.contains("basica"), "{e}");
}

#[test]
fn the_real_shapes_read_like_the_python_ast() {
    let puerto = "BASICA = \"basica\"\nHISTORIAL = \"historial\"\nANCLA = \"ancla\"\n\
PRIMITIVAS = {\n    BASICA: (\"sesiones(root)\", \"estado(sid)\"),\n    HISTORIAL: (\"ultimo_turno(sid)\",),\n}\n\
_PRIMITIVA_CAPACIDAD = {\"compacto_desde\": ANCLA}\n";
    let c = relay_rules::capacidades::constantes_de(puerto);
    let p = primitivas(puerto, &c);
    assert_eq!(
        p["basica"],
        vec![Some("sesiones(root)".into()), Some("estado(sid)".into())]
    );
    assert_eq!(p["historial"], vec![Some("ultimo_turno(sid)".into())]);
    assert!(!p.contains_key("ancla"));
    let adapter = "import harness as puerto\n# comment\nMATRIZ = puerto.matriz(\n    {puerto.HISTORIAL: \"T-1\",\n     puerto.ANCLA: 'T-2'},\n    \"ev \" \"joined\")\n\
MATRIZ[puerto.BASICA] = {\"estado\": \"no-soporta\"}\n";
    let f = firma_adapter(adapter, &c);
    assert_eq!(f["historial"], ("pendiente".into(), Some("T-1".into())));
    assert_eq!(f["ancla"], ("pendiente".into(), Some("T-2".into())));
    assert_eq!(f["basica"], ("verificado".into(), Some("ev joined".into())));
    assert!(firma_adapter("MATRIZ = puerto.matriz({\n", &c).is_empty());
}
