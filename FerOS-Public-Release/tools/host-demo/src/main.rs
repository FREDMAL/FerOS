//! Demonstração do FerOS no host: Root Manager (política de acesso) + driver de disco
//! modelo + fila IPC do kernel (`fer_kernel::ipc::messages`). Não representa o
//! scheduler bare-metal. Legado: `main()` do modo `host-demo` do kernel C3.201.

fn main() {
    use fer_root_manager::{Message, RootManager};
    use fer_kernel::ipc::messages::{send_bit, Ipc, Message as IpcMessage};

    println!("======================================");
    println!("          FerOS Kernel v0.25.0 (C14)");
    println!("     Microkernel modular - host demo");
    println!("======================================");

    let manager = RootManager::new();
    let allowed = Message::ReadRequest {
        client: "Shell".into(),
        resource: "/public/readme.txt".into(),
    };
    println!("[Kernel] Requisição 1 -> {:?}", manager.route_ipc("Shell", allowed));

    let denied = Message::ReadRequest {
        client: "Shell".into(),
        resource: "/system/shadow_passwords".into(),
    };
    println!("[Kernel] Requisição 2 -> {:?}", manager.route_ipc("Shell", denied));

    println!("\n[IPC] Testando mensagens entre tarefas...");
    let ipc = Ipc::new();
    ipc.register(1).expect("register task 1");
    ipc.register(2).expect("register task 2");
    let ping = IpcMessage::new(1, 2, 1, b"ping da tarefa 1").expect("message");
    // Fora do kernel so existe o envio autorizado pela mascara de destinos do processo.
    ipc.send_authorized(ping, send_bit(2)).expect("send IPC");
    let received = ipc.receive(2).expect("receive IPC").expect("queued message");
    println!("[IPC] Tarefa {} -> tarefa {}: {}", received.from, received.to,
        core::str::from_utf8(received.data()).unwrap_or("<dados binarios>"));
    println!("[IPC] Fila apos recebimento: {} mensagem(ns)", ipc.pending(2).unwrap());
    println!("[IPC] TESTE DE FILA: OK (demo host; nao representa scheduler bare-metal)");
}
