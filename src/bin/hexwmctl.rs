use std::env;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process;

fn ipc_socket_path() -> PathBuf {
    if let Ok(dir) = env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("hexwm.sock");
        }
    }
    PathBuf::from("/tmp/hexwm.sock")
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("Usage: hexwmctl <reload|restart|layout [tiling|monocle|floating|next]|layout-tag|status [--json]|clients [--json]|subscribe|workspace <1-9>|focus <next|prev|win_id>|scratchpad [name]|close|quit>");
        process::exit(1);
    }

    let path = ipc_socket_path();
    let mut stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("hexwmctl: cannot connect to {} ({})", path.display(), e);
            process::exit(1);
        }
    };

    let cmd = args.join(" ");
    if let Err(e) = writeln!(stream, "{}", cmd) {
        eprintln!("hexwmctl: write failed: {}", e);
        process::exit(1);
    }

    if args[0] == "subscribe" {
        let mut reader = BufReader::new(stream);
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if out.write_all(line.as_bytes()).is_err() || out.flush().is_err() {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("hexwmctl: stream read failed: {}", e);
                    process::exit(1);
                }
            }
        }
        return;
    }

    let mut reply = String::new();
    if let Err(e) = stream.read_to_string(&mut reply) {
        eprintln!("hexwmctl: read failed: {}", e);
        process::exit(1);
    }

    let out = reply.trim();
    if !out.is_empty() {
        println!("{}", out);
    }
    if out.starts_with("err:") {
        process::exit(1);
    }
}
