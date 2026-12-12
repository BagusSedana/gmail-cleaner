use crate::error::AppError;
use crate::gmail::is_valid_message_id;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::Path;

const MAX_LOG_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrashLogFile {
    pub query: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogSummary {
    pub file: String,
    pub query: String,
    pub count: usize,
}

pub fn is_valid_log_name(file: &str) -> bool {
    let Some(mid) = file
        .strip_prefix("trash-")
        .and_then(|s| s.strip_suffix(".json"))
    else {
        return false;
    };
    !mid.is_empty()
        && mid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn write_trash_log(log_dir: &Path, query: &str, ids: &[String]) -> Result<String, AppError> {
    fs::create_dir_all(log_dir)
        .map_err(|e| AppError::internal(format!("Gagal membuat folder log: {e}")))?;
    let stamp = Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ");
    let mut file = format!("trash-{stamp}.json");
    let mut seq = 1usize;
    while log_dir.join(&file).exists() {
        file = format!("trash-{stamp}-{seq}.json");
        seq += 1;
    }
    let payload = TrashLogFile {
        query: query.to_owned(),
        ids: ids.to_vec(),
    };
    let raw = serde_json::to_string_pretty(&payload)
        .map_err(|_| AppError::internal("Gagal menyiapkan file log restore."))?;
    fs::write(log_dir.join(&file), raw)
        .map_err(|e| AppError::internal(format!("Gagal menyimpan file log restore: {e}")))?;
    Ok(file)
}

pub fn read_trash_log(log_dir: &Path, file: &str) -> Result<TrashLogFile, AppError> {
    if !is_valid_log_name(file) {
        return Err(AppError::bad_request("Nama file log nggak valid."));
    }
    let path = log_dir.join(file);
    let meta = fs::symlink_metadata(&path)
        .map_err(|_| AppError::not_found("File log nggak ketemu."))?;
    if !meta.file_type().is_file() {
        return Err(AppError::bad_request("File log tidak valid."));
    }
    if meta.len() > MAX_LOG_FILE_BYTES {
        return Err(AppError::bad_request("File log terlalu besar."));
    }
    let f = fs::File::open(&path).map_err(|_| AppError::not_found("File log nggak ketemu."))?;
    let mut raw = String::new();
    let read = f
        .take(MAX_LOG_FILE_BYTES + 1)
        .read_to_string(&mut raw)
        .map_err(|_| AppError::bad_request("Isi file log rusak."))?;
    if read as u64 > MAX_LOG_FILE_BYTES {
        return Err(AppError::bad_request("File log terlalu besar."));
    }
    let parsed: TrashLogFile =
        serde_json::from_str(&raw).map_err(|_| AppError::bad_request("Isi file log rusak."))?;
    if !parsed.ids.iter().all(|id| is_valid_message_id(id)) {
        return Err(AppError::bad_request("Daftar ID di file log tidak valid."));
    }
    Ok(parsed)
}

pub fn list_logs(log_dir: &Path) -> Result<Vec<LogSummary>, AppError> {
    let entries = match fs::read_dir(log_dir) {
        Ok(e) => e,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(AppError::internal(format!("Gagal membaca folder log: {err}"))),
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| is_valid_log_name(name))
        .collect();
    names.sort();
    names.reverse();

    let mut out = Vec::new();
    for file in names {
        if let Ok(parsed) = read_trash_log(log_dir, &file) {
            out.push(LogSummary {
                file,
                query: parsed.query,
                count: parsed.ids.len(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn write_read_and_list_logs_sorted_newest_first() {
        let dir = tempdir().unwrap();
        let f1 = write_trash_log(dir.path(), "older_than:5y -is:starred -is:important", &["a".into(), "b".into()]).unwrap();
        assert!(is_valid_log_name(&f1));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let f2 = write_trash_log(dir.path(), "older_than:2y -is:starred -is:important", &["c".into()]).unwrap();
        assert!(is_valid_log_name(&f2));
        assert_ne!(f1, f2);

        let loaded = read_trash_log(dir.path(), &f1).unwrap();
        assert_eq!(loaded.ids, vec!["a", "b"]);

        let list = list_logs(dir.path()).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].file, f2);
        assert_eq!(list[0].count, 1);
        assert_eq!(list[1].file, f1);
        assert_eq!(list[1].count, 2);
    }

    #[test]
    fn restore_rejects_path_traversal_and_list_logs_skips_corrupt_json() {
        assert!(!is_valid_log_name("../token.json"));
        assert!(!is_valid_log_name("sub/trash-1.json"));
        assert!(!is_valid_log_name("sub\\trash-1.json"));
        assert!(!is_valid_log_name("trash-.json"));
        assert!(!is_valid_log_name("other-1.json"));
        assert!(is_valid_log_name("trash-2026-12-12T08-00-00-000Z.json"));

        let dir = tempdir().unwrap();
        assert!(read_trash_log(dir.path(), "../token.json").is_err());

        let valid = write_trash_log(dir.path(), "q", &["x".into()]).unwrap();
        fs::write(dir.path().join("trash-corrupt.json"), "{not-valid-json").unwrap();
        fs::write(dir.path().join("unrelated.json"), "{}").unwrap();

        let list = list_logs(dir.path()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].file, valid);

        fs::write(
            dir.path().join("trash-bad-ids.json"),
            r#"{"query":"q","ids":["../evil"]}"#,
        )
        .unwrap();
        assert!(read_trash_log(dir.path(), "trash-bad-ids.json").is_err());
    }
}
