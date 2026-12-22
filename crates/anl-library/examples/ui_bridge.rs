//! Lets the window be tried in a browser with real videos: `npm run dev` in `app`, this program
//! with a folder of videos, then `http://localhost:1420/?kopru`. Deleting there is real.

use anl_library::{export_edit, make_copy, CopyKind, EditPlan, Jobs, MediaServer};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

struct App {
    dir: PathBuf,
    media: MediaServer,
    jobs: Jobs,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl App {
    fn file(&self, args: &Value) -> Result<PathBuf, String> {
        let p = PathBuf::from(args["path"].as_str().unwrap_or_default());
        self.check(&p)?;
        Ok(p)
    }

    fn check(&self, p: &Path) -> Result<(), String> {
        if p.parent() == Some(&self.dir) && p.is_file() { Ok(()) } else { Err(format!("not in the folder: {}", p.display())) }
    }

    fn list(&self) -> Result<Value, String> {
        let mut all = Vec::new();
        for e in std::fs::read_dir(&self.dir).map_err(text)?.flatten() {
            let (p, meta) = (e.path(), e.metadata().map_err(text)?);
            if !p.extension().is_some_and(|x| x == "mp4" || x == "mkv") {
                continue;
            }
            let v = self.media.register(&p);
            all.push(json!({
                "path": p, "name": e.file_name().to_string_lossy(), "folder": "Test",
                "size_mb": meta.len() as f64 / 1_048_576.0, "duration_secs": v.duration_secs,
                "width": v.width, "height": v.height, "codec": v.codec, "is_clip": false, "thumbnail": null,
                "modified_unix": meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()),
            }));
        }
        Ok(all.into())
    }

    fn call(&self, cmd: &str, args: &Value) -> Result<Value, String> {
        let plan = || -> Result<EditPlan, String> {
            let plan: EditPlan = serde_json::from_value(args["plan"].clone()).map_err(text)?;
            plan.clips.iter().try_for_each(|c| self.check(&c.path))?;
            plan.checked().map_err(text)
        };
        Ok(match cmd {
            "list_recordings" => self.list()?,
            "get_playback_source" => json!(self.media.register(&self.file(args)?)),
            "delete_recording" => {
                let p = self.file(args)?;
                self.jobs.stop_using(&p, Duration::from_secs(20));
                self.media.release(&p);
                std::fs::remove_file(&p).map_err(text)?;
                json!({ "done": true, "used_by": [] })
            }
            "export_h264" => json!(make_copy(&self.jobs, &self.file(args)?, CopyKind::Share).map_err(text)?),
            "optimize_av1" => json!(make_copy(&self.jobs, &self.file(args)?, CopyKind::Small).map_err(text)?),
            "edit_preview" => json!(self.media.preview(plan()?)),
            "edit_export" => {
                json!(export_edit(&self.jobs, plan()?, args["quick"] == true).map_err(text)?)
            }
            "list_jobs" => json!(self.jobs.list()),
            "cancel_job" => {
                self.jobs.stop(args["id"].as_u64().unwrap_or(0));
                Value::Null
            }
            _ => return Err(format!("unknown command {cmd}")),
        })
    }

    fn answer(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let cmd = line.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
        let mut length = 0;
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let args = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (status, body) = match self.call(&cmd, &args) {
            Ok(v) => ("200 OK", v),
            Err(e) => ("500 Error", json!(e)),
        };
        let body = body.to_string();
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: http://localhost:1420\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("give the folder with the videos"));
    let app = App { dir, media: MediaServer::start().expect("media server"), jobs: Jobs::default() };
    let listener = TcpListener::bind("127.0.0.1:1421").expect("port 1421");
    println!("ready");
    std::thread::scope(|s| {
        for conn in listener.incoming().flatten() {
            let app = &app;
            s.spawn(move || app.answer(conn));
        }
    });
}
