use crate::{audit, auth, App};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::time::Duration;
use tokio::sync::mpsc;
use vmdash_proto as p;

struct Term {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

fn shell_for(run_as: &str) -> CommandBuilder {
    let euid_root = unsafe { libc::geteuid() } == 0;
    let mut cmd = if run_as == "root" && euid_root {
        let mut c = CommandBuilder::new("/bin/bash");
        c.arg("-l");
        c.env("HOME", "/root");
        c
    } else {
        // `su -l` from root needs no password and sets up HOME, PATH, groups.
        let mut c = CommandBuilder::new("su");
        c.args(["-l", "--", run_as]);
        c
    };
    cmd.env("TERM", "xterm-256color");
    cmd.env("LANG", "C.UTF-8");
    cmd
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(10, 500), rows: rows.clamp(2, 200), pixel_width: 0, pixel_height: 0 }
}

pub async fn handle(socket: WebSocket, app: App, token: String, user: String, run_as: String) {
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(256);
    let (exit_tx, mut exit_rx) = mpsc::unbounded_channel::<u16>();

    let writer = tokio::spawn(async move {
        while let Some(b) = out_rx.recv().await {
            if sink.send(Message::Binary(b)).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let mut terms: HashMap<u16, Term> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(15));

    loop {
        tokio::select! {
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else { break };
                let Message::Binary(buf) = msg else {
                    if matches!(msg, Message::Close(_)) { break }
                    continue;
                };
                let Some((kind, chan, payload)) = p::decode(&buf) else { continue };
                // Re-validate on every message so logout/expiry cuts the connection.
                if auth::session_check(&app.cfg, &app.auth, &token).is_none() { break }
                match kind {
                    p::OPEN => {
                        if chan == 0 || terms.contains_key(&chan) { continue }
                        if terms.len() >= app.cfg.max_terminals {
                            let _ = out_tx.send(p::encode(p::ERROR, chan, b"terminal limit reached")).await;
                            continue;
                        }
                        let (cols, rows) = p::unpack_size(payload).unwrap_or((80, 24));
                        match open(&run_as, chan, cols, rows, out_tx.clone(), exit_tx.clone()) {
                            Ok(t) => {
                                audit(&app, "terminal_open", &user, &format!("chan={chan} run_as={run_as}"));
                                terms.insert(chan, t);
                                let _ = out_tx.send(p::encode(p::OPENED, chan, &[])).await;
                            }
                            Err(e) => {
                                let _ = out_tx.send(p::encode(p::ERROR, chan, e.as_bytes())).await;
                            }
                        }
                    }
                    p::DATA => {
                        if let Some(t) = terms.get_mut(&chan) {
                            let _ = t.writer.write_all(payload);
                            let _ = t.writer.flush();
                        }
                    }
                    p::RESIZE => {
                        if let (Some(t), Some((c, r))) = (terms.get(&chan), p::unpack_size(payload)) {
                            let _ = t.master.resize(size(c, r));
                        }
                    }
                    p::CLOSE => {
                        if let Some(mut t) = terms.remove(&chan) {
                            let _ = t.killer.kill();
                            audit(&app, "terminal_close", &user, &format!("chan={chan}"));
                        }
                    }
                    _ => {}
                }
            }
            Some(chan) = exit_rx.recv() => {
                if terms.remove(&chan).is_some() {
                    audit(&app, "terminal_exit", &user, &format!("chan={chan}"));
                }
            }
            _ = tick.tick() => {
                if auth::session_check(&app.cfg, &app.auth, &token).is_none() { break }
            }
        }
    }

    for (chan, mut t) in terms.drain() {
        let _ = t.killer.kill();
        audit(&app, "terminal_close", &user, &format!("chan={chan} reason=disconnect"));
    }
    drop(out_tx);
    let _ = writer.await;
}

fn open(
    run_as: &str,
    chan: u16,
    cols: u16,
    rows: u16,
    out: mpsc::Sender<Vec<u8>>,
    exit_tx: mpsc::UnboundedSender<u16>,
) -> Result<Term, String> {
    let pair = native_pty_system().openpty(size(cols, rows)).map_err(|e| e.to_string())?;
    let mut child = pair.slave.spawn_command(shell_for(run_as)).map_err(|e| e.to_string())?;
    drop(pair.slave);
    let killer = child.clone_killer();
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;

    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out.blocking_send(p::encode(p::DATA, chan, &buf[..n])).is_err() {
                        break;
                    }
                }
            }
        }
        let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
        let _ = out.blocking_send(p::encode(p::EXIT, chan, &code.to_be_bytes()));
        let _ = exit_tx.send(chan);
    });

    Ok(Term { writer, master: pair.master, killer })
}
