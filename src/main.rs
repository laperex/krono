mod config;
mod ipc;
mod model;
mod providers;
mod theme;
mod ui;
mod util;

use crate::config::load_config;
use crate::ipc::{IpcCommand, IpcReply, bind_listener, send_command};
use crate::model::LauncherMode;
use crate::providers::AppState;
use crate::ui::window::KronoUi;
use crate::util::log_msg;
use gtk4::prelude::*;
use gtk4::{Application, gio, glib};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::rc::Rc;

thread_local! {
    static ACTIVE_UI: RefCell<Option<Rc<KronoUi>>> = const { RefCell::new(None) };
}

fn print_usage() {
    eprintln!(
        "krono v{} - sleek square-edge transparent Wayland launcher\n\n\
         Usage:\n\
           krono daemon                          Start background launcher daemon\n\
           krono toggle [--mode <mode>] [query]  Toggle launcher (auto-starts daemon if needed)\n\
           krono show   [--mode <mode>] [query]  Show launcher\n\
           krono hide                            Hide launcher\n\
           krono reload-theme                    Reload palette.json CSS\n\
           krono dmenu [-p <prompt>] [--allow-custom]  Read stdin lines and print selection\n\
           krono quit                            Stop running daemon\n\
           krono --version | -V                  Show version\n\n\
         Modes: all, apps, windows, clipboard, qr, calc, emoji, ssh, firefox, commands, files, vscode, power",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_mode_and_query(args: &[String]) -> (LauncherMode, Option<String>) {
    let mut mode = LauncherMode::All;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--mode" || args[i] == "-m" {
            if let Some(v) = args.get(i + 1) {
                mode = LauncherMode::from_str_loose(v);
                i += 2;
                continue;
            }
        } else if let Some(v) = args[i].strip_prefix("--mode=") {
            mode = LauncherMode::from_str_loose(v);
            i += 1;
            continue;
        }
        rest.push(args[i].clone());
        i += 1;
    }
    let query = if rest.is_empty() {
        None
    } else {
        Some(rest.join(" "))
    };
    (mode, query)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sub = args.first().map(String::as_str).unwrap_or("toggle");

    match sub {
        "-h" | "--help" | "help" => {
            print_usage();
        }
        "-V" | "--version" | "version" => {
            println!("krono {}", env!("CARGO_PKG_VERSION"));
        }
        "daemon" => run_daemon(),
        "dmenu" => run_dmenu(args.get(1..).unwrap_or(&[])),
        "hide" => {
            if let Err(e) = send_command(&IpcCommand::Hide) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "reload-theme" => {
            if let Err(e) = send_command(&IpcCommand::ReloadTheme) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "quit" => {
            if let Err(e) = send_command(&IpcCommand::Quit) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "show" | "toggle" => {
            let (mode, query) = parse_mode_and_query(args.get(1..).unwrap_or(&[]));
            let cmd = if sub == "show" {
                IpcCommand::Show {
                    mode,
                    query: query.clone(),
                }
            } else {
                IpcCommand::Toggle {
                    mode,
                    query: query.clone(),
                }
            };
            if send_command(&cmd).is_err() {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe)
                        .arg("daemon")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    for _ in 0..40 {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                        if send_command(&IpcCommand::Show {
                            mode,
                            query: query.clone(),
                        })
                        .is_ok()
                        {
                            return;
                        }
                    }
                }
                eprintln!("krono: failed to start daemon");
                std::process::exit(1);
            }
        }
        _ => {
            let (mode, query) = parse_mode_and_query(args.as_slice());
            let cmd = IpcCommand::Toggle { mode, query };
            if let Err(e) = send_command(&cmd) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
}

fn run_dmenu(args: &[String]) {
    let mut prompt: Option<String> = None;
    let mut allow_custom = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-p" | "--prompt" => {
                if let Some(v) = args.get(i + 1) {
                    prompt = Some(v.clone());
                    i += 2;
                    continue;
                }
            }
            "--allow-custom" => {
                allow_custom = true;
            }
            _ => {}
        }
        i += 1;
    }

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let lines: Vec<String> = input
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let cfg = load_config();
    log_msg(&format!(
        "krono v{} dmenu start lines={} prompt={:?}",
        env!("CARGO_PKG_VERSION"),
        lines.len(),
        prompt
    ));
    let state = AppState::new(cfg);
    *state.dmenu_lines.write().unwrap() = lines;
    *state.dmenu_prompt.write().unwrap() = prompt;
    *state.dmenu_allow_custom.write().unwrap() = allow_custom;

    let app = Application::builder()
        .application_id("org.laperex.krono.dmenu")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let state_cl = state.clone();
    app.connect_activate(move |app| {
        // Retain Rc<KronoUi> for the lifetime of the GTK loop; otherwise weak signal handlers drop immediately.
        ACTIVE_UI.with(|slot| {
            if slot.borrow().is_some() {
                return;
            }
            let ui = KronoUi::new(app, state_cl.clone(), true);
            ui.show_with_mode(LauncherMode::Dmenu, None);
            *slot.borrow_mut() = Some(ui);
        });
    });
    app.run_with_args::<&str>(&[]);
    ACTIVE_UI.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn run_daemon() {
    let listener = match bind_listener() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("krono daemon: {e}");
            std::process::exit(1);
        }
    };

    log_msg(&format!("krono v{} daemon start", env!("CARGO_PKG_VERSION")));
    let cfg = load_config();
    let state = AppState::new(cfg);

    let app = Application::builder()
        .application_id("org.laperex.krono")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(move |app| {
        ACTIVE_UI.with(|slot| {
            if slot.borrow().is_some() {
                return;
            }
            let _hold = Box::leak(Box::new(app.hold()));
            let ui = KronoUi::new(app, state.clone(), false);
            *slot.borrow_mut() = Some(ui);
        });
    });

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok() && !line.trim().is_empty() {
                if let Ok(cmd) = serde_json::from_str::<IpcCommand>(line.trim()) {
                    let (tx, rx) = std::sync::mpsc::channel::<String>();
                    glib::MainContext::default().invoke(move || {
                        let resp = ACTIVE_UI.with(|slot| {
                            if let Some(ref ui) = *slot.borrow() {
                                ui.handle_ipc_command(cmd)
                            } else {
                                "not ready".into()
                            }
                        });
                        let _ = tx.send(resp);
                    });
                    let msg = rx.recv().unwrap_or_else(|_| "ok".into());
                    let reply = serde_json::to_string(&IpcReply::Ok(msg)).unwrap_or_default();
                    let mut wr = &stream;
                    let _ = wr.write_all(format!("{reply}\n").as_bytes());
                }
            }
        }
    });

    app.run_with_args::<&str>(&[]);
    ACTIVE_UI.with(|slot| {
        *slot.borrow_mut() = None;
    });
    let _ = std::fs::remove_file(ipc::socket_path());
}
