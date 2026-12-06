//! A disposable policy worker. A panic or exit cannot take the Wayland server with it.
use fractal_core::protocol::{MAX_MESSAGE, Request, execute};
use std::io::{self, Read, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut size = [0; 4];
        match input.read_exact(&mut size) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            result => result?,
        }
        let size = u32::from_be_bytes(size) as usize;
        if size > MAX_MESSAGE {
            return Err("policy request too large".into());
        }
        let mut bytes = vec![0; size];
        input.read_exact(&mut bytes)?;
        let request: Request = serde_json::from_slice(&bytes)?;
        let response = execute(request)?;
        let bytes = serde_json::to_vec(&response)?;
        if bytes.len() > MAX_MESSAGE {
            return Err("policy response too large".into());
        }
        output.write_all(&(bytes.len() as u32).to_be_bytes())?;
        output.write_all(&bytes)?;
        output.flush()?;
    }
}
