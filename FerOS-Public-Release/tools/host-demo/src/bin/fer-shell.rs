use fer_root_manager::{Message, RootManager};

fn main() {
    println!("[Fer Shell] Interface de comandos iniciada.");
    let manager = RootManager::new();
    let response = manager.route_ipc("Shell", Message::ReadRequest {
        client: "Shell".into(),
        resource: "/public/readme.txt".into(),
    });
    println!("[Shell] Resposta: {response:?}");
}
