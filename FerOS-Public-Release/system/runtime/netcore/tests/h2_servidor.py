# Servidor HTTP/2 de teste (h2c, conhecimento prévio) com a biblioteca `h2` do Python: outra implementação, para o
# cliente do Fer (`netcore::h2`) conversar com algo que ele não escreveu. Usado por `tests/h2_servidor.rs`.
import socket, sys, h2.connection, h2.config, h2.events
GRANDE = bytes(i % 251 for i in range(3 * 1024 * 1024))
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", 0)); s.listen(1)
print(s.getsockname()[1], flush=True)
c, _ = s.accept()
conn = h2.connection.H2Connection(config=h2.config.H2Configuration(client_side=False, header_encoding="utf-8"))
conn.initiate_connection(); c.sendall(conn.data_to_send())
pend = {}   # fluxo -> bytes ainda por mandar
req = {}    # fluxo -> (caminho, corpo)
def flush():
    for sid in list(pend):
        while pend[sid]:
            n = min(conn.local_flow_control_window(sid), conn.max_outbound_frame_size, len(pend[sid]))
            if n <= 0: break
            conn.send_data(sid, pend[sid][:n]); pend[sid] = pend[sid][n:]
        if not pend[sid]: conn.end_stream(sid); del pend[sid]
    c.sendall(conn.data_to_send())
def responder(sid):
    path, body = req[sid]
    if path == "/grande": data, tipo = GRANDE, "application/octet-stream"
    elif path == "/eco": data, tipo = body, "text/plain"
    else: data, tipo = "olá do servidor h2".encode(), "text/plain; charset=utf-8"
    conn.send_headers(sid, [(":status", "200"), ("content-type", tipo), ("content-length", str(len(data))), ("set-cookie", "sessao=h2; Path=/"), ("x-caminho", path)])
    pend[sid] = data; flush()
while True:
    d = c.recv(65536)
    if not d: break
    for ev in conn.receive_data(d):
        if isinstance(ev, h2.events.RequestReceived): req[ev.stream_id] = (dict(ev.headers)[":path"], b"")
        elif isinstance(ev, h2.events.DataReceived):
            p, b = req[ev.stream_id]; req[ev.stream_id] = (p, b + ev.data); conn.acknowledge_received_data(ev.flow_controlled_length, ev.stream_id)
        elif isinstance(ev, h2.events.StreamEnded): responder(ev.stream_id)
        elif isinstance(ev, h2.events.ConnectionTerminated): sys.exit(0)
    flush()
