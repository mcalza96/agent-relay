//! What a re-queue of the same head asks of the gate book: a green delivery
//! over that head. Also the gate's own test identity, which keys inherited
//! reds.

use serde_json::Value;

/// Identidad de un test con la clave del propio gate, tratando el `::`
/// de JUnit como el `.` del selector con nombre (`classname::name` y
/// `classname > name` nombran el mismo test). Solo une ortografías que
/// el gate ya emite; nunca adivina por el nombre.
#[must_use]
pub fn identidad(test: &str) -> String {
    crate::atribucion::clave(&test.replace("::", "."))
}

/// Whether the book holds a green delivery over `head`. A delivery whose
/// selection did not run ([`crate::seleccion::AMPLIA`]) does not count.
#[must_use]
pub fn entrega_verde(libro: &[Value], head: &str) -> bool {
    libro.iter().filter_map(Value::as_object).any(|r| {
        let texto = |k: &str| r.get(k).and_then(Value::as_str);
        texto("etapa") == Some("entrega")
            && texto("sha") == Some(head)
            && !texto("motivo").is_some_and(|m| m.starts_with(crate::seleccion::AMPLIA))
            && crate::delivery::green(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delivery_that_skipped_its_selection_is_not_a_green_delivery() {
        let fila = |motivo: &str| {
            serde_json::json!({
                "etapa": "entrega",
                "sha": "abc",
                "resultado": "ok-incremental",
                "modo": "incremental",
                "tests": {"corridos": 10, "fallidos": 0, "errores": 0, "saltados": 0},
                "motivo": motivo,
            })
        };
        assert!(!entrega_verde(
            &[fila("seleccion-amplia: 9 de 10 unidades")],
            "abc"
        ));
        assert!(entrega_verde(&[fila("seleccion-vacia")], "abc"));
        assert!(!entrega_verde(&[fila("seleccion-vacia")], "otro"));
    }
}
