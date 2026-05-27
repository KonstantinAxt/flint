use anyhow::Result;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};

pub struct PtySession {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    /// Send (cols, rows) to resize the PTY.
    pub resize_tx: std::sync::mpsc::SyncSender<(u16, u16)>,
    /// Keep the child alive — portable-pty kills the process on Drop.
    _child: Box<dyn portable_pty::Child + Send>,
}

impl PtySession {
    pub fn spawn(rows: u16, cols: u16, term: &str) -> Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        // Set TERM so programs like vim know what they're running in.
        cmd.env("TERM", term);

        // Spawn the shell in the slave PTY. Drop the slave right after — the
        // child holds its own reference to the slave fd.
        let _child = pair.slave.spawn_command(cmd)?;

        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        // Move master into a dedicated thread that handles resize requests.
        let (resize_tx, resize_rx) = std::sync::mpsc::sync_channel::<(u16, u16)>(4);
        let master = pair.master;
        std::thread::spawn(move || {
            while let Ok((cols, rows)) = resize_rx.recv() {
                if let Err(e) = master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                }) {
                    tracing::warn!("PTY resize failed: {e}");
                }
            }
            // When the channel closes, the master fd is dropped here,
            // which sends SIGHUP to the shell and cleans up the PTY.
        });

        Ok(PtySession {
            reader,
            writer,
            resize_tx,
            _child,
        })
    }
}
