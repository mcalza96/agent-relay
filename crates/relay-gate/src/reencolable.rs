//! MERGE-REENCOLAR-MISMO-HEAD: a merge red that only names tests the PR
//! does not touch is not the PR's red. The delivery gate already computed
//! the PR's own selection over this same head (the `tests` of its green
//! book row); this module only compares against it. Test identity is the
//! gate's own key ([`crate::atribucion::clave`]), never a guess from the
//! test name. Fail-closed: anything unclear is not foreign-only, and the
//! order goes back as it does today.

use serde_json::Value;
use std::collections::BTreeSet;

/// Identidad de un test con la clave del propio gate, tratando el `::`
/// de JUnit como el `.` del selector con nombre (`classname::name` y
/// `classname > name` nombran el mismo test). Solo une ortografías que
/// el gate ya emite; nunca adivina por el nombre. Dirección fail-closed:
/// ante la duda un fallo cuenta como tocado y no hay reencolado.
#[must_use]
pub fn identidad(test: &str) -> String {
    crate::atribucion::clave(&test.replace("::", "."))
}

/// Selección del gate de entrega verde sobre `head`: la que el gate ya
/// computó (`tests` de la fila `entrega` del libro). `None` sin entrega
/// verde sobre el head: fail-closed. Ante varias filas verdes vale la de
/// selección más ancha.
#[must_use]
pub fn seleccion_entrega_verde(libro: &[Value], head: &str) -> Option<Vec<String>> {
    let mut mejor: Option<Vec<String>> = None;
    for fila in libro {
        let r = fila.as_object()?;
        if r.get("etapa").and_then(Value::as_str) != Some("entrega") {
            continue;
        }
        if r.get("sha").and_then(Value::as_str) != Some(head) {
            continue;
        }
        // ENTREGA-SIN-SUITE-AMPLIA: the selection did not run, so this row's
        // tests do not say what the PR touches. Fail-closed: no attribution.
        if r.get("motivo")
            .and_then(Value::as_str)
            .is_some_and(|m| m.starts_with(crate::seleccion::AMPLIA))
        {
            continue;
        }
        if !crate::delivery::green(r) {
            continue;
        }
        let seleccion: Vec<String> = r
            .get("tests")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if mejor
            .as_ref()
            .is_none_or(|m: &Vec<String>| seleccion.len() > m.len())
        {
            mejor = Some(seleccion);
        }
    }
    mejor
}

/// Whether every merge failure is foreign to the PR: none of the failing
/// tests is in the delivery selection of this same head, and that delivery
/// is green. An empty failure list, an empty or missing delivery selection
/// (`tests` null: `sin gate_entrega`, or the empty selection) and a
/// non-green delivery all answer `false`: the red stays the PR's.
#[must_use]
pub fn solo_ajenos(entrega_tests: &[String], entrega_verde: bool, fallos_merge: &[String]) -> bool {
    if !entrega_verde || fallos_merge.is_empty() || entrega_tests.is_empty() {
        return false;
    }
    let propios: BTreeSet<String> = entrega_tests.iter().map(|t| identidad(t)).collect();
    let ajenos = fallos_merge
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .all(|t| !propios.contains(&identidad(t)));
    ajenos && fallos_merge.iter().any(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn t(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn el_rojo_solo_ajeno_no_toca_la_seleccion_de_entrega() {
        let entrega = vec![t("pagos.Cobro.test_cobra"), t("pagos.Cierre.test_cierra")];
        // ` > ` and `(param)` spell the same tests as the delivery names.
        let fallos = vec![
            t("otro.Modulo.test_rompe"),
            t("status_alta_mapa.StatusAltaMapa > test_el_tope"),
        ];
        assert!(solo_ajenos(&entrega, true, &fallos));
        // The same test under another spelling still counts as touched.
        let fallos = vec![t("pagos.Cobro.test_cobra (comando='x')")];
        assert!(!solo_ajenos(&entrega, true, &fallos));
        // JUnit `::` names the same test as the dotted selector.
        let fallos = vec![t("pagos::Cobro::test_cobra")];
        assert!(!solo_ajenos(&entrega, true, &fallos));
    }

    #[test]
    fn cierra_con_lo_dudoso_rojo_de_la_pr() {
        let entrega = vec![t("a.B.test_uno")];
        let fallos = vec![t("b.C.test_dos")];
        // Delivery red: the order already goes back for its own red.
        assert!(!solo_ajenos(&entrega, false, &fallos));
        // No selection to compare against: no verdict from here.
        assert!(!solo_ajenos(&[], true, &fallos));
        assert!(!solo_ajenos(&entrega, true, &[]));
        // A touched failure among foreign ones stays the PR's red.
        let mixto = vec![t("b.C.test_dos"), t("a.B.test_uno")];
        assert!(!solo_ajenos(&entrega, true, &mixto));
    }

    #[test]
    fn una_entrega_amplia_no_atribuye_el_rojo_del_merge() {
        let fila = |motivo: &str| {
            serde_json::json!({
                "etapa": "entrega",
                "sha": "abc",
                "resultado": "ok-incremental",
                "modo": "incremental",
                "tests": ["pagos.Cobro.test_cobra"],
                "motivo": motivo,
            })
        };
        // The selection was skipped: its tests are not the PR's selection.
        assert_eq!(
            seleccion_entrega_verde(&[fila("seleccion-amplia: 9 de 10 unidades")], "abc"),
            None
        );
        // Any other green delivery still attributes with its tests.
        assert_eq!(
            seleccion_entrega_verde(&[fila("seleccion-vacia")], "abc"),
            Some(vec![t("pagos.Cobro.test_cobra")])
        );
    }
}
