use std::{env, fs, io, path::PathBuf};
pub fn lock_file(dir: &std::path::Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("session.lock"))
}
pub fn directory() -> io::Result<PathBuf> {
    let root = if let Some(dir) = env::var_os("AEROBROWSER_DATA") {
        PathBuf::from(dir)
    } else {
        PathBuf::from(env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA"))?)
            .join("AeroBrowser")
    };
    fs::create_dir_all(&root)?;
    std::path::absolute(root)
}
