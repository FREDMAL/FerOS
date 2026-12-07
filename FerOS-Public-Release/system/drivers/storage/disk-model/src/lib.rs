#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    ReadRequest { client: String, resource: String },
    DataResponse { data: String },
    AccessDenied { reason: String },
}

/// Política demonstrativa: só aceita caminhos absolutos dentro de /public/.
/// Um driver real também precisaria validar o descritor/dispositivo e o filesystem.
fn is_public_path(resource: &str) -> bool {
    let normalized = resource.replace('\\', "/");
    normalized.starts_with("/public/")
        && !normalized.contains('\0')
        && !normalized.contains("//")
        && normalized.split('/').all(|part| part != "." && part != "..")
        && normalized.len() > "/public/".len()
}

pub fn handle_message(msg: &Message) -> Message {
    match msg {
        Message::ReadRequest { resource, .. } if is_public_path(resource) =>
            Message::DataResponse {
                data: format!("Conteúdo demonstrativo de [{}]", resource),
            },
        _ => Message::AccessDenied {
            reason: "Caminho inválido ou recurso não público.".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_public_file() {
        let msg = Message::ReadRequest {
            client: "Shell".into(),
            resource: "/public/readme.txt".into(),
        };
        assert!(matches!(handle_message(&msg), Message::DataResponse { .. }));
    }

    #[test]
    fn rejects_traversal_even_when_called_directly() {
        let msg = Message::ReadRequest {
            client: "Shell".into(),
            resource: "/public/../../etc/passwd".into(),
        };
        assert!(matches!(handle_message(&msg), Message::AccessDenied { .. }));
    }

    #[test]
    fn rejects_duplicate_separators() {
        let msg = Message::ReadRequest {
            client: "Shell".into(),
            resource: "/public//secret".into(),
        };
        assert!(matches!(handle_message(&msg), Message::AccessDenied { .. }));
    }
}
