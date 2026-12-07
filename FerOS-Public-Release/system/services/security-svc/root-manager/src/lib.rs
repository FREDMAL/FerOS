use fer_disk_driver::handle_message;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    ReadRequest { client: String, resource: String },
    DataResponse { data: String },
    AccessDenied { reason: String },
}

pub struct RootManager;

impl RootManager {
    pub fn new() -> Self { Self }

    pub fn route_ipc(&self, client_name: &str, msg: Message) -> Message {
        match msg {
            Message::ReadRequest { client, resource } => {
                if client != client_name {
                    return Message::AccessDenied {
                        reason: "Identidade do remetente não confere.".into(),
                    };
                }
                if Self::check_permission(&client, &resource) {
                    let request = fer_disk_driver::Message::ReadRequest { client, resource };
                    match handle_message(&request) {
                        fer_disk_driver::Message::DataResponse { data } =>
                            Message::DataResponse { data },
                        _ => Message::AccessDenied { reason: "Resposta inválida do driver.".into() },
                    }
                } else {
                    Message::AccessDenied {
                        reason: format!("Processo '{}' bloqueado pelo Fer Manager.", client),
                    }
                }
            }
            _ => Message::AccessDenied { reason: "Protocolo desconhecido.".into() },
        }
    }

    fn check_permission(client: &str, resource: &str) -> bool {
        let normalized = resource.replace('\\', "/");
        client == "Shell"
            && normalized.starts_with("/public/")
            && normalized.len() > "/public/".len()
            && !normalized.contains("//")
            && !normalized.contains('\0')
            && !normalized.split('/').any(|part| part == "." || part == "..")
    }
}

impl Default for RootManager {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_public_file() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Shell".into(), resource: "/public/readme.txt".into()
        });
        assert!(matches!(r, Message::DataResponse { .. }));
    }
    #[test]
    fn denies_system_file() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Shell".into(), resource: "/system/shadow_passwords".into()
        });
        assert!(matches!(r, Message::AccessDenied { .. }));
    }
    #[test]
    fn denies_path_traversal() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Shell".into(), resource: "/public/../../etc/passwd".into()
        });
        assert!(matches!(r, Message::AccessDenied { .. }));
    }
    #[test]
    fn denies_spoofed_client() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Admin".into(), resource: "/public/readme.txt".into()
        });
        assert!(matches!(r, Message::AccessDenied { .. }));
    }

    #[test]
    fn denies_duplicate_separators() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Shell".into(), resource: "/public//secret".into()
        });
        assert!(matches!(r, Message::AccessDenied { .. }));
    }

    #[test]
    fn denies_empty_public_path() {
        let r = RootManager::new().route_ipc("Shell", Message::ReadRequest {
            client: "Shell".into(), resource: "/public/".into()
        });
        assert!(matches!(r, Message::AccessDenied { .. }));
    }
}
