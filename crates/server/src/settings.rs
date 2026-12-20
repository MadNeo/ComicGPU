use super::*;
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf};
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub output_directory: String,
    pub workers: usize,
    pub profile: String,
    pub gpu: bool,
}
fn location() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".config")
        });
    base.join("ComicGPU").join("settings.json")
}
pub fn load() -> Settings {
    std::fs::read(location())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Settings {
            workers: 1,
            profile: "digital".into(),
            ..Default::default()
        })
}
pub async fn get_settings() -> Json<Settings> {
    Json(load())
}
pub async fn save_settings(Json(settings): Json<Settings>) -> ApiResult<Json<Settings>> {
    if !(1..=4).contains(&settings.workers)
        || !["digital", "scan", "manga"].contains(&settings.profile.as_str())
    {
        return Err(error("Ongeldige instellingen"));
    }
    if !settings.output_directory.is_empty() {
        let directory = std::path::Path::new(&settings.output_directory);
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(error("Kies een bestaande absolute uitvoermap"));
        }
        tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    }
    let path = location();
    std::fs::create_dir_all(path.parent().unwrap()).map_err(error)?;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(error)?;
    file.write_all(&serde_json::to_vec_pretty(&settings).map_err(error)?)
        .map_err(error)?;
    file.persist(path).map_err(error)?;
    Ok(Json(settings))
}
pub async fn choose_folder() -> ApiResult<Json<serde_json::Value>> {
    #[cfg(windows)]
    {
        let folder = tokio::task::spawn_blocking(|| {
            rfd::FileDialog::new()
                .set_title("Uitvoermap kiezen")
                .pick_folder()
        })
        .await
        .map_err(error)?;
        return Ok(Json(
            serde_json::json!({"path":folder.map(|p| p.to_string_lossy().into_owned())}),
        ));
    }
    #[cfg(not(windows))]
    Err(error("Vul het pad naar een map op de server in"))
}
pub fn save_output(
    directory: &std::path::Path,
    filename: &str,
    write: impl FnOnce(&mut std::fs::File) -> anyhow::Result<()>,
) -> anyhow::Result<PathBuf> {
    use anyhow::Context;
    let name = filename.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let base = std::path::Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("comic");
    let mut file = tempfile::NamedTempFile::new_in(directory).with_context(|| {
        format!(
            "Controleer de uitvoermap en schrijfrechten: {}",
            directory.display()
        )
    })?;
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    for index in 1..=10000 {
        let suffix = if index == 1 {
            String::new()
        } else {
            format!(" ({index})")
        };
        let path = directory.join(format!("{base}_verbeterd{suffix}.cbz"));
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("Geen vrije bestandsnaam gevonden in de uitvoermap")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_unique_and_failed_export_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let save = |bytes: &[u8]| save_output(dir.path(), "Boek.cbr", |f| Ok(f.write_all(bytes)?));
        let first = save(b"one").unwrap();
        let second = save(b"two").unwrap();
        assert_eq!(first, dir.path().join("Boek_verbeterd.cbz"));
        assert_eq!(second, dir.path().join("Boek_verbeterd (2).cbz"));
        assert_eq!(std::fs::read(first).unwrap(), b"one");
        assert!(save_output(dir.path(), "fout", |f| {
            f.write_all(b"partial")?;
            anyhow::bail!("stop")
        })
        .is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }
}
