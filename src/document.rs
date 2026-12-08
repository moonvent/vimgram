use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    Reveal,
}

/// Whether opening a containing folder could also select the document.
pub async fn open(path: PathBuf, action: Action) -> Result<bool, String> {
    if action == Action::Open {
        #[cfg(target_os = "linux")]
        let mut command = Command::new("xdg-open");
        #[cfg(target_os = "macos")]
        let mut command = Command::new("open");
        #[cfg(windows)]
        let mut command = Command::new("explorer.exe");
        command.arg(&path);
        launch(command)?;
        return Ok(true);
    }

    #[cfg(target_os = "linux")]
    {
        if show_items(&path).await.is_ok() {
            return Ok(true);
        }
        let folder = path.parent().ok_or("The file has no containing folder")?;
        let mut command = Command::new("xdg-open");
        command.arg(folder);
        launch(command)?;
        Ok(false)
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command.arg("-R").arg(&path);
        launch(command)?;
        Ok(true)
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("explorer.exe");
        let mut select = std::ffi::OsString::from("/select,");
        select.push(&path);
        command.arg(select);
        launch(command)?;
        Ok(true)
    }
}

#[cfg(target_os = "linux")]
async fn show_items(path: &Path) -> Result<(), String> {
    let uri = url::Url::from_file_path(path).map_err(|_| "Invalid file path")?;
    let bus = zbus::Connection::session().await.map_err(|e| e.to_string())?;
    bus.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowItems",
        &(vec![uri.as_str()], ""),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn launch(mut command: Command) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Copy a downloaded file to Downloads, never overwriting an existing file.
/// For open and reveal, reuse an earlier download if its contents match.
pub fn save(src: &Path, dir: &Path, name: &str, reuse: bool) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = Path::new(name).file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => (stem, &name[stem.len()..]),
        _ => (name.as_str(), ""),
    };
    let mut source = File::open(src)?;
    let size = source.metadata()?.len();
    if reuse {
        let numbered_prefix = format!("{stem} (");
        for entry in std::fs::read_dir(dir)?.flatten() {
            let filename = entry.file_name();
            let Some(filename) = filename.to_str() else { continue };
            let numbered = filename.strip_prefix(&numbered_prefix)
                .and_then(|tail| tail.strip_suffix(ext))
                .and_then(|tail| tail.strip_suffix(')'))
                .is_some_and(|number| number.parse::<usize>().is_ok_and(|n| n > 0));
            if (filename == name || numbered)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.metadata().is_ok_and(|meta| meta.len() == size)
                && same_contents(&mut source, &entry.path(), size).unwrap_or(false)
            {
                return Ok(entry.path());
            }
        }
    }

    source.rewind()?;
    let mut n = 0;
    loop {
        let path = if n == 0 { dir.join(&name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        let mut output = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                n += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        if let Err(error) = io::copy(&mut source, &mut output) {
            drop(output);
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
}

fn same_contents(source: &mut File, candidate: &Path, mut size: u64) -> io::Result<bool> {
    source.rewind()?;
    let mut candidate = File::open(candidate)?;
    let mut left = [0; 8192];
    let mut right = [0; 8192];
    while size > 0 {
        let len = size.min(left.len() as u64) as usize;
        source.read_exact(&mut left[..len])?;
        candidate.read_exact(&mut right[..len])?;
        if left[..len] != right[..len] {
            return Ok(false);
        }
        size -= len as u64;
    }
    Ok(candidate.read(&mut right[..1])? == 0)
}
