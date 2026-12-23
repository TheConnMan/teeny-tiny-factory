use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

fn serve(port: u16, label: &str) {
    let listener = TcpListener::bind(("0.0.0.0", port)).expect("bind");
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let label = label.to_string();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = format!(
                "<!doctype html><title>Teeny Tiny Factory</title><h1>Teeny Tiny Factory</h1><p>{label}</p>"
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        });
    }
}

fn main() {
    let _ = std::fs::create_dir_all("/data");
    thread::spawn(|| serve(8081, "model gate placeholder"));
    thread::spawn(|| serve(8082, "package proxy placeholder"));
    serve(8080, "placeholder is live; the factory binary lands here next");
}
