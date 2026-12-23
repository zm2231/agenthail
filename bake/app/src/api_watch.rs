use std::io::BufRead;
use std::net::TcpListener;
use std::time::Duration;

/// Other tests' clients can land on this port once the OS reuses it, so only requests under `mark` count.
pub struct ApiWatch {
    listener: TcpListener,
    mark: String,
}

impl ApiWatch {
    pub fn new() -> ApiWatch {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        ApiWatch { listener, mark: format!("watched-{}-{unique}", std::process::id()) }
    }

    pub fn url(&self) -> String {
        format!("http://{}/{}", self.listener.local_addr().unwrap(), self.mark)
    }

    pub fn reached(&self) -> Option<String> {
        while let Ok((stream, _)) = self.listener.accept() {
            stream.set_nonblocking(false).ok()?;
            stream.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
            let mut line = String::new();
            let _ = std::io::BufReader::new(stream).read_line(&mut line);
            if line.contains(&format!("/{}/", self.mark)) {
                return Some(line.trim().to_string());
            }
        }
        None
    }
}
